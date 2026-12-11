//! Renzora's markup loader.
//!
//! Walks a parsed `HtmlTemplate` and spawns a `bevy_ui` entity tree. Each
//! `<node>` / `<text>` / `<image>` / `<button>` becomes a real entity with
//! standard bevy_ui components (`Node`, `BackgroundColor`, `Text`, `TextFont`,
//! `TextColor`, `BorderColor`, etc.) attached directly, with no per-frame style
//! re-assertion: components hold the truth, and bevy_ui handles layout and
//! rendering as it does for any other UI.
//!
//! - this module walks the tree: a template's root onto its holder, each child
//!   as an entity of its own, `<slot/>` filled with the caller's children, and
//!   the body of a `<for>` once per matched entity;
//! - [`apply`] builds one node onto one entity;
//! - [`deps`] loads the components a template names with `template="..."`, so a
//!   build never starts with half of them missing;
//! - [`attrs`] holds the attribute helpers: `{prop}` substitution, design
//!   tokens, and the parsed style that maps onto a `Node`;
//! - [`text`] keeps built text on the UI font.

use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::ui::widget::NodeImageMode;
use crate::markup::parse::{
    Action, AssetServerAdaptor, Attribute, HtmlTemplate, NodeType, OnUiChange,
    OnUiEnter, OnUiExit, OnUiPress, OnUiSpawn, StyleAttr, TemplateProperties, XNode,
};

use crate::interaction::PASS_THROUGH;
use crate::markup::drag::Draggable;
use crate::markup::provenance::{MarkupImage, MarkupSource};
use crate::UiInteraction;

mod apply;
mod attrs;
mod deps;
mod text;

use apply::apply_xnode_to;
use attrs::*;
use deps::report_failed_component;

pub(crate) use attrs::substitute_text;
pub use deps::{component_path, template_deps_ready, TemplateHandles};
pub(crate) use deps::template_dir;
pub use text::MarkupText;
pub(crate) use text::{apply_ui_font_to_markup_text, markup_font_may_need_applying};

/// Spawn the template's root node onto `entity` (and its subtree as children).
///
/// `template_handle` is the asset handle the markup was loaded from; it gets
/// stamped on every spawned entity via [`MarkupSource`] so the editor knows
/// which template built it. Passing `Handle<HtmlTemplate>::default()` is
/// valid for markup with no file behind it.
#[allow(clippy::too_many_arguments)]
pub fn build_template_onto(
    commands: &mut Commands,
    server: &AssetServer,
    host: Entity,
    entity: Entity,
    template: &HtmlTemplate,
    template_handle: Handle<HtmlTemplate>,
    templates: &Assets<HtmlTemplate>,
    overrides: &HashMap<String, String>,
) {
    expand_template(commands, server, host, entity, template, template_handle, templates, overrides, None, None);
}

/// [`build_template_onto`], with the caller's children to put at the
/// template's `<slot/>`, when it is expanded from inside another template.
#[allow(clippy::too_many_arguments)]
fn expand_template(
    commands: &mut Commands,
    server: &AssetServer,
    host: Entity,
    entity: Entity,
    template: &HtmlTemplate,
    template_handle: Handle<HtmlTemplate>,
    templates: &Assets<HtmlTemplate>,
    overrides: &HashMap<String, String>,
    slot: Option<SlotFill>,
    scene_host: Option<Entity>,
) {
    let mut props = TemplateProperties::default();
    // Defaults first, then overrides win.
    for (k, v) in &template.properties {
        props.insert(k.clone(), v.clone());
    }
    for (k, v) in overrides {
        props.insert(k.clone(), v.clone());
    }

    let ctx = BuildCtx {
        server,
        templates,
        props: &props,
        slot,
        template_handle: &template_handle,
        host,
        scene_node: false,
        scene_host,
    };

    let Some(root) = template.root.first() else {
        return;
    };
    // Root entity lives at the empty path, `template.root[0]` itself.
    let root_path: Vec<u32> = Vec::new();
    apply_xnode_to(commands, &ctx, entity, root, template, &root_path);
    for (i, child) in root.children.iter().enumerate() {
        let mut child_path = root_path.clone();
        child_path.push(i as u32);
        spawn_subtree(commands, &ctx, entity, child, template, child_path);
    }
}

