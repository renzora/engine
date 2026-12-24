//! Every path and example on docs/r1-alpha9/api/physics.md, compiled. A failure here means the page needs the same change.
#![allow(unused_imports, dead_code, unused_variables)]

use renzora_sdk as renzora;
use renzora::bevy;

// Bodies and colliders.
use renzora::physics::{
    CoefficientCombine, CollisionLayers, CollisionShapeData, CollisionShapeType, Physics2d, PhysicsBodyData,
    PhysicsBodyType, RuntimeOnlyPhysics, NoDefaultCollider, DEFAULT_ROLLING_RESISTANCE,
};
// Reading what physics did.
use renzora::physics::{BodyAsleep, BodyVelocity, CollisionEnded, CollisionStarted, Contact, PhysicsContacts};
// Pushing bodies, settings.
use renzora::physics::{PhysicsCommand, PhysicsCommands, PhysicsDim, PhysicsSettings};
// Queries.
use renzora::physics::{Cast, CastBatch, CastHit, CastLog, CastShape, Overlap, OverlapBatch, PhysicsBackends};
// Joints.
use renzora::physics::{JointKind, PhysicsJoint};
// Vehicles.
use renzora::vehicle::{Vehicle, VehicleControls, VehicleDrive, VehicleState};
// Scene queries.
use renzora::scene_query::{SceneHit, SceneQueries, SceneQuery, SceneQueryBatch, SceneRay};
// Collide and slide.
use renzora::slide::{collide_and_slide, SlideResult, SweepHit};
// Backends.
use renzora::physics::{
    physics_backend_selected, AppPhysicsBackendExt, Caps, HeightfieldData, HeightfieldSource, PhysicsBackend,
    PhysicsSet, PhysicsStats, PhysicsStatsWanted, ResolvedCollider, ResolvedShape, RuntimePhysics,
    RuntimePhysics2d, TriMeshData, WorldStats,
};

// Each example in a module of its own, with the page's own `use` lines.

mod bodies {
    use super::{bevy, renzora};
    use bevy::prelude::*;
    use renzora::physics::{CollisionShapeData, PhysicsBodyData};
    use renzora::ScriptCtx;

    fn spawn_ball(ctx: &mut ScriptCtx) {
        ctx.world().spawn((
            Name::new("ball"),
            Transform::from_xyz(0.0, 5.0, 0.0),
            PhysicsBodyData { mass: 2.0, ccd: true, ..default() },
            CollisionShapeData::sphere(0.25),
        ));
    }
}

mod reading {
    use super::{bevy, renzora};
    use bevy::prelude::*;
    use renzora::physics::{BodyVelocity, CollisionStarted, PhysicsContacts};
    use renzora::ScriptCtx;

    fn update(ctx: &mut ScriptCtx) {
        let speed = ctx.get::<BodyVelocity>().map_or(0.0, |v| v.linear.length());
        if let Some(contacts) = ctx.get::<PhysicsContacts>() {
            for contact in &contacts.0 {
                if contact.impulse > 2.0 {
                    info!("hit {:?} at {speed:.1} m/s", contact.entity);
                }
            }
        }
    }

    fn listen(ctx: &mut ScriptCtx) {
        let me = ctx.entity();
        ctx.world().entity_mut(me).observe(|hit: On<CollisionStarted>| {
            info!("started touching {:?} at {}", hit.other, hit.contact.point);
        });
    }
}

mod pushing {
    use super::{bevy, renzora};
    use bevy::prelude::*;
    use renzora::physics::{PhysicsCommand, PhysicsCommands};
    use renzora::ScriptCtx;

    fn jump(ctx: &mut ScriptCtx) {
        let me = ctx.entity();
        if let Some(mut physics) = ctx.get_resource_mut::<PhysicsCommands>() {
            physics.push(PhysicsCommand::AddImpulse { entity: me, impulse: Vec3::Y * 5.0 });
        }
    }
}

mod settings {
    use super::{bevy, renzora};
    use bevy::prelude::*;
    use renzora::physics::PhysicsSettings;
    use renzora::ScriptCtx;

    fn moon_gravity(ctx: &mut ScriptCtx) {
        if let Some(mut settings) = ctx.get_resource_mut::<PhysicsSettings>() {
            settings.gravity = Vec3::new(0.0, -1.6, 0.0);
        }
    }
}

mod casts {
    use super::{bevy, renzora};
    use bevy::prelude::*;
    use renzora::physics::{Cast, CastShape, Overlap, OverlapBatch, PhysicsBackends, PhysicsDim, ResolvedShape};
    use renzora::ScriptCtx;

    fn probe(ctx: &mut ScriptCtx) {
        let me = ctx.entity();
        let Some(from) = ctx.get::<GlobalTransform>().map(|t| t.translation()) else { return };

        let down = Cast::ray(PhysicsDim::D3, from, Vec3::NEG_Y, 10.0).excluding([me]);
        if let Some(hit) = PhysicsBackends::cast_one(ctx.world(), down) {
            info!("{:.2} above {:?}", hit.distance, hit.entity);
        }

        let ball = CastShape::Shape(ResolvedShape::Sphere { radius: 0.3 });
        let sweep = Cast::shape(PhysicsDim::D3, ball, from, Quat::IDENTITY, Vec3::NEG_Z, 5.0);
        let _ahead = PhysicsBackends::cast_one(ctx.world(), sweep);

        let mut nearby = OverlapBatch {
            queries: vec![Overlap::new(PhysicsDim::D3, ResolvedShape::Sphere { radius: 4.0 }, from)],
            hits: Vec::new(),
        };
        PhysicsBackends::overlap(ctx.world(), &mut nearby);
        info!("{} colliders within 4 m", nearby.hits[0].len());
    }
}

