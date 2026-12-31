//! Gas emitters. The settings, the kernels' text and the backend rules are
//! tested on any machine; the solver and the picture need a GPU
//! (`RENZORA_GPU_TESTS=1`). `RENZORA_LIQUID_PICTURES` keeps the pictures.

use bevy::math::Affine3A;
use bevy::prelude::*;
use bevy::render::render_resource::{
    Buffer, BufferDescriptor, BufferUsages, CommandEncoderDescriptor, Extent3d, MapMode, PollType, TexelCopyBufferInfo,
    TexelCopyBufferLayout,
};
use bevy::render::renderer::{RenderDevice, RenderQueue};

use super::fluid_tests::Tank;
use super::gas::{gas_source, GasProbe};
use super::select::*;
use crate::asset::*;
use crate::compile::compile_graph;
use crate::fluid::without_looks;
use crate::gas::*;
use crate::tests::simple_effect;

fn gas_effect() -> VfxAsset {
    let mut asset = simple_effect(&[], vec![], vec![]);
    asset.emitters[0].gas.enabled = true;
    asset
}

pub(super) fn preset(name: &str) -> VfxAsset {
    parse_vfx(crate::presets::PRESETS.iter().find(|p| p.name == name).unwrap().source).unwrap()
}

// ── Settings ────────────────────────────────────────────────────────────

#[test]
fn an_effect_without_a_gas_saves_as_it_did() {
    let plain = simple_effect(&[], vec![], vec![]);
    assert!(!write_vfx(&plain).unwrap().contains("gas"));
    let mut lit = plain.clone();
    lit.emitters[0].gas = Gas { enabled: true, lift: 3.0, ..default() };
    assert_eq!(parse_vfx(&write_vfx(&lit).unwrap()).unwrap(), lit);
}

#[test]
fn nonsense_settings_still_give_a_grid_that_fits() {
    let mad = Gas { size: Vec3::new(f32::NAN, -4.0, f32::INFINITY), center: Vec3::NAN, resolution: 9000, detail: 0, cycles: 0, lift: f32::NAN, ..default() };
    let u = GasUniform::new(&mad, &GasFrame { world_from_box: Mat4::ZERO, ..default() }, &default(), 1);
    assert!(u.origin.is_finite() && u.size.is_finite() && u.motion.is_finite() && u.box_from_world.is_finite());
    for size in [Vec3::ONE, Vec3::new(1000.0, 0.01, 0.01), Vec3::splat(1000.0), Vec3::new(2.0, 4.0, 2.0)] {
        for resolution in [MIN_GAS_RESOLUTION, 60, MAX_GAS_RESOLUTION] {
            for detail in 1..=MAX_GAS_DETAIL {
                let gas = Gas { size, resolution, detail, ..default() };
                let grid = gas.grid();
                assert!(grid.air.to_array().iter().all(|n| n % 8 == 0 && *n > 0), "{grid:?}");
                assert!(grid.fine().element_product() <= 1 << 23, "{grid:?}");
                assert!((grid.size() - size).min_element() > -0.01 * size.max_element(), "smaller than asked: {grid:?}");
                let (levels, cells) = grid.levels();
                let sum: u32 = levels.iter().map(|l| l.truncate().element_product()).sum();
                assert_eq!(cells, sum);
            }
        }
    }
}

#[test]
fn a_gas_burns_on_when_only_its_behaviour_is_edited() {
    let mut e = gas_effect();
    let built = without_looks(&e);
    assert!(built.is_some());
    e.emitters[0].gas.lift = 2.0;
    e.emitters[0].gas.density = 40.0;
    assert_eq!(without_looks(&e), built);
    e.emitters[0].gas.resolution = 32;
    assert_ne!(without_looks(&e), built);
}

#[test]
fn a_gas_runs_on_the_gpu_or_says_why_not() {
    let caps = GpuCaps::all();
    let choice = |e: &Emitter, two_d, caps: &GpuCaps| choose_in(e, &compile_graph(&e.graph).unwrap(), false, two_d, caps);
    let e = gas_effect().emitters.remove(0);
    assert_eq!(choice(&e, false, &caps).active, ActiveBackend::Gpu, "at any size");
    for (c, why) in [
        (choice(&e, true, &caps), "3D only"),
        (choice(&Emitter { backend: Backend::Cpu, ..e.clone() }, false, &caps), "set to CPU"),
        (choice(&e, false, &GpuCaps::none()), "no GPU"),
    ] {
        assert!(c.fell_back && c.reason.as_deref().unwrap_or("").contains(why), "{why}: {c:?}");
    }
    let both = Emitter { fluid: Fluid { enabled: true, ..default() }, ..e };
    assert!(!both.is_gas(), "one set to be both is a liquid");
}

