//! One-way 2D colliders: a body coming up from below passes through, a body
//! coming down lands on top, and the same platform without the flag blocks
//! both ways.

use bevy::prelude::*;
use renzora_physics::{
    CollisionShapeData, CollisionShapeType, Physics2d, PhysicsBodyData, PhysicsBodyType,
};
use renzora_physics_api::physics::{Caps, PhysicsDim};

use crate::collision_2d::drive;
use crate::{physics_app, supports, Install};

/// A 100 by 10 platform centred on the origin, and a ball of radius 5 at
/// `start` moving at `velocity`. Returns the ball's height after two seconds,
/// or `None` when the backend has no 2D world to run it in.
fn run(install: Install, one_way: bool, start: Vec2, velocity: Vec2) -> Option<f32> {
    let mut app = physics_app(install);
    if !supports(&app, PhysicsDim::D2, Caps::default()) {
        return None;
    }
    app.world_mut().spawn((
        Physics2d,
        renzora_physics::auto_fit::SkipAutoFit,
        CollisionShapeData {
            shape_type: CollisionShapeType::Box,
            half_extents: Vec3::new(50.0, 5.0, 5.0),
            one_way,
            ..Default::default()
        },
        Transform::default(),
    ));
    let ball = app
        .world_mut()
        .spawn((
            Physics2d,
            renzora_physics::auto_fit::SkipAutoFit,
            PhysicsBodyData {
                body_type: PhysicsBodyType::RigidBody,
                gravity_scale: 0.0,
                lock_rotation_z: true,
                ..Default::default()
            },
            CollisionShapeData { shape_type: CollisionShapeType::Sphere, radius: 5.0, ..Default::default() },
            Transform::from_translation(start.extend(0.0)),
        ))
        .id();
    app.update();
    app.update();
    drive(&mut app, ball, velocity, 120);
    Some(app.world().get::<Transform>(ball).unwrap().translation.y)
}

pub fn a_body_from_below_passes_up_through_a_one_way_platform(install: Install) {
    let Some(y) = run(install, true, Vec2::new(0.0, -40.0), Vec2::new(0.0, 100.0)) else { return };
    assert!(y > 100.0, "stopped under the platform at y = {y}");
}

pub fn a_body_from_above_lands_on_a_one_way_platform(install: Install) {
    let Some(y) = run(install, true, Vec2::new(0.0, 40.0), Vec2::new(0.0, -100.0)) else { return };
    // Resting on top: platform half-height 5 plus radius 5.
    assert!(y > 7.0 && y < 14.0, "did not land on top (y = {y})");
}

pub fn without_the_flag_the_platform_blocks_from_below(install: Install) {
    let Some(y) = run(install, false, Vec2::new(0.0, -40.0), Vec2::new(0.0, 100.0)) else { return };
    assert!(y < -7.0, "went through a solid platform (y = {y})");
}
