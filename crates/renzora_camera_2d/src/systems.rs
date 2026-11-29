use std::hash::{Hash, Hasher};

use bevy::prelude::*;

use renzora_project_api::{EditorSession, PlayModeState};

use crate::{CameraFollow2d, CameraFollowState};

/// Move each following camera toward its target. Runs in `PostUpdate` before
/// transform propagation, so the camera is drawn where this frame's movement
/// put the target, not a frame behind it.
#[allow(clippy::type_complexity)]
pub(crate) fn follow(
    time: Res<Time>,
    session: Option<Res<EditorSession>>,
    play: Option<Res<PlayModeState>>,
    mut cameras: Query<(
        Entity,
        &CameraFollow2d,
        Option<&mut CameraFollowState>,
        &mut Transform,
        &Camera,
        &Projection,
    )>,
    names: Query<(Entity, &Name)>,
    targets: Query<(&Transform, &GlobalTransform, Has<ChildOf>), Without<CameraFollow2d>>,
    mut commands: Commands,
) {
    // In the editor the camera is scene data: moving it would rewrite the saved
    // scene. The Play button's game is its own process, a game session.
    let editing = session.is_some_and(|s| s.is_editor()) && !play.is_some_and(|p| p.is_in_play_mode());
    if editing {
        return;
    }
    let dt = time.delta_secs();
    for (camera_e, follow, state, mut transform, camera, projection) in &mut cameras {
        let mut state = state.map(|s| *s).unwrap_or_default();
        let key = name_key(&follow.target);

        // Resolve the target by name, and only again when it goes away or the
        // name changes: a scene holds thousands of named tiles.
        let still_valid = state
            .resolved
            .is_some_and(|(e, k)| k == key && names.get(e).is_ok_and(|(_, n)| n.as_str() == follow.target));
        if !still_valid {
            state.resolved = if follow.target.is_empty() {
                None
            } else {
                names
                    .iter()
                    .find(|(_, n)| n.as_str() == follow.target)
                    .map(|(e, _)| (e, key))
            };
        }
        let Some((target_e, _)) = state.resolved else {
            commands.entity(camera_e).try_insert(state);
            continue;
        };
        let Ok((t_local, t_global, parented)) = targets.get(target_e) else {
            commands.entity(camera_e).try_insert(state);
            continue;
        };
        // A root target's Transform already holds this frame's movement; its
        // GlobalTransform is a frame old until propagation runs.
        let target = if parented { t_global.translation().truncate() } else { t_local.translation.truncate() };

        let scale = match projection {
            Projection::Orthographic(o) => o.scale,
            _ => 1.0,
        };
        let Some(view_px) = camera.logical_viewport_size() else {
            commands.entity(camera_e).try_insert(state);
            continue;
        };
        let view = view_px * scale;

        let centre = step_follow(state.centre, target + follow.offset, follow, dt);
        let centre = if follow.limits { clamp_to_limits(centre, view, follow.limit_min, follow.limit_max) } else { centre };
        state.centre = Some(centre);

        // Top-left of the view, the camera's position.
        let mut top_left = Vec2::new(centre.x - view.x * 0.5, centre.y + view.y * 0.5);
        if follow.pixel_snap {
            top_left = top_left.round();
        }
        if transform.translation.truncate() != top_left {
            transform.translation.x = top_left.x;
            transform.translation.y = top_left.y;
        }
        commands.entity(camera_e).try_insert(state);
    }
}

fn name_key(name: &str) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    name.hash(&mut h);
    h.finish()
}

