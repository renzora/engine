//! Spawning a canvas, and the hierarchy walks the canvas healers share.
//!
//! This held the old widget kit's 29 builders (`spawn_widget` and a
//! `spawn_<kind>` per widget) until nothing called them: the palette and the
//! `.html` import build markup nodes now. What is left is the one definition of
//! a fresh canvas and the questions the healers ask of the tree.

use bevy::prelude::*;

use crate::game_ui::components::*;

/// Walk up the parent chain to find the enclosing `UiCanvas`.
///
/// The canvas-invariant healer (`game_ui::mod`) uses it to decide whether a
/// widget still has a canvas ancestor.
pub(crate) fn find_ancestor_canvas(world: &World, mut entity: Entity) -> Option<Entity> {
    loop {
        if world.get::<UiCanvas>(entity).is_some() {
            return Some(entity);
        }
        entity = world.get::<ChildOf>(entity)?.parent();
    }
}

/// Whether `entity` sits inside a world-panel's UI subtree.
///
/// A [`WorldUiRoot`](super::world_panel::WorldUiRoot) is routed to its panel's
/// camera by `UiTargetCamera`, not by a `UiCanvas` ancestor, so the widgets a
/// panel's markup builds have no canvas above them and would otherwise trip the
/// orphan healer into wrapping them in a stray `UiCanvas`. This lets the healer
/// recognise the panel root as a legitimate UI scope and leave the subtree be.
///
/// Without `render_3d` there are no world panels, so nothing can be inside one.
#[cfg(feature = "render_3d")]
pub(crate) fn is_within_world_ui_root(world: &World, mut entity: Entity) -> bool {
    loop {
        if world.get::<super::world_panel::WorldUiRoot>(entity).is_some() {
            return true;
        }
        match world.get::<ChildOf>(entity) {
            Some(co) => entity = co.parent(),
            None => return false,
        }
    }
}

#[cfg(not(feature = "render_3d"))]
pub(crate) fn is_within_world_ui_root(_world: &World, _entity: Entity) -> bool {
    false
}

/// Spawn a bare full-screen root `UiCanvas` (no parent): the wrapper the
/// invariant healer parents an orphaned widget under.
pub(crate) fn spawn_root_canvas(world: &mut World) -> Entity {
    // Geometry comes from `canvas_root_node`, not written out longhand here:
    // a longhand copy is what drifted when the canvas root stopped being a
    // plain full-target box.
    let canvas = UiCanvas::default();
    let node = canvas_root_node(&canvas);
    world.spawn((Name::new("UI Canvas"), canvas, node)).id()
}

/// Spawn a fresh screen [`UiCanvas`] whose template is `asset_path`, stored
/// directly in the canvas's [`HtmlTemplatePath`] field.
///
/// The scene hierarchy shows just the canvas and its template component, the
/// markup builds as the canvas's content, and the canvas is the binding host
/// (so `{{ }}` and scripts resolve against it). In the editor the template is
/// then imported into scene nodes.
pub fn spawn_ui_canvas_with_template(world: &mut World, asset_path: &std::path::Path) -> Entity {
    let load_path = if let Some(project) = world.get_resource::<renzora_project_api::CurrentProject>() {
        project.make_asset_relative(asset_path)
    } else {
        asset_path.to_string_lossy().replace('\\', "/")
    };
    let base = asset_path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "UI Canvas".to_string());
    let canvas = UiCanvas::default();
    let node = canvas_root_node(&canvas);
    let entity = world
        .spawn((canvas, HtmlTemplatePath(load_path), node))
        .id();
    // Named after the template it mounts, then run through the engine's
    // one-id-per-entity rule: dropping the same `.html` twice is a reasonable
    // thing to do, and two rows called `main_menu` are two rows you cannot tell
    // apart.
    let id = renzora_scene_api::unique_entity_name(world, &base, entity);
    world.entity_mut(entity).insert(Name::new(id));
    entity
}

/// Whether `entity` is laid out by a flex parent rather than placed freely.
///
/// Used by the canvas editor's drag handlers to skip writes that would convert
/// a flex-flow child to absolute positioning. Without this guard, dragging or
/// resizing a node nested inside a flex container silently force-converts it
/// to `position_type: Absolute` with canvas-relative coordinates, undoing the
/// auto-layout entirely.
pub fn is_flex_child(world: &World, entity: Entity) -> bool {
    let Some(parent) = world.get::<ChildOf>(entity).map(|c| c.parent()) else {
        return false;
    };
    // Direct child of canvas → free placement, not flex flow.
    if world.get::<UiCanvas>(parent).is_some() {
        return false;
    }
    // Only widget parents with explicit Flex display count as auto-layout.
    if world.get::<UiWidget>(parent).is_none() {
        return false;
    }
    world
        .get::<Node>(parent)
        .map(|n| matches!(n.display, Display::Flex))
        .unwrap_or(false)
}
