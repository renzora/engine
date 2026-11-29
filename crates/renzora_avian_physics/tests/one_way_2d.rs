//! One-way 2D colliders: a body coming up from below passes through, a body
//! coming down lands on top, and the same platform without the flag blocks
//! both ways. Run through the real avian2d backend, as the game runs it.

use std::time::Duration;

use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use renzora_avian_physics::AvianPhysicsPlugin;
use renzora_physics::{
    CollisionShapeData, CollisionShapeType, Physics2d, PhysicsBodyData, PhysicsBodyType, PhysicsPlugin,
};

/// The runtime's app shape without rendering, as `avian2d_collision.rs` builds it.
fn physics_app() -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        bevy::diagnostic::DiagnosticsPlugin,
        bevy::asset::AssetPlugin::default(),
        TransformPlugin,
    ));
    app.init_asset::<Mesh>();
    app.add_plugins((PhysicsPlugin, AvianPhysicsPlugin));
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(1.0 / 60.0)));
    app.finish();
    app.cleanup();
    app
}

/// A 100 by 10 platform centred on the origin, and a ball of radius 5 at
/// `start` moving at `velocity`. Returns the ball's height after two seconds.
fn run(one_way: bool, start: Vec2, velocity: Vec2) -> f32 {
    let mut app = physics_app();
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
    for _ in 0..120 {
        app.world_mut().entity_mut(ball).insert(avian2d::prelude::LinearVelocity(velocity));
        app.update();
    }
    app.world().get::<Transform>(ball).unwrap().translation.y
}

#[test]
fn a_body_from_below_passes_up_through_a_one_way_platform() {
    let y = run(true, Vec2::new(0.0, -40.0), Vec2::new(0.0, 100.0));
    assert!(y > 100.0, "stopped under the platform at y = {y}");
}

#[test]
fn a_body_from_above_lands_on_a_one_way_platform() {
    let y = run(true, Vec2::new(0.0, 40.0), Vec2::new(0.0, -100.0));
    // Resting on top: platform half-height 5 plus radius 5.
    assert!(y > 7.0 && y < 14.0, "did not land on top (y = {y})");
}

#[test]
fn without_the_flag_the_platform_blocks_from_below() {
    let y = run(false, Vec2::new(0.0, -40.0), Vec2::new(0.0, 100.0));
    assert!(y < -7.0, "went through a solid platform (y = {y})");
}