#[test]
fn the_gas_kernels_validate() {
    renzora_shader_api::wgsl::check(gas_source()).unwrap_or_else(|e| panic!("WGSL does not validate:\n{e}"));
}

// ── The solver, on a GPU ────────────────────────────────────────────────

fn read_buffer(device: &RenderDevice, buffer: &Buffer) -> Vec<u8> {
    buffer.slice(..).map_async(MapMode::Read, |r| r.expect("mapped"));
    device.poll(PollType::wait_indefinitely()).expect("the GPU answers");
    let data = buffer.slice(..).get_mapped_range().expect("mapped").to_vec();
    buffer.unmap();
    data
}

pub(super) struct Inside {
    grid: GasGrid,
    /// Heat, fuel, smoke and burning, by cell.
    gas: Vec<Vec4>,
    pressure: Vec<f32>,
    wanted: Vec<f32>,
}

impl Inside {
    pub(super) fn read(tank: &mut Tank) -> Option<Self> {
        let world = tank.app.world();
        let (device, queue) = (world.resource::<RenderDevice>(), world.resource::<RenderQueue>());
        let (grid, texture, pressure, wanted) = world.resource::<GasProbe>().0.lock().unwrap().grids.clone()?;
        let n = grid.fine();
        let row = (n.x * 8).next_multiple_of(256);
        let back = |size| {
            device.create_buffer(&BufferDescriptor {
                label: None,
                size,
                usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
                mapped_at_creation: false,
            })
        };
        let gas = back(u64::from(row * n.y * n.z));
        let [pressure, wanted] = [&pressure, &wanted].map(|b| (b, back(b.size())));
        let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            TexelCopyBufferInfo {
                buffer: &gas,
                layout: TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(n.y) },
            },
            Extent3d { width: n.x, height: n.y, depth_or_array_layers: n.z },
        );
        for (from, to) in [&pressure, &wanted] {
            encoder.copy_buffer_to_buffer(from, 0, to, 0, from.size());
        }
        queue.submit([encoder.finish()]);
        let floats = |b| read_buffer(device, b).as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect::<Vec<_>>();
        let bytes = read_buffer(device, &gas);
        let cells = bytes
            .chunks_exact(row as usize)
            .flat_map(|r| r[..(n.x * 8) as usize].as_chunks::<8>().0)
            .map(|t| Vec4::from_array(std::array::from_fn(|i| half::f16::from_le_bytes([t[2 * i], t[2 * i + 1]]).to_f32())))
            .collect();
        Some(Self { grid, gas: cells, pressure: floats(&pressure.1), wanted: floats(&wanted.1) })
    }

    /// Each cell's middle in the box, with what is in it.
    pub(super) fn cells(&self) -> impl Iterator<Item = (Vec3, Vec4)> + '_ {
        let n = self.grid.fine();
        let side = self.grid.cell / self.grid.detail as f32;
        self.gas.iter().enumerate().map(move |(i, v)| {
            let i = i as u32;
            let c = UVec3::new(i % n.x, i / n.x % n.y, i / n.x / n.y);
            (self.grid.origin + (c.as_vec3() + 0.5) * side, *v)
        })
    }

    /// The middle of the smoke.
    pub(super) fn smoke_center(&self) -> Vec3 {
        let (sum, weight) = self.cells().fold((Vec3::ZERO, 0.0), |(s, w), (x, v)| (s + x * v.z, w + v.z));
        sum / weight.max(1e-6)
    }

    /// The share of the wanted flow the pressure still gets wrong, in the way
    /// `gas.wgsl` states the equation.
    fn left_over(&self) -> f32 {
        let n = self.grid.air.as_ivec3();
        let at = |c: IVec3| (c.x + n.x * (c.y + n.y * c.z)) as usize;
        let (mut wrong, mut all) = (0.0f64, 0.0f64);
        for z in 0..n.z {
            for y in 0..n.y {
                for x in 0..n.x {
                    let c = IVec3::new(x, y, z);
                    let here = self.pressure[at(c)];
                    let mut sum = 0.0;
                    for way in [IVec3::X, IVec3::Y, IVec3::Z, -IVec3::X, -IVec3::Y, -IVec3::Z] {
                        let next = c + way;
                        sum += if next.cmpge(IVec3::ZERO).all() && next.cmplt(n).all() {
                            self.pressure[at(next)] - here
                        } else if next.y < 0 {
                            0.0
                        } else {
                            -2.0 * here
                        };
                    }
                    wrong += f64::from(sum - self.wanted[at(c)]).powi(2);
                    all += f64::from(self.wanted[at(c)]).powi(2);
                }
            }
        }
        (wrong / all.max(1e-12)).sqrt() as f32
    }
}

