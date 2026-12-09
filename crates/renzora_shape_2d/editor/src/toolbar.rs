//! The shape tools on the viewport toolbar.
//!
//! Everything a shape's points can do was already in the 2D view, but behind a
//! modifier key, a double-click or a dot a few pixels wide, so the only way to
//! find it was to be told. These buttons put it where an artist looks for it:
//!
//! - the four point tools ([`ShapeTool`]): Edit, Add Point, Curve and Delete
//!   Point;
//! - for a rectangle, ellipse or regular polygon, Edit Points, which turns it
//!   into points so the tools have something to work on.
//!
//! They show only while one shape is selected in the 2D view, so the strip
//! stays short the rest of the time.
//!
//! A UI element's outline shows its points only while they are being edited
//! (`ShapePointsEditing`), so on one of those any of these buttons starts the
//! editing, and none reads as active until it has.

use bevy::prelude::*;

use renzora_editor_api::{AppEditorExt, EditorSelection, ToolEntry, ToolSection};
use renzora_project_api::PlayModeState;
use renzora_shape_2d::{Shape2d, Shape2dKind, ShapeOutlineOnly, ShapePointsEditing};
use renzora_viewport_api::{ViewportSettings, ViewportView};

use crate::edit::ShapeTool;

/// The section these buttons share, so they sit together on the strip.
const SECTION: ToolSection = ToolSection::Custom("shape_2d");

/// The one selected shape, while the 2D view is editing (not playing, and no
/// collider is being edited over it).
fn selected_shape(world: &World) -> Option<(Entity, &Shape2d)> {
    let view_2d = world.get_resource::<ViewportSettings>().is_some_and(|s| s.viewport_view == ViewportView::Two);
    let playing = world.get_resource::<PlayModeState>().is_some_and(|p| p.is_in_play_mode());
    let collider = world.get_resource::<renzora_physics::ColliderEditMode>().is_some_and(|c| c.active);
    if !view_2d || playing || collider {
        return None;
    }
    let selection = world.get_resource::<EditorSelection>()?;
    if selection.get_all().len() != 1 {
        return None;
    }
    let entity = selection.get()?;
    Some((entity, world.get::<Shape2d>(entity)?))
}

fn has_points(world: &World) -> bool {
    selected_shape(world).is_some_and(|(_, s)| s.kind == Shape2dKind::Polygon)
}

/// Whether the selected shape's points are out to be worked on. A shape of
/// its own always has them out; an outline (a UI element's) only while they
/// are being edited (`ShapePointsEditing`), so until then no point tool reads
/// as active beside the Select tool.
fn points_out(world: &World) -> bool {
    selected_shape(world).is_some_and(|(e, _)| {
        world.get::<ShapeOutlineOnly>(e).is_none() || world.get::<ShapePointsEditing>(e).is_some()
    })
}

/// Picking a point tool, or Edit Points, on a selected outline starts the
/// editing of its points: the tool is a request to work on them.
fn start_editing_outline(world: &mut World) {
    let outline = selected_shape(world).map(|(e, _)| e).filter(|e| world.get::<ShapeOutlineOnly>(*e).is_some());
    if let Some(entity) = outline {
        world.entity_mut(entity).insert(ShapePointsEditing);
    }
}

fn tool(id: &'static str, icon: &'static str, tooltip: &'static str, order: i32, which: ShapeTool) -> ToolEntry {
    ToolEntry::new(id, icon, tooltip, SECTION)
        .order(order)
        .visible_if(has_points)
        .active_if(move |w| points_out(w) && w.get_resource::<ShapeTool>().is_some_and(|t| *t == which))
        .on_activate(move |w| {
            w.insert_resource(which);
            start_editing_outline(w);
        })
}

pub(crate) fn register(app: &mut App) {
    app.register_tool(tool(
        "shape_2d.edit",
        "navigation-arrow",
        "Edit points: drag points and handles, drag a halfway dot to add a point",
        0,
        ShapeTool::Edit,
    ));
    app.register_tool(tool(
        "shape_2d.add",
        "pen-nib",
        "Add point: click anywhere on the outline",
        1,
        ShapeTool::Add,
    ));
    app.register_tool(tool(
        "shape_2d.curve",
        "bezier-curve",
        "Curve: click a point to curve or sharpen it, drag a point to pull handles, drag a handle to bend one side",
        2,
        ShapeTool::Curve,
    ));
    app.register_tool(tool(
        "shape_2d.delete",
        "minus-circle",
        "Delete point: click a point to remove it",
        3,
        ShapeTool::Delete,
    ));

    // The picked point's type is not here, though it was tried: four more
    // buttons that came and went with the point pushed the strip onto a second
    // row at an ordinary window width, so the whole view jumped 30 pixels
    // every time a point was picked or let go. The card's Point Type row and
    // the Curve tool cover it without moving anything.

    // An action, so it never reads as active.
    app.register_tool(
        ToolEntry::new("shape_2d.edit_points", "polygon", "Edit points: turn this shape into points you can move and curve", SECTION)
            .order(0)
            .visible_if(|w| selected_shape(w).is_some_and(|(_, s)| s.kind != Shape2dKind::Polygon))
            .active_if(|_| false)
            .on_activate(|w| {
                let Some((entity, shape)) = selected_shape(w) else { return };
                let before = Some(shape.clone());
                if let Some(mut s) = w.get_mut::<Shape2d>(entity) {
                    *s = s.to_polygon();
                }
                w.insert_resource(ShapeTool::Edit);
                renzora_undo::record_component_change(w, entity, before, "Edit shape points", None);
                start_editing_outline(w);
            }),
    );
}
