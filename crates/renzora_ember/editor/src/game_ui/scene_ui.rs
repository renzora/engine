//! Editing UI nodes that are scene entities (`UiMarkup`), as opposed to the
//! nodes a `.html` template builds.
//!
//! A template node is edited by patching its file; a scene node is edited by
//! changing its markup, which rebuilds it, and every change goes on the undo
//! stack like any other entity edit. The canvas gestures keep moving the live
//! `Node` while the mouse is down, because rebuilding from markup every frame
//! of a drag is wasted work, and write the result into the markup once on
//! release ([`commit_layout`]).

use bevy::prelude::*;
use bevy::ui::UiTransform;
use renzora_editor_api::EditorSelection;
use renzora_ember::game_ui::components::UiMarkup;
use renzora_ember::markup::report::console_warn;

/// Whether `entity` is a scene UI node.
pub(crate) fn is_scene_node(world: &World, entity: Entity) -> bool {
    world.get::<UiMarkup>(entity).is_some()
}

/// Whether a new element placed under `entity` belongs in the scene rather
/// than in a template file: a scene node, or a canvas that shows no template.
///
/// The canvas half matters for a drop. A drop whose parent was the canvas
/// itself (an empty canvas, or the gap between top-level elements) was not a
/// scene node, so it went to the template writer, which had no file to write
/// and did nothing.
pub(crate) fn holds_scene_ui(world: &World, entity: Entity) -> bool {
    is_scene_node(world, entity)
        || (world.get::<renzora_ember::game_ui::UiCanvas>(entity).is_some()
            && world.get::<renzora_ember::game_ui::HtmlTemplatePath>(entity).is_none())
}

/// Tags that hold content rather than other elements, so an insert with one
/// selected goes beside it rather than into it.
fn is_leaf(markup: &UiMarkup) -> bool {
    matches!(markup.tag.as_str(), "text" | "image" | "icon" | "input")
}

/// Where a palette insert lands in the scene: `(parent, index)`. Into the
/// selected scene node, beside it if it is a leaf, or at the end of the canvas.
pub(crate) fn insertion_point(world: &World, selected: Option<Entity>, canvas: Option<Entity>) -> Option<(Entity, Option<usize>)> {
    if let Some(sel) = selected {
        if let Some(markup) = world.get::<UiMarkup>(sel) {
            if !is_leaf(markup) {
                return Some((sel, None));
            }
            let parent = world.get::<ChildOf>(sel)?.parent();
            let at = world.get::<Children>(parent).and_then(|k| k.iter().position(|c| c == sel)).map(|i| i + 1);
            return Some((parent, at));
        }
    }
    canvas.map(|c| (c, None))
}

/// Insert `html` as scene nodes under `parent` at `index`, select them, and
/// put the insert on the undo stack.
pub(crate) fn insert(world: &mut World, parent: Entity, index: Option<usize>, html: &str) {
    match renzora_ember::markup::scene_node::import_markup(world, parent, index, html) {
        Ok(made) => {
            renzora_undo::record_spawned(world, &made, "Add UI Element");
            if let Some(sel) = world.get_resource::<EditorSelection>() {
                sel.set_multiple(made);
            }
        }
        Err(err) => warn!("ui palette: could not add the element: {err}"),
    }
}

/// Turn the template a canvas shows into scene nodes under it, and stop the
/// canvas loading the file. One undo step: undo takes the nodes away and puts
/// the template back.
///
/// The `.html` is left as it is on disk. After this the scene is the record of
/// this UI and the file is no longer read for it.
pub(crate) fn convert_template_to_entities(world: &mut World, canvas: Entity) {
    use renzora_ember::game_ui::HtmlTemplatePath;
    let before_path = world.get::<HtmlTemplatePath>(canvas).cloned();
    let made = match convert(world, canvas) {
        Ok(Some(made)) if made.is_empty() => return,
        Ok(Some(made)) => made,
        Ok(None) => {
            console_warn("The template has not loaded yet, so it cannot become scene entities; try again in a moment.");
            return;
        }
        Err(err) => {
            console_warn(format!("Convert to Entities: {err}"));
            return;
        }
    };
    let mut cmds: Vec<Box<dyn renzora_undo::UndoCommand>> = Vec::new();
    cmds.push(Box::new(renzora_undo::ComponentChangeCmd {
        entity: canvas,
        before: before_path,
        after: None,
        label: "Convert to Entities".into(),
        after_restore: Some(remove_template_build),
    }));
    if let Some(spawned) = renzora_undo::spawned_cmd(world, &made, "Convert to Entities") {
        cmds.push(Box::new(spawned));
    }
    let ctx = renzora_undo::active_context(world);
    renzora_undo::record(world, ctx.clone(), Box::new(renzora_undo::CompoundCmd { label: "Convert to Entities".into(), cmds }));
    renzora_undo::seal(world, &ctx);
    if let Some(sel) = world.get_resource::<EditorSelection>() {
        sel.set_multiple(made);
    }
}

