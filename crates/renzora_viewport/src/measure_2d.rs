//! The 2D measure tool: with it on, a left-drag draws a line and reads out
//! its length, its x and y spans, its angle and its length in grid cells.
//!
//! The measurement stays up after release, so it can be read while working,
//! until the next drag replaces it, `Esc` clears it, or the tool is turned off.
//! `Shift` snaps both ends to grid-cell corners, for measuring in whole tiles.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use renzora_ember::font::{ui_font, EmberFonts};
use renzora_project_api::{InputFocusState, PlayModeState};
use renzora_viewport_api::{ViewportSettings, ViewportState, ViewportView};

/// The current measurement, in world units. `dragging` while the button is
/// held; afterwards the line stays until replaced or cleared.
#[derive(Resource, Default)]
struct Measure2d {
    start: Option<Vec2>,
    end: Vec2,
    dragging: bool,
}

/// The readout label, rebuilt in place each frame it is shown.
#[derive(Component)]
struct MeasureLabel;

const LINE: Color = Color::srgb(1.0, 0.82, 0.25);

pub(crate) fn register(app: &mut App) {
    app.init_resource::<Measure2d>().add_systems(
        Update,
        (
            track_measure_2d.run_if(measure_tool_live),
            draw_measure_2d.run_if(measure_shown),
        )
            .chain()
            .after(renzora_viewport_api::Camera2dControlSystems)
            .run_if(in_state(renzora_editor_framework::SplashState::Editor)),
    );
}

/// [`track_measure_2d`]'s trigger: the tool is up, or a line it left has to
/// be cleared. With neither it would return without touching anything.
fn measure_tool_live(settings: Option<Res<ViewportSettings>>, measure: Res<Measure2d>) -> bool {
    measure.start.is_some() || settings.is_some_and(|s| s.measure_2d)
}

/// [`draw_measure_2d`]'s trigger: a line to draw, or last frame's label to
/// despawn.
fn measure_shown(measure: Res<Measure2d>, labels: Query<(), With<MeasureLabel>>) -> bool {
    measure.start.is_some() || !labels.is_empty()
}

/// Follow the left button while the tool is up.
#[allow(clippy::too_many_arguments)]
fn track_measure_2d(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    settings: Option<Res<ViewportSettings>>,
    play: Option<Res<PlayModeState>>,
    focus: Option<Res<InputFocusState>>,
    viewport: Option<Res<ViewportState>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cameras: Query<(&Camera, &Transform), With<renzora_scene_api::EditorCamera2d>>,
    mut measure: ResMut<Measure2d>,
    // A press on a ruler or guide is the guides' (see `guides_2d`).
    guide_hover: Option<Res<renzora_viewport_api::GuideHover2d>>,
) {
    let active = settings.as_ref().is_some_and(|s| s.measure_2d && s.viewport_view == ViewportView::Two)
        && !play.is_some_and(|p| p.is_in_play_mode());
    if !active || (keys.just_pressed(KeyCode::Escape) && !focus.is_some_and(|f| f.ui_wants_keyboard)) {
        if measure.start.is_some() {
            *measure = Measure2d::default();
        }
        return;
    }
    let Some(vs) = viewport else { return };
    let (Ok(window), Ok((camera, cam_tf))) = (windows.single(), cameras.single()) else { return };
    let Some(cursor) = window.cursor_position() else { return };
    let Some(mut point) = cursor_to_world(cursor, &vs, camera, &GlobalTransform::from(*cam_tf)) else {
        return;
    };
    if keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight) {
        let cell = settings.as_ref().map_or(16.0, |s| s.grid_size_2d).max(1.0);
        point = (point / cell).round() * cell;
    }
    if mouse.just_pressed(MouseButton::Left) && vs.hovered && !guide_hover.is_some_and(|g| g.0) {
        *measure = Measure2d { start: Some(point), end: point, dragging: true };
    } else if measure.dragging {
        measure.end = point;
        if !mouse.pressed(MouseButton::Left) {
            measure.dragging = false;
        }
    }
}

/// The line, its end ticks, and the readout beside its middle.
#[allow(clippy::too_many_arguments)]
fn draw_measure_2d(
    measure: Res<Measure2d>,
    settings: Option<Res<ViewportSettings>>,
    viewport: Option<Res<ViewportState>>,
    cameras: Query<(&Camera, &Transform), With<renzora_scene_api::EditorCamera2d>>,
    fonts: Option<Res<EmberFonts>>,
    labels: Query<Entity, With<MeasureLabel>>,
    mut gizmos: Gizmos,
    mut commands: Commands,
) {
    for e in &labels {
        commands.entity(e).despawn();
    }
    let Some(start) = measure.start else { return };
    let end = measure.end;
    let delta = end - start;
    if delta.length() < 0.5 {
        return;
    }
    gizmos.line_2d(start, end, LINE);
    // Short ticks across each end, so where it starts and stops is clear.
    let across = delta.normalize().perp() * 4.0;
    for p in [start, end] {
        gizmos.line_2d(p - across, p + across, LINE);
    }

    let (Some(vs), Ok((camera, cam_tf)), Some(fonts)) = (viewport, cameras.single(), fonts) else { return };
    let cell = settings.map_or(16.0, |s| s.grid_size_2d).max(1.0);
    let angle = delta.y.atan2(delta.x).to_degrees();
    let text = format!(
        "{:.1}  (Δx {:.1}, Δy {:.1})  {:.1}°  {:.2} cells",
        delta.length(),
        delta.x.abs(),
        delta.y.abs(),
        angle,
        delta.length() / cell
    );
    let Some(at) = world_to_window(start.lerp(end, 0.5), &vs, camera, &GlobalTransform::from(*cam_tf)) else {
        return;
    };
    commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(at.x + 10.0),
            top: Val::Px(at.y + 10.0),
            padding: UiRect::axes(Val::Px(6.0), Val::Px(2.0)),
            border_radius: BorderRadius::all(Val::Px(3.0)),
            ..default()
        },
        BackgroundColor(Color::srgba(0.08, 0.08, 0.1, 0.85)),
        GlobalZIndex(150),
        bevy::picking::Pickable::IGNORE,
        Text::new(text),
        ui_font(&fonts.ui, 12.0),
        TextColor(LINE),
        MeasureLabel,
        renzora_scene_api::HideInHierarchy,
        Name::new("measure-2d-label"),
    ));
}

fn cursor_to_world(cursor: Vec2, vs: &ViewportState, camera: &Camera, cam_gt: &GlobalTransform) -> Option<Vec2> {
    let in_rect = cursor - vs.screen_position;
    let image = vs.current_size.as_vec2();
    if vs.screen_size.x <= 0.0 || vs.screen_size.y <= 0.0 {
        return None;
    }
    camera.viewport_to_world_2d(cam_gt, in_rect * image / vs.screen_size).ok()
}

fn world_to_window(point: Vec2, vs: &ViewportState, camera: &Camera, cam_gt: &GlobalTransform) -> Option<Vec2> {
    let image = vs.current_size.as_vec2();
    if image.x <= 0.0 || image.y <= 0.0 {
        return None;
    }
    let px = camera.world_to_viewport(cam_gt, point.extend(0.0)).ok()?;
    Some(vs.screen_position + px * vs.screen_size / image)
}
