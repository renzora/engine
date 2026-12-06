//! The `kinematic_slide` script action: collide-and-slide driven through the
//! selected backend, so every backend gets `move_controller` without
//! implementing a character controller.
//!
//! The algorithm itself lives in the contract
//! (`renzora_physics_api::slide`), so the parkour plugin can drive it from its
//! own spatial queries without linking this crate.

use bevy::prelude::*;
use renzora_physics_api::physics::{Cast, CastBatch, CastShape, PhysicsBackends, PhysicsDim, PhysicsSettings, ResolvedCollider};
pub use renzora_physics_api::slide::{collide_and_slide, SlideResult, SweepHit};

use crate::data::RuntimePhysics2d;
use crate::read_state::PhysicsReadState;

/// One pending kinematic slide request.
#[derive(Clone, Copy, Debug)]
pub struct PendingSlide {
    pub entity: Entity,
    pub delta: Vec3,
    pub max_slope: f32,
}

/// Queue of slide requests produced by the `kinematic_slide` script action
/// and drained each frame by [`run_kinematic_slides`].
#[derive(Resource, Default)]
pub struct PendingKinematicSlides(pub Vec<PendingSlide>);

/// Applies pending kinematic slides with full collision response, sweeping
/// each body's own collider through the backend simulating the 3D world.
///
/// Exclusive because a backend's cast reads its state out of the world. A 2D
/// body, or one whose collider is not built yet (a mesh still loading), is
/// skipped and does not move, rather than moving through everything.
pub fn run_kinematic_slides(world: &mut World) {
    let slides = match world.get_resource_mut::<PendingKinematicSlides>() {
        Some(mut queue) if !queue.0.is_empty() => std::mem::take(&mut queue.0),
        _ => return,
    };
    // While a freshly loaded scene is held the world is still (see
    // `PhysicsSettings::loading`), and a character a script moves must wait
    // too, or it falls through a level whose collider is not built yet. The
    // moves are dropped rather than kept: kept, a second of them would all
    // land in the first frame after the hold.
    if world.get_resource::<PhysicsSettings>().is_some_and(|s| s.loading) {
        return;
    }
    let mut batch = CastBatch::default();
    for slide in slides {
        let Ok(entity) = world.get_entity(slide.entity) else {
            continue;
        };
        if entity.contains::<RuntimePhysics2d>() || !entity.contains::<ResolvedCollider>() {
            continue;
        }
        let Some(transform) = entity.get::<Transform>().copied() else {
            continue;
        };
        // A `Collider` cast is placed by the entity's own pose; the backend
        // adds the collider's offset and turn, exactly as it built them.
        let layers = entity.get::<ResolvedCollider>().map(|c| c.layers.filters).unwrap_or(u32::MAX);

        let result = collide_and_slide(
            |origin, direction, max_distance| {
                batch.casts.clear();
                batch.casts.push(
                    Cast::shape(
                        PhysicsDim::D3,
                        CastShape::Collider(slide.entity),
                        origin,
                        transform.rotation,
                        *direction,
                        max_distance,
                    )
                    .excluding([slide.entity])
                    .with_sensors(true)
                    .ignoring_origin_penetration(true)
                    .colliding_with(layers),
                );
                PhysicsBackends::cast(world, &mut batch);
                batch.hits[0].map(|h| SweepHit { distance: h.distance, normal: h.normal })
            },
            transform.translation,
            slide.delta,
            slide.max_slope,
        );

        let Ok(mut entity) = world.get_entity_mut(slide.entity) else {
            continue;
        };
        if let Some(mut t) = entity.get_mut::<Transform>() {
            t.translation = transform.translation + result.actual_delta;
        }
        if let Some(mut rs) = entity.get_mut::<PhysicsReadState>() {
            rs.grounded = result.grounded;
            rs.ground_normal = result.ground_normal;
        }
    }
}