/// One frame of the follow: where the view's centre goes from `current`
/// (`None` on the first frame, which snaps) toward `goal`.
///
/// The dead zone is applied first: on each axis the camera only moves far
/// enough to bring the goal back to the zone's edge. Then the ease, which is
/// frame-rate independent; a follow speed of 0 sticks exactly.
pub fn step_follow(current: Option<Vec2>, goal: Vec2, follow: &CameraFollow2d, dt: f32) -> Vec2 {
    let Some(current) = current else { return goal };
    let dz = follow.dead_zone.max(Vec2::ZERO);
    let axis = |cur: f32, goal: f32, half: f32| {
        let d = goal - cur;
        if d > half {
            goal - half
        } else if d < -half {
            goal + half
        } else {
            cur
        }
    };
    let wanted = Vec2::new(axis(current.x, goal.x, dz.x), axis(current.y, goal.y, dz.y));
    if follow.follow_speed <= 0.0 {
        return wanted;
    }
    let k = 1.0 - (-follow.follow_speed * dt).exp();
    current.lerp(wanted, k)
}

/// The view centre moved just enough to keep a view of size `view` inside the
/// limits. On an axis where the view is bigger than the limits, it centres on
/// them instead, so a small level sits in the middle of the screen.
pub fn clamp_to_limits(centre: Vec2, view: Vec2, min: Vec2, max: Vec2) -> Vec2 {
    let (lo, hi) = (min.min(max), min.max(max));
    let axis = |c: f32, half: f32, lo: f32, hi: f32| {
        if hi - lo <= half * 2.0 {
            (lo + hi) * 0.5
        } else {
            c.clamp(lo + half, hi - half)
        }
    };
    Vec2::new(axis(centre.x, view.x * 0.5, lo.x, hi.x), axis(centre.y, view.y * 0.5, lo.y, hi.y))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn follow() -> CameraFollow2d {
        CameraFollow2d { follow_speed: 0.0, ..Default::default() }
    }

    #[test]
    fn the_first_frame_snaps_to_the_target() {
        assert_eq!(step_follow(None, Vec2::new(100.0, 50.0), &follow(), 0.016), Vec2::new(100.0, 50.0));
    }

    #[test]
    fn inside_the_dead_zone_the_camera_stays_put() {
        let f = CameraFollow2d { dead_zone: Vec2::new(20.0, 10.0), ..follow() };
        assert_eq!(step_follow(Some(Vec2::ZERO), Vec2::new(15.0, -8.0), &f, 0.016), Vec2::ZERO);
        // Past it, the camera moves just far enough to bring the target to the edge.
        assert_eq!(step_follow(Some(Vec2::ZERO), Vec2::new(50.0, 0.0), &f, 0.016), Vec2::new(30.0, 0.0));
    }

    #[test]
    fn the_ease_is_the_same_whatever_the_frame_rate() {
        let f = CameraFollow2d { follow_speed: 6.0, ..Default::default() };
        let goal = Vec2::new(100.0, 0.0);
        let mut fast = Vec2::ZERO;
        for _ in 0..144 {
            fast = step_follow(Some(fast), goal, &f, 1.0 / 144.0);
        }
        let mut slow = Vec2::ZERO;
        for _ in 0..30 {
            slow = step_follow(Some(slow), goal, &f, 1.0 / 30.0);
        }
        assert!((fast.x - slow.x).abs() < 0.01, "144 fps {fast} vs 30 fps {slow}");
    }

    #[test]
    fn the_view_stays_inside_the_limits() {
        let view = Vec2::new(320.0, 180.0);
        let (min, max) = (Vec2::new(0.0, -400.0), Vec2::new(1000.0, 0.0));
        // Near the top-left corner: pushed in so the view's edge meets the limit.
        assert_eq!(clamp_to_limits(Vec2::new(10.0, -10.0), view, min, max), Vec2::new(160.0, -90.0));
        // Well inside: untouched.
        assert_eq!(clamp_to_limits(Vec2::new(500.0, -200.0), view, min, max), Vec2::new(500.0, -200.0));
        // Limits narrower than the view: centred on them.
        let narrow = clamp_to_limits(Vec2::new(900.0, -200.0), view, Vec2::new(0.0, -400.0), Vec2::new(200.0, 0.0));
        assert_eq!(narrow.x, 100.0);
    }
}