/// A template's text: read from the project when the file is there, so a
/// conversion does not wait on the asset server, else from the loaded asset
/// (an engine template beside the executable). `Ok(None)` while it is
/// loading, an error when it cannot be found at all.
fn template_html(world: &World, path: &str) -> Result<Option<String>, String> {
    if let Some(project) = world.get_resource::<renzora_project_api::CurrentProject>() {
        if let Ok(html) = std::fs::read_to_string(project.path.join(path)) {
            return Ok(Some(html));
        }
    }
    let server = world.resource::<AssetServer>();
    let handle: Handle<renzora_ember::markup::parse::HtmlTemplate> = server.load(path.to_string());
    if let Some(t) = world.resource::<Assets<renzora_ember::markup::parse::HtmlTemplate>>().get(&handle) {
        return Ok(Some(String::from_utf8_lossy(&t.source).to_string()));
    }
    if server.load_state(&handle).is_failed() {
        return Err(format!("`{path}` could not be found"));
    }
    Ok(None)
}

/// Replace a canvas's template with the same UI as scene nodes. Records
/// nothing; the callers decide what goes on the undo stack.
///
/// `Ok(None)` while the template is still loading. An error, with the canvas
/// left exactly as it was, when the template does not parse or uses something
/// a scene node cannot be yet: a template that works is better kept than
/// converted into one that quietly does less.
fn convert(world: &mut World, canvas: Entity) -> Result<Option<Vec<Entity>>, String> {
    use renzora_ember::game_ui::HtmlTemplatePath;
    use renzora_ember::markup::scene_node;
    let Some(path) = world.get::<HtmlTemplatePath>(canvas).map(|p| p.0.clone()).filter(|p| !p.is_empty()) else {
        return Ok(Some(Vec::new()));
    };
    let Some(html) = template_html(world, &path)? else {
        return Ok(None);
    };
    match scene_node::unsupported_in_scene(&html, world.resource::<AssetServer>()) {
        Err(err) => return Err(format!("`{path}` does not parse: {err}")),
        Ok(Some(tag)) => return Err(format!("`{path}` uses <{tag}>, which scene UI does not support yet; it stays a template")),
        Ok(None) => {}
    }
    // The path goes first, so the template's hidden build is cleared before the
    // nodes that replace it arrive.
    world.entity_mut(canvas).remove::<HtmlTemplatePath>();
    remove_template_build(world, canvas);
    // A `./` component path in the template counts from the template's folder.
    let dir = path.rsplit_once('/').map(|(dir, _)| dir.to_string());
    scene_node::import_markup_from(world, canvas, None, &html, dir.as_deref()).map(Some).map_err(|err| {
        world.entity_mut(canvas).insert(HtmlTemplatePath(path.clone()));
        format!("`{path}` does not import: {err}")
    })
}

/// Canvases that arrived with their template and still wait for it to load.
#[derive(Resource, Default)]
pub(crate) struct PendingConversions(pub(crate) Vec<Entity>);

/// Convert the template of every canvas a scene brings in, so a project from
/// before UI was scene entities opens as scene entities.
///
/// "Brings in" is a canvas whose `UiCanvas` and template path were added on
/// the same frame: a scene load, a paste, a duplicate. Picking a template in
/// the inspector adds the path to a canvas that already exists, so it links
/// the file as it always has, and Convert to Entities is still there for it.
/// That distinction is what keeps undo sound: a pick is a field change that
/// redo replays, and a field change that also imported would import again on
/// every redo.
///
/// Not an undo step: it is how the scene is read, not an edit, and undoing it
/// would only bring the template back to be converted again. The scene file
/// is untouched until it is saved, so a scene never saved keeps its template
/// and converts each time it opens. A world-space canvas keeps its template:
/// scene UI on a 3D panel is not built yet.
///
/// [`queue_arrived_canvases`] spots them; this does the work, which needs the
/// whole world.
pub(crate) fn convert_loaded_templates(world: &mut World) {
    let pending = std::mem::take(&mut world.resource_mut::<PendingConversions>().0);
    let mut waiting = Vec::new();
    for canvas in pending {
        if world.get_entity(canvas).is_err() {
            continue;
        }
        match convert(world, canvas) {
            Ok(Some(made)) if !made.is_empty() => {
                let name = world.get::<Name>(canvas).map(|n| n.as_str().to_string()).unwrap_or_default();
                info!("ui: `{name}` now holds its UI as scene entities; save the scene to keep them");
            }
            Ok(Some(_)) => {}
            Ok(None) => waiting.push(canvas),
            Err(err) => {
                let name = world.get::<Name>(canvas).map(|n| n.as_str().to_string()).unwrap_or_default();
                console_warn(format!("The UI on `{name}` stays a template and was not made scene entities: {err}"));
            }
        }
    }
    world.resource_mut::<PendingConversions>().0 = waiting;
}

