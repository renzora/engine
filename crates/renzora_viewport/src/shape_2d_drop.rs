//! Dropping a 2D shape from the Shape Library's 2D tab onto the viewport.
//!
//! In the 2D view the shape lands under the cursor, on the snap grid when
//! snapping is on, exactly as a dropped image does. In the 3D view there is no
//! 2D point under the cursor to use, so it lands at the 2D origin, as a click
//! on the tile would put it; selecting it brings the 2D view up.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use renzora_editor_api::{EditorCommands, Shape2dDrag};
use renzora_viewport_api::{ViewportSettings, ViewportView};

use crate::ViewportState;

/// Runs while a 2D shape is being dragged.
pub fn shape_2d_drag_live(drag: Option<Res<Shape2dDrag>>) -> bool {
    drag.is_some_and(|d| d.dragging.is_some())
}

/// On release, place the dragged 2D shape if the cursor is over the viewport,
/// and end the drag either way.
pub fn native_shape_2d_drop(
    mouse: Res<ButtonInput<MouseButton>>,
    mut drag: ResMut<Shape2dDrag>,
    viewport: Res<ViewportState>,
    settings: Option<Res<ViewportSettings>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cmds: Option<Res<EditorCommands>>,
) {
    if !mouse.just_released(MouseButton::Left) {
        return;
    }
    let Some(id) = drag.dragging.take() else { return };
    let Some(cursor) = windows.single().ok().and_then(|w| w.cursor_position()) else { return };
    let rect = Rect::from_corners(viewport.screen_position, viewport.screen_position + viewport.screen_size);
    if !rect.contains(cursor) {
        return;
    }
    let in_2d = settings.as_ref().is_some_and(|s| s.viewport_view == ViewportView::Two);
    let Some(cmds) = cmds else { return };
    cmds.push(move |world: &mut World| {
        let point = if in_2d {
            crate::sprite_drop::cursor_to_world_2d(world, cursor, rect)
                .map(|p| crate::sprite_drop::drop_position(p, world.get_resource::<ViewportSettings>()))
                .unwrap_or(Vec2::ZERO)
        } else {
            Vec2::ZERO
        };
        if let Some(e) = renzora_editor_api::place_shape_2d(world, id, point) {
            renzora_undo::record_spawned(world, &[e], "Add 2D Shape");
        }
    });
}