/// `asset` once its gas has begun, `frames` later.
pub(super) fn burning(asset: VfxAsset, frames: usize) -> Option<Tank> {
    let mut tank = Tank::new(asset)?;
    let begun = std::time::Instant::now();
    while Inside::read(&mut tank).is_none_or(|i| i.gas.iter().all(|v| *v == Vec4::ZERO)) {
        assert!(begun.elapsed().as_secs() < 30, "the gas never started: {}", tank.app.world().resource::<GasProbe>().0.lock().unwrap().broken);
        tank.run(3);
    }
    tank.run(frames);
    Some(tank)
}

#[test]
fn a_fire_burns_and_its_smoke_rises() {
    let Some(mut tank) = burning(preset("Gas Fire"), 20) else { return };
    let young = Inside::read(&mut tank).unwrap();
    tank.run(280);
    let old = Inside::read(&mut tank).unwrap();
    assert!(old.gas.iter().all(|v| v.is_finite() && v.min_element() >= 0.0));
    let hottest = old.gas.iter().map(|v| v.x).fold(0.0, f32::max);
    let flame_top = old.cells().filter(|(_, v)| v.x > 0.6).map(|(x, _)| x.y).fold(0.0, f32::max);
    let (from, to) = (young.smoke_center(), old.smoke_center());
    let left = old.left_over();
    println!("hottest {hottest:.2}, flames to {flame_top:.2} m, smoke from {from:.2} to {to:.2}, {:.1}% of the flow left over", left * 100.0);
    assert!((0.8..2.0).contains(&hottest), "{hottest}");
    assert!((0.4..3.0).contains(&flame_top), "{flame_top}");
    assert!(to.y > from.y + 0.3, "the smoke rises: {from} to {to}");
    assert!(to.x.abs() < 0.4 && to.z.abs() < 0.4, "straight up, with no wind: {to}");
    assert!(left < 0.1, "the pressure is solved: {left}");
}

#[test]
fn a_world_gas_stays_behind_when_its_box_is_moved() {
    let center = |space| {
        let mut asset = preset("Gas Smoke");
        asset.emitters[0].space = space;
        let mut tank = burning(asset, 90)?;
        let before = Inside::read(&mut tank).unwrap().smoke_center();
        tank.place(Transform::from_xyz(1.0, 0.0, 0.0));
        tank.run(2);
        Some(Inside::read(&mut tank).unwrap().smoke_center().x - before.x)
    };
    let (Some(world), Some(local)) = (center(SimulationSpace::World), center(SimulationSpace::Local)) else { return };
    println!("moved a metre: the smoke moved {world:.2} m in a World box, {local:.2} m in a Local one");
    assert!((world + 1.0).abs() < 0.25, "{world}");
    assert!(local.abs() < 0.1, "{local}");
}

#[test]
fn a_box_moved_by_nothing_is_not_moved() {
    let at = Affine3A::from_rotation_y(0.3);
    assert_eq!(GasUniform::new(&Gas::default(), &GasFrame { world_from_box: at.into(), ..default() }, &default(), 1).flags.z, 0);
}

/// Steps and seconds of gas in `seconds` at `fps`, once it has run for `age`.
fn paced(seconds: f32, fps: f32, age: f32, seen: GasSeen, looping: bool) -> (u32, f32, GasPace) {
    let mut pace = GasPace::default();
    let (mut steps, mut time) = (0, 0.0);
    for _ in 0..(seconds * fps).round() as u32 {
        let s = pace.steps(1.0 / fps, age, seen, looping, false, 0.3);
        assert!(s.steps <= MAX_GAS_STEPS && s.dt <= 1.0 / 14.9, "{s:?}");
        steps += s.steps;
        time += s.steps as f32 * s.dt;
    }
    (steps, time, pace)
}

#[test]
fn a_gas_keeps_time_at_any_frame_rate_in_no_more_steps_than_frames() {
    for fps in [20.0, 25.0, 30.0, 32.0, 45.0, 60.0, 75.0, 144.0, 240.0] {
        let (steps, time, _) = paced(10.0, fps, 0.0, GasSeen::InView, true);
        assert!((time - 10.0).abs() < 0.1, "{fps}: {time}");
        if fps >= 30.0 {
            assert!(steps as f32 <= 10.0 * fps + 1.0, "{fps}: {steps}");
        }
    }
    let (steps, time, _) = paced(10.0, 10.0, 0.0, GasSeen::InView, true);
    assert_eq!(steps, 200, "a frame that long gets all it may have");
    assert!(time < 10.0, "and the gas slows down");
}

