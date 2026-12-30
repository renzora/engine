//! Ordinary particles in the mirrors of a camera Solari lights. Needs a GPU that
//! can ray trace (`RENZORA_GPU_TESTS=1`).
//!
//! A flat mirror shows what an eye as far behind it as the camera is in front
//! would see, the other way about. So each kind of particle is looked at twice,
//! in the mirror and from there, and the two have to be the same.

use bevy::prelude::*;

use super::fluid_tests::dam;
use super::gas_reflect_tests::{Room, EYE, LOOKS_AT, MIRROR_FACE};
use crate::asset::{Backend, BlendMode, Facing, ParticleMesh, RenderSettings, RibbonKind, RibbonShape, Shading, VfxAsset};
use crate::component::ParticlePlayback;
use crate::tests::simple_effect;
use crate::PinValue;

const WIDE: usize = 1280;
const STAGES: [&str; 3] = ["particle_reflect_build", "particle_reflect_find", "particle_reflect"];

/// A few pink particles in an arc, one behind another.
fn arc(backend: Backend, change: &dyn Fn(&mut RenderSettings)) -> VfxAsset {
    let mut asset = simple_effect(
        &[
            ("spawn_rate", PinValue::Float(8.0)),
            ("lifetime", PinValue::Float(1.0)),
            ("position", PinValue::Vec3([-0.5, 0.6, 0.0])),
            ("velocity", PinValue::Vec3([1.2, 2.4, 0.0])),
            ("gravity", PinValue::Vec3([0.0, -4.0, 0.0])),
            ("size", PinValue::Vec2([0.16, 0.24])),
            ("color", PinValue::Color([1.0, 0.02, 0.9, 1.0])),
        ],
        vec![],
        vec![],
    );
    asset.looping = true;
    let e = &mut asset.emitters[0];
    e.backend = backend;
    e.capacity = 64;
    e.render.blend = BlendMode::Alpha;
    change(&mut e.render);
    asset
}

/// How many pixels are pink, and the middle of them.
fn pink(picture: &[[u8; 4]]) -> (f32, Vec2) {
    let mut sum = Vec2::ZERO;
    let mut count = 0.0;
    for (i, p) in picture.iter().enumerate() {
        if p[0].min(p[2]) > p[1].saturating_add(20) {
            sum += Vec2::new((i % WIDE) as f32, (i / WIDE) as f32);
            count += 1.0;
        }
    }
    (count, sum / f32::max(count, 1.0))
}

fn play(room: &mut Room, asset: VfxAsset) {
    let world = room.shot.tank.app.world_mut();
    let old = world.query_filtered::<Entity, With<ParticlePlayback>>().single(world).expect("one effect");
    world.despawn(old);
    let handle = world.resource_mut::<Assets<VfxAsset>>().add(asset);
    world.spawn((crate::from_handle(handle), Transform::from_xyz(0.0, 0.0, 4.0)));
}

/// Look from `eye`, until something pink is there and the arc is whole.
fn seen_from(room: &mut Room, eye: Vec3, at: Vec3, name: &str) -> (f32, Vec2) {
    let camera = room.shot.camera;
    *room.shot.tank.app.world_mut().get_mut::<Transform>(camera).unwrap() = Transform::from_translation(eye).looking_at(at, Vec3::Y);
    room.shot.tank.run(75);
    let begun = std::time::Instant::now();
    loop {
        let seen = pink(&room.shot.picture(name));
        if seen.0 > 100.0 || begun.elapsed().as_secs() > 5 {
            return seen;
        }
        room.shot.tank.run(20);
    }
}

type Change = &'static dyn Fn(&mut RenderSettings);

const KINDS: [(&str, Change); 9] = [
    ("dots", &|_| {}),
    ("sparks", &|r| {
        r.blend = BlendMode::Additive;
        r.facing = Facing::VelocityAligned;
        r.stretch = 0.1;
    }),
    ("puffs", &|r| r.shading = Shading::ProceduralSmoke),
    ("lit", &|r| r.lighting.lit = true),
    ("masked", &|r| r.blend = BlendMode::AlphaMask),
    ("trails", &|r| {
        r.facing = Facing::Ribbon;
        r.ribbon.kind = RibbonKind::Trail;
    }),
    ("ribbon", &|r| {
        r.facing = Facing::Ribbon;
        r.ribbon.kind = RibbonKind::Connect;
    }),
    ("tube", &|r| {
        r.facing = Facing::Ribbon;
        r.ribbon.kind = RibbonKind::Connect;
        r.ribbon.shape = RibbonShape::Tube;
        r.blend = BlendMode::Opaque;
    }),
    ("cubes", &|r| {
        r.mesh = Some(ParticleMesh::Cube);
        r.blend = BlendMode::Opaque;
    }),
];

