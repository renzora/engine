//! A selected shape's handles in the 2D view.
//!
//! A free polygon shows a dot on every point and a smaller one halfway along
//! every edge. Drag a point to move it; drag an edge's dot to pull a new point
//! out of that edge; `Alt` and click a point to remove it (down to three). The
//! halfway dot, rather than a click anywhere on an edge, is what adds a point,
//! so grabbing a shape near its edge to move it never adds one by accident.
//!
//! A rectangle, ellipse or regular polygon gets eight handles round its size
//! instead, which resize it about its centre the way a circle collider's
//! handles do, so it stays where it was placed.
//!
//! Moves land on the grid while snap is on, or while `Shift` is held. Each drag
//! is one undo step. The body of the shape is left to the 2D picker, so a
//! press inside it selects and moves the shape as it does a sprite: these
//! handles claim only a press that lands on one of them, through
//! `OverlayHover2d`.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use renzora_editor_api::EditorSelection;
use renzora_project_api::{InputFocusState, PlayModeState};
use renzora_scene_api::EditorCamera2d;
use renzora_shape_2d::{Shape2d, Shape2dKind};
use renzora_viewport_api::{OverlayHover2d, ViewportSettings, ViewportState, ViewportView};

/// This overlay's name in `OverlayHover2d`.
const OWNER: &str = "shape_points";
/// Close enough to a handle, in screen pixels, for a press to grab it.
const GRAB_PX: f32 = 7.0;
const POINT_PX: f32 = 4.0;
const MIDPOINT_PX: f32 = 2.5;
const POINT: Color = Color::srgb(1.0, 0.85, 0.55);
const HOT: Color = Color::WHITE;

/// What a press grabbed.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Grab {
    /// A free polygon's point, by index into `Shape2d::points`.
    Point(usize),
    /// The dot halfway along the edge from point `i` to the next.
    Midpoint(usize),
    /// A size handle, by which side of the shape it is on: each component -1,
    /// 0 or 1 (a corner moves both, an edge one).
    Size(Vec2),
}

/// A drag in flight, and the shape as it was when it began, which is the undo
/// step's "before" on release.
struct Drag {
    entity: Entity,
    grab: Grab,
    before: Shape2d,
}

pub(crate) fn register(app: &mut App) {
    app.init_resource::<OverlayHover2d>().add_systems(
        Update,
        shape_handles
            .after(renzora_viewport_api::Camera2dControlSystems)
            .run_if(in_state(renzora_project_api::SplashState::Editor)),
    );
}

/// The handles of `shape` in its local frame, in the order a press tests them:
/// points before the halfway dots, so a short edge's dot never hides a point.
fn handles(shape: &Shape2d) -> Vec<(Grab, Vec2)> {
    if shape.kind == Shape2dKind::Polygon {
        let p = &shape.points;
        let points = p.iter().enumerate().map(|(i, at)| (Grab::Point(i), *at));
        let mids = (0..p.len()).map(|i| (Grab::Midpoint(i), (p[i] + p[(i + 1) % p.len()]) * 0.5));
        return points.chain(mids).collect();
    }
    let half = shape.size * 0.5;
    [-1.0, 0.0, 1.0]
        .into_iter()
        .flat_map(|x| [-1.0, 0.0, 1.0].map(|y| Vec2::new(x, y)))
        .filter(|side| *side != Vec2::ZERO)
        .map(|side| (Grab::Size(side), side * half))
        .collect()
}

