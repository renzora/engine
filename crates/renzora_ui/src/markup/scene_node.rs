//! UI that lives in the scene: one entity per element, each carrying its own
//! [`UiMarkup`], saved with the scene like any other entity.
//!
//! A `.html` template is a file the loader builds a hidden tree from; nothing
//! in that tree is scene content, so it cannot be selected in the hierarchy,
//! placed beside 2D or 3D objects, or saved. A scene node is the other way
//! round. The scene is its source of truth, and markup is how one is written
//! and read: [`import_markup`] turns HTML into entities, and each entity's
//! [`UiMarkup`] is what it is built from.
//!
//! Building reuses the template builder one node at a time (see
//! `loader::build_scene_node`), so a scene node understands every attribute a
//! template does. When its markup changes, what the last build added is taken
//! away first ([`forget_built`]) and the node is built again: an attribute that
//! was removed must stop having an effect, not linger from the build before.

use bevy::prelude::*;
use crate::markup::parse::{AssetServerAdaptor, HtmlTemplate, NodeType, VerboseHtmlError, XNode};

use crate::game_ui::components::{UiAttr, UiMarkup};
use crate::markup::loader::{build_scene_node, template_deps_ready, TemplateHandles};

/// A scene node whose markup names a `template=` that has not loaded yet. Its
/// build is retried each frame until it has.
#[derive(Component)]
struct AwaitingTemplate;

/// Parse one element's markup into a template whose root is that element.
pub(crate) fn parse_markup(markup: &UiMarkup, server: &AssetServer) -> Result<HtmlTemplate, String> {
    parse_html(&format!("<template>{}</template>", markup.to_html()), server)
}

pub(crate) fn parse_html(html: &str, server: &AssetServer) -> Result<HtmlTemplate, String> {
    let mut adaptor = AssetServerAdaptor { server };
    match crate::markup::parse::parse_template::<VerboseHtmlError>(html.as_bytes(), &mut adaptor) {
        Ok((_, template)) => Ok(template),
        // The caller names the file or node, so the message carries only the
        // line and what is wrong on it.
        Err(nom::Err::Error(err) | nom::Err::Failure(err)) => Err(err.message(html.as_bytes(), "")),
        Err(nom::Err::Incomplete(_)) => Err("the markup ended before it was complete".to_string()),
    }
}

/// Take away everything a build of `entity` added, so the next build starts
/// from the entity's own components: its name, markup, place in the hierarchy
/// and whatever the user put on it.
///
/// `generated` is the node's children that the build made (a gauge's readout,
/// a widget element's body): the ones with no markup of their own. Children
/// that do have markup are scene nodes and stay.
fn forget_built(commands: &mut Commands, entity: Entity, generated: &[Entity]) {
    use crate::markup::{binding, dnd, transitions, widgets};
    use crate::markup::parse::{OnUiChange, OnUiEnter, OnUiExit, OnUiPress, OnUiSpawn};

    for &child in generated {
        commands.entity(child).try_despawn();
    }
    crate::markup::shape::forget(commands, entity);
    let mut ec = commands.entity(entity);
    crate::markup::vector::forget(&mut ec);
    crate::markup::elements::forget(&mut ec);
    crate::markup::text_fx::forget(&mut ec);
    crate::markup::colour_filter::forget(&mut ec);
    ec.remove::<(crate::markup::decor::UiInsetShadows, crate::markup::decor::UiBorderStyle)>();
    // Removed in groups because a bundle tuple has a size limit. `ContentSize`
    // and the image size go too: a text or image measures its node through
    // them, and a node that stopped being one would keep the old size.
    ec.remove::<(
        Node,
        BackgroundColor,
        BorderColor,
        BackgroundGradient,
        BorderGradient,
        BoxShadow,
        bevy::ui::UiTransform,
        ZIndex,
        GlobalZIndex,
        Outline,
        bevy::ui::widget::TextShadow,
        bevy::ui::ContentSize,
    )>();
    ec.remove::<(
        Text,
        TextFont,
        TextColor,
        bevy::text::TextLayout,
        crate::markup::loader::MarkupText,
        ImageNode,
        bevy::ui::widget::ImageNodeSize,
        crate::markup::provenance::MarkupImage,
        crate::markup::provenance::MarkupSource,
        bevy::picking::Pickable,
    )>();
    ec.remove::<(
        crate::game_ui::components::UiButton,
        crate::UiInteraction,
        crate::UiCursor,
        transitions::Interactive,
        crate::markup::drag::Draggable,
        dnd::DragItem,
        dnd::DropZone,
        crate::cursor_icon::HoverCursor,
        crate::game_ui::components::UiImageFill,
        crate::game_ui::UiWidget,
    )>();
    ec.remove::<(
        widgets::Toggle,
        widgets::DragValue,
        widgets::ValueFill,
        widgets::Disclose,
        crate::icons::Icon,
        binding::ShowBinding,
        binding::TextBinding,
        crate::markup::foreach::ForEach,
        crate::markup::foreach::SceneForEach,
        crate::markup::input_field::TextInput,
        crate::game_ui::script_canvas::ScriptCanvas,
    )>();
    ec.remove::<(OnUiPress, OnUiEnter, OnUiExit, OnUiSpawn, OnUiChange)>();
    // Typography lives on its own components, and motion keeps state the next
    // build must not inherit (a hover pose, an edited animation's progress;
    // an unchanged animation's clock is handed back by `rebuild_scene_nodes`
    // after the build). `Faded`
    // stays: it holds the colours a fade took from children that are not
    // rebuilt with this node.
    ec.remove::<(
        bevy::text::LetterSpacing,
        bevy::text::LineHeight,
        crate::markup::motion::Motion,
        transitions::HoverFx,
        crate::markup::animate::UiAnimate,
        crate::markup::camera_view::CameraView,
        crate::game_ui::draw2d::UiParticles,
    )>();
    // A `<video>` that is still one gets its player back from the build, and
    // the same file and looping carry on without restarting.
    ec.remove::<renzora_video_api::VideoPlayer>();
}