/// Queue each screen canvas that arrived with a template for
/// [`convert_loaded_templates`]. An ordinary system, so its `Added` filter
/// sees everything since it last ran, whichever system did the adding.
pub(crate) fn queue_arrived_canvases(
    arrived: Query<
        (Entity, &renzora_ember::game_ui::UiCanvas),
        (Added<renzora_ember::game_ui::UiCanvas>, Added<renzora_ember::game_ui::HtmlTemplatePath>),
    >,
    mut pending: ResMut<PendingConversions>,
) {
    pending.0.extend(arrived.iter().filter(|(_, c)| !c.is_world()).map(|(e, _)| e));
}

/// Despawn a canvas's built template: its `Node` children that are not scene
/// nodes. Re-inserting the path on undo builds it again.
fn remove_template_build(world: &mut World, canvas: Entity) {
    let kids: Vec<Entity> = world.get::<Children>(canvas).map(|k| k.to_vec()).unwrap_or_default();
    for k in kids {
        if world.get::<Node>(k).is_some() && world.get::<UiMarkup>(k).is_none() {
            world.entity_mut(k).despawn();
        }
    }
}

/// `entity`'s place among its parent's children, as a snapshot for undo.
type Place = (Entity, Option<Entity>, usize);

fn place_of(world: &World, entity: Entity) -> Place {
    let parent = world.get::<ChildOf>(entity).map(|c| c.parent());
    let index = parent
        .and_then(|p| world.get::<Children>(p))
        .and_then(|k| k.iter().position(|c| c == entity))
        .unwrap_or(0);
    (entity, parent, index)
}

fn put_at(world: &mut World, place: &Place) {
    let (entity, Some(parent), index) = *place else { return };
    if world.get_entity(entity).is_err() || world.get_entity(parent).is_err() {
        return;
    }
    let mut kids: Vec<Entity> = world.get::<Children>(parent).map(|k| k.to_vec()).unwrap_or_default();
    kids.retain(|k| *k != entity);
    let at = index.min(kids.len());
    kids.insert(at, entity);
    // Not `insert_children`: moving an existing child to the end of the list
    // panics in Bevy's ordered relationship `place`.
    world.entity_mut(parent).replace_children(&kids);
}

/// Move a scene node to `parent`, before `before` (or last), with undo. What a
/// flow drag on the canvas commits on release.
pub(crate) fn move_node(world: &mut World, entity: Entity, parent: Entity, before: Option<Entity>) {
    if entity == parent || before == Some(entity) {
        return;
    }
    let old = place_of(world, entity);
    let mut kids: Vec<Entity> = world.get::<Children>(parent).map(|k| k.to_vec()).unwrap_or_default();
    kids.retain(|k| *k != entity);
    let index = before.and_then(|b| kids.iter().position(|k| *k == b)).unwrap_or(kids.len());
    let new = (entity, Some(parent), index);
    put_at(world, &new);
    if old == place_of(world, entity) {
        return;
    }
    let ctx = renzora_undo::active_context(world);
    renzora_undo::record(
        world,
        ctx.clone(),
        Box::new(renzora_undo::SnapshotCmd { label: "Move UI Element".into(), before: old, after: new, restore: put_at, merge_key: None }),
    );
    renzora_undo::seal(world, &ctx);
}

/// What a canvas gesture changed, so only those attributes are written.
#[derive(Clone, Copy)]
pub(crate) enum Gesture {
    /// Placed freely: position, size, and absolute positioning.
    Move,
    /// Resized: size, plus position when the node is placed freely.
    Resize,
    Rotate,
}

