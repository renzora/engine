//! The 2D world end to end: a `Physics2d` body driven into a static
//! collider-only entity (the shape a tilemap's merged tile colliders and
//! stamped object colliders take) must be stopped by it, including when the
//! collider is offset from its entity or is a concave outline. A regression
//! here is "the player walks through walls".

use bevy::prelude::*;
use renzora_physics::{
    CollisionShapeData, CollisionShapeType, Physics2d, PhysicsBodyData, PhysicsBodyType,
};
use renzora_physics_api::physics::{Caps, PhysicsCommand, PhysicsCommands, PhysicsDim};

use crate::{physics_app, supports, Install};

/// Hold `body` at `velocity` for `frames` frames, re-stating it every frame the
/// way a character script drives movement.
pub fn drive(app: &mut App, body: Entity, velocity: Vec2, frames: usize) {
    for _ in 0..frames {
        app.world_mut()
            .resource_mut::<PhysicsCommands>()
            .push(PhysicsCommand::SetLinearVelocity { entity: body, velocity: velocity.extend(0.0) });
        app.update();
    }
}

/// A top-down character: a dynamic circle of radius 5, no gravity, rotation
/// locked, at the origin.
fn player(app: &mut App) -> Entity {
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
            CollisionShapeData { shape_type: CollisionShapeType::Sphere, radius: 5.0, ..Default::default() },
            Transform::default(),
        ))
        .id()
}

/// Walk the player +X at 100 units/s for two seconds and return where it ended.
fn walk_into(app: &mut App) -> f32 {
    let player = player(app);
    app.update();
    app.update();
    drive(app, player, Vec2::new(100.0, 0.0), 120);
    app.world().get::<Transform>(player).unwrap().translation.x
}

pub fn a_2d_body_is_blocked_by_a_static_collider(install: Install) {
    let mut app = physics_app(install);
    if !supports(&app, PhysicsDim::D2, Caps::default()) {
        return;
    }
    // A 10 by 100 collider-only wall centred at x = 30, as a merged tile collider.
    app.world_mut().spawn((
        Physics2d,
        renzora_physics::auto_fit::SkipAutoFit,
        CollisionShapeData {
            shape_type: CollisionShapeType::Box,
            half_extents: Vec3::new(5.0, 50.0, 5.0),
            ..Default::default()
        },
        Transform::from_xyz(30.0, 0.0, 0.0),
    ));
    let x = walk_into(&mut app);
    // Free travel would be 200; contact is at 30 - 5 (wall half) - 5 (radius) = 20.
    assert!(x < 26.0, "body passed through the static collider (x = {x}, contact expected near 20)");
    assert!(x > 5.0, "body never moved (x = {x}): velocity isn't driving the 2D simulation");
}

/// A wall stripped out of the world and given its shape back stops the player
/// again. In Avian the strip took the body with the collider, and the shape
/// came back body-less, which avian2d files where nothing collides with it.
pub fn a_stripped_2d_wall_blocks_again_once_its_shape_returns(install: Install) {
    let mut app = physics_app(install);
    if !supports(&app, PhysicsDim::D2, Caps::default()) {
        return;
    }
    let shape = CollisionShapeData {
        shape_type: CollisionShapeType::Box,
        half_extents: Vec3::new(5.0, 50.0, 5.0),
        ..Default::default()
    };
    let wall = app
        .world_mut()
        .spawn((Physics2d, renzora_physics::auto_fit::SkipAutoFit, shape.clone(), Transform::from_xyz(30.0, 0.0, 0.0)))
        .id();
    app.update();
    app.update();
    let mut commands = app.world_mut().commands();
    renzora_physics::despawn_physics_components(&mut commands, wall);
    app.world_mut().flush();
    app.update();
    app.world_mut().entity_mut(wall).insert(shape);
    let x = walk_into(&mut app);
    assert!(x < 26.0, "the restored wall let the body through (x = {x})");
}

/// The trunk-collider case: the palette collision box and the viewport collider
/// editor both author an offset, and the collider must sit at the offset, not
/// at the entity origin.
pub fn an_offset_2d_collider_collides_at_its_offset(install: Install) {
    let mut app = physics_app(install);
    if !supports(&app, PhysicsDim::D2, Caps::default()) {
        return;
    }
    // Entity at x = 60, collider offset -30, so the collider is centred at 30.
    app.world_mut().spawn((
        Physics2d,
        renzora_physics::auto_fit::SkipAutoFit,
        CollisionShapeData {
            shape_type: CollisionShapeType::Box,
            offset: Vec3::new(-30.0, 0.0, 0.0),
            half_extents: Vec3::new(5.0, 50.0, 5.0),
            ..Default::default()
        },
        Transform::from_xyz(60.0, 0.0, 0.0),
    ));
    let x = walk_into(&mut app);
    assert!(x < 26.0, "offset collider ignored: body reached x = {x}, expected to stop near 20");
}

/// An offset, concave polygon. Built from convex pieces it is a compound, and
/// wrapping that in another compound to apply the offset once panicked in
/// Avian ("Nested composite shapes are not allowed").
pub fn an_offset_concave_polygon_collides_at_its_offset(install: Install) {
    let mut app = physics_app(install);
    if !supports(&app, PhysicsDim::D2, Caps::default()) {
        return;
    }
    // An L: a tall bar at x 0..10 with a foot to x 40. Entity at x = 60, offset
    // -30, so the bar's left face sits at x = 30.
    let outline = vec![
        Vec2::new(0.0, -50.0),
        Vec2::new(40.0, -50.0),
        Vec2::new(40.0, -40.0),
        Vec2::new(10.0, -40.0),
        Vec2::new(10.0, 50.0),
        Vec2::new(0.0, 50.0),
    ];
    app.world_mut().spawn((
        Physics2d,
        renzora_physics::auto_fit::SkipAutoFit,
        CollisionShapeData {
            shape_type: CollisionShapeType::Polygon,
            offset: Vec3::new(-30.0, 0.0, 0.0),
            points: outline,
            ..Default::default()
        },
        Transform::from_xyz(60.0, 0.0, 0.0),
    ));
    let x = walk_into(&mut app);
    assert!(x < 26.0, "offset polygon ignored: body reached x = {x}, expected to stop near 25");
}