/// Build every scene node whose markup is new or changed since last frame, and
/// any still waiting on a `template=` it names.
#[allow(clippy::too_many_arguments)]
fn rebuild_scene_nodes(
    server: Res<AssetServer>,
    templates: Res<Assets<HtmlTemplate>>,
    mut keeper: ResMut<TemplateHandles>,
    changed: Query<Entity, Or<(Changed<UiMarkup>, With<AwaitingTemplate>)>>,
    nodes: Query<(&UiMarkup, Option<&Children>, Option<&crate::markup::animate::UiAnimate>)>,
    generated: Query<(), (With<Node>, Without<UiMarkup>)>,
    mut commands: Commands,
) {
    for entity in &changed {
        let Ok((markup, children, playing)) = nodes.get(entity) else { continue };
        let template = match parse_markup(markup, &server) {
            Ok(t) => t,
            Err(err) => {
                // Left as the last build: a half-typed attribute in the
                // inspector should not blank the node while it is typed.
                warn!("renzora_ui: the markup of UI node {entity} does not parse: {err}");
                commands.entity(entity).remove::<AwaitingTemplate>();
                continue;
            }
        };
        if !template_deps_ready(&template, None, &server, &templates, &mut keeper) {
            commands.entity(entity).insert(AwaitingTemplate);
            continue;
        }
        let made: Vec<Entity> = children
            .map(|kids| kids.iter().filter(|k| generated.contains(*k)).collect())
            .unwrap_or_default();
        forget_built(&mut commands, entity, &made);
        // Bindings resolve from the node itself, walking up its ancestors, so
        // a `{{ Health.current }}` finds the component on whichever entity
        // above the node has it: the canvas, or the player it hangs from.
        build_scene_node(&mut commands, &server, &templates, entity, &template, entity);
        commands.entity(entity).remove::<AwaitingTemplate>();
        // Queued after the build, so it finds the animations just made.
        if let Some(old) = playing.cloned() {
            commands.entity(entity).queue(move |mut e: EntityWorldMut| {
                if let Some(mut new) = e.get_mut::<crate::markup::animate::UiAnimate>() {
                    new.adopt_clocks(&old);
                }
            });
        }
    }
}

/// Keep what a build makes inside a scene node out of the hierarchy and out of
/// saves: a gauge's readout, a widget element's body, an included template.
///
/// The shape layer and a template's nodes mark themselves; these are the ones
/// that do not, because their builders were written for templates, whose whole
/// tree is hidden. The saver drops a hidden entity's subtree with it.
fn hide_generated_children(
    new: Query<(Entity, &ChildOf), (Added<Node>, Without<UiMarkup>, Without<renzora_scene_api::HideInHierarchy>)>,
    scene_nodes: Query<(), With<UiMarkup>>,
    mut commands: Commands,
) {
    for (entity, parent) in &new {
        if scene_nodes.contains(parent.parent()) {
            commands.entity(entity).insert(renzora_scene_api::HideInHierarchy);
        }
    }
}

/// The tag an element was written with: `node`, `text`, `dropdown`.
fn tag_of(node: &XNode, source: &[u8]) -> String {
    let start = node.element.start as usize + 1;
    let name: String = source
        .get(start..)
        .unwrap_or_default()
        .iter()
        .take_while(|b| b.is_ascii_alphanumeric() || **b == b'_' || **b == b'-' || **b == b':')
        .map(|b| *b as char)
        .collect();
    if !name.is_empty() {
        return name;
    }
    match &node.node_type {
        NodeType::Text => "text",
        NodeType::Button => "button",
        NodeType::Image => "image",
        NodeType::Custom(n) => n.as_str(),
        _ => "node",
    }
    .to_string()
}

/// One parsed element as the markup a scene node keeps: its attributes as they
/// were written, `{{ }}` bindings and `hover:` prefixes included, and its text.
pub(crate) fn markup_of(node: &XNode, template: &HtmlTemplate) -> UiMarkup {
    let src = &template.source;
    let slice = |s: crate::markup::parse::Span| {
        String::from_utf8_lossy(src.get(s.start as usize..s.end as usize).unwrap_or_default()).to_string()
    };
    let attrs = node
        .attr_spans
        .iter()
        .map(|a| UiAttr {
            key: match &a.prefix {
                Some(p) => format!("{p}:{}", a.key_ident),
                None => a.key_ident.clone(),
            },
            value: slice(a.value),
        })
        .collect();
    let text = match node.template.is_some() {
        // What is written inside a component is its slot content, which is
        // markup of its own, not words. It is kept as written, children and
        // all, and parses back into the element's children on every build,
        // where the component's `<slot/>` takes them. Keeping only the text
        // between the tags lost it the moment the template became scene UI.
        true => inner_markup(node, src),
        false => node.content_span.map(slice).map(|t| t.trim().to_string()).unwrap_or_default(),
    };
    UiMarkup { tag: tag_of(node, src), attrs, text }
}

/// Everything between an element's opening and closing tags, as written. Empty
/// for a self-closing element.
fn inner_markup(node: &XNode, src: &[u8]) -> String {
    let open_end = node.open_tag_close.start as usize;
    let end = node.element.end as usize;
    if src.get(open_end) != Some(&b'>') || end <= open_end {
        return String::new();
    }
    let Some(body) = src.get(open_end + 1..end) else { return String::new() };
    // The closing tag is the last `</` in the element.
    let close = body.windows(2).rposition(|w| w == b"</").unwrap_or(body.len());
    String::from_utf8_lossy(&body[..close]).trim().to_string()
}

