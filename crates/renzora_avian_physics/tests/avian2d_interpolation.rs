//! A moving 2D body is drawn eased between physics steps, and moving it by
//! writing its `Transform` from game code must still be a teleport.
//!
//! The easing writes the previous physics position back into the `Transform`
//! at the start of every fixed step. Unless the easing is cleared first, a
//! position a script wrote in `Update` is overwritten before physics ever sees
//! it, and the body stays where it was. In a game that is a respawn leaving
//! the player where they died.

use std::time::Duration;

use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use renzora_avian_physics::AvianPhysicsPlugin;
use renzora_physics::{
    CollisionShapeData, CollisionShapeType, Physics2d, PhysicsBodyData, PhysicsBodyType,
    PhysicsPlugin,
};

/// The runtime's app shape minus rendering, on manual 60 Hz time so the
/// 64 Hz fixed schedule runs on most frames and skips the odd one, as it
/// does in a game.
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
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
        1.0 / 60.0,
    )));
    app.finish();
    app.cleanup();
    app
}

fn spawn_player(app: &mut App) -> Entity {
    app.world_mut()
        .spawn((
            Physics2d,
            renzora_physics::auto_fit::SkipAutoFit,
            PhysicsBodyData {
                body_type: PhysicsBodyType::RigidBody,
                gravity_scale: 0.0,
                lock_rotation_z: true,
                ..Default::default()
            },
            CollisionShapeData {
                shape_type: CollisionShapeType::Sphere,
                radius: 5.0,
                ..Default::default()
            },
            Transform::from_xyz(0.0, 0.0, 0.0),
        ))
        .id()
}

#[test]
fn a_moving_2d_body_is_interpolated() {
    let mut app = physics_app();
    let player = spawn_player(&mut app);
    app.update();
    app.update();
    assert!(
        app.world()
            .get::<avian2d::prelude::TranslationInterpolation>(player)
            .is_some(),
        "a dynamic 2D body should be opted into interpolation"
    );
}

/// Teleport a body that is moving, on several different frames so both a
/// frame with a fixed step and one without are covered, and check it lands.
#[test]
fn writing_the_transform_teleports_an_interpolated_2d_body() {
    for frames_before in [10, 11, 12, 13, 14, 15] {
        let mut app = physics_app();
        let player = spawn_player(&mut app);
        app.update();
        app.update();

        for _ in 0..frames_before {
            app.world_mut()
                .entity_mut(player)
                .insert(avian2d::prelude::LinearVelocity(Vec2::new(100.0, 0.0)));
            app.update();
        }

        // The respawn: stop, and put the body somewhere else entirely.
        let target = Vec2::new(500.0, -300.0);
        {
            let mut e = app.world_mut().entity_mut(player);
            e.insert(avian2d::prelude::LinearVelocity(Vec2::ZERO));
            let mut t = e.get_mut::<Transform>().unwrap();
            t.translation.x = target.x;
            t.translation.y = target.y;
        }
        for _ in 0..5 {
            app.update();
        }

        let drawn = app.world().get::<Transform>(player).unwrap().translation.truncate();
        let simulated = app.world().get::<avian2d::prelude::Position>(player).unwrap().0;
        assert!(
            drawn.distance(target) < 1.0 && simulated.distance(target) < 1.0,
            "teleport after {frames_before} frames was lost: drawn at {drawn}, \
             simulated at {simulated}, expected {target}"
        );
    }
}
