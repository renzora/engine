//! Things that push particles and gas out of their way.
//!
//! A [`ParticlePusher`] on an entity is a sphere every effect gives way to: an
//! ordinary particle is moved out of it and dragged along beside it, and a gas
//! has it as a solid that carries the air with it, so smoke parts round it and
//! closes behind. It is asked for by a component and not read from the scene's
//! colliders because most of what moves in a game should not stir every effect
//! it passes, and because a character's collider is rarely the shape wanted.
//!
//! The rule is written twice, here for the CPU and in `gpu/library.wgsl` for
//! the GPU, and the parity tests hold the two together. The gas has its own in
//! `gpu/gas.wgsl`: it moves air and not particles.

use bevy::math::Affine3A;
use bevy::prelude::*;

pub use renzora_particles_api::ParticlePusher;

/// The most pushers one effect feels at a time, the nearest first.
/// `MAX_PUSHERS` in the shaders.
pub const MAX_PUSHERS: usize = 8;

/// Faster than this in m/s, a pusher has been put somewhere else rather than
/// moved there, and sweeps nothing on the way.
const TELEPORT: f32 = 100.0;

/// How far past the sphere, in radii, the air it drags along reaches.
const WAKE: f32 = 0.6;
/// How soon that air takes a particle with it, per second at the surface.
const WAKE_GRIP: f32 = 10.0;

/// A sphere, where it is now and how it moves.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pusher {
    pub center: Vec3,
    pub radius: f32,
    pub velocity: Vec3,
    /// How long it took to get here, in seconds: the frame. An effect may take
    /// several steps in one, or none, and the way it came is the same for all.
    pub over: f32,
}

/// The pushers an effect feels this frame. Unused ones have no radius.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pushers(pub [Pusher; MAX_PUSHERS]);

