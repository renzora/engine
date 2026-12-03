//! Renzora's markup loader.
//!
//! Walks a parsed `HtmlTemplate` and spawns a `bevy_ui` entity tree. Each
//! `<node>` / `<text>` / `<image>` / `<button>` becomes a real entity with
//! standard bevy_ui components (`Node`, `BackgroundColor`, `Text`, `TextFont`,
//! `TextColor`, `BorderColor`, etc.) attached directly. **No `HtmlNode`, no
//! `HtmlStyle`, no per-frame style re-assertion.** Components hold the truth;
//! bevy_ui handles layout and rendering as it does for any other UI.
//!
//! Features covered:
//! - All `<node>` / `<text>` / `<image>` / `<button>` styling: layout (flex +
//!   grid), box model, colors, borders, font size/color, text content.
//! - `{prop}` substitution in both attribute values (via `AttrTokens::compile`)
//!   and text content.
//! - Custom component tags (`<stat_bar>`, `<menu_button>`, …) — looked up in
//!   the [`ComponentRegistry`], built recursively with merged property
//!   overrides.
//! - `<slot/>` — caller's children get reparented to slots in the component
//!   template.
//!
//! Out of scope for now (later phases):
//! - Hover/pressed transitions.
//! - Atlas/flipbook animations.
//! - Custom font assets.

use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::ui::widget::NodeImageMode;
use bevy_hui::prelude::{
    Action, AssetServerAdaptor, AttrTokens, Attribute, HtmlTemplate, NodeType, OnUiChange,
    OnUiEnter, OnUiExit, OnUiPress, OnUiSpawn, StyleAttr, TemplateProperties, XNode,
};

use crate::interaction::PASS_THROUGH;
use crate::markup::drag::Draggable;
use crate::markup::provenance::{MarkupImage, MarkupSource};
use crate::UiInteraction;

/// Spawn the template's root node onto `entity` (and its subtree as children).
///
/// `template_handle` is the asset handle the markup was loaded from; it gets
/// stamped on every spawned entity via [`MarkupSource`] so the editor's
/// inspector can locate this entity's attribute byte ranges in
/// `template.source` when writing back to disk. Passing
/// `Handle<HtmlTemplate>::default()` is valid for non-editor callers that
/// don't need provenance.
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
    slot_children: Option<&[XNode]>,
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
        slot_children,
        template_handle: &template_handle,
        host,
    };

    let Some(root) = template.root.first() else {
        return;
    };
    // Root entity lives at the empty path — `template.root[0]` itself.
    let root_path: Vec<u32> = Vec::new();
    apply_xnode_to(commands, &ctx, entity, root, template, &root_path);
    for (i, child) in root.children.iter().enumerate() {
        let mut child_path = root_path.clone();
        child_path.push(i as u32);
        spawn_subtree(commands, &ctx, entity, child, template, child_path);
    }
}

#[derive(Copy, Clone)]
struct BuildCtx<'a> {
    server: &'a AssetServer,
    templates: &'a Assets<HtmlTemplate>,
    props: &'a TemplateProperties,
    slot_children: Option<&'a [XNode]>,
    /// Asset handle the *current* template was loaded from. `template="..."`
    /// expansions swap this with the inner template's handle in their child
    /// context so provenance keeps pointing at the right `.html`.
    template_handle: &'a Handle<HtmlTemplate>,
    /// The entity that holds the `HtmlTemplatePath` this whole tree was built
    /// from — the data source for `{{ Component.field }}` bindings. Stays
    /// constant through nested `template="..."` expansions so a reused
    /// component (e.g. a healthbar) reads the host entity's components, not
    /// the intermediate UI node it expanded onto.
    host: Entity,
}