/// Apply a drag of `grab` to the cursor at `local` (the shape's frame).
fn drag_to(shape: &mut Shape2d, grab: Grab, local: Vec2) {
    match grab {
        Grab::Point(i) | Grab::Midpoint(i) => {
            // A halfway dot became a point when the drag began (see the press).
            if let Some(p) = shape.points.get_mut(i) {
                *p = local;
            }
        }
        Grab::Size(side) => {
            // About the centre: the dragged side goes to the cursor and the
            // opposite one mirrors it.
            if side.x != 0.0 {
                shape.size.x = (local.x.abs() * 2.0).max(1.0);
            }
            if side.y != 0.0 {
                shape.size.y = (local.y.abs() * 2.0).max(1.0);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn shape_handles(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    settings: Option<Res<ViewportSettings>>,
    (play, focus, collider_edit): (
        Option<Res<PlayModeState>>,
        Option<Res<InputFocusState>>,
        Option<Res<renzora_physics::ColliderEditMode>>,
    ),
    selection: Option<Res<EditorSelection>>,
    viewport: Option<Res<ViewportState>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    editor_cams: Query<(&Camera, &Transform), With<EditorCamera2d>>,
    mut shapes: Query<(&mut Shape2d, &GlobalTransform)>,
    mut hover: ResMut<OverlayHover2d>,
    mut drag: Local<Option<Drag>>,
    mut gizmos: Gizmos,
    mut commands: Commands,
) {
    // Finish a drag first, so its undo step is recorded even if the shape was
    // deselected or the view changed mid-drag.
    if drag.is_some() && !mouse.pressed(MouseButton::Left) {
        if let Some(d) = drag.take() {
            if shapes.get(d.entity).is_ok_and(|(s, _)| *s != d.before) {
                let (entity, before) = (d.entity, d.before);
                commands.queue(move |w: &mut World| {
                    renzora_undo::record_component_change(w, entity, Some(before), "Shape points", None);
                });
            }
        }
    }

    let showing = settings.as_ref().is_some_and(|s| s.viewport_view == ViewportView::Two)
        && !play.is_some_and(|p| p.is_in_play_mode())
        && !collider_edit.is_some_and(|c| c.active);
    let single = selection.as_ref().is_some_and(|s| s.get_all().len() == 1);
    let target = selection.as_ref().and_then(|s| s.get()).filter(|e| single && shapes.contains(*e));
    let (true, Some(entity)) = (showing, target) else {
        set(&mut hover, false);
        return;
    };

    // The cursor in world space, and how many world units one screen pixel is,
    // for grab distances and dot sizes that stay the same at any zoom.
    let pointer = (|| {
        let vs = viewport.as_deref()?;
        let (cam, cam_tf) = editor_cams.single().ok()?;
        let gt = GlobalTransform::from(*cam_tf);
        let image = vs.current_size.as_vec2();
        if vs.screen_size.x <= 0.0 || image.x <= 0.0 {
            return None;
        }
        let a = cam.viewport_to_world_2d(&gt, Vec2::ZERO).ok()?;
        let b = cam.viewport_to_world_2d(&gt, Vec2::X * image.x).ok()?;
        let world_per_px = (b.x - a.x).abs() / vs.screen_size.x;
        let cursor = windows.single().ok()?.cursor_position();
        let world = cursor.and_then(|c| cam.viewport_to_world_2d(&gt, (c - vs.screen_position) * image / vs.screen_size).ok());
        Some((world, world_per_px, vs.hovered))
    })();
    let Some((cursor_world, world_per_px, over_view)) = pointer else {
        set(&mut hover, drag.is_some());
        return;
    };
    let Ok((mut shape, gt)) = shapes.get_mut(entity) else { return };
    let to_world = |local: Vec2| gt.transform_point(local.extend(0.0)).truncate();
    let to_local = |world: Vec2| gt.affine().inverse().transform_point3(world.extend(gt.translation().z)).truncate();

    // The cursor where a drag puts things: on the grid while snap is on or
    // Shift is held.
    let snapped = cursor_world.map(|w| {
        let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
        let step = settings.as_ref().and_then(|s| {
            if s.snap.translate_enabled && s.snap.translate_snap > 0.0 {
                Some(s.snap.translate_snap)
            } else if shift {
                Some(s.grid_size_2d.max(1.0))
            } else {
                None
            }
        });
        step.map_or(w, |step| (w / step).round() * step)
    });

    let mut hot: Option<Grab> = None;
    if let (Some(d), Some(at)) = (drag.as_ref(), snapped) {
        if d.entity == entity {
            let local = to_local(at);
            drag_to(&mut shape, d.grab, local);
            hot = Some(d.grab);
        }
    } else if let (Some(world), true) = (cursor_world, over_view) {
        let grab = GRAB_PX * world_per_px;
        hot = handles(&shape)
            .into_iter()
            .find(|(_, local)| to_world(*local).distance(world) <= grab)
            .map(|(g, _)| g);
        let typing = focus.is_some_and(|f| f.ui_wants_keyboard);
        if let (Some(g), true, false) = (hot, mouse.just_pressed(MouseButton::Left), typing) {
            let alt = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);
            let before = shape.clone();
            match g {
                Grab::Point(i) if alt => {
                    if shape.points.len() > 3 {
                        shape.points.remove(i);
                        commands.queue(move |w: &mut World| {
                            renzora_undo::record_component_change(w, entity, Some(before), "Remove shape point", None);
                        });
                    }
                    hot = None;
                }
                Grab::Midpoint(i) if !alt => {
                    let n = shape.points.len();
                    let at = (shape.points[i] + shape.points[(i + 1) % n]) * 0.5;
                    shape.points.insert(i + 1, at);
                    *drag = Some(Drag { entity, grab: Grab::Point(i + 1), before });
                }
                Grab::Midpoint(_) => hot = None,
                g => *drag = Some(Drag { entity, grab: g, before }),
            }
        }
    }
    set(&mut hover, hot.is_some() || drag.is_some());

    // Drawn after any change above, so the handles never trail the shape. The
    // outline itself is the selection chrome's (`renzora_viewport`'s 2D
    // overlay traces a shape's `PickOutline2d`), so only the dots are here.
    for (g, local) in handles(&shape) {
        let color = if hot == Some(g) { HOT } else { POINT };
        let radius = match g {
            Grab::Midpoint(_) => MIDPOINT_PX,
            _ => POINT_PX,
        } * world_per_px;
        gizmos.circle_2d(Isometry2d::from_translation(to_world(local)), radius, color);
    }
}

fn set(hover: &mut ResMut<OverlayHover2d>, hot: bool) {
    // Compared first so an unchanged frame does not mark the resource changed.
    if hover.has(OWNER) != hot {
        hover.set(OWNER, hot);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_polygon_has_a_point_and_a_halfway_dot_per_edge() {
        let s = Shape2d::polygon(vec![Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(0.0, 10.0)]);
        let h = handles(&s);
        assert_eq!(h.len(), 6);
        assert_eq!(h[3], (Grab::Midpoint(0), Vec2::new(5.0, 0.0)));
    }

    #[test]
    fn size_handles_resize_about_the_centre() {
        let mut s = Shape2d { size: Vec2::new(10.0, 10.0), ..default() };
        assert_eq!(handles(&s).len(), 8);
        drag_to(&mut s, Grab::Size(Vec2::new(1.0, 0.0)), Vec2::new(-30.0, 99.0));
        assert_eq!(s.size, Vec2::new(60.0, 10.0));
    }
}