#[test]
fn a_mirror_shows_every_kind_of_particle() {
    let Some(mut room) = Room::new(arc(Backend::Cpu, &|_| {})) else { return };
    // It would only be a second picture to tell from the first.
    room.put(room.ball, Vec3::new(0.0, -20.0, 0.0));
    // Solari has no sky here, so the mirror's is black. The other has to be, for
    // what is half see-through to come out alike.
    let camera = room.shot.camera;
    room.shot.tank.app.world_mut().get_mut::<Camera>(camera).unwrap().clear_color = ClearColorConfig::Custom(Color::BLACK);
    room.wait_for("particle_reflect");
    let wall= Vec3::new(0.0, 1.5, MIRROR_FACE - 0.05);
    let behind = |p: Vec3| Vec3::new(p.x, p.y, 2.0 * MIRROR_FACE - p.z);

    let mut wrong = Vec::new();
    for (backend, runs_on) in [(Backend::Cpu, "cpu"), (Backend::Gpu, "gpu")] {
        for (kind, change) in KINDS {
            play(&mut room, arc(backend, change));
            room.put(room.wall, wall);
            let name = format!("reflect_{kind}_{runs_on}");
            let (mirrored, at) = seen_from(&mut room, EYE, LOOKS_AT, &name);
            room.put(room.wall, Vec3::new(0.0, -30.0, 0.0));
            let (direct, from_there) = seen_from(&mut room, behind(EYE), behind(LOOKS_AT), &format!("{name}_direct"));
            // The other way about.
            let expected = Vec2::new(WIDE as f32 - 1.0 - from_there.x, from_there.y);
            let off = at.distance(expected);
            println!("{kind} on the {runs_on}: {mirrored} pixels in the mirror, {direct} without, {off:.1} apart");
            // The arc moves on between the two pictures, by up to one particle.
            if direct < 100.0 || (mirrored / direct - 1.0).abs() > 0.2 || off > 14.0 {
                wrong.push(name);
            }
        }
    }
    assert!(wrong.is_empty(), "not the same in the mirror: {wrong:?}. {}", room.shot.broken_pipelines());
}

/// The camera smooths a liquid across its screen and the mirror finds the
/// surface among the particles, so this is what holds the two together.
#[test]
fn a_mirror_shows_a_pool_of_liquid() {
    let mut asset = dam(8000, true);
    let e = &mut asset.emitters[0];
    // Paint: all of it seen is its own colour.
    e.fluid.surface.cloudiness = 1.0;
    e.fluid.surface.clarity = 0.05;
    if let Some(out) = e.graph.nodes.iter_mut().find(|n| n.id == 1) {
        out.input_values.insert("color".into(), PinValue::Color([1.0, 0.05, 0.9, 1.0]));
    }
    let Some(mut room) = Room::new(asset) else { return };
    room.put(room.ball, Vec3::new(0.0, -20.0, 0.0));
    let camera = room.shot.camera;
    // Enough light on the side the sun is not on for the colour to be told.
    room.shot.tank.app.world_mut().insert_resource(GlobalAmbientLight { brightness: 2000.0, ..default() });
    room.shot.tank.app.world_mut().get_mut::<Camera>(camera).unwrap().clear_color = ClearColorConfig::Custom(Color::BLACK);
    room.wait_for("particle_reflect");
    room.shot.tank.run(400);

    // Down on it, so that its top is seen too.
    let (eye, at) = (Vec3::new(-0.4, 1.6, 0.6), Vec3::new(0.0, 1.0, MIRROR_FACE));
    let behind = |p: Vec3| Vec3::new(p.x, p.y, 2.0 * MIRROR_FACE - p.z);
    let (mirrored, middle) = seen_from(&mut room, eye, at, "reflect_liquid");
    room.shot.print_times("a liquid of 8000", &STAGES);
    room.put(room.wall, Vec3::new(0.0, -30.0, 0.0));
    let (direct, from_there) = seen_from(&mut room, behind(eye), behind(at), "reflect_liquid_direct");
    let off = middle.distance(Vec2::new(WIDE as f32 - 1.0 - from_there.x, from_there.y));
    println!("{mirrored} pixels in the mirror, {direct} without, {off:.1} apart. {}", room.shot.broken_pipelines());
    assert!(direct > 500.0, "there is a pool to see: {direct}");
    assert!((mirrored / direct - 1.0).abs() < 0.2 && off < 10.0, "and the same in the mirror");
}

