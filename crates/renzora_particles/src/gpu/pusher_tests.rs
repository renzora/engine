//! Pushers on the GPU: a cloud of still particles, and smoke in a box, with a
//! sphere put into them. The rule itself is tested in `pusher.rs`; these need a
//! GPU (`RENZORA_GPU_TESTS=1`).

use bevy::prelude::*;

use super::fluid_tests::Tank;
use super::gas_tests::{burning, preset, Inside};
use crate::asset::*;
use crate::component::ParticlePusher;
use crate::tests::{f, simple_effect, v3};

/// Particles that hang still in a box two metres wide.
fn cloud() -> VfxAsset {
    let mut asset = simple_effect(
        &[("spawn_rate", f(0.0)), ("burst_count", f(3000.0)), ("burst_cycles", f(1.0)), ("lifetime", f(1.0e6))],
        vec![VfxNode::new(2, "shape/box").with("size", v3(2.0, 2.0, 2.0))],
        vec![Connection::new(2, "position", 1, "position")],
    );
    asset.emitters[0].capacity = 3000;
    asset.emitters[0].backend = Backend::Gpu;
    asset
}

fn put(tank: &mut Tank, sphere: Entity, at: Vec3) {
    tank.app.world_mut().entity_mut(sphere).insert(Transform::from_translation(at));
}

#[test]
fn a_sphere_clears_a_way_through_gpu_particles() {
    const RADIUS: f32 = 0.4;
    let Some(mut tank) = Tank::new(cloud()) else { return };
    tank.start();
    let sphere = tank.app.world_mut().spawn((ParticlePusher { radius: RADIUS, ..default() }, Transform::from_xyz(-3.0, 0.0, 0.0))).id();
    tank.run(5);
    let within = |all: &[(Vec3, Vec3)], at: Vec3| all.iter().filter(|(x, _)| x.distance(at) < RADIUS * 0.99).count();
    let before = tank.particles();
    assert!(within(&before, Vec3::ZERO) > 50 && before.iter().all(|(_, v)| *v == Vec3::ZERO), "a still cloud to begin with");
    for i in 1..=30 {
        put(&mut tank, sphere, Vec3::new(-3.0 + i as f32 * 0.1, 0.0, 0.0));
        tank.run(1);
    }
    let after = tank.particles();
    let stirred = after.iter().filter(|(_, v)| v.x > 0.1).count();
    println!("{} were in its place, {} are; {stirred} of {} were taken along", within(&before, Vec3::ZERO), within(&after, Vec3::ZERO), after.len());
    assert_eq!(within(&after, Vec3::ZERO), 0);
    assert!(stirred > 50, "{stirred}");
    assert_eq!(after.len(), before.len());
    assert!(after.iter().all(|(x, v)| x.is_finite() && v.is_finite()));
    // Out of reach of the sphere the whole way.
    let still = after.iter().filter(|(x, _)| x.y > 0.9).all(|(_, v)| *v == Vec3::ZERO);
    assert!(still, "those it did not come near still hang there");
}

#[test]
fn smoke_parts_round_a_sphere_and_closes_behind_it() {
    let Some(mut tank) = burning(preset("Gas Smoke"), 200) else { return };
    let before = Inside::read(&mut tank).unwrap();
    // Where the smoke is, a little way up.
    let at = before.smoke_center();
    let radius = 0.45;
    let held = |i: &Inside| {
        let inner = i.cells().filter(|(x, _)| x.distance(at) < radius * 0.7).map(|(_, v)| v.z);
        let (n, sum) = inner.fold((0, 0.0), |(n, s), v| (n + 1, s + v));
        sum / n.max(1) as f32
    };
    let sphere = tank.app.world_mut().spawn((ParticlePusher { radius, ..default() }, Transform::from_translation(at))).id();
    tank.run(20);
    let with = Inside::read(&mut tank).unwrap();
    // Dragged away, fast.
    for i in 1..=20 {
        put(&mut tank, sphere, at + Vec3::X * i as f32 * 0.2);
        tank.run(1);
    }
    tank.run(90);
    let gone = Inside::read(&mut tank).unwrap();
    println!("smoke there: {:.4} before, {:.4} with the sphere, {:.4} once it has left", held(&before), held(&with), held(&gone));
    assert!(held(&before) > 0.0);
    assert!(held(&with) < held(&before) * 0.02, "none is left inside it");
    assert!(held(&gone) > held(&before) * 0.2, "and it closes again");
    assert!(with.cells().chain(gone.cells()).all(|(_, v)| v.is_finite()));
}
