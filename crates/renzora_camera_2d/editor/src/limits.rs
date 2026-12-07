//! A following camera's limits, drawn and dragged in the 2D view.
//!
//! While such a camera is selected and its limits are on, they show as a
//! rectangle. Each edge drags (hold `Shift` to land it on the grid), so a
//! level's bounds are set by eye against the level itself rather than by
//! typing four numbers. A drag is one undo step.
//!
//! A press on an edge claims the pointer through `OverlayHover2d`, so the 2D
//! picker does not also start a box select under it.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use renzora_camera_2d::CameraFollow2d;
use renzora_editor_api::EditorSelection;
use renzora_project_api::{InputFocusState, PlayModeState};
use renzora_scene_api::EditorCamera2d;
use renzora_viewport_api::{OverlayHover2d, ViewportSettings, ViewportState, ViewportView};

/// The limits' colour: apart from the amber game boundary and the pink snap
/// lines, so the three never read as each other.
const LIMITS: Color = Color::srgb(0.35, 0.8, 1.0);
const LIMITS_HOT: Color = Color::srgb(0.75, 0.95, 1.0);
/// How close to an edge, in screen pixels, a press grabs it.
const GRAB_PX: f32 = 6.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

/// An edge being dragged: which, on which camera, and the component as it was
/// when the drag began, recorded as the undo step on release.
struct Drag {
    edge: Edge,
    camera: Entity,
    before: CameraFollow2d,
}

pub(crate) fn register(app: &mut App) {
    app.init_resource::<OverlayHover2d>().add_systems(
        Update,
        limits_overlay
            .after(renzora_viewport_api::Camera2dControlSystems)
            .run_if(in_state(renzora_project_api::SplashState::Editor)),
    );
}

#[allow(clippy::too_many_arguments)]
fn limits_overlay(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    settings: Option<Res<ViewportSettings>>,
    play: Option<Res<PlayModeState>>,
    focus: Option<Res<InputFocusState>>,
    selection: Option<Res<EditorSelection>>,
    viewport: Option<Res<ViewportState>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    editor_cams: Query<(&Camera, &Transform), With<EditorCamera2d>>,
    mut follows: Query<&mut CameraFollow2d>,
    mut hover: ResMut<OverlayHover2d>,
    mut drag: Local<Option<Drag>>,
    mut gizmos: Gizmos,
    mut commands: Commands,
) {
    let mut hot = false;
    // Finish (or drop) a drag first, so its undo step is recorded even if the
    // camera was deselected mid-drag.
    if drag.is_some() && !mouse.pressed(MouseButton::Left) {
        if let Some(d) = drag.take() {
            let changed = follows.get(d.camera).is_ok_and(|f| *f != d.before);
            if changed {
                let (camera, before) = (d.camera, d.before);
                commands.queue(move |w: &mut World| {
                    renzora_undo::record_component_change(w, camera, Some(before), "Camera limits", None);
                });
            }
        }
    }

    let showing = settings.as_ref().is_some_and(|s| s.viewport_view == ViewportView::Two)
        && !play.is_some_and(|p| p.is_in_play_mode());
    let camera = selection.as_ref().and_then(|s| s.get()).filter(|e| follows.get(*e).is_ok_and(|f| f.limits));
    let (true, Some(camera_e)) = (showing, camera) else {
        set(&mut hover, drag.is_some());
        return;
    };
    let Ok(follow) = follows.get(camera_e) else { return };
    let (min, max) = (follow.limit_min.min(follow.limit_max), follow.limit_min.max(follow.limit_max));

    // World units per screen pixel, for the grab distance.
    let pointer = (|| {
        let vs = viewport.as_deref()?;
        let (cam, cam_tf) = editor_cams.single().ok()?;
        let gt = GlobalTransform::from(*cam_tf);
        let image = vs.current_size.as_vec2();
        if vs.screen_size.x <= 0.0 || image.x <= 0.0 {
            return None;
        }
        let world_per_px = {
            let a = cam.viewport_to_world_2d(&gt, Vec2::ZERO).ok()?;
            let b = cam.viewport_to_world_2d(&gt, Vec2::X * image.x).ok()?;
            (b.x - a.x).abs() / vs.screen_size.x
        };
        let cursor = windows.single().ok()?.cursor_position()?;
        let world = cam.viewport_to_world_2d(&gt, (cursor - vs.screen_position) * image / vs.screen_size).ok()?;
        Some((world, world_per_px, vs.hovered))
    })();

    if let (Some(d), Some((world, _, _))) = (drag.as_ref(), pointer) {
        // Mid-drag: the dragged edge follows the pointer.
        let mut p = world;
        if keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight) {
            let cell = settings.as_ref().map_or(16.0, |s| s.grid_size_2d).max(1.0);
            p = (p / cell).round() * cell;
        }
        if let Ok(mut f) = follows.get_mut(d.camera) {
            match d.edge {
                Edge::Left => f.limit_min.x = p.x,
                Edge::Right => f.limit_max.x = p.x,
                Edge::Top => f.limit_max.y = p.y,
                Edge::Bottom => f.limit_min.y = p.y,
            }
        }
        hot = true;
    } else if let Some((world, world_per_px, over_view)) = pointer {
        let grab = GRAB_PX * world_per_px;
        let within_x = world.x >= min.x - grab && world.x <= max.x + grab;
        let within_y = world.y >= min.y - grab && world.y <= max.y + grab;
        let candidates = [
            (Edge::Left, (world.x - min.x).abs(), within_y),
            (Edge::Right, (world.x - max.x).abs(), within_y),
            (Edge::Top, (world.y - max.y).abs(), within_x),
            (Edge::Bottom, (world.y - min.y).abs(), within_x),
        ];
        let near = candidates
            .iter()
            .filter(|(_, d, along)| *along && *d <= grab)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(e, ..)| *e);
        let typing = focus.is_some_and(|f| f.ui_wants_keyboard);
        if let (Some(edge), true, false) = (near, over_view, typing) {
            hot = true;
            if mouse.just_pressed(MouseButton::Left) {
                *drag = Some(Drag { edge, camera: camera_e, before: follow.clone() });
            }
        }
    }
    set(&mut hover, hot);

    let Ok(follow) = follows.get(camera_e) else { return };
    let (min, max) = (follow.limit_min.min(follow.limit_max), follow.limit_min.max(follow.limit_max));
    gizmos.rect_2d(Isometry2d::from_translation((min + max) * 0.5), max - min, if hot { LIMITS_HOT } else { LIMITS });
}

fn set(hover: &mut ResMut<OverlayHover2d>, v: bool) {
    // Compared first so an unchanged frame does not mark the resource changed.
    if hover.has("camera_limits") != v {
        hover.set("camera_limits", v);
    }
}