impl Pushers {
    /// The nearest of `all` to `place`.
    pub fn near(all: &[Pusher], place: Vec3) -> Self {
        let mut out = Self::default();
        if all.is_empty() {
            return out;
        }
        let mut all: Vec<_> = all.to_vec();
        let away = |p: &Pusher| p.center.distance(place) - p.radius;
        all.sort_by(|a, b| away(a).total_cmp(&away(b)));
        for (slot, p) in out.0.iter_mut().zip(all) {
            *slot = p;
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.0.iter().all(|p| p.radius <= 0.0)
    }

    /// The same spheres in another space. One that is squashed there stays a
    /// sphere, of its mean size.
    pub fn within(&self, from_world: Affine3A) -> Self {
        if self.is_empty() || from_world == Affine3A::IDENTITY {
            return *self;
        }
        let scale = from_world.matrix3.determinant().abs().cbrt();
        if !from_world.is_finite() || !scale.is_finite() {
            return Self::default();
        }
        Self(self.0.map(|p| Pusher {
            center: from_world.transform_point3(p.center),
            radius: p.radius * scale,
            velocity: from_world.transform_vector3(p.velocity),
            over: p.over,
        }))
    }

    /// As the shaders read them: a centre with its radius, then a velocity with
    /// the time it took.
    pub fn rows(&self) -> [Vec4; 2 * MAX_PUSHERS] {
        std::array::from_fn(|i| {
            let p = &self.0[i / 2];
            if i % 2 == 0 { p.center.extend(p.radius) } else { p.velocity.extend(p.over) }
        })
    }

    /// Move a particle out of every sphere, over the way the sphere came: a
    /// fast one would otherwise pass over particles between frames.
    /// `push_out` in `library.wgsl`.
    pub fn push_out(&self, position: &mut Vec3, velocity: &mut Vec3, dt: f32) {
        for p in self.0.iter().filter(|p| p.radius > 0.0) {
            let came = p.velocity * p.over.max(dt);
            let from_center = *position - p.center;
            let back = (-from_center.dot(came) / came.length_squared().max(1e-12)).clamp(0.0, 1.0);
            let off = from_center + came * back;
            let away = off.length();
            let wake = p.radius * (1.0 + WAKE);
            if away >= wake {
                continue;
            }
            if away < p.radius {
                let n = if away > 1e-6 { off / away } else { Vec3::Y };
                // Out of where the sphere is now, not of where it was.
                *position = p.center + n * p.radius;
                let into = (*velocity - p.velocity).dot(n).min(0.0);
                *velocity -= n * into;
            }
            if p.velocity != Vec3::ZERO {
                let near = ((wake - away) / (wake - p.radius)).clamp(0.0, 1.0);
                *velocity += (p.velocity - *velocity) * (1.0 - (-WAKE_GRIP * near * dt).exp());
            }
        }
    }
}

/// Every pusher in the scene this frame, in world space.
#[derive(Resource, Clone, Debug, Default)]
pub struct ScenePushers(pub Vec<Pusher>);

/// Where a pusher was last frame. Runtime only.
#[derive(Component, Clone, Copy, Debug)]
pub struct PusherWas(Vec3);

pub fn gather_pushers(
    mut commands: Commands,
    time: Res<Time>,
    mut found: ResMut<ScenePushers>,
    pushers: Query<(Entity, &ParticlePusher, &GlobalTransform, Option<&InheritedVisibility>, Option<&PusherWas>)>,
) {
    if pushers.is_empty() && found.0.is_empty() {
        return;
    }
    let dt = time.delta_secs();
    found.0.clear();
    for (entity, pusher, at, visible, was) in &pushers {
        let center = at.translation();
        if was.is_none_or(|w| w.0 != center) {
            commands.entity(entity).try_insert(PusherWas(center));
        }
        let radius = pusher.radius * at.affine().matrix3.determinant().abs().cbrt();
        let hidden = visible.is_some_and(|v| !v.get());
        if !pusher.enabled || hidden || !radius.is_finite() || radius <= 0.0 || !center.is_finite() {
            continue;
        }
        let velocity = match was {
            Some(w) if dt > 0.0 => (center - w.0) / dt,
            _ => Vec3::ZERO,
        };
        let velocity = if velocity.length() <= TELEPORT { velocity } else { Vec3::ZERO };
        found.0.push(Pusher { center, radius, velocity, over: dt });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(center: Vec3, radius: f32, velocity: Vec3) -> Pushers {
        Pushers::near(&[Pusher { center, radius, velocity, over: 0.0 }], Vec3::ZERO)
    }

    #[test]
    fn a_particle_inside_is_moved_to_the_surface_and_stops_going_in() {
        let (mut x, mut v) = (Vec3::new(0.2, 0.0, 0.0), Vec3::new(-3.0, 1.0, 0.0));
        one(Vec3::ZERO, 1.0, Vec3::ZERO).push_out(&mut x, &mut v, 0.1);
        assert!((x - Vec3::X).length() < 1e-5, "{x}");
        assert!((v - Vec3::Y).length() < 1e-5, "{v}");
    }

    #[test]
    fn one_that_is_far_away_is_left_alone() {
        let (mut x, mut v) = (Vec3::splat(5.0), Vec3::X);
        one(Vec3::ZERO, 1.0, Vec3::X).push_out(&mut x, &mut v, 0.1);
        assert_eq!((x, v), (Vec3::splat(5.0), Vec3::X));
    }

    #[test]
    fn a_fast_sphere_does_not_pass_over_a_particle() {
        // It went from x = -10 to x = 10 in this step, past the particle.
        let (mut x, mut v) = (Vec3::new(0.0, 0.3, 0.0), Vec3::ZERO);
        one(Vec3::X * 10.0, 0.5, Vec3::X * 200.0).push_out(&mut x, &mut v, 0.1);
        assert!(x.distance(Vec3::X * 10.0) < 0.51, "taken along: {x}");
        assert!(v.x > 0.0, "{v}");
    }

    #[test]
    fn a_short_step_still_sees_the_whole_frames_way() {
        let mut fast = one(Vec3::X * 10.0, 0.5, Vec3::X * 90.0);
        fast.0[0].over = 0.2;
        let (mut x, mut v) = (Vec3::new(-5.0, 0.0, 0.0), Vec3::ZERO);
        fast.push_out(&mut x, &mut v, 0.01);
        assert!(v.x > 0.0 && x.x > 9.0, "{x} {v}");
    }

    #[test]
    fn the_nearest_are_kept_and_they_follow_a_change_of_space() {
        let all: Vec<_> = (0..20).map(|i| Pusher { center: Vec3::X * i as f32, radius: 0.1, velocity: Vec3::Y, over: 0.0 }).collect();
        let near = Pushers::near(&all, Vec3::X * 19.0);
        assert_eq!(near.0[0].center.x, 19.0);
        assert!(near.0.iter().all(|p| p.center.x >= 12.0));
        let half = near.within(Affine3A::from_scale(Vec3::splat(0.5)));
        assert!((half.0[0].center.x - 9.5).abs() < 1e-5 && (half.0[0].radius - 0.05).abs() < 1e-5);
        assert!(near.within(Affine3A::from_scale(Vec3::splat(f32::NAN))).is_empty());
    }
}