/// A length as markup writes it: `12px`, `25%`, `auto`.
fn val_attr(v: Val) -> Option<String> {
    let num = |n: f32| {
        let s = format!("{:.2}", n);
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    };
    Some(match v {
        Val::Px(n) => format!("{}px", num(n)),
        Val::Percent(n) => format!("{}%", num(n)),
        Val::Vw(n) => format!("{}vw", num(n)),
        Val::Vh(n) => format!("{}vh", num(n)),
        Val::Auto => "auto".into(),
        _ => return None,
    })
}

/// Write what a finished canvas gesture did to `entity`'s live layout into its
/// markup, with undo. The rebuild that follows produces the same layout the
/// gesture left, so nothing visibly changes; what changes is that the edit is
/// now part of the scene and survives a save.
pub(crate) fn commit_layout(world: &mut World, entity: Entity, gesture: Gesture) {
    let Some(before) = world.get::<UiMarkup>(entity).cloned() else { return };
    let mut markup = before.clone();
    match gesture {
        Gesture::Move | Gesture::Resize => {
            let Some(node) = world.get::<Node>(entity).cloned() else { return };
            let free = node.position_type == PositionType::Absolute;
            for (key, v) in [("width", node.width), ("height", node.height)] {
                if let Some(s) = val_attr(v) {
                    markup.set(key, s);
                }
            }
            if free {
                for (key, v) in [("left", node.left), ("top", node.top)] {
                    if let Some(s) = val_attr(v) {
                        markup.set(key, s);
                    }
                }
                markup.set("position", "absolute");
            }
        }
        Gesture::Rotate => {
            let deg = world.get::<UiTransform>(entity).map(|t| t.rotation.as_degrees()).unwrap_or(0.0);
            let s = format!("{:.1}", deg);
            markup.set("rotate", format!("{}deg", s.trim_end_matches('0').trim_end_matches('.')));
        }
    }
    if markup == before {
        return;
    }
    world.entity_mut(entity).insert(markup);
    renzora_undo::record_component_change(world, entity, Some(before), "Edit UI Element", None);
}

/// The outline as it was when the editing of its points began, which the
/// point editing bar's ✕ puts back.
#[derive(Resource, Default)]
pub(crate) struct PointsBeforeEditing(Option<(Entity, renzora_ui_api::shape::Shape2d)>);

/// Note the outline as the editing of its points begins.
pub(crate) fn note_points_before_editing(
    trigger: On<Add<renzora_ui_api::shape::ShapePointsEditing>>,
    shapes: Query<&renzora_ui_api::shape::Shape2d>,
    mut start: ResMut<PointsBeforeEditing>,
) {
    start.0 = shapes.get(trigger.entity).ok().map(|s| (trigger.entity, s.clone()));
}

/// Put an outline back as it was when the editing of its points began, as one
/// undo step. The steps of the editing itself stay on the stack beneath it.
pub(crate) fn restore_points_before_editing(world: &mut World, entity: Entity) {
    let start = world.get_resource_mut::<PointsBeforeEditing>().and_then(|mut s| s.0.take());
    let Some((_, shape)) = start.filter(|(e, _)| *e == entity) else { return };
    let before = world.get::<renzora_ui_api::shape::Shape2d>(entity).cloned();
    if before.as_ref().is_none_or(|b| *b == shape) {
        return;
    }
    world.entity_mut(entity).insert(shape);
    renzora_undo::record_component_change(world, entity, before, "Cancel point edits", None);
}

/// When the editing of a scene node's outline points ends (see
/// `ShapePointsEditing`), fit its box to the outline.
pub(crate) fn fit_after_point_editing(
    trigger: On<Remove<renzora_ui_api::shape::ShapePointsEditing>>,
    mut commands: Commands,
) {
    let entity = trigger.entity;
    commands.queue(move |w: &mut World| fit_box_to_outline(w, entity));
}