#[test]
fn a_gas_nobody_sees_steps_seldom_and_a_warm_looping_one_not_at_all() {
    let (young, time, _) = paced(6.0, 60.0, 0.0, GasSeen::Not, true);
    assert!((85..=95).contains(&young) && (time - 6.0).abs() < 0.2, "{young}, {time}");
    assert_eq!(paced(6.0, 60.0, 20.0, GasSeen::Not, true).0, 0, "a fire that has burnt for a while rests");
    assert!(paced(6.0, 60.0, 20.0, GasSeen::Not, false).0 > 80, "an explosion goes on, or it would wait for the player");
    assert!(paced(6.0, 60.0, 20.0, GasSeen::Mirrored, true).0 > 80, "one in a mirror goes on");
    let mut pace = paced(6.0, 60.0, 20.0, GasSeen::Not, true).2;
    let back = pace.steps(1.0 / 60.0, 20.0, GasSeen::InView, true, false, 0.3);
    assert!(back.steps == 1 && back.dt < 0.02, "looked at again it goes on at once, with nothing to catch up: {back:?}");
}

#[test]
fn smoke_left_by_a_crowd_of_blasts_steps_seldom_and_a_new_blast_does_not() {
    let run = |age, looping| {
        let mut pace = GasPace::default();
        (0..120).map(|_| pace.steps(1.0 / 60.0, age, GasSeen::InView, looping, true, 0.3)).fold((0, 0.0), |(n, t), s| (n + s.steps, t + s.steps as f32 * s.dt))
    };
    let (steps, time) = run(5.0, false);
    assert!((38..=42).contains(&steps) && (time - 2.0f32).abs() < 0.1, "{steps}, {time}");
    assert_eq!(run(0.5, false).0, 120, "still burning");
    assert_eq!(run(5.0, true).0, 120, "a fire burns on");
}

/// The frames' part of it: a camera that turns away stops the solver, and one
/// that turns back starts it where it was.
#[test]
fn a_fire_behind_the_camera_rests() {
    let Some(mut tank) = burning(preset("Gas Fire"), 0) else { return };
    let towards = Transform::from_xyz(0.0, 1.0, 5.0).looking_at(Vec3::Y, Vec3::Y);
    let away = Transform::from_xyz(0.0, 1.0, 5.0).looking_at(Vec3::new(0.0, 1.0, 20.0), Vec3::Y);
    let camera = tank.app.world_mut().spawn((Camera3d::default(), towards)).id();
    let changes = |tank: &mut Tank| {
        let before = Inside::read(tank).unwrap().gas;
        tank.run(20);
        Inside::read(tank).unwrap().gas != before
    };
    tank.run(500);
    assert!(changes(&mut tank), "it burns while it is looked at");
    tank.app.world_mut().entity_mut(camera).insert(away);
    tank.run(4);
    assert!(!changes(&mut tank), "and rests while it is not");
    tank.app.world_mut().entity_mut(camera).insert(renzora_render_api::ReflectsParticles);
    assert!(changes(&mut tank), "but not where a mirror could show it");
    tank.app.world_mut().entity_mut(camera).remove::<renzora_render_api::ReflectsParticles>();
    tank.run(4);
    assert!(!changes(&mut tank));
    tank.app.world_mut().entity_mut(camera).insert(towards);
    tank.run(2);
    assert!(changes(&mut tank), "it burns again when it is looked at");
}

#[test]
fn a_script_sets_a_gas_by_name_without_starting_it_again() {
    let gas = Gas { enabled: true, ..default() };
    let values = [("gas.lift", 9.0), ("gas.resolution", 8.0), ("gas.nothing", 1.0), ("lift", 3.0), ("gas.heat", f32::NAN), ("gas.flame_color", 0.25)]
        .map(|(name, v)| (name.to_string(), Vec4::splat(v)));
    let set = gas.with_parameters(&values.into_iter().collect());
    assert_eq!(set.lift, 9.0);
    assert_eq!(set.flame_color, [0.25; 3]);
    assert_eq!(set.grid(), gas.grid());
    assert!(set.heat.is_finite());
    assert_eq!(gas.with_parameters(&default()), gas.sanitized());
}