/// The name an imported node gets in the hierarchy: its `id`, else its
/// `name`, else a short form of its text, else its tag.
fn import_name(markup: &UiMarkup) -> String {
    if let Some(id) = markup.get("id") {
        return format!("#{id}");
    }
    if let Some(name) = markup.get("name") {
        return name.to_string();
    }
    // A component's text is the markup written into its slot, so it is named
    // for the file it is made from instead: `panel`, not `<node flex_dir`.
    // The build used to overwrite this name, which hid the problem until
    // component hosts started keeping theirs.
    if let Some(template) = markup.get("template") {
        let file = template.rsplit(['/', '\\']).next().unwrap_or(template);
        let stem = file.split('.').next().unwrap_or(file);
        if !stem.is_empty() {
            return stem.to_string();
        }
    }
    let text = markup.text.trim();
    if !text.is_empty() && !text.contains("{{") {
        return text.chars().take(24).collect();
    }
    markup.tag.clone()
}

/// Turn HTML into scene UI nodes under `parent`: one named entity per element,
/// nested as written, each built from its own [`UiMarkup`]. Inserted at
/// `index` among `parent`'s children, or after them.
///
/// `html` is one or more elements, with or without a `<template>` around them.
/// Returns the new top-level entities. A `template="..."` on an element stays
/// on it, and the file it names is built inside that node, as it would be in a
/// template.
pub fn import_markup(world: &mut World, parent: Entity, index: Option<usize>, html: &str) -> Result<Vec<Entity>, String> {
    import_markup_from(world, parent, index, html, None)
}

/// [`import_markup`] of a template file kept in the folder `dir` (an asset
/// path, `ui/menus`). A `./` or `../` component path in it counts from that
/// folder, so it is written into the scene as the project path it means: the
/// scene has no folder of its own for it to count from.
pub fn import_markup_from(
    world: &mut World,
    parent: Entity,
    index: Option<usize>,
    html: &str,
    dir: Option<&str>,
) -> Result<Vec<Entity>, String> {
    let server = world.resource::<AssetServer>().clone();
    let template = parse_html(&as_template(html), &server)?;
    if template.root.is_empty() {
        return Err("the markup has no elements".into());
    }

    // A template's `<property name="x">default</property>` fills its `{x}`
    // references. A scene node has no caller to pass properties, so the
    // defaults are written in: the imported UI looks as the template did.
    //
    // Filled in before the node is named, because the name can come from the
    // text: named first, `<text>{amount}</text>` became a node called
    // `{amount}` showing "142", and its HTML view then carried a `name=` the
    // template never had.
    let mut props = crate::markup::parse::TemplateProperties::default();
    for (k, v) in &template.properties {
        props.insert(k.clone(), v.clone());
    }

    fn spawn(
        world: &mut World,
        node: &XNode,
        template: &HtmlTemplate,
        props: &crate::markup::parse::TemplateProperties,
        dir: Option<&str>,
    ) -> Entity {
        let mut markup = markup_of(node, template);
        if !props.is_empty() {
            for a in &mut markup.attrs {
                a.value = crate::markup::loader::substitute_text(&a.value, props);
            }
            markup.text = crate::markup::loader::substitute_text(&markup.text, props);
        }
        if dir.is_some() {
            if let Some(path) = markup.get("template") {
                let resolved = crate::markup::loader::component_path(dir, path);
                markup.set("template", resolved);
            }
            // Slot content is kept as markup, so a component used inside it
            // is rewritten the same way.
            if node.template.is_some() && markup.text.contains("template=\"") {
                markup.text = rewrite_component_paths(&markup.text, dir);
            }
        }
        let name = import_name(&markup);
        let entity = world.spawn((Name::new(name), markup)).id();
        // An included template's slot content is that template's, not nodes
        // of this scene: it is built inside the include from its markup.
        if node.template.is_none() {
            let kids: Vec<Entity> = node.children.iter().map(|c| spawn(world, c, template, props, dir)).collect();
            world.entity_mut(entity).add_children(&kids);
        }
        entity
    }

    let tops: Vec<Entity> = template.root.iter().map(|n| spawn(world, n, &template, &props, dir)).collect();
    let mut all: Vec<Entity> = world.get::<Children>(parent).map(|k| k.to_vec()).unwrap_or_default();
    let at = index.unwrap_or(all.len()).min(all.len());
    all.splice(at..at, tops.iter().copied());
    // Not `insert_children`: moving related children to the end of the list
    // panics in Bevy's ordered relationship `place`. Setting the whole order
    // sidesteps it.
    world.entity_mut(parent).replace_children(&all);
    Ok(tops)
}