/// What a component's `<slot/>` is filled with: the children written inside
/// the element that used the component, and everything needed to build them
/// as part of the template they were written in.
///
/// They belong to the caller, not the component: their text sits in the
/// caller's content map, a `{prop}` in them is the caller's, and their
/// provenance is a path in the caller's file. Building them with the
/// component's own scope read their words from the wrong map.
#[derive(Copy, Clone)]
struct SlotFill<'a> {
    nodes: &'a [XNode],
    template: &'a HtmlTemplate,
    ctx: &'a BuildCtx<'a>,
    /// Where the element that used the component sits in `template`.
    path: &'a [u32],
}

#[derive(Copy, Clone)]
struct BuildCtx<'a> {
    server: &'a AssetServer,
    templates: &'a Assets<HtmlTemplate>,
    props: &'a TemplateProperties,
    slot: Option<SlotFill<'a>>,
    /// Asset handle the *current* template was loaded from. `template="..."`
    /// expansions swap this with the inner template's handle in their child
    /// context so provenance keeps pointing at the right `.html`.
    template_handle: &'a Handle<HtmlTemplate>,
    /// The entity that holds the `HtmlTemplatePath` this whole tree was built
    /// from: the data source for `{{ Component.field }}` bindings. Stays
    /// constant through nested `template="..."` expansions so a reused
    /// component (e.g. a healthbar) reads the host entity's components, not
    /// the intermediate UI node it expanded onto.
    host: Entity,
    /// Building one scene UI node from its `UiMarkup` (see
    /// `markup::scene_node`) rather than a template's tree. Such a node is
    /// scene content, so it is not hidden from the hierarchy, and its `Name` is
    /// the user's (renamed in the hierarchy) so the build leaves it alone.
    scene_node: bool,
    /// A scene node that a component (`template="..."`) is being built onto:
    /// the component's root lands on that very entity. The root is built as
    /// template content in every other respect, but the entity is still the
    /// scene's, so it keeps its name and is not hidden. Hidden, the saver
    /// dropped it with everything under it, and every card written as a
    /// component vanished from the saved scene and from the game.
    scene_host: Option<Entity>,
}

impl BuildCtx<'_> {
    /// Whether `entity` is scene content: a scene node, or one a component
    /// was built onto.
    fn is_scene_entity(&self, entity: Entity) -> bool {
        self.scene_node || self.scene_host == Some(entity)
    }
}

fn spawn_subtree(
    commands: &mut Commands,
    ctx: &BuildCtx,
    parent: Entity,
    node: &XNode,
    template: &HtmlTemplate,
    node_path: Vec<u32>,
) {
    // `<slot/>`: drop the caller's children here instead of spawning ourselves.
    if matches!(node.node_type, NodeType::Slot) {
        if let Some(fill) = ctx.slot {
            for (i, slot_child) in fill.nodes.iter().enumerate() {
                let mut path = fill.path.to_vec();
                path.push(i as u32);
                spawn_subtree(commands, fill.ctx, parent, slot_child, fill.template, path);
            }
        }
        return;
    }

    let child = commands.spawn_empty().id();
    commands.entity(parent).add_child(child);
    apply_xnode_to(commands, ctx, child, node, template, &node_path);

    // `<for>` spawns children per entity at runtime; `<input>` and `<icon>`
    // own their own text content, and a widget element (`<dropdown>`, `<card>`)
    // is filled by its ember widget. None recurse their markup children here.
    // A container element (`<tabs>`, `<accordion>`) does: its children are
    // spawned as usual and then moved into the widget as its content.
    //
    // A `template="..."` node's children were already placed by the expansion,
    // at the component's `<slot/>`; spawning them here as well showed text
    // written inside a component twice.
    let leaf_element = element_kind(node).is_some_and(|k| !k.takes_children());
    let expanded = node.template.is_some();
    if expanded || is_for_node(node) || is_input_node(node) || is_icon_node(node) || leaf_element {
        return;
    }
    for (i, grand) in node.children.iter().enumerate() {
        let mut grand_path = node_path.clone();
        grand_path.push(i as u32);
        spawn_subtree(commands, ctx, child, grand, template, grand_path);
    }
}

/// The ember widget element (`<dropdown>`, `<card>`, `<tabs>`, ...) a tag
/// stands for; see `markup::elements`.
pub(crate) fn element_kind(node: &XNode) -> Option<crate::markup::elements::ElementKind> {
    match &node.node_type {
        NodeType::Custom(n) => crate::markup::elements::ElementKind::from_tag(n),
        _ => None,
    }
}