#[test]
fn a_mirror_does_not_see_particles_through_a_wall_or_switched_off() {
    let Some(mut room) = Room::new(arc(Backend::Gpu, &|_| {})) else { return };
    room.put(room.ball, Vec3::new(0.0, -20.0, 0.0));
    room.wait_for("particle_reflect");
    let clear = seen_from(&mut room, EYE, LOOKS_AT, "reflect_clear").0;
    assert!(clear > 200.0, "it sees them at all: {clear}");
    room.shot.print_times("one emitter", &STAGES);

    room.reflecting(false);
    let off = pink(&room.shot.picture("reflect_off")).0;
    room.reflecting(true);

    room.finish_wall(0.9);
    let dull = pink(&room.shot.picture("reflect_dull")).0;
    let mut many = arc(Backend::Gpu, &|_| {});
    many.emitters = vec![many.emitters[0].clone(); 30];
    play(&mut room, many);
    room.shot.tank.run(120);
    room.shot.print_times("30 emitters and no mirror", &STAGES);
    room.finish_wall(0.05);
    room.shot.print_times("30 emitters", &STAGES);

    // As a level has them: about the place, and few in any one mirror. The one
    // that is must still be there, whichever list is its own.
    let mut about = arc(Backend::Gpu, &|_| {});
    let one = about.emitters[0].clone();
    about.emitters = (0..30)
        .map(|i| {
            let mut e = one.clone();
            let x = if i == 17 { -0.5 } else { 40.0 + 3.0 * i as f32 };
            if let Some(out) = e.graph.nodes.iter_mut().find(|n| n.id == 1) {
                out.input_values.insert("position".into(), PinValue::Vec3([x, 0.6, 0.0]));
            }
            e
        })
        .collect();
    play(&mut room, about);
    let among = seen_from(&mut room, EYE, LOOKS_AT, "reflect_among").0;
    room.shot.print_times("30 emitters about the place", &STAGES);
    assert!((among / clear - 1.0).abs() < 0.3, "the one in front of the mirror: {among} of {clear}");

    // More than there are lists. Any of them may be the ones that share, so each
    // has a place of its own in a row, and none may be missing from it.
    let mut crowd = arc(Backend::Gpu, &|_| {});
    let one = crowd.emitters[0].clone();
    crowd.emitters = (0..300)
        .map(|i| {
            let mut e = one.clone();
            if let Some(out) = e.graph.nodes.iter_mut().find(|n| n.id == 1) {
                let at = Vec3::new((i % 25) as f32 * 0.12 - 1.44, (i / 25) as f32 * 0.12 + 0.8, 0.0);
                out.input_values.insert("position".into(), PinValue::Vec3(at.to_array()));
                out.input_values.insert("velocity".into(), PinValue::Vec3([0.0; 3]));
                out.input_values.insert("gravity".into(), PinValue::Vec3([0.0; 3]));
                out.input_values.insert("size".into(), PinValue::Vec2([0.12, 0.12]));
            }
            e
        })
        .collect();
    play(&mut room, crowd);
    let crowded = seen_from(&mut room, EYE, LOOKS_AT, "reflect_crowd").0;
    room.shot.print_times("300 emitters", &STAGES);
    println!("{crowded} pink pixels of a crowd. {}", room.shot.broken_pipelines());
    // 15,500 with every dot there, some 52 each. Without the 44 that share a
    // list it would be 13,200.
    assert!(crowded > 14_500.0, "some of the crowd are missing: {crowded}");

    room.put(room.screen, Vec3::new(0.0, 3.0, 2.2));
    room.shot.tank.run(60);
    let blocked = pink(&room.shot.picture("reflect_blocked")).0;
    println!("{clear} pink pixels; {off} switched off, {dull} in a dull wall, {blocked} behind a screen");
    assert!(off.max(dull).max(blocked) < 0.05 * clear);
}