fn spawn_subtree(
    commands: &mut Commands,
    ctx: &BuildCtx,
    parent: Entity,
    node: &XNode,
    template: &HtmlTemplate,
    node_path: Vec<u32>,
) {
    // `<slot/>` — drop the caller's children here instead of spawning ourselves.
    if matches!(node.node_type, NodeType::Slot) {
        if let Some(slot_kids) = ctx.slot_children {
            // Use the OUTER context for the slot children's properties (their
            // scope is the caller, not the component template). Slot children
            // *originate* from the caller's template, so they don't carry a
            // provenance path under *this* node — the loader that invoked us
            // already paid the cost to attribute them.
            let outer_ctx = BuildCtx {
                slot_children: None,
                ..*ctx
            };
            for slot_child in slot_kids {
                spawn_subtree(commands, &outer_ctx, parent, slot_child, template, node_path.clone());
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
    let leaf_element = element_kind(node).is_some_and(|k| !k.takes_children());
    if is_for_node(node) || is_input_node(node) || is_icon_node(node) || leaf_element {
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
fn element_kind(node: &XNode) -> Option<crate::markup::elements::ElementKind> {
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

/// True for a `<canvas>` element — a script draw surface (see
/// [`game_ui::script_canvas`](crate::game_ui::script_canvas)).
fn is_canvas_node(node: &XNode) -> bool {
    matches!(&node.node_type, NodeType::Custom(n) if n == "canvas")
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
        slot_children: None,
        template_handle,
        host,
    };
    for (i, child) in for_node.children.iter().enumerate() {
        spawn_subtree(commands, &ctx, parent, child, template, vec![i as u32]);
    }
}

/// Persistent cache of every `template="..."` handle the loader has seen.
///
/// Without this resource, strong handles produced inside `template_deps_ready`
/// would drop at the end of the function call. Bevy's asset GC then unloads
/// the template, the next frame's call re-triggers the load, drops it again,
/// and we ping-pong forever — never reaching the "loaded" state. Stashing the
/// handle here keeps the asset alive while the template that needs it is
/// still being built (and beyond — they act as a hot-reload cache).
#[derive(Resource, Default)]
pub struct TemplateHandles {
    handles: bevy::platform::collections::HashMap<String, Handle<HtmlTemplate>>,
}

impl TemplateHandles {
    /// Stash a strong handle so its asset stays loaded for the lifetime of the
    /// editor. Sub-templates land here automatically via `template_deps_ready`,
    /// but a *root* template (the one a `HtmlTemplatePath` points at) otherwise
    /// has no long-lived owner once `PendingTemplate` is dropped post-build —
    /// the asset would be GC'd and `AssetEvent::Modified` would never fire for
    /// it, so hot-reload on save couldn't see the change. Idempotent.
    pub fn keep(&mut self, path: String, handle: Handle<HtmlTemplate>) {
        self.handles.entry(path).or_insert(handle);
    }
}

/// Walk a template's AST (and recursively, every template it references via
/// `template="path"`) to confirm all dependent assets are loaded. Used by
/// `finalize_pending_templates` before kicking off a build so the loader never
/// has to bail half-way through with "template not loaded yet."
pub fn template_deps_ready(
    template: &HtmlTemplate,
    server: &AssetServer,
    templates: &Assets<HtmlTemplate>,
    keeper: &mut TemplateHandles,
) -> bool {
    fn walk(
        nodes: &[XNode],
        server: &AssetServer,
        templates: &Assets<HtmlTemplate>,
        keeper: &mut TemplateHandles,
        seen: &mut bevy::platform::collections::HashSet<String>,
    ) -> bool {
        for node in nodes {
            if let Some(path) = &node.template {
                // Cache the handle so the asset doesn't get dropped between
                // our load and the next frame's check. Idempotent: subsequent
                // visits reuse the same handle.
                let handle = keeper
                    .handles
                    .entry(path.clone())
                    .or_insert_with(|| server.load(path))
                    .clone();
                if !seen.insert(path.clone()) {
                    continue;
                }
                let Some(sub) = templates.get(&handle) else {
                    return false;
                };
                if !walk(&sub.root, server, templates, keeper, seen) {
                    return false;
                }
            }
            if !walk(&node.children, server, templates, keeper, seen) {
                return false;
            }
        }
        true
    }
    let mut seen = bevy::platform::collections::HashSet::default();
    walk(&template.root, server, templates, keeper, &mut seen)
}

/// Build one `XNode` onto `entity`: insert the appropriate bevy_ui components
/// based on node type, parsed `StyleAttr`s, and compiled `{prop}` references.
fn apply_xnode_to(
    commands: &mut Commands,
    ctx: &BuildCtx,
    entity: Entity,
    node: &XNode,
    template: &HtmlTemplate,
    node_path: &[u32],
) {
    // `template="path/to/foo.html"` — explicit-path expansion. Takes priority
    // over `<custom_tag>` resolution so an author can use `<node template="x"
    // .../>` on any built-in element and have the inner template's root
    // collapse onto this entity. Property overrides come from `node.defs`
    // (every unknown attribute), slot children come from `node.children` —
    // identical semantics to the registry path, just resolved differently.
    if let Some(template_path) = &node.template {
        let handle: Handle<HtmlTemplate> = ctx.server.load(template_path);
        // `template_deps_ready` already gated us — the asset *should* be in
        // `Assets<HtmlTemplate>` by the time we get here. Bail gracefully if
        // the gate missed an edge case (e.g. hot-reload races); the parent
        // build will be retried next frame and pick it up.
        let Some(component_template) = ctx.templates.get(&handle) else {
            warn!(
                "renzora_hui: template `{}` not loaded yet — re-try next frame",
                template_path
            );
            return;
        };
        // `<node template="x" label="HP" fill="72%">` → `node.defs = { label,
        // fill }`. Substitute any `{prop}` refs in those override values from
        // the OUTER scope, so chaining works.
        let mut overrides: HashMap<String, String> = HashMap::default();
        for (k, v) in &node.defs {
            overrides.insert(k.clone(), substitute_text(v, ctx.props));
        }
        // `src="..."` is parsed as `Attribute::Path` → `node.src`, not into
        // `defs`. Forward it manually so a template can use `{src}` for its
        // own image source (e.g. the cursor template's `<image src="{src}">`).
        if let Some(s) = &node.src {
            overrides
                .entry("src".to_string())
                .or_insert_with(|| substitute_text(s, ctx.props));
        }
        // The host entity's provenance still points at the *outer* template
        // (it's the entity the user sees and clicks), so stamp it before
        // recursing into the inner template. Children spawned by
        // `build_template_onto` will get their own MarkupSource entries
        // anchored at the inner template's handle.
        commands.entity(entity).insert(MarkupSource {
            template_handle: ctx.template_handle.clone(),
            node_path: node_path.to_vec(),
        });
        build_template_onto(
            commands,
            ctx.server,
            ctx.host,
            entity,
            component_template,
            handle,
            ctx.templates,
            &overrides,
            Some(&node.children),
        );
        return;
    }

    // `<for group="...">` — a runtime-reactive list. Stamp a `ForEach` and fall
    // through to normal node styling so the `<for>` is itself a styled flex
    // container (its `flex_direction`, `row_gap`, etc. apply); the foreach
    // system fills it with one copy of its children per group member.
    if is_for_node(node) {
        let group = node.defs.get("group").cloned().unwrap_or_default();
        commands.entity(entity).insert(crate::markup::foreach::ForEach::new(
            ctx.template_handle.clone(),
            node_path.to_vec(),
            group,
        ));
    } else if is_input_node(node) {
        // `<input bind="Entity.var" placeholder=".." password="true">` — a
        // focusable text field. Stamp TextInput + UiButton (for click focus);
        // the `Text` is added in the node-type match below. Falls through to
        // node styling so its box/border/padding apply.
        let bind = node.defs.get("bind").cloned().unwrap_or_default();
        let placeholder = node.defs.get("placeholder").cloned().unwrap_or_default();
        let password = node
            .defs
            .get("password")
            .map(|v| v != "false")
            .unwrap_or(false);
        commands
            .entity(entity)
            .insert(crate::markup::input_field::TextInput::new(
                bind,
                placeholder,
                password,
                ctx.host,
            ));
        commands.entity(entity).insert(crate::game_ui::components::UiButton);
    } else if is_icon_node(node) {
        // `<icon>` — styled like a node here; the glyph + Phosphor font are
        // applied later by `icons::apply_icons` (stamped below where the font
        // size/color are known). Fall through to node styling.
    } else if is_canvas_node(node) {
        // `<canvas width=.. height=..>` — a script draw surface. The owning
        // script's `on_draw(g)` (bound to `ctx.host`) paints into it via the SDF
        // shape pool. Falls through to node styling so its size/background apply.
        commands
            .entity(entity)
            .insert(crate::game_ui::script_canvas::ScriptCanvas::new(ctx.host));
    } else if element_kind(node).is_some() {
        // A widget element: styled like a node here, and stamped once its
        // attributes are compiled (below), so a `{prop}` in `setting=` or
        // `options=` resolves first.
    } else if let NodeType::Custom(name) = &node.node_type {
        // Bare `<custom_tag>` with no `template=` attribute. The file-stem
        // registry that used to resolve these is gone — components must be
        // referenced by explicit path now. Warn so any un-migrated demo
        // template surfaces clearly instead of silently rendering an empty box.
        warn!(
            "renzora_hui: <{name}> is not a built-in element — use \
             `<node template=\"path/to/{name}.html\" ...>` instead"
        );
        return;
    }

    let mut layout = Node::default();
    let mut background = None;
    let mut border_color = None;
    let mut border_radius_rect: Option<UiRect> = None;
    let mut font_size = None;
    let mut font_color = None;
    let mut image_src: Option<String> = node.src.clone();

    // Statically-parsed styles (no `{prop}` in attribute value).
    for style in &node.styles {
        apply_style(
            style,
            &mut layout,
            &mut background,
            &mut border_color,
            &mut border_radius_rect,
            &mut font_size,
            &mut font_color,
        );
    }

    // Effective property map = statically-parsed `defs` plus any `{prop}`
    // attributes compiled below. This is what the widget/vector/decoration
    // stampers read, so a component template can forward props into a widget
    // (`<node vector="arc" value="{speed}" min="{min}">`).
    let mut defs = node.defs.clone();

    // Attributes with `{prop}` refs — compile them now with the current scope.
    let mut adapter = AssetServerAdaptor { server: ctx.server };
    for tokens in &node.uncompiled {
        if let Some(attr) = compile_attr(tokens, ctx.props, &mut adapter) {
            match attr {
                Attribute::Style(s) => apply_style(
                    &s,
                    &mut layout,
                    &mut background,
                    &mut border_color,
                    &mut border_radius_rect,
                    &mut font_size,
                    &mut font_color,
                ),
                Attribute::Path(p) => image_src = Some(p),
                // A compiled `key="{prop}"` (non-style) → an effective def, so
                // widget/vector attributes accept props from the call site.
                Attribute::PropertyDefinition(k, v) => {
                    defs.insert(k, v);
                }
                // Other compiled attribute kinds (Action, Tag, Name, Id, Target,
                // Watch, Uncompiled) aren't applied per-node here.
                _ => {}
            }
        }
    }

    // `border_radius` lives on `Node`; map `UiRect` (top,right,bottom,left) to
    // the adjacent corners (top→top_left, right→top_right, …) — same mapping
    // bevy_hui's apply_computed uses.
    if let Some(r) = border_radius_rect {
        layout.border_radius.top_left = r.top.into();
        layout.border_radius.top_right = r.right.into();
        layout.border_radius.bottom_right = r.bottom.into();
        layout.border_radius.bottom_left = r.left.into();
    }

    // Capture the authored display before `layout` is moved, so a `show=`
    // conditional can restore it when the condition is true.
    let display_when_shown = layout.display;

    let mut ec = commands.entity(entity);
    ec.insert(layout);
    if let Some(kind) = element_kind(node) {
        ec.insert(crate::markup::elements::MarkupElement::new(kind, &defs, ctx.host));
    }

    // `show="{{ cond }}"` — conditional visibility. Stamp a `ShowBinding` the
    // binding system evaluates each frame (Display::None when falsy).
    if let Some(expr) = node.tags.get("show") {
        ec.insert(crate::markup::binding::ShowBinding::new(
            expr.clone(),
            ctx.host,
            display_when_shown,
        ));
    }

    // Interactive widget behaviors (see `widgets.rs`). Each needs `UiButton` so
    // it tracks `UiInteraction`. Targets are plain paths (not `{{ }}`).
    if let Some(target) = defs.get("toggle") {
        ec.insert(crate::markup::widgets::Toggle {
            target: target.clone(),
            host: ctx.host,
        });
        ec.insert(crate::game_ui::components::UiButton);
    }
    if let Some(target) = defs.get("drag_value") {
        let min = defs.get("drag_min").and_then(|s| s.parse().ok()).unwrap_or(0.0);
        let max = defs.get("drag_max").and_then(|s| s.parse().ok()).unwrap_or(1.0);
        ec.insert(crate::markup::widgets::DragValue {
            target: target.clone(),
            min,
            max,
            host: ctx.host,
        });
        ec.insert(crate::game_ui::components::UiButton);
        // `UiCursor` is kept up to date from picking and gives the cursor's
        // position within the node, which is what the drag reads.
        ec.insert(crate::UiCursor::default());
    }
    // `image_fill="0.75"` — declare a textured fill with a starting fraction and
    // let something else drive it later, by writing `UiImageFill.value` from a
    // script or from the inspector. The `fill=` attribute below is the other
    // half of the same idea: it *binds* the fraction to a reflected path.
    // Both exist because a Rust script has no reflected path to point at — it
    // holds the component and writes it — while Lua and the inspector do.
    if let Some(spec) = defs.get("image_fill") {
        match spec.trim().parse::<f32>() {
            Ok(value) => {
                let direction = defs
                    .get("fill_dir")
                    .and_then(|s| parse_progress_direction(s))
                    .unwrap_or(crate::game_ui::components::ProgressDirection::LeftToRight);
                let extent_px = defs
                    .get("fill_extent")
                    .and_then(|s| s.trim().trim_end_matches("px").parse().ok())
                    .unwrap_or(0.0);
                ec.insert(crate::game_ui::components::UiImageFill {
                    value,
                    max: 1.0,
                    direction,
                    extent_px,
                });
            }
            Err(_) => warn!(
                "renzora_ember: image_fill=\"{spec}\" is not a number — use \
                 fill=\"Some.path\" to bind a fraction, or a literal like \
                 image_fill=\"0.75\" to set a starting one"
            ),
        }
    }

    if let Some(target) = defs.get("fill") {
        let min = defs.get("fill_min").and_then(|s| s.parse().ok()).unwrap_or(0.0);
        let max = defs.get("fill_max").and_then(|s| s.parse().ok()).unwrap_or(1.0);
        let direction = defs
            .get("fill_dir")
            .and_then(|s| parse_progress_direction(s))
            .unwrap_or(crate::game_ui::components::ProgressDirection::LeftToRight);
        let extent_px = defs
            .get("fill_extent")
            .and_then(|s| s.trim().trim_end_matches("px").parse().ok())
            .unwrap_or(0.0);
        ec.insert(crate::markup::widgets::ValueFill {
            target: target.clone(),
            min,
            max,
            host: ctx.host,
            direction,
            extent_px,
        });
        // A fill is decorative — let clicks pass through to the slider track
        // beneath it so dragging works across the filled portion.
        ec.insert(PASS_THROUGH);
    }
    if let Some(target) = defs.get("toggles") {
        ec.insert(crate::markup::widgets::Disclose {
            target: target.clone(),
        });
        ec.insert(crate::game_ui::components::UiButton);
    }

    // `<icon name="...">` — stamp the Icon; the icons system renders the glyph
    // in the Phosphor font. Size from `font_size` (or `size`), color from
    // `font_color`.
    if is_icon_node(node) {
        let raw_size = font_size
            .or_else(|| defs.get("size").and_then(|s| s.parse().ok()))
            .unwrap_or(16.0);
        let size = if raw_size.is_finite() {
            raw_size.clamp(1.0, 512.0)
        } else {
            16.0
        };
        // `name="check"` parses to the entity `Name` (node.name), not defs —
        // that's the icon name. Fall back to defs["icon"] if someone used that.
        let icon_name = node
            .name
            .clone()
            .or_else(|| defs.get("icon").cloned())
            .unwrap_or_default();
        ec.insert(crate::icons::Icon::new(icon_name, size, font_color));
    }
    // Every markup node is its own selectable widget — the canvas editor
    // hit-tests `UiWidget` entities, so clicking a `<text>` inside a `<panel>`
    // lands on the text (deepest match wins). Combined with `MarkupSource`
    // below, that makes per-element edits round-trip to the `.html` file.
    ec.insert(crate::game_ui::UiWidget::default());
    // …and no markup node belongs in the scene hierarchy.
    //
    // The `.html` is the source of truth for this tree: it is rebuilt from the
    // file on every load and hot-reload, and `finalize_pending_templates`
    // despawns the whole subtree before rebuilding it. So the hierarchy showing
    // it offered a tree you could select in and reorder, whose edits the next
    // rebuild silently threw away — and the scene *saved* it, serialising a
    // duplicate of the template into the scene file that is discarded on load.
    //
    // The scene panel shows the canvas; the canvas's own editor shows what is on
    // it. Marked per node rather than once on the root because the hierarchy's
    // `HideInHierarchy` deliberately does not cascade to children (it is how
    // dropped-model wrapper nodes are skipped without hiding the meshes under
    // them); the scene *saver* does cascade, via `has_hidden_ancestor`.
    ec.insert(renzora_scene_api::HideInHierarchy);

    // `hover:` / `pressed:` color overrides + tween timing → `Interactive`.
    // bevy_hui parses these into `StyleAttr::Hover/Pressed(inner)`; collect the
    // background/border ones so `transitions::apply_interactive` can swap/ease
    // them on interaction. (Base colors are the already-computed `background` /
    // `border_color`.)
    {
        let mut hover_bg = None;
        let mut hover_border = None;
        let mut pressed_bg = None;
        let mut pressed_border = None;
        let mut tween = 0.0_f32;
        for style in &node.styles {
            match style {
                StyleAttr::Hover(inner) => match inner.as_ref() {
                    StyleAttr::Background(c) => hover_bg = Some(*c),
                    StyleAttr::BorderColor(c) => hover_border = Some(*c),
                    _ => {}
                },
                StyleAttr::Pressed(inner) => match inner.as_ref() {
                    StyleAttr::Background(c) => pressed_bg = Some(*c),
                    StyleAttr::BorderColor(c) => pressed_border = Some(*c),
                    _ => {}
                },
                StyleAttr::Delay(d) | StyleAttr::Duration(d) => tween = *d,
                _ => {}
            }
        }

        if hover_bg.is_some()
            || hover_border.is_some()
            || pressed_bg.is_some()
            || pressed_border.is_some()
        {
            // The transition system mutates BackgroundColor/BorderColor, so make
            // sure they exist even when only a hover/pressed value was given.
            if background.is_none() && (hover_bg.is_some() || pressed_bg.is_some()) {
                ec.insert(BackgroundColor(Color::NONE));
            }
            // UiInteraction must be present to detect hover/press. Buttons already
            // require it; insert for plain hover nodes too (harmless on buttons).
            ec.insert(UiInteraction::default());
            ec.insert(crate::markup::transitions::Interactive {
                base_bg: background,
                hover_bg,
                pressed_bg,
                base_border: border_color,
                hover_border,
                pressed_border,
                duration: tween,
            });
        }
    }

    // `draggable="true"` (parsed into `node.tags`) opts the entity into the
    // drag system. Any value except `"false"` counts as truthy — same loose
    // semantics HTML's own `draggable` attr uses.
    if let Some(v) = node.tags.get("draggable") {
        if v != "false" {
            ec.insert(Draggable);
        }
    }

    // `drag_item` — a drag-and-drop source. Payload is the binding host (the
    // item entity inside a `<for>`). Needs UiButton for UiInteraction.
    if defs.contains_key("drag_item") || node.tags.contains_key("drag_item") {
        ec.insert(crate::markup::dnd::DragItem { payload: ctx.host });
        ec.insert(crate::game_ui::components::UiButton);
        // Pass so the item still receives UiInteraction (for pickup) but doesn't
        // block the drop zone beneath it from detecting the cursor.
        ec.insert(PASS_THROUGH);
    }
    // `cursor="grab"` — OS cursor icon shown while this node is hovered.
    if let Some(name) = defs.get("cursor") {
        if let Some(icon) = crate::cursor_icon::parse_cursor(name) {
            ec.insert(crate::cursor_icon::HoverCursor(icon));
            ec.insert(UiInteraction::default());
        }
    }
    // `dropzone drop_group="basket" on_drop="..."` — a drop target.
    if defs.contains_key("dropzone") || node.tags.contains_key("dropzone") {
        ec.insert(crate::markup::dnd::DropZone {
            drop_group: defs.get("drop_group").cloned(),
            on_drop: defs.get("on_drop").cloned(),
        });
        ec.insert(crate::UiCursor::default());
        ec.insert(UiInteraction::default());
    }

    // `vector="gauge|ring|bars|line|waveform|speedometer"` — a vector graphic
    // rendered with ember's own WGSL widgets (see `vector.rs`). bevy_ui lays the
    // node out; the `vector_attach`/`*_sync` systems then add the right material
    // / children and drive them from the spec + live `{{ }}` bindings.
    if defs.contains_key("vector") {
        if let Some(spec) = crate::markup::vector::spec_from_defs(&defs, ctx.host) {
            ec.insert(spec);
        }
    }


    // `gradient="linear 180deg #A #B"` / `shadow="0px 6px 16px #00000088"` —
    // native bevy_ui decoration (see `decor.rs`). Static; no per-frame system.
    if let Some(g) = defs.get("gradient").and_then(|v| crate::markup::decor::parse_gradient(v)) {
        ec.insert(g);
    }
    if let Some(s) = defs.get("shadow").and_then(|v| crate::markup::decor::parse_shadow(v)) {
        ec.insert(s);
    }

    // Event listeners (`on_press="..."`, `on_enter="..."`, `on_exit="..."`,
    // `on_spawn`, `on_change`) get attached as bevy_hui's prelude components.
    // `interactions.rs` then watches `Changed<UiInteraction>` on these entities
    // and forwards the names into `renzora::ScriptUiInbox` so every script's
    // `on_ui(name, args, entity)` Lua hook fires.
    for action in &node.event_listener {
        match action {
            Action::OnPress(fns) => {
                ec.insert(OnUiPress(fns.clone()));
            }
            Action::OnEnter(fns) => {
                ec.insert(OnUiEnter(fns.clone()));
            }
            Action::OnExit(fns) => {
                ec.insert(OnUiExit(fns.clone()));
            }
            Action::OnSpawn(fns) => {
                ec.insert(OnUiSpawn(fns.clone()));
            }
            Action::OnChange(fns) => {
                ec.insert(OnUiChange(fns.clone()));
            }
        }
    }

    // Provenance: the editor's inspector reads this back to locate the byte
    // range to patch when a user edits an attribute. Skipped for entities
    // whose handle is `default()` (non-editor callers that don't need it).
    if ctx.template_handle != &Handle::<HtmlTemplate>::default() {
        ec.insert(MarkupSource {
            template_handle: ctx.template_handle.clone(),
            node_path: node_path.to_vec(),
        });
    }

    if let Some(c) = background {
        ec.insert(BackgroundColor(c));
    }
    if let Some(c) = border_color {
        ec.insert(BorderColor::all(c));
    }
    // Always set a `Name` so the entity is visible in the hierarchy panel and
    // identifiable. Markup `id="..."` and `name="..."` win over the node-type
    // fallback.
    let display_name = node
        .id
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
        });
    ec.insert(Name::new(display_name));

    match &node.node_type {
        NodeType::Button => {
            ec.insert(crate::game_ui::components::UiButton);
        }
        NodeType::Text => {
            // `<text>HERE</text>`: text content lives in the template's slot
            // map, indexed by the node's `content_id` (captured at parse). May
            // contain `{prop}` references.
            let raw = template
                .content
                .get(node.content_id)
                .cloned()
                .unwrap_or_default();
            let content = substitute_text(raw.trim(), ctx.props);
            if !content.is_empty() {
                // Runtime binding (`{{ Component.field }}`): stamp a
                // `TextBinding` so `binding::update_text_bindings` re-resolves
                // it against `ctx.host`'s live components each frame. The
                // initial `Text` is the raw token; the system overwrites it
                // on the first tick.
                if has_binding(&content) {
                    ec.insert(crate::markup::binding::TextBinding::new(content.clone(), ctx.host));
                }
                // `font="fonts/x.ttf"` names the text's own font, which it
                // keeps; otherwise it follows the UI font (see `MarkupText`).
                // The attribute was parsed and then dropped, so a sign written
                // in one typeface came out in another.
                let own_font = defs
                    .get("font")
                    .map(|p| p.trim())
                    .filter(|p| !p.is_empty())
                    .map(|p| bevy::text::FontSource::Handle(ctx.server.load(p.to_string())));
                ec.insert(Text::new(content));
                match own_font {
                    Some(font) => {
                        let mut tf = TextFont { font, ..default() };
                        if let Some(s) = font_size {
                            tf.font_size = TextFont::from_font_size(s).font_size;
                        }
                        ec.insert(tf);
                    }
                    None => {
                        ec.insert(MarkupText);
                        if let Some(s) = font_size {
                            ec.insert(TextFont::from_font_size(s));
                        }
                    }
                }
                if let Some(c) = font_color {
                    ec.insert(TextColor(c));
                }
                // `text_align="center"` lines the text up inside its own box. It
                // was read nowhere, so a centred label came out left-aligned
                // with no warning; the box still has to be wider than the text
                // (a `width`, or `align_self="stretch"`) for it to show.
                if let Some(align) = defs.get("text_align").or_else(|| defs.get("text-align")) {
                    match parse_text_align(align) {
                        Some(justify) => {
                            ec.insert(bevy::text::TextLayout::justify(justify));
                        }
                        None => warn!(
                            "renzora_ember: text_align=\"{align}\" is not an alignment; \
                             expected left, center, right or justify"
                        ),
                    }
                }
            }
        }
        NodeType::Image => {
            // Every `<image>` gets a `MarkupImage` marker so the inspector can
            // surface the "UI Image" drag-drop slot even before `src` is set.
            ec.insert(MarkupImage);
            // `ImageNode` only gets inserted when `src` actually resolves to a
            // non-empty path — otherwise `server.load("")` errors out and we'd
            // be left with a broken image handle on what's meant to render as
            // a styled `<node>` fallback (e.g. the default `<cursor>` dot).
            if let Some(src) = image_src {
                if !src.is_empty() {
                    // `image_mode="sliced(8)"` etc. A bad value warns and falls
                    // back to `Auto` rather than being ignored in silence —
                    // "my nine-slice did nothing" is otherwise indistinguishable
                    // from a misspelled attribute.
                    let image_mode = match defs.get("image_mode") {
                        Some(spec) => {
                            crate::markup::image_attrs::parse_image_mode(spec).unwrap_or_else(|| {
                                warn!(
                                    "renzora_ember: image_mode=\"{spec}\" is not a valid mode — \
                                     expected auto, stretch, sliced(..) or tiled(..); using auto"
                                );
                                NodeImageMode::Auto
                            })
                        }
                        None => NodeImageMode::Auto,
                    };

                    // `pixelated` swaps the asset server's default linear
                    // sampler for nearest, which pixel art needs at any scale
                    // but 1:1. Opt-in per node: the editor's own interface is
                    // built from this markup, so this cannot key off a
                    // project-wide art-style setting.
                    let pixelated = defs
                        .get("pixelated")
                        .is_some_and(|v| crate::markup::image_attrs::attr_is_true(v));
                    let image = if pixelated {
                        let sampler = crate::markup::image_attrs::pixelated_sampler();
                        ctx.server
                            .load_builder()
                            .with_settings(move |s: &mut bevy::image::ImageLoaderSettings| {
                                s.sampler = sampler.clone();
                            })
                            .load::<bevy::image::Image>(src)
                    } else {
                        ctx.server.load(src)
                    };

                    ec.insert(ImageNode {
                        image,
                        image_mode,
                        ..default()
                    });
                }
            }
        }
        NodeType::Node
        | NodeType::Custom(_)
        | NodeType::Slot
        | NodeType::Template
        | NodeType::Property => {}
    }

    // `<input>` renders its edited value as text on the entity itself; the
    // input system (`input_field::sync_inputs`) keeps it updated.
    if is_input_node(node) {
        ec.insert((Text::new(String::new()), MarkupText));
        if let Some(s) = font_size {
            ec.insert(TextFont::from_font_size(s));
        }
        if let Some(c) = font_color {
            ec.insert(TextColor(c));
        }
    }
}

/// Text a template built, which takes the UI font: the editor's in the editor,
/// the project's Game UI Font in a game.
///
/// Markup never names a font itself, and the text it built used to keep
/// Bevy's built-in one. So the Game UI Font setting changed every widget a
/// script spawned and none of the `<text>` in a template: a HUD came out in
/// two typefaces. [`apply_ui_font_to_markup_text`] keeps these on the current
/// UI font, including when it changes while they are on screen.
#[derive(Component)]
pub struct MarkupText;

/// Run condition for [`apply_ui_font_to_markup_text`]: markup text was built,
/// or something the font is chosen from changed (the UI fonts, the project's
/// Game UI Font setting, the project's font set). The project going away
/// shows as no change tick, hence the remembered presence.
pub(crate) fn markup_font_may_need_applying(
    fonts: Option<Res<crate::font::EmberFonts>>,
    project: Option<Res<renzora_project_api::CurrentProject>>,
    registry: Option<Res<crate::font::FontRegistry>>,
    added: Query<(), Added<MarkupText>>,
    mut had_project: Local<Option<bool>>,
) -> bool {
    let came_or_went = had_project.replace(project.is_some()) != Some(project.is_some());
    came_or_went
        || !added.is_empty()
        || fonts.is_some_and(|f| f.is_changed())
        || project.is_some_and(|p| p.is_changed())
        || registry.is_some_and(|r| r.is_changed())
}

/// Give markup text its font, when it is built and whenever the font changes.
///
/// Text on a game canvas (anything under a `UiCanvas`, or under a world
/// canvas's generated root) takes the project's Game UI Font, in the editor
/// as well as in the game, so a HUD looks the same in the viewport as it will
/// when played. Everything else (the editor's own panels) takes the UI font.
pub(crate) fn apply_ui_font_to_markup_text(
    fonts: Option<Res<crate::font::EmberFonts>>,
    project: Option<Res<renzora_project_api::CurrentProject>>,
    registry: Option<Res<crate::font::FontRegistry>>,
    server: Option<Res<AssetServer>>,
    parents: Query<&ChildOf>,
    canvases: Query<(), Or<(With<crate::game_ui::UiCanvas>, With<crate::game_ui::world_panel::WorldUiRoot>)>>,
    mut texts: ParamSet<(
        Query<(Entity, &mut TextFont), Added<MarkupText>>,
        Query<(Entity, &mut TextFont), With<MarkupText>>,
    )>,
    mut game_font: Local<(Option<String>, u64, Option<bevy::text::FontSource>)>,
) {
    let Some(fonts) = fonts else { return };

    // The Game UI Font, resolved again only when the setting or the project's
    // fonts change.
    let wanted = project.as_ref().and_then(|p| p.config.ui_font.clone());
    let revision = registry.as_ref().map_or(0, |r| r.revision());
    let game_changed = wanted != game_font.0 || revision != game_font.1;
    if game_changed {
        let source = wanted.as_deref().and_then(|name| {
            registry.as_ref().and_then(|r| r.resolve(name)).or_else(|| {
                let server = server.as_ref()?;
                Some(bevy::text::FontSource::Handle(server.load(name.to_string())))
            })
        });
        *game_font = (wanted, revision, source);
    }

    let on_game_canvas = |mut e: Entity| {
        for _ in 0..256 {
            if canvases.get(e).is_ok() {
                return true;
            }
            match parents.get(e) {
                Ok(p) => e = p.parent(),
                Err(_) => return false,
            }
        }
        false
    };
    let pick = |e: Entity| match (&game_font.2, on_game_canvas(e)) {
        (Some(game), true) => game.clone(),
        _ => fonts.ui.clone(),
    };
    let set = |e: Entity, tf: &mut Mut<TextFont>| {
        let want = pick(e);
        if tf.font != want {
            tf.font = want;
        }
    };
    if fonts.is_changed() || game_changed {
        for (e, mut tf) in &mut texts.p1() {
            set(e, &mut tf);
        }
    } else {
        for (e, mut tf) in &mut texts.p0() {
            set(e, &mut tf);
        }
    }
}

#[cfg(test)]
mod markup_text_tests {
    use super::*;

    fn fonts(ui: &str) -> crate::font::EmberFonts {
        crate::font::EmberFonts {
            ui: bevy::text::FontSource::Family(ui.into()),
            phosphor: Handle::default(),
            mono: bevy::text::FontSource::default(),
            default_ui: bevy::text::FontSource::default(),
            default_mono: bevy::text::FontSource::default(),
        }
    }

    /// Template text takes the UI font when built, and again when it changes;
    /// text nobody built from a template keeps its own.
    #[test]
    fn markup_text_follows_the_ui_font() {
        let mut world = World::new();
        world.insert_resource(fonts("Isometra"));
        let built = world.spawn((Text::new("score"), TextFont::default(), MarkupText)).id();
        let other = world.spawn((Text::new("fps"), TextFont::default())).id();
        let mut schedule = Schedule::default();
        schedule.add_systems(apply_ui_font_to_markup_text);
        schedule.run(&mut world);
        assert_eq!(world.get::<TextFont>(built).unwrap().font, fonts("Isometra").ui);
        assert_eq!(world.get::<TextFont>(other).unwrap().font, bevy::text::FontSource::default());

        world.insert_resource(fonts("Inter"));
        schedule.run(&mut world);
        assert_eq!(world.get::<TextFont>(built).unwrap().font, fonts("Inter").ui);
    }

    /// Text on a game canvas takes the project's Game UI Font even where the
    /// UI font is the editor's; text elsewhere keeps the UI font.
    #[test]
    fn game_canvas_text_takes_the_game_font() {
        let mut world = World::new();
        world.insert_resource(fonts("Inter"));
        let mut project = renzora_project_api::CurrentProject {
            path: std::path::PathBuf::from("/proj"),
            config: Default::default(),
        };
        project.config.ui_font = Some("Isometra".into());
        world.insert_resource(project);
        let mut registry = crate::font::FontRegistry::default();
        registry.entries.push(crate::font::FontEntry {
            name: "Isometra".into(),
            source: bevy::text::FontSource::Family("Isometra".into()),
            origin: crate::font::FontOrigin::Project,
            path: Some("fonts/isometra/Isometra-Regular.ttf".into()),
        });
        world.insert_resource(registry);

        let canvas = world.spawn(crate::game_ui::UiCanvas::default()).id();
        let hud = world
            .spawn((Text::new("score"), TextFont::default(), MarkupText, ChildOf(canvas)))
            .id();
        let panel = world.spawn((Text::new("Inspector"), TextFont::default(), MarkupText)).id();
        let mut schedule = Schedule::default();
        schedule.add_systems(apply_ui_font_to_markup_text);
        schedule.run(&mut world);
        assert_eq!(
            world.get::<TextFont>(hud).unwrap().font,
            bevy::text::FontSource::Family("Isometra".into())
        );
        assert_eq!(world.get::<TextFont>(panel).unwrap().font, fonts("Inter").ui);
    }

    #[test]
    fn text_align_values() {
        use bevy::text::Justify;
        assert_eq!(parse_text_align("center"), Some(Justify::Center));
        assert_eq!(parse_text_align(" Right "), Some(Justify::Right));
        assert_eq!(parse_text_align("middleish"), None);
    }
}

/// Parse a `text_align="..."` value.
fn parse_text_align(v: &str) -> Option<bevy::text::Justify> {
    use bevy::text::Justify;
    match v.trim().to_ascii_lowercase().as_str() {
        "left" | "start" => Some(Justify::Left),
        "center" | "centre" | "middle" => Some(Justify::Center),
        "right" | "end" => Some(Justify::Right),
        "justify" | "justified" => Some(Justify::Justified),
        _ => None,
    }
}

/// Parse a `fill_dir="..."` value into the edge a fill grows from.
///
/// Both the underscored and hyphenated spellings are accepted because markup
/// attributes elsewhere use hyphens and component fields use underscores, and
/// guessing wrong here fails silently as a bar that drains the wrong way.
fn parse_progress_direction(v: &str) -> Option<crate::game_ui::components::ProgressDirection> {
    use crate::game_ui::components::ProgressDirection as D;
    match v.trim().to_ascii_lowercase().replace('-', "_").as_str() {
        "left_to_right" | "ltr" | "right" => Some(D::LeftToRight),
        "right_to_left" | "rtl" | "left" => Some(D::RightToLeft),
        "bottom_to_top" | "btt" | "up" => Some(D::BottomToTop),
        "top_to_bottom" | "ttb" | "down" => Some(D::TopToBottom),
        _ => None,
    }
}

/// Resolve one `AttrTokens` (a `key="{prop}"` style attribute) using the
/// current property scope. Wraps bevy_hui's `AttrTokens::compile`.
fn compile_attr(
    tokens: &AttrTokens,
    props: &TemplateProperties,
    adapter: &mut AssetServerAdaptor,
) -> Option<Attribute> {
    tokens.compile(props, adapter)
}

/// Replace build-time `{key}` occurrences in `s` with `props[key]`.
///
/// **Runtime bindings `{{ ... }}` are passed through verbatim** — they're a
/// different mechanism (resolved every frame against live ECS components by
/// `binding::update_text_bindings`), so the build-time pass must not touch
/// them. A `{{` always wins over a single `{`.
fn substitute_text(s: &str, props: &TemplateProperties) -> String {
    if !s.contains('{') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '{' {
            out.push(c);
            continue;
        }
        // Runtime binding `{{ ... }}` — copy through (both braces + body +
        // closing `}}`) untouched and leave it for the binding system.
        if chars.peek() == Some(&'{') {
            out.push('{');
            out.push(chars.next().unwrap()); // second '{'
            while let Some(pc) = chars.next() {
                out.push(pc);
                if pc == '}' && chars.peek() == Some(&'}') {
                    out.push(chars.next().unwrap()); // closing second '}'
                    break;
                }
            }
            continue;
        }
        let mut key = String::new();
        let mut closed = false;
        for pc in chars.by_ref() {
            if pc == '}' {
                closed = true;
                break;
            }
            key.push(pc);
        }
        if !closed {
            // Unterminated `{...` — emit literally.
            out.push('{');
            out.push_str(&key);
            continue;
        }
        let key = key.trim();
        if let Some(v) = props.get(key) {
            out.push_str(v);
        }
        // If unknown, drop silently (matches bevy_hui's behaviour).
    }
    out
}

/// True if `s` contains a runtime binding token `{{ ... }}`.
fn has_binding(s: &str) -> bool {
    s.contains("{{")
}

/// Update a partial `Node` (and the color/text "side" slots) from one parsed
/// style attribute.
fn apply_style(
    style: &StyleAttr,
    n: &mut Node,
    bg: &mut Option<Color>,
    border: &mut Option<Color>,
    border_radius_rect: &mut Option<UiRect>,
    font_size: &mut Option<f32>,
    font_color: &mut Option<Color>,
) {
    use StyleAttr as S;
    match style {
        S::Display(d) => n.display = *d,
        S::Position(p) => n.position_type = *p,
        S::Left(v) => n.left = *v,
        S::Right(v) => n.right = *v,
        S::Top(v) => n.top = *v,
        S::Bottom(v) => n.bottom = *v,
        S::Width(v) => n.width = *v,
        S::Height(v) => n.height = *v,
        S::MinWidth(v) => n.min_width = *v,
        S::MinHeight(v) => n.min_height = *v,
        S::MaxWidth(v) => n.max_width = *v,
        S::MaxHeight(v) => n.max_height = *v,
        S::AspectRatio(f) => n.aspect_ratio = Some(*f),
        S::AlignItems(a) => n.align_items = *a,
        S::JustifyItems(a) => n.justify_items = *a,
        S::AlignSelf(a) => n.align_self = *a,
        S::JustifySelf(a) => n.justify_self = *a,
        S::AlignContent(a) => n.align_content = *a,
        S::JustifyContent(a) => n.justify_content = *a,
        S::Margin(r) => n.margin = *r,
        S::Padding(r) => n.padding = *r,
        S::FlexDirection(d) => n.flex_direction = *d,
        S::FlexWrap(w) => n.flex_wrap = *w,
        S::FlexGrow(f) => n.flex_grow = *f,
        S::FlexShrink(f) => n.flex_shrink = *f,
        S::FlexBasis(v) => n.flex_basis = *v,
        S::RowGap(v) => n.row_gap = *v,
        S::ColumnGap(v) => n.column_gap = *v,
        S::Border(r) => n.border = *r,
        S::BorderColor(c) => *border = Some(*c),
        S::BorderRadius(r) => *border_radius_rect = Some(*r),
        S::Background(c) => *bg = Some(*c),
        // Clamp to a finite, sane range. A malformed markup value (e.g. a
        // huge number that overflows to inf) would otherwise produce
        // infinite/NaN text dimensions and crash bevy_ui's layout
        // (`BorderRadius::resolve` panics clamping against NaN).
        S::FontSize(f) => {
            let v = if f.is_finite() { f.clamp(1.0, 512.0) } else { 16.0 };
            *font_size = Some(v);
        }
        S::FontColor(c) => *font_color = Some(*c),
        S::GridAutoFlow(g) => n.grid_auto_flow = *g,
        S::GridTemplateRows(v) => n.grid_template_rows = v.clone(),
        S::GridTemplateColumns(v) => n.grid_template_columns = v.clone(),
        S::GridAutoRows(v) => n.grid_auto_rows = v.clone(),
        S::GridAutoColumns(v) => n.grid_auto_columns = v.clone(),
        S::GridRow(g) => n.grid_row = *g,
        S::GridColumn(g) => n.grid_column = *g,
        // Skipped for now: Hover/Pressed/Active (transitions → Phase D),
        // animation knobs, image styles, shadows, outline, overflow, zindex,
        // custom fonts.
        _ => {}
    }
}