/// True for a `<for>` element.
fn is_for_node(node: &XNode) -> bool {
    matches!(&node.node_type, NodeType::Custom(n) if n == "for")
}

/// True for an `<input>` element.
fn is_input_node(node: &XNode) -> bool {
    matches!(&node.node_type, NodeType::Custom(n) if n == "input")
}

/// True for an `<icon>` element.
fn is_icon_node(node: &XNode) -> bool {
    matches!(&node.node_type, NodeType::Custom(n) if n == "icon")
}

/// Words or an icon: content that sits inside something clickable rather than
/// being clicked itself.
fn is_label(node: &XNode) -> bool {
    matches!(node.node_type, NodeType::Text) || is_icon_node(node)
}

/// True for a `<canvas>` element, a script draw surface (see
/// [`game_ui::script_canvas`](crate::game_ui::script_canvas)).
fn is_canvas_node(node: &XNode) -> bool {
    matches!(&node.node_type, NodeType::Custom(n) if n == "canvas")
}

fn is_camera_view_node(node: &XNode) -> bool {
    matches!(&node.node_type, NodeType::Custom(n) if n == "camera_view")
}

fn is_video_node(node: &XNode) -> bool {
    matches!(&node.node_type, NodeType::Custom(n) if n == "video")
}

/// Navigate `template` from its root down `path` (chain of child indices).
fn node_at<'a>(template: &'a HtmlTemplate, path: &[u32]) -> Option<&'a XNode> {
    let mut node = template.root.first()?;
    for &idx in path {
        node = node.children.get(idx as usize)?;
    }
    Some(node)
}

/// Build the children of a `<for>` node once for a single matched `host`
/// entity, parented under `parent`. Called by `foreach::update_foreach` per
/// matched entity; each spawned subtree binds `{{ Component.field }}` against
/// `host`, so the loop body reads the entity it was spawned for.
pub fn build_for_children(
    commands: &mut Commands,
    server: &AssetServer,
    templates: &Assets<HtmlTemplate>,
    template_handle: &Handle<HtmlTemplate>,
    for_node_path: &[u32],
    host: Entity,
    parent: Entity,
) {
    let Some(template) = templates.get(template_handle) else {
        return;
    };
    let Some(for_node) = node_at(template, for_node_path) else {
        return;
    };
    let mut props = TemplateProperties::default();
    for (k, v) in &template.properties {
        props.insert(k.clone(), v.clone());
    }
    let ctx = BuildCtx {
        server,
        templates,
        props: &props,
        slot: None,
        template_handle,
        host,
        scene_node: false,
        scene_host: None,
    };
    for (i, child) in for_node.children.iter().enumerate() {
        spawn_subtree(commands, &ctx, parent, child, template, vec![i as u32]);
    }
}

/// The name a built node gets: `#id`, else `name="..."`, else its tag.
pub(crate) fn display_name(node: &XNode) -> String {
    node.id
        .as_ref()
        .map(|id| format!("#{}", id))
        .or_else(|| node.name.clone())
        .unwrap_or_else(|| match &node.node_type {
            NodeType::Node => "node".to_string(),
            NodeType::Button => "button".to_string(),
            NodeType::Text => "text".to_string(),
            NodeType::Image => "image".to_string(),
            NodeType::Custom(s) => s.clone(),
            NodeType::Slot => "slot".to_string(),
            NodeType::Template => "template".to_string(),
            NodeType::Property => "property".to_string(),
        })
}

/// Build one scene UI node onto `entity` from its parsed markup: the root of
/// `template`, which `markup::scene_node` writes from the entity's `UiMarkup`.
///
/// Only the node itself; its children are entities of their own and build
/// from their own markup. `host` is where `{{ }}` bindings and `fill=` paths
/// resolve, as a template's holder is for a template.
pub(crate) fn build_scene_node(
    commands: &mut Commands,
    server: &AssetServer,
    templates: &Assets<HtmlTemplate>,
    entity: Entity,
    template: &HtmlTemplate,
    host: Entity,
) {
    let Some(node) = template.root.first() else { return };
    let props = TemplateProperties::default();
    let handle = Handle::<HtmlTemplate>::default();
    let ctx = BuildCtx {
        server,
        templates,
        props: &props,
        slot: None,
        template_handle: &handle,
        host,
        scene_node: true,
        scene_host: None,
    };
    apply_xnode_to(commands, &ctx, entity, node, template, &[]);
}