/// Fit a scene node's box to its outline after its points were dragged, so a
/// point dragged outside the box is inside it again (see
/// `element_shape::fit_box_to_outline` for why that matters). The outline
/// stays where it was drawn; the box moves and resizes round it, and both
/// changes are one undo step.
///
/// Only a box placed by coordinates (`position: absolute` with `left` and
/// `top` in pixels, unturned and unscaled) is fitted. One laid out by its
/// parent cannot be moved by a fit, and resizing it alone would shift the
/// outline off where it was drawn.
fn fit_box_to_outline(world: &mut World, entity: Entity) {
    use renzora_ember::game_ui::element_shape;
    let (Some(shape), Some(before), Some(node), Some(computed)) = (
        world.get::<renzora_ui_api::shape::Shape2d>(entity).cloned(),
        world.get::<UiMarkup>(entity).cloned(),
        world.get::<Node>(entity).cloned(),
        world.get::<bevy::ui::ComputedNode>(entity),
    ) else {
        return;
    };
    let logical = computed.size() * computed.inverse_scale_factor();
    let (PositionType::Absolute, Val::Px(left), Val::Px(top)) = (node.position_type, node.left, node.top) else {
        return;
    };
    if world.get::<UiTransform>(entity).is_some_and(|t| t.rotation != Rot2::IDENTITY || t.scale != Vec2::ONE) {
        return;
    }
    let Some(fit) = element_shape::fit_box_to_outline(&shape, logical) else { return };
    let left = Val::Px(left + fit.shift.x + (logical.x - fit.size.x) * 0.5);
    let top = Val::Px(top + fit.shift.y + (logical.y - fit.size.y) * 0.5);
    // A size given as a share of the parent stays one, grown or shrunk by
    // the same amount as the box.
    let length = |old: Val, new: f32, was: f32| match old {
        Val::Percent(p) if was > 0.0 => Val::Percent(p * new / was),
        _ => Val::Px(new),
    };
    let width = length(node.width, fit.size.x, logical.x);
    let height = length(node.height, fit.size.y, logical.y);

    let mut markup = before.clone();
    for (key, v) in [("left", left), ("top", top), ("width", width), ("height", height)] {
        if let Some(s) = val_attr(v) {
            markup.set(key, s);
        }
    }
    if let Some(mut n) = world.get_mut::<Node>(entity) {
        n.left = left;
        n.top = top;
        n.width = width;
        n.height = height;
    }
    world.entity_mut(entity).insert((fit.shape.clone(), markup.clone()));

    let label = "Fit UI element to shape";
    let cmds: Vec<Box<dyn renzora_undo::UndoCommand>> = vec![
        Box::new(renzora_undo::ComponentChangeCmd {
            entity,
            before: Some(shape),
            after: Some(fit.shape),
            label: label.into(),
            after_restore: None,
        }),
        Box::new(renzora_undo::ComponentChangeCmd {
            entity,
            before: Some(before),
            after: Some(markup),
            label: label.into(),
            after_restore: None,
        }),
    ];
    let ctx = renzora_undo::active_context(world);
    renzora_undo::record(world, ctx.clone(), Box::new(renzora_undo::CompoundCmd { label: label.into(), cmds }));
    renzora_undo::seal(world, &ctx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_are_written_the_way_markup_reads_them() {
        assert_eq!(val_attr(Val::Px(12.0)).as_deref(), Some("12px"));
        assert_eq!(val_attr(Val::Percent(33.333)).as_deref(), Some("33.33%"));
        assert_eq!(val_attr(Val::Percent(50.0)).as_deref(), Some("50%"));
        assert_eq!(val_attr(Val::Auto).as_deref(), Some("auto"));
    }

    #[test]
    fn a_selected_leaf_takes_an_insert_beside_it() {
        let mut world = World::new();
        let canvas = world.spawn_empty().id();
        let a = world.spawn((UiMarkup::new("text"), ChildOf(canvas))).id();
        let _b = world.spawn((UiMarkup::new("node"), ChildOf(canvas))).id();
        assert_eq!(insertion_point(&world, Some(a), Some(canvas)), Some((canvas, Some(1))));
        assert_eq!(insertion_point(&world, Some(_b), Some(canvas)), Some((_b, None)));
        assert_eq!(insertion_point(&world, None, Some(canvas)), Some((canvas, None)));
    }

    #[test]
    fn put_at_reorders_and_reparents() {
        let mut world = World::new();
        let p = world.spawn_empty().id();
        let q = world.spawn_empty().id();
        let a = world.spawn(ChildOf(p)).id();
        let b = world.spawn(ChildOf(p)).id();
        put_at(&mut world, &(a, Some(p), 1));
        assert_eq!(world.get::<Children>(p).unwrap().to_vec(), vec![b, a]);
        put_at(&mut world, &(a, Some(q), 5));
        assert_eq!(world.get::<ChildOf>(a).unwrap().parent(), q);
        assert_eq!(world.get::<Children>(p).unwrap().to_vec(), vec![b]);
    }
}