/// Every `template="./..."` or `template="../..."` in `html` as the project
/// path it means from the folder `dir`.
fn rewrite_component_paths(html: &str, dir: Option<&str>) -> String {
    const KEY: &str = "template=\"";
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(at) = rest.find(KEY) {
        let value_start = at + KEY.len();
        out.push_str(&rest[..value_start]);
        let after = &rest[value_start..];
        let end = after.find('"').unwrap_or(after.len());
        out.push_str(&crate::markup::loader::component_path(dir, &after[..end]));
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

/// The first element in `html` that a scene node cannot be yet, by tag, or
/// `None` when all of it can. An error if `html` does not parse.
///
/// Today that is the container elements (`scroll`, `tabs`, `accordion`,
/// `popover`, `tree`): they move their children into the widget they build,
/// and in the scene those children are entities the next rebuild would take
/// with it, so a scene node of one is built as a plain box. Converting a
/// template that uses one would quietly lose what it does, so a conversion
/// asks here first and leaves such a template as it is.
pub fn unsupported_in_scene(html: &str, server: &AssetServer) -> Result<Option<String>, String> {
    fn find(node: &XNode, source: &[u8]) -> Option<String> {
        if crate::markup::loader::element_kind(node).is_some_and(|k| k.takes_children()) {
            return Some(tag_of(node, source));
        }
        if node.template.is_some() {
            return None;
        }
        node.children.iter().find_map(|c| find(c, source))
    }
    let template = parse_html(&as_template(html), server)?;
    Ok(template.root.iter().find_map(|n| find(n, &template.source)))
}

/// `html` as a whole template: as it is when it already is one, or wrapped in
/// `<template>` when it is loose elements. A template file often opens with a
/// comment saying what it is for, so comments before the first tag are looked
/// past; testing only the first characters wrapped such a file a second time.
fn as_template(html: &str) -> String {
    let mut rest = html.trim_start();
    while let Some(after) = rest.strip_prefix("<!--") {
        match after.find("-->") {
            Some(end) => rest = after[end + 3..].trim_start(),
            None => break,
        }
    }
    if rest.starts_with("<template") {
        html.to_string()
    } else {
        format!("<template>{html}</template>")
    }
}

/// The scene UI at `root` as a `.html` template: `root` itself if it is a UI
/// node, or every UI node directly under it if it is not (a canvas).
///
/// This is the HTML view of scene UI. It is generated, never kept: the scene
/// is the record, so formatting and comments are this function's, the same
/// every time. Reading it back with [`import_markup`] gives the same nodes.
///
/// A node renamed in the hierarchy keeps its name through a `name="..."`,
/// written only when the name is not the one importing would give it anyway.
/// Values are written as the node holds them, which is as they were written:
/// `UiMarkup` keeps an attribute's source text, so nothing needs escaping that
/// was not already escaped.
pub fn export_html(world: &World, root: Entity) -> String {
    let tops: Vec<Entity> = if world.get::<UiMarkup>(root).is_some() {
        vec![root]
    } else {
        ui_children(world, root)
    };
    let mut out = String::from("<template>\n");
    for e in tops {
        write_element(world, e, 1, &mut out);
    }
    out.push_str("</template>\n");
    out
}

/// The UI under a scene `<for>` as a template whose root is a bare `<for>`
/// holding it, which is the shape `loader::build_for_children` repeats.
///
/// The `<for>` keeps none of its own attributes here: it is the scene node
/// itself that lays the rows out, and the wrapper only carries the body.
pub(crate) fn loop_body_html(world: &World, for_node: Entity) -> String {
    let mut out = String::from("<template>\n    <for>\n");
    for e in ui_children(world, for_node) {
        write_element(world, e, 2, &mut out);
    }
    out.push_str("    </for>\n</template>\n");
    out
}

fn ui_children(world: &World, e: Entity) -> Vec<Entity> {
    world
        .get::<Children>(e)
        .map(|k| k.iter().filter(|c| world.get::<UiMarkup>(*c).is_some()).collect())
        .unwrap_or_default()
}

fn write_element(world: &World, e: Entity, depth: usize, out: &mut String) {
    let Some(markup) = world.get::<UiMarkup>(e) else { return };
    let mut markup = markup.clone();
    // The element's outline is its `Shape2d`, which may have been edited
    // since its `shape` was written: written out from the shape, so the view
    // reads back as the same outline (see `game_ui::element_shape`).
    if let Some(shape) = world.get::<renzora_ui_api::shape::Shape2d>(e) {
        use crate::game_ui::element_shape::{largest_px, spec_from_outline};
        use renzora_ui_api::shape::Shape2dKind;
        markup.set("shape", spec_from_outline(shape));
        // Its rounding goes in `border_radius`, the attribute it came from;
        // left as written while it still says the same, so a per-corner
        // radius is not flattened to one.
        if !matches!(shape.kind, Shape2dKind::Ellipse | Shape2dKind::Polygon) {
            let written = markup.get("border_radius").and_then(largest_px).unwrap_or(0.0);
            if (written - shape.corner_radius).abs() > 0.01 {
                if shape.corner_radius > 0.0 {
                    markup.set("border_radius", format!("{}px", shape.corner_radius));
                } else {
                    markup.remove("border_radius");
                }
            }
        }
    }
    if let Some(name) = world.get::<Name>(e) {
        if markup.get("name").is_none() && name.as_str() != import_name(&markup) {
            markup.set("name", name.as_str());
        }
    }
    let kids = ui_children(world, e);
    let pad = "    ".repeat(depth);
    if kids.is_empty() {
        out.push_str(&pad);
        out.push_str(&markup.to_html());
        out.push('\n');
        return;
    }
    // The opening tag is the element's own markup without its closing half.
    let text = std::mem::take(&mut markup.text);
    let open = markup.to_html();
    let open = open.strip_suffix(" />").unwrap_or(&open);
    out.push_str(&pad);
    out.push_str(open);
    out.push_str(">\n");
    if !text.is_empty() {
        out.push_str(&pad);
        out.push_str("    ");
        out.push_str(&text);
        out.push('\n');
    }
    for k in kids {
        write_element(world, k, depth + 1, out);
    }
    out.push_str(&pad);
    out.push_str("</");
    out.push_str(&markup.tag);
    out.push_str(">\n");
}

/// Replace the scene UI directly under `parent` with `html`, in the same place
/// among its other children. What saving an HTML view does.
///
/// Parsed first, so markup that does not parse changes nothing. Children that
/// are not UI nodes (a built template, a script's own entities) are left alone.
pub fn replace_markup(world: &mut World, parent: Entity, html: &str) -> Result<Vec<Entity>, String> {
    let empty = parse_html(&as_template(html), world.resource::<AssetServer>())?.root.is_empty();
    let old = ui_children(world, parent);
    let index = world
        .get::<Children>(parent)
        .and_then(|k| old.first().and_then(|f| k.iter().position(|c| c == *f)));
    for e in old {
        if let Ok(ent) = world.get_entity_mut(e) {
            ent.despawn();
        }
    }
    // An empty view is a canvas with nothing on it, not a mistake.
    if empty {
        return Ok(Vec::new());
    }
    import_markup(world, parent, index, html)
}

pub(crate) fn plugin(app: &mut App) {
    // After a scene arrives and before scripts run. A scene stores its UI as
    // markup alone, so until this has built it there is no `Node` to hide and
    // no `Text` to write, and whatever a script did in `Ready` was lost: a
    // dialogue box came up open whenever a game switched scene.
    app.add_systems(
        Update,
        (rebuild_scene_nodes, hide_generated_children)
            .chain()
            .after(renzora_scene_api::SceneArrivalSet)
            .before(renzora_scripting::ScriptingSet::PreScript),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<HtmlTemplate>()
            .init_asset::<Image>()
            .init_asset::<Font>()
            .init_resource::<TemplateHandles>()
            .add_plugins(plugin);
        app
    }

    /// UI that arrives with a scene is built by the time scripts run in that
    /// same frame, so a script that hides its panel in `Ready` finds the panel.
    #[test]
    fn a_scenes_ui_is_built_before_its_scripts_run() {
        #[derive(Resource, Default)]
        struct Seen(Option<bool>);

        let mut app = app();
        app.init_resource::<Seen>()
            .add_systems(
                Update,
                (|mut commands: Commands| {
                    commands.spawn(UiMarkup { tag: "node".into(), attrs: Vec::new(), text: String::new() });
                })
                .in_set(renzora_scene_api::SceneArrivalSet)
                .run_if(run_once),
            )
            .add_systems(
                Update,
                (|parts: Query<Has<Node>, With<UiMarkup>>, mut seen: ResMut<Seen>| {
                    seen.0 = parts.iter().next();
                })
                .in_set(renzora_scripting::ScriptingSet::PreScript),
            );
        app.update();
        assert_eq!(app.world().resource::<Seen>().0, Some(true));
    }

    #[test]
    fn imported_markup_becomes_named_nested_nodes() {
        let mut app = app();
        let canvas = app.world_mut().spawn(Node::default()).id();
        let tops = import_markup(
            app.world_mut(),
            canvas,
            None,
            r##"<node id="menu" padding="8px"><text font_size="20" hover:font_color="#FFF">Play</text><button on_press="quit" /></node>"##,
        )
        .unwrap();
        assert_eq!(tops.len(), 1);
        let world = app.world();
        let menu = world.get::<UiMarkup>(tops[0]).unwrap();
        assert_eq!(menu.tag, "node");
        assert_eq!(menu.get("padding"), Some("8px"));
        assert_eq!(world.get::<Name>(tops[0]).unwrap().as_str(), "#menu");
        let kids = world.get::<Children>(tops[0]).unwrap().to_vec();
        assert_eq!(kids.len(), 2);
        let text = world.get::<UiMarkup>(kids[0]).unwrap();
        assert_eq!(text.text, "Play");
        assert_eq!(text.get("hover:font_color"), Some("#FFF"));
        assert_eq!(world.get::<UiMarkup>(kids[1]).unwrap().get("on_press"), Some("quit"));
        assert_eq!(world.get::<ChildOf>(tops[0]).unwrap().parent(), canvas);
    }

    /// Every node under `root` as `(depth, name, markup)`, in hierarchy order.
    fn tree(world: &World, root: Entity) -> Vec<(usize, String, UiMarkup)> {
        fn walk(world: &World, e: Entity, depth: usize, out: &mut Vec<(usize, String, UiMarkup)>) {
            if let Some(m) = world.get::<UiMarkup>(e) {
                let name = world.get::<Name>(e).map(|n| n.as_str().to_string()).unwrap_or_default();
                out.push((depth, name, m.clone()));
            }
            for k in ui_children(world, e) {
                walk(world, k, depth + 1, out);
            }
        }
        let mut out = Vec::new();
        for k in ui_children(world, root) {
            walk(world, k, 0, &mut out);
        }
        out
    }

    /// The engine's example templates are the widest sample of real markup
    /// there is. Each must become scene nodes, and the HTML view of those
    /// nodes must read back as the same nodes: that is what makes converting a
    /// project's templates safe, and the HTML view a faithful editor of them.
    #[test]
    fn every_engine_template_converts_and_reads_back_the_same() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/ui");
        let mut files: Vec<std::path::PathBuf> = Vec::new();
        for sub in [dir.clone(), dir.join("components")] {
            for entry in std::fs::read_dir(&sub).unwrap().flatten() {
                if entry.path().extension().is_some_and(|e| e == "html") {
                    files.push(entry.path());
                }
            }
        }
        assert!(files.len() > 100, "found only {} templates in {}", files.len(), dir.display());

        let mut app = app();
        let mut failures = Vec::new();
        for file in &files {
            let html = std::fs::read_to_string(file).unwrap();
            let world = app.world_mut();
            if let Ok(Some(tag)) = unsupported_in_scene(&html, world.resource::<AssetServer>()) {
                failures.push(format!("{}: uses <{tag}>", file.display()));
                continue;
            }
            let first = world.spawn(Node::default()).id();
            if let Err(err) = import_markup(world, first, None, &html) {
                failures.push(format!("{}: does not import: {err}", file.display()));
                continue;
            }
            let view = export_html(world, first);
            let second = world.spawn(Node::default()).id();
            if let Err(err) = import_markup(world, second, None, &view) {
                failures.push(format!("{}: its HTML view does not import: {err}\n{view}", file.display()));
                continue;
            }
            if tree(world, first) != tree(world, second) {
                failures.push(format!("{}: its HTML view reads back different\n{view}", file.display()));
            }
            world.entity_mut(first).despawn();
            world.entity_mut(second).despawn();
        }
        assert!(failures.is_empty(), "{} of {} templates:\n{}", failures.len(), files.len(), failures.join("\n"));
    }

    #[test]
    fn a_template_that_opens_with_a_comment_is_not_wrapped_twice() {
        let mut app = app();
        let canvas = app.world_mut().spawn(Node::default()).id();
        let tops = import_markup(app.world_mut(), canvas, None, "<!-- a menu -->\n<template><node /></template>").unwrap();
        assert_eq!(tops.len(), 1);
        assert_eq!(app.world().get::<UiMarkup>(tops[0]).unwrap().tag, "node");
    }

    /// A `<for>` in a game, and in the editor, with two members of its group.
    /// Returns the `<for>`, its body node, and the `<for>`'s children.
    fn for_with_two_members(editor: bool) -> (App, Entity, Entity, Vec<Entity>) {
        let mut app = app();
        app.add_plugins(crate::markup::foreach::plugin);
        app.insert_resource(renzora_project_api::EditorSession(editor));
        for _ in 0..2 {
            app.world_mut().spawn(renzora_scene_api::EntityGroup { group: "enemy".into() });
        }
        let canvas = app.world_mut().spawn(Node::default()).id();
        let tops = import_markup(
            app.world_mut(),
            canvas,
            None,
            r#"<for group="enemy" flex_direction="column"><text font_size="12">row</text></for>"#,
        )
        .unwrap();
        let body = app.world().get::<Children>(tops[0]).unwrap()[0];
        for _ in 0..3 {
            app.update();
        }
        let kids = app.world().get::<Children>(tops[0]).unwrap().to_vec();
        (app, tops[0], body, kids)
    }

    #[test]
    fn a_scene_for_repeats_its_children_per_member_in_a_game() {
        let (app, _, body, kids) = for_with_two_members(false);
        let world = app.world();
        assert!(kids.contains(&body), "the body is the scene's and stays");
        assert_eq!(world.get::<Node>(body).unwrap().display, Display::None, "the body itself is not a row");
        let rows: Vec<Entity> = kids.iter().copied().filter(|k| *k != body).collect();
        assert_eq!(rows.len(), 2, "one row per member");
        for row in rows {
            assert!(world.get::<UiMarkup>(row).is_none(), "a row is generated, never saved");
            assert!(world.get::<renzora_scene_api::HideInHierarchy>(row).is_some());
        }
    }

    #[test]
    fn a_scene_for_shows_its_children_once_in_the_editor() {
        let (app, _, body, kids) = for_with_two_members(true);
        assert_eq!(kids, vec![body], "nothing is repeated over the design");
        assert_ne!(app.world().get::<Node>(body).unwrap().display, Display::None);
    }

    /// A `<canvas>` scene element is a draw surface, drawn by the script on the
    /// UI Canvas above it.
    #[cfg(feature = "canvas")]
    #[test]
    fn a_canvas_element_is_a_draw_surface() {
        let mut app = app();
        let canvas = app
            .world_mut()
            .spawn((Node::default(), renzora_scripting_api::component::ScriptComponent::default()))
            .id();
        let tops = import_markup(app.world_mut(), canvas, None, r#"<canvas width="400px" height="300px"></canvas>"#)
            .unwrap();
        app.update();
        assert!(
            app.world().get::<crate::game_ui::script_canvas::ScriptCanvas>(tops[0]).is_some(),
            "the element is built as a draw surface"
        );
    }

    #[test]
    fn a_node_builds_from_its_markup_and_drops_what_an_edit_removed() {
        let mut app = app();
        let canvas = app.world_mut().spawn(Node::default()).id();
        let tops = import_markup(
            app.world_mut(),
            canvas,
            None,
            r##"<node width="120px" background="#FF0000" shadow="0px 4px 8px #00000088" />"##,
        )
        .unwrap();
        let e = tops[0];
        app.update();
        let world = app.world();
        assert_eq!(world.get::<Node>(e).unwrap().width, Val::Px(120.0));
        assert!(world.get::<BackgroundColor>(e).is_some());
        assert!(world.get::<BoxShadow>(e).is_some());
        assert!(world.get::<renzora_scene_api::HideInHierarchy>(e).is_none(), "a scene node shows in the hierarchy");
        assert_eq!(world.get::<Name>(e).unwrap().as_str(), "node", "the build keeps the node's own name");

        let mut markup = app.world_mut().get_mut::<UiMarkup>(e).unwrap();
        markup.remove("background");
        markup.remove("shadow");
        markup.set("width", "64px");
        app.update();
        let world = app.world();
        assert_eq!(world.get::<Node>(e).unwrap().width, Val::Px(64.0));
        // `Node` brings a transparent background of its own.
        assert!(
            world.get::<BackgroundColor>(e).is_none_or(|b| b.0 == Color::NONE),
            "a removed background goes"
        );
        assert!(world.get::<BoxShadow>(e).is_none(), "a removed shadow goes");
    }

    #[test]
    fn text_and_events_come_from_markup() {
        let mut app = app();
        let canvas = app.world_mut().spawn(Node::default()).id();
        let tops = import_markup(
            app.world_mut(),
            canvas,
            None,
            r#"<text on_press="start">HP {{ Health.current }}</text>"#,
        )
        .unwrap();
        app.update();
        let world = app.world();
        let e = tops[0];
        assert!(world.get::<Text>(e).is_some());
        assert!(world.get::<crate::markup::binding::TextBinding>(e).is_some());
        assert!(world.get::<crate::markup::parse::OnUiPress>(e).is_some());
    }

    #[test]
    fn a_whole_template_imports_with_its_property_defaults_filled_in() {
        let mut app = app();
        let canvas = app.world_mut().spawn(Node::default()).id();
        let tops = import_markup(
            app.world_mut(),
            canvas,
            None,
            r#"<template><property name="title">Settings</property><node><text>{title} {{ Player.name }}</text></node></template>"#,
        )
        .unwrap();
        let kid = app.world().get::<Children>(tops[0]).unwrap()[0];
        assert_eq!(app.world().get::<UiMarkup>(kid).unwrap().text, "Settings {{ Player.name }}");
    }

    /// `$tokens`, a `class` and a `text_style` all reach the built element,
    /// and the element's own attributes win over a class's.
    #[test]
    fn design_tokens_build_into_the_element() {
        let file = r##"
accent = "#FF0000"
pad = "12px"
[class.card]
padding = "$pad"
background = "#00FF00"
[class.tall]
height = "90px"
[type.h1]
font_size = "40"
"##;
        crate::markup::tokens::install_for_test(crate::markup::tokens::UiTokens::parse(file, "Dark").unwrap());
        let mut app = app();
        let canvas = app.world_mut().spawn(Node::default()).id();
        let tops = import_markup(
            app.world_mut(),
            canvas,
            None,
            r##"<node class="card tall" background="$accent" hover:background="$accent" /><text text_style="$type.h1">Hi</text>"##,
        )
        .unwrap();
        app.update();
        let world = app.world();
        let node = world.get::<Node>(tops[0]).unwrap();
        assert_eq!(node.padding.left, Val::Px(12.0), "the class's token resolves");
        assert_eq!(node.height, Val::Px(90.0), "every class named applies");
        // The token's red, not the class's green.
        let is_red = |c: Color| {
            let c = c.to_srgba();
            c.red > 0.99 && c.green < 0.01
        };
        assert!(is_red(world.get::<BackgroundColor>(tops[0]).unwrap().0), "own attributes win");
        let hover = world.get::<crate::markup::transitions::Interactive>(tops[0]).unwrap();
        assert!(hover.hover_bg.is_some_and(is_red), "a prefixed token applies under its prefix");
        assert_eq!(world.get::<TextFont>(tops[1]).unwrap().font_size, TextFont::from_font_size(40.0).font_size);
    }

    #[test]
    fn relative_component_paths_count_from_the_template_folder() {
        use crate::markup::loader::component_path;
        assert_eq!(component_path(Some("ui/menus"), "./card.html"), "ui/menus/card.html");
        assert_eq!(component_path(Some("ui/menus"), "../parts/bar.html"), "ui/parts/bar.html");
        assert_eq!(component_path(Some("ui"), "../../x.html"), "x.html");
        assert_eq!(component_path(None, "./card.html"), "card.html");
        assert_eq!(component_path(Some("ui/menus"), "ui/other.html"), "ui/other.html");

        // Converting writes the project path in, slot content included.
        let mut app = app();
        let canvas = app.world_mut().spawn(Node::default()).id();
        let tops = import_markup_from(
            app.world_mut(),
            canvas,
            None,
            r#"<node template="./card.html" title="A"><node template="../parts/icon.html" /><text>inside</text></node>"#,
            Some("ui/menus"),
        )
        .unwrap();
        let markup = app.world().get::<UiMarkup>(tops[0]).unwrap();
        assert_eq!(markup.get("template"), Some("ui/menus/card.html"));
        assert!(markup.text.contains(r#"template="ui/parts/icon.html""#), "{}", markup.text);
        assert!(markup.text.contains("<text>inside</text>"), "slot content is kept: {}", markup.text);
        assert!(app.world().get::<Children>(tops[0]).is_none_or(|k| k.is_empty()), "slot content is not scene nodes");
    }

    /// A scene node written as a component (`template="..."`) has the
    /// component's root built onto it. It must stay scene content: hidden, the
    /// saver dropped it and everything inside, so a card made from a
    /// component was missing from the saved scene and from the game. A
    /// `{prop}` in an icon's name is filled in like any other attribute.
    #[test]
    fn a_component_scene_node_stays_in_the_scene_with_its_props_filled() {
        let dir = std::env::temp_dir().join(format!("renzora_ui_component_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("ui")).unwrap();
        std::fs::write(
            dir.join("ui/card.html"),
            r#"<template><property name="glyph">star</property><property name="act">none</property><node padding="4px"><icon name="{glyph}" size="20" /><button on_press="{act}" /><slot /></node></template>"#,
        )
        .unwrap();
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin { file_path: dir.to_string_lossy().into_owned(), ..Default::default() },
        ))
        .add_plugins(crate::markup::parse::LoaderPlugin)
        .init_asset::<Image>()
        .init_asset::<Font>()
        .init_resource::<TemplateHandles>()
        .add_plugins(plugin);
        let canvas = app.world_mut().spawn(Node::default()).id();
        let tops = import_markup(
            app.world_mut(),
            canvas,
            None,
            r#"<node template="ui/card.html" glyph="crown" act="claim"><text>inside</text></node>"#,
        )
        .unwrap();
        let card = tops[0];
        assert_eq!(
            app.world().get::<Name>(card).unwrap().as_str(),
            "card",
            "a component is named for its file, not the markup in its slot"
        );
        app.world_mut().entity_mut(card).insert(Name::new("my card"));
        for _ in 0..200 {
            app.update();
            if app.world().get::<Children>(card).is_some_and(|k| !k.is_empty()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let _ = std::fs::remove_dir_all(&dir);
        let world = app.world_mut();
        assert!(world.get::<Children>(card).is_some_and(|k| !k.is_empty()), "the component was built");
        assert!(world.get::<renzora_scene_api::HideInHierarchy>(card).is_none(), "the host stays in the scene");
        assert_eq!(world.get::<Name>(card).unwrap().as_str(), "my card", "and keeps its own name");
        let mut icons = world.query::<&crate::icons::Icon>();
        let names: Vec<String> = icons.iter(world).map(|i| i.name.clone()).collect();
        assert_eq!(names, ["crown"], "the icon's name is the property's value");
        let mut presses = world.query::<&crate::markup::parse::OnUiPress>();
        let sent: Vec<String> = presses.iter(world).flat_map(|p| p.0.clone()).collect();
        assert_eq!(sent, ["claim"], "the button sends the property's event");
    }

    #[test]
    fn import_places_nodes_at_the_index_asked() {
        let mut app = app();
        let canvas = app.world_mut().spawn(Node::default()).id();
        let a = import_markup(app.world_mut(), canvas, None, "<node /><node />").unwrap();
        let b = import_markup(app.world_mut(), canvas, Some(1), r#"<text>mid</text>"#).unwrap();
        let kids = app.world().get::<Children>(canvas).unwrap().to_vec();
        assert_eq!(kids, vec![a[0], b[0], a[1]]);
    }

    #[test]
    fn markup_survives_a_scene_round_trip_through_reflection() {
        use bevy::reflect::serde::{TypedReflectDeserializer, TypedReflectSerializer};
        use serde::de::DeserializeSeed;
        let mut registry = bevy::reflect::TypeRegistry::default();
        registry.register::<UiMarkup>();
        registry.register::<UiAttr>();
        registry.register::<Vec<UiAttr>>();
        let mut m = UiMarkup::new("text");
        m.set("font_size", "18");
        m.text = "Play".into();
        let ron = ron::to_string(&TypedReflectSerializer::new(&m, &registry)).unwrap();
        let reg = registry.get(std::any::TypeId::of::<UiMarkup>()).unwrap();
        let mut de = ron::Deserializer::from_str(&ron).unwrap();
        let back = TypedReflectDeserializer::new(reg, &registry).deserialize(&mut de).unwrap();
        let back = <UiMarkup as FromReflect>::from_reflect(back.as_partial_reflect()).unwrap();
        assert_eq!(back, m);
        // A node saved before a field existed still loads.
        let mut de = ron::Deserializer::from_str(r#"(tag: "node")"#).unwrap();
        let old = TypedReflectDeserializer::new(reg, &registry).deserialize(&mut de).unwrap();
        let old = <UiMarkup as FromReflect>::from_reflect(old.as_partial_reflect()).unwrap();
        assert_eq!(old, UiMarkup::new("node"));
    }

    #[test]
    fn the_html_view_is_indented_and_reads_back_as_the_same_nodes() {
        let mut app = app();
        let canvas = app.world_mut().spawn(Node::default()).id();
        let tops = import_markup(
            app.world_mut(),
            canvas,
            None,
            r##"<node id="menu" padding="8px"><text font_size="20">Play</text><button on_press="quit" /></node>"##,
        )
        .unwrap();
        // A rename in the hierarchy survives as a `name`.
        let button = app.world().get::<Children>(tops[0]).unwrap()[1];
        app.world_mut().entity_mut(button).insert(Name::new("Quit Button"));
        let html = export_html(app.world(), canvas);
        assert_eq!(
            html,
            "<template>\n    <node id=\"menu\" padding=\"8px\">\n        <text font_size=\"20\">Play</text>\n        <button on_press=\"quit\" name=\"Quit Button\" />\n    </node>\n</template>\n"
        );

        let other = app.world_mut().spawn(Node::default()).id();
        import_markup(app.world_mut(), other, None, &html).unwrap();
        assert_eq!(export_html(app.world(), other), html);
    }

    #[test]
    fn replacing_keeps_other_children_and_the_place_in_the_list() {
        let mut app = app();
        let canvas = app.world_mut().spawn(Node::default()).id();
        let before = app.world_mut().spawn(Name::new("before")).id();
        app.world_mut().entity_mut(canvas).add_child(before);
        import_markup(app.world_mut(), canvas, None, "<node /><text>Old</text>").unwrap();
        let after = app.world_mut().spawn(Name::new("after")).id();
        app.world_mut().entity_mut(canvas).add_child(after);

        let made = replace_markup(app.world_mut(), canvas, "<template><text>New</text></template>").unwrap();
        let kids = app.world().get::<Children>(canvas).unwrap().to_vec();
        assert_eq!(kids, vec![before, made[0], after]);
        assert_eq!(app.world().get::<UiMarkup>(made[0]).unwrap().text, "New");

        // Markup that does not parse changes nothing.
        assert!(replace_markup(app.world_mut(), canvas, "<text>unclosed").is_err());
        assert_eq!(app.world().get::<Children>(canvas).unwrap().len(), 3);

        // An empty view empties the canvas of UI.
        replace_markup(app.world_mut(), canvas, "<template></template>").unwrap();
        assert_eq!(app.world().get::<Children>(canvas).unwrap().to_vec(), vec![before, after]);
    }

    /// An element's `shape` becomes its `Shape2d`, the shape is what the HTML
    /// view writes back after it is edited point by point, and only a change
    /// to the attribute itself remakes it.
    #[test]
    fn an_edited_outline_goes_out_in_the_html_view_and_comes_back() {
        use renzora_ui_api::shape::{Shape2d, Shape2dKind, ShapeOutlineOnly};
        let mut app = app();
        crate::game_ui::element_shape::register(&mut app);
        let canvas = app.world_mut().spawn(Node::default()).id();
        let button = import_markup(app.world_mut(), canvas, None, r#"<button shape="hexagon" />"#).unwrap()[0];
        app.update();
        let world = app.world();
        assert_eq!(world.get::<Shape2d>(button).unwrap().kind, Shape2dKind::Polygon);
        assert!(world.get::<ShapeOutlineOnly>(button).is_some());
        // Placed by its layout: the transform the shape brought is gone.
        assert!(world.get::<Transform>(button).is_none());

        // A point dragged in the view.
        app.world_mut().get_mut::<Shape2d>(button).unwrap().points[0] = Vec2::new(0.0, 40.0);
        // An unrelated edit to the markup leaves the dragged outline alone.
        app.world_mut().get_mut::<UiMarkup>(button).unwrap().set("padding", "4px");
        app.update();
        assert_eq!(app.world().get::<Shape2d>(button).unwrap().points[0], Vec2::new(0.0, 40.0));

        let html = export_html(app.world(), canvas);
        assert!(html.contains(r#"shape="polygon(50% 10%, "#), "{html}");
        let other = app.world_mut().spawn(Node::default()).id();
        let copy = import_markup(app.world_mut(), other, None, &html).unwrap()[0];
        app.update();
        assert_eq!(export_html(app.world(), other), html);
        assert_eq!(app.world().get::<Shape2d>(copy).unwrap().points[0], Vec2::new(0.0, 40.0));

        // Retyping the attribute does remake it.
        app.world_mut().get_mut::<UiMarkup>(copy).unwrap().set("shape", "star 5");
        app.update();
        assert_eq!(app.world().get::<Shape2d>(copy).unwrap().kind, Shape2dKind::Star);
    }
}
