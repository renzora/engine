//! Collide-and-slide, the pure algorithm behind `move_controller`.
//!
//! In the contract because it takes the sweep as a closure and touches no
//! physics engine: `renzora_physics` drives it through the selected backend for
//! the `kinematic_slide` script action, and the parkour plugin drives it from
//! its own spatial queries, without linking the physics crate.

use bevy::prelude::*;

/// Result of a [`collide_and_slide`] call.
#[derive(Clone, Copy, Debug, Default)]
pub struct SlideResult {
    /// The movement that was actually applied after collide-and-slide.
    pub actual_delta: Vec3,
    /// True if a downward probe found ground at the end of the slide.
    pub grounded: bool,
    /// True if the slide hit a wall (non-walkable surface) during iteration.
    pub hit_wall: bool,
    /// Normal of the last ground hit (or `Vec3::Y` if airborne).
    pub ground_normal: Vec3,
}

/// What one sweep reports: how far the shape travelled before touching, and
/// the hit surface's normal.
#[derive(Clone, Copy, Debug)]
pub struct SweepHit {
    pub distance: f32,
    pub normal: Vec3,
}

/// Collide-and-slide: move a shape by `desired_delta`, clipping against hits
/// and retrying along the remaining tangent up to a fixed iteration budget.
/// Returns the effective delta and a grounded flag.
///
/// `sweep(origin, direction, max_distance)` casts the moving shape. It must
/// ignore the shape's own body and anything it already overlaps at `origin`,
/// or a body resting on the floor could never move along it.
///
/// The caller is responsible for applying `result.actual_delta` to the
/// `Transform` (this function only does the query math).
pub fn collide_and_slide(
    mut sweep: impl FnMut(Vec3, Dir3, f32) -> Option<SweepHit>,
    origin: Vec3,
    desired_delta: Vec3,
    max_slope_deg: f32,
) -> SlideResult {
    const MAX_ITERS: usize = 4;
    const SKIN: f32 = 0.002;

    let mut remaining = desired_delta;
    let mut origin = origin;
    let mut actual = Vec3::ZERO;
    let mut hit_wall = false;
    let max_slope_rad = max_slope_deg.to_radians();

    for _ in 0..MAX_ITERS {
        let dist = remaining.length();
        if dist < 1e-5 {
            break;
        }
        let dir = remaining / dist;
        let Ok(dir3) = Dir3::new(dir) else { break };

        match sweep(origin, dir3, dist + SKIN) {
            None => {
                actual += remaining;
                origin += remaining;
                break;
            }
            Some(h) => {
                let travel = (h.distance - SKIN).max(0.0);
                let moved = dir * travel;
                actual += moved;
                origin += moved;

                let angle = h.normal.angle_between(Vec3::Y);
                if angle > max_slope_rad {
                    hit_wall = true;
                }

                // What is left of the move, with the part into the surface
                // taken off: the projection, not the leftover length turned
                // along the surface. Keeping the length turned the speed of a
                // fall into speed along the floor on landing (a 27 m/s drop
                // skidded off at 10 m/s), and a run into a wall at an angle
                // into faster running along it.
                let leftover = (dist - travel).max(0.0) / dist;
                let tangent = remaining - h.normal * remaining.dot(h.normal);
                if tangent.length_squared() < 1e-8 {
                    break;
                }
                remaining = tangent * leftover;
            }
        }
    }

    // Downward probe to decide grounded at the final position.
    let mut grounded = false;
    let mut ground_normal = Vec3::Y;
    if let Some(h) = sweep(origin, Dir3::NEG_Y, 0.15) {
        let angle = h.normal.angle_between(Vec3::Y);
        if angle <= max_slope_rad {
            grounded = true;
            ground_normal = h.normal;
        }
    }

    SlideResult {
        actual_delta: actual,
        grounded,
        hit_wall,
        ground_normal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sweep against the plane y = 0 for a point mover.
    fn floor(origin: Vec3, dir: Dir3, max: f32) -> Option<SweepHit> {
        if dir.y >= 0.0 || origin.y < 0.0 {
            return None;
        }
        let t = origin.y / -dir.y;
        (t <= max).then_some(SweepHit { distance: t, normal: Vec3::Y })
    }

    /// A sweep against the wall x = 1, facing -x.
    fn wall(origin: Vec3, dir: Dir3, max: f32) -> Option<SweepHit> {
        if dir.x <= 0.0 || origin.x > 1.0 {
            return None;
        }
        let t = (1.0 - origin.x) / dir.x;
        (t <= max).then_some(SweepHit { distance: t, normal: Vec3::NEG_X })
    }

    #[test]
    fn landing_does_not_turn_the_fall_into_speed_along_the_floor() {
        // Falling fast with a little forward drift, from just above the floor.
        let delta = Vec3::new(0.02, -0.3, 0.0);
        let r = collide_and_slide(floor, Vec3::new(0.0, 0.05, 0.0), delta, 45.0);
        assert!(r.actual_delta.x <= 0.02 + 1e-4, "moved {} along the floor", r.actual_delta.x);
        assert!(r.grounded);
    }

    #[test]
    fn running_into_a_wall_at_an_angle_slides_slower_not_faster() {
        let delta = Vec3::new(0.1, 0.0, 0.1);
        let r = collide_and_slide(wall, Vec3::new(0.95, 1.0, 0.0), delta, 45.0);
        let along = r.actual_delta.z;
        assert!(along <= 0.1 + 1e-4, "slid {along} along the wall from a 0.1 push");
        assert!(r.actual_delta.x <= 0.05 + 1e-4);
    }
}
