//! What the 2D view's Zoom menu and the F key frame, worked out here because
//! this crate can see the selection and the project; the 2D camera controller
//! (`renzora_engine`) carries out the [`Zoom2dRequest`] they send.

use bevy::prelude::*;

use renzora_editor_framework::EditorSelection;
use renzora_project_api::{CurrentProject, InputFocusState};
use renzora_shell_api::keybindings::{EditorAction, KeyBindings};
use renzora_viewport_api::{ViewportSettings, ViewportView, Zoom2dAction, Zoom2dRequest};

pub(crate) fn register(app: &mut App) {
    app.init_resource::<Zoom2dRequest>().add_systems(
        Update,
        frame_selection_key_2d
            .run_if(in_state(renzora_editor_framework::SplashState::Editor))
            .run_if(crate::shortcut_may_fire),
    );
}

/// The world rectangle around everything selected: each sprite's drawn box,
/// or a small box around anything without one (a light, an empty group).
pub(crate) fn selection_rect(world: &mut World) -> Option<Rect> {
    let selected = world.get_resource::<EditorSelection>()?.get_all();
    let images = world.get_resource::<Assets<Image>>()?;
    let mut rect: Option<Rect> = None;
    for entity in selected {
        let Some(gt) = world.get::<GlobalTransform>(entity) else { continue };
        let center = gt.translation().truncate();
        let half = world
            .get::<Sprite>(entity)
            .and_then(|s| renzora_viewport_api::sprite_pick::sprite_size(s, images))
            .map_or(Vec2::splat(8.0), |size| size * gt.scale().truncate().abs() * 0.5);
        let r = Rect::from_center_half_size(center, half);
        rect = Some(rect.map_or(r, |acc| acc.union(r)));
    }
    rect
}

/// The game area: what a Camera 2D at the origin shows, from (0, 0) to
/// (width, -height), the amber boundary in the view.
pub(crate) fn game_area_rect(world: &World) -> Option<Rect> {
    let project = world.get_resource::<CurrentProject>()?;
    let w = project.config.viewport.width.max(1) as f32;
    let h = project.config.viewport.height.max(1) as f32;
    Some(Rect::new(0.0, -h, w, 0.0))
}

/// F frames the selection in the 2D view, as it does in 3D. Same binding, same
/// guards: not while typing, rebinding a key, playing, or right-drag looking.
fn frame_selection_key_2d(
    keyboard: Res<ButtonInput<KeyCode>>,
    keybindings: Res<KeyBindings>,
    input_focus: Res<InputFocusState>,
    mouse: Res<ButtonInput<MouseButton>>,
    settings: Option<Res<ViewportSettings>>,
    play: Option<Res<renzora_project_api::PlayModeState>>,
    mut commands: Commands,
) {
    if settings.is_none_or(|s| s.viewport_view != ViewportView::Two)
        || play.is_some_and(|p| p.is_in_play_mode())
        || keybindings.rebinding.is_some()
        || input_focus.ui_wants_keyboard
        || mouse.pressed(MouseButton::Right)
        || !keybindings.just_pressed(EditorAction::FocusSelected, &keyboard)
    {
        return;
    }
    commands.queue(|world: &mut World| {
        if let Some(rect) = selection_rect(world) {
            world.insert_resource(Zoom2dRequest(Some(Zoom2dAction::Frame(rect))));
        }
    });
}
