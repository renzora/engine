//! The keyboard grab in the 2D view: `G` (the Modal Grab binding) picks up
//! the selection and it follows the cursor with no button held, as `G` does
//! in 3D.
//!
//! The 3D modal transform is built round the 3D camera (it locks the cursor
//! and projects onto planes through the pivot), so it does not run in the 2D
//! view, and `G` there did nothing. This starts the 2D picker's own Move
//! drag in its keyboard mode instead (`Drag2dState::modal`), so the grab
//! gets everything a mouse drag has: grid snap, smart snap, `X` / `Y` axis
//! locks (the diamond's axes on an isometric grid) and one undo step. A left
//! click places it; `Esc` or a right click puts it back.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use renzora_editor_framework::EditorSelection;
use renzora_project_api::InputFocusState;
use renzora_shell_api::keybindings::{EditorAction, KeyBindings};
use renzora_viewport_api::{ViewportSettings, ViewportState};

use crate::picker_2d::{cursor_to_world, Drag2dState, DragMode};

#[allow(clippy::too_many_arguments)]
pub fn start_modal_grab_2d(
    keyboard: Res<ButtonInput<KeyCode>>,
    keybindings: Res<KeyBindings>,
    mouse: Res<ButtonInput<MouseButton>>,
    selection: Res<EditorSelection>,
    viewport: Option<Res<ViewportState>>,
    settings: Option<Res<ViewportSettings>>,
    input_focus: Res<InputFocusState>,
    mut drag: ResMut<Drag2dState>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cameras_2d: Query<(&Camera, &GlobalTransform), With<renzora_scene_api::EditorCamera2d>>,
    transforms: Query<&Transform>,
) {
    if !keybindings.just_pressed(EditorAction::ModalGrab, &keyboard)
        || keybindings.rebinding.is_some()
        || input_focus.ui_wants_keyboard
        || mouse.pressed(MouseButton::Left)
        || mouse.pressed(MouseButton::Right)
        || drag.mode != DragMode::None
    {
        return;
    }
    // Only over entities: the tilemap's paint mode and the other view modes
    // own their keys.
    if !matches!(
        settings.as_deref().map(|s| s.viewport_mode),
        None | Some(renzora_viewport_api::ViewportMode::Scene)
    ) {
        return;
    }
    let Some(viewport) = viewport.filter(|v| v.hovered) else { return };
    let selected = selection.get_all();
    let Some(primary) = selection.get() else { return };
    let Some(cursor) = windows.single().ok().and_then(|w| w.cursor_position()) else { return };
    let Ok((camera, cam_gt)) = cameras_2d.single() else { return };
    let Some(cursor_world) = cursor_to_world(cursor, &viewport, camera, cam_gt) else { return };

    drag.move_set = selected
        .into_iter()
        .filter_map(|e| Some((e, transforms.get(e).ok()?.translation.truncate() - cursor_world)))
        .collect();
    if drag.move_set.is_empty() {
        return;
    }
    drag.entity = Some(primary);
    drag.mode = DragMode::Move { grab_world: cursor_world };
    drag.modal = true;
}