mod joints {
    use super::{bevy, renzora};
    use bevy::prelude::*;
    use renzora::physics::{JointKind, PhysicsJoint};

    fn hinge(world: &mut World, door: Entity, frame: Entity) -> Entity {
        let kind = JointKind::Revolute { axis: Vec3::Y, limits: Some((-1.5, 1.5)) };
        world
            .spawn(PhysicsJoint::new(door, frame, kind).with_anchors(Vec3::new(-0.5, 0.0, 0.0), Vec3::ZERO))
            .id()
    }
}

mod vehicles {
    use super::{bevy, renzora};
    use renzora::vehicle::{Vehicle, VehicleControls, VehicleState};
    use renzora::ScriptCtx;

    fn autopilot(ctx: &mut ScriptCtx) {
        if let Some(mut vehicle) = ctx.get_mut::<Vehicle>() {
            vehicle.use_input = false;
        }
        let speed = ctx.get::<VehicleState>().map_or(0.0, |s| s.speed);
        if let Some(mut controls) = ctx.get_mut::<VehicleControls>() {
            controls.throttle = if speed < 15.0 { 1.0 } else { 0.0 };
            controls.steer = 0.2;
        }
    }
}

mod scene_queries {
    use super::{bevy, renzora};
    use bevy::prelude::*;
    use renzora::scene_query::{SceneQueries, SceneQueryBatch, SceneRay};

    fn sparks_hit_the_level(world: &mut World) {
        let Some(queries) = world.get_resource::<SceneQueries>().cloned() else { return };
        let mut batch = SceneQueryBatch::default();
        batch.rays.push(SceneRay {
            origin: Vec3::new(0.0, 2.0, 0.0),
            direction: Vec3::NEG_Y,
            max_distance: 10.0,
            radius: 0.05,
            planar: false,
        });
        queries.cast(world, &mut batch);
        if let Some(hit) = batch.hits[0] {
            info!("spark lands at {}", hit.point);
        }
    }
}

mod slide {
    use super::{bevy, renzora};
    use bevy::prelude::*;
    use renzora::physics::{Cast, CastShape, PhysicsBackends, PhysicsDim};
    use renzora::slide::{collide_and_slide, SweepHit};

    fn walk(world: &World, me: Entity, from: Vec3, wanted: Vec3) -> Vec3 {
        let sweep = |origin: Vec3, dir: Dir3, max: f32| {
            let cast = Cast::shape(PhysicsDim::D3, CastShape::Collider(me), origin, Quat::IDENTITY, *dir, max)
                .excluding([me])
                .ignoring_origin_penetration(true);
            PhysicsBackends::cast_one(world, cast).map(|hit| SweepHit { distance: hit.distance, normal: hit.normal })
        };
        collide_and_slide(sweep, from, wanted, 45.0).actual_delta
    }
}

mod backend {
    use super::{bevy, renzora};
    use bevy::prelude::*;
    use renzora::physics::{
        physics_backend_selected, AppPhysicsBackendExt, CastBatch, Caps, PhysicsBackend, PhysicsDim, PhysicsSet,
    };

    struct MyPhysics;

    impl PhysicsBackend for MyPhysics {
        fn name(&self) -> &str {
            "my_physics"
        }
        fn caps(&self) -> Caps {
            Caps::DIM_3D.union(Caps::JOINTS)
        }
        fn cast(&self, _world: &World, _batch: &mut CastBatch) {
            // Answer each cast whose `dim` is D3 by writing `batch.hits[i]`.
        }
    }

    fn sync_bodies() {}
    fn write_back() {}

    fn install(app: &mut App) {
        app.add_physics_backend(MyPhysics).add_systems(
            Update,
            (
                sync_bodies.in_set(PhysicsSet::Sync),
                write_back.in_set(PhysicsSet::Writeback),
            )
                .run_if(physics_backend_selected("my_physics", PhysicsDim::D3)),
        );
    }
}

// Names the page mentions in prose.
fn mentioned(shape: CollisionShapeData, contacts: PhysicsContacts, backends: PhysicsBackends) {
    use bevy::prelude::*;
    let _ = (shape.layers(), shape.box_outline(), PhysicsBodyData::static_body(), PhysicsBodyData::kinematic_body());
    let _ = (
        CollisionShapeData::capsule(1.0, 1.0),
        CollisionShapeData::cylinder(1.0, 1.0),
        CollisionShapeData::cuboid(Vec3::ONE),
        CollisionShapeData::mesh(),
    );
    let _ = (CollisionLayers::DEFAULT, CollisionLayers::ALL, CollisionLayers::DEFAULT.interacts_with(CollisionLayers::ALL));
    let _ = (CoefficientCombine::ALL, CoefficientCombine::Max.label(), contacts.touches(Entity::PLACEHOLDER));
    let _ = (CastLog::CAP, backends.selected(PhysicsDim::D2).is_some(), backends.is_runtime_type("x"));
    let _ = PhysicsSettings::default().is_running();
    let _ = ResolvedCollider::new(ResolvedShape::Circle { radius: 1.0 }).local_aabb();
    let _ = HeightfieldData::default().triangles();
    let _ = Caps::dim(PhysicsDim::D2).contains(Caps::DIM_2D);
    let _ = PhysicsStats::default().world(PhysicsDim::D3).steps;
}

#[test]
fn every_documented_path_resolves() {}
