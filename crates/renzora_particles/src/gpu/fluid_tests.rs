//! Fluid emitters. The settings, the kernels' text and the backend rules are
//! tested on any machine; the solver itself needs a GPU, so those tests run
//! only with `RENZORA_GPU_TESTS=1`, like the rest of the engine's.

use std::sync::{Arc, Mutex};

use bevy::diagnostic::DiagnosticsStore;
use bevy::prelude::*;
use bevy::render::gpu_readback::{Readback, ReadbackComplete};
use bevy::render::render_resource::PollType;
use bevy::render::renderer::RenderDevice;
use renzora_physics_api::physics::{PhysicsBodyData, ResolvedCollider, ResolvedShape, TriMeshData};

use super::level::Level;
use super::codegen::{fluid_source, generate_with, GpuEmitterConfig, FLUID_KERNELS, LIBRARY};
use super::layout::PARTICLE_STRIDE;
use super::runtime::GpuEmitterLink;
use super::select::*;
use crate::asset::*;
use crate::compile::compile_graph;
use crate::fluid::*;
use crate::sim::{EffectSim, FrameInput, GpuStepPlan, SEEK_STEP};
use crate::tests::{f, graph, out_node, simple_effect, v3};

fn check(source: &str) {
    renzora_shader_api::wgsl::check(source).unwrap_or_else(|e| panic!("WGSL does not validate:\n{e}"));
}

fn fluid_effect() -> VfxAsset {
    let mut asset = simple_effect(&[], vec![], vec![]);
    asset.emitters[0].fluid.enabled = true;
    asset
}

// ── Settings ────────────────────────────────────────────────────────────

#[test]
fn an_effect_without_a_fluid_saves_as_it_did() {
    let plain = simple_effect(&[], vec![], vec![]);
    let text = write_vfx(&plain).unwrap();
    assert!(!text.contains("fluid"), "{text}");
    let mut wet = plain.clone();
    wet.emitters[0].fluid = Fluid { enabled: true, viscosity: 0.4, ..default() };
    let text = write_vfx(&wet).unwrap();
    assert_eq!(parse_vfx(&text).unwrap(), wet);
}

#[test]
fn only_a_liquids_look_can_change_without_a_replay() {
    let mut wet = fluid_effect();
    assert_eq!(without_looks(&simple_effect(&[], vec![], vec![])), None);
    let built = without_looks(&wet);
    assert!(built.is_some());
    wet.emitters[0].fluid.surface.clarity = 3.0;
    assert_eq!(without_looks(&wet), built);
    wet.emitters[0].fluid.viscosity = 0.9;
    assert_ne!(without_looks(&wet), built);
    // Drawing the particles instead needs their mesh, so it is a rebuild.
    let mut dots = fluid_effect();
    dots.emitters[0].fluid.surface.enabled = false;
    assert_ne!(without_looks(&dots), built);
}

#[test]
fn nonsense_settings_still_give_a_finite_solver() {
    let mad = Fluid {
        enabled: true,
        radius: f32::NAN,
        stiffness: 9.0,
        viscosity: -3.0,
        surface_tension: f32::INFINITY,
        iterations: 0,
        substeps: 900,
        surface: LiquidSurface { clarity: f32::NAN, cloudiness: 7.0, smoothing: f32::INFINITY, ..default() },
    };
    for radius in [f32::NAN, 0.0, -1.0, 1.0e9, MIN_FLUID_RADIUS, MAX_FLUID_RADIUS] {
        let p = GpuFluidParams::new(&Fluid { radius, ..mad }, 0);
        assert!(p.scale.is_finite() && p.kernel.is_finite() && p.tune.is_finite(), "{radius}: {p:?}");
        assert!(p.kernel.x > 0.0 && p.kernel.y < 0.0 && p.kernel.z > 0.0, "{radius}: {p:?}");
    }
    let s = mad.sanitized();
    assert_eq!((s.iterations, s.substeps), (1, MAX_FLUID_SUBSTEPS));
}

#[test]
fn the_grid_never_visits_a_cell_twice() {
    for capacity in [1, 64, 65, 1000, 40_000, MAX_FLUID_CAPACITY] {
        let table = table_size(capacity);
        let bits = grid_bits(table);
        assert!(table >= capacity.min(MAX_FLUID_CAPACITY) && table.is_power_of_two());
        assert_eq!(1u32 << bits.iter().sum::<u32>(), table);
        assert!(bits.iter().all(|b| *b >= 2), "{capacity}: {bits:?}");
        // The third level of the prefix sum is one block.
        assert!((table / 64).div_ceil(64) <= 64);
    }
}

// ── Steps ───────────────────────────────────────────────────────────────

#[test]
fn substeps_keep_the_time_the_births_and_their_indices() {
    let mut asset = fluid_effect();
    asset.emitters[0].graph.nodes[0].input_values.insert("spawn_rate".into(), f(1000.0));
    let (mut sim, _) = EffectSim::with_backends(&asset, &GpuCaps::all());
    // A 30 fps frame, a normal one, and a burst that must not be stepped.
    sim.step(1.0 / 30.0, &FrameInput::default());
    sim.step(SEEK_STEP, &FrameInput::default());
    sim.burst(7, &FrameInput::default());
    let mut plans = sim.emitters[0].gpu.as_ref().unwrap().plans.clone();
    let born: u32 = plans.iter().map(|p| p.spawn_count).sum();
    split_steps(&mut plans, 2, &mut FluidPace::default());
    assert_eq!(plans.len(), 4 + 2 + 1);
    let time: f32 = plans.iter().map(|p| p.dt).sum();
    assert!((time - 1.0 / 30.0 - SEEK_STEP).abs() < 1e-6);
    let mut next = 0;
    for p in &plans {
        assert_eq!(p.first_id, next);
        next += p.spawn_count;
        assert!(p.spawn_only || (p.dt - SEEK_STEP / 2.0).abs() < 1e-6);
    }
    assert_eq!(next, born);
    assert!(plans.last().unwrap().spawn_only);
}

/// Every step of a liquid is as long as the last, whatever the frames are, and
/// together they keep the frames' time.
#[test]
fn uneven_frames_are_stepped_evenly() {
    let plan = |dt: f32| GpuStepPlan {
        dt,
        emitter_time: 0.0,
        spawn_count: 3,
        first_id: 0,
        params: [Vec4::ZERO; crate::gpu::layout::MAX_GPU_PARAMS],
        frame: FrameInput::default(),
        wind: Vec3::ZERO,
        pushers: Default::default(),
        spawn_only: false,
    };
    // Frames in ms, the fewest and most steps a frame may take, and the step's
    // length as a part of the usual one.
    for (frames, few, most, part) in [
        // A hair under 60 to the second, so now and then one step is left out.
        (vec![16.4, 16.9, 16.5, 16.8], 1, 2, 1.0),
        (vec![18.0, 16.2, 19.5, 16.4, 21.0, 16.0], 1, 3, 1.0),
        (vec![33.0, 35.0, 31.0], 3, 5, 1.0),
        (vec![6.94], 0, 1, 1.0),
        // A tenth of the speed.
        (vec![1.7, 1.6], 0, 2, 0.25),
    ] {
        let mut pace = FluidPace::default();
        let (mut time, mut stepped, mut born) = (0.0, 0.0, 0);
        for k in 0..600 {
            let dt = frames[k % frames.len()] / 1000.0;
            let mut plans = vec![plan(dt)];
            split_steps(&mut plans, 2, &mut pace);
            let steps: Vec<f32> = plans.iter().filter(|p| !p.spawn_only).map(|p| p.dt).collect();
            assert!((few..=most).contains(&steps.len()), "{frames:?}: {} steps", steps.len());
            assert!(steps.iter().all(|s| (s - SEEK_STEP / 2.0 * part).abs() < 1e-7), "{frames:?}: {steps:?}");
            time += dt;
            stepped += steps.iter().sum::<f32>();
            born += plans.iter().map(|p| p.spawn_count).sum::<u32>();
            assert!((time - stepped).abs() < SEEK_STEP / 2.0 + 1e-3, "{frames:?}: {time} against {stepped}");
        }
        assert_eq!(born, 1800, "{frames:?}");
    }
}

// ── Kernels ─────────────────────────────────────────────────────────────

#[test]
fn the_solver_kernels_validate() {
    check(&fluid_source());
}

#[test]
fn the_apply_kernel_validates_and_evaluates_only_what_its_colliders_read() {
    for shape in ["collide/plane", "collide/sphere", "collide/box"] {
        for inside in [false, true] {
            for world in [false, true] {
                let node = VfxNode::new(2, shape)
                    .with("inside", PinValue::Bool(inside))
                    .with("world", PinValue::Bool(world));
                let noise = VfxNode::new(3, "force/curl_noise");
                let g = graph(vec![out_node(), node, noise], vec![Connection::new(3, "force", 1, "acceleration")]);
                let compiled = compile_graph(&g).unwrap();
                for space in [SimulationSpace::Local, SimulationSpace::World] {
                    let config = GpuEmitterConfig { fluid: true, ..GpuEmitterConfig::plain(space) };
                    let p = generate_with(&compiled, &config).unwrap();
                    check(&p.source);
                    let apply = p.source.split("fn fluid_apply").nth(1).expect("an apply kernel");
                    assert!(apply.contains("collide("), "{apply}");
                    assert!(!apply.contains("curl"), "the forces are update's: {apply}");
                }
            }
        }
    }
}

#[test]
fn the_kernels_of_a_fluid_in_the_level_validate() {
    for kill in [false, true] {
        let node = VfxNode::new(2, "collide/scene").with("kill", PinValue::Bool(kill));
        let compiled = compile_graph(&graph(vec![out_node(), node, VfxNode::new(3, "collide/plane")], vec![])).unwrap();
        for space in [SimulationSpace::Local, SimulationSpace::World] {
            let config = GpuEmitterConfig { fluid: true, ..GpuEmitterConfig::plain(space) };
            let p = generate_with(&compiled, &config).unwrap();
            check(&p.source);
            let (update, apply) = p.source.split_once("fn fluid_apply").expect("an apply kernel");
            assert!(update.contains("dead = true") && update.split("fn update").nth(1).unwrap().contains("level_move("));
            assert_eq!(apply.contains("level_move("), !kill, "a kill collider only kills");
            let plain = generate_with(&compiled, &GpuEmitterConfig::plain(space)).unwrap();
            assert!(!plain.source.contains("level"), "only a fluid is given the level");
        }
    }
}

#[test]
fn an_ordinary_emitter_carries_no_fluid_code() {
    let compiled = compile_graph(&graph(vec![out_node()], vec![])).unwrap();
    let p = generate_with(&compiled, &GpuEmitterConfig::plain(SimulationSpace::Local)).unwrap();
    assert!(!p.source.contains("fluid"));
    assert!(!LIBRARY.contains("fluid") && FLUID_KERNELS.contains("fluid_density"));
}

// ── Backend ─────────────────────────────────────────────────────────────

#[test]
fn a_fluid_runs_on_the_gpu_at_any_size_or_says_why_not() {
    let choose_for = |change: &dyn Fn(&mut Emitter), driven, two_d, caps: &GpuCaps| {
        let mut e = fluid_effect().emitters.remove(0);
        e.capacity = 100;
        change(&mut e);
        let compiled = compile_graph(&e.graph).unwrap();
        choose_in(&e, &compiled, driven, two_d, caps)
    };
    let caps = GpuCaps::all();
    assert_eq!(choose_for(&|_| {}, false, false, &caps).active, ActiveBackend::Gpu, "a small fluid still needs the solver");
    let refused = |change: &dyn Fn(&mut Emitter), driven, two_d, caps: &GpuCaps, why: &str| {
        let c = choose_for(change, driven, two_d, caps);
        assert_eq!(c.active, ActiveBackend::Cpu);
        assert!(c.fell_back, "{why}: the Console must say so");
        assert!(c.reason.as_deref().unwrap_or("").contains(why), "{why}: {:?}", c.reason);
    };
    refused(&|e| e.backend = Backend::Cpu, false, false, &caps, "set to CPU");
    refused(&|_| {}, false, true, &caps, "3D only");
    refused(&|_| {}, true, false, &caps, "sub-emitters");
    refused(&|e| e.sub_emitters.push(SubEmitter::default()), false, false, &caps, "sub-emitters");
    refused(&|e| e.render.facing = Facing::Ribbon, false, false, &caps, "ribbon");
    refused(&|e| e.capacity = MAX_FLUID_CAPACITY + 1, false, false, &caps, "fluid limit");
    refused(&|_| {}, false, false, &GpuCaps { fluid: false, ..caps }, "cannot bind");
    let in_level = |e: &mut Emitter| e.graph.nodes.push(VfxNode::new(9, "collide/scene"));
    assert_eq!(choose_for(&in_level, false, false, &caps).active, ActiveBackend::Gpu, "a fluid is given the level");
    refused(&in_level, false, false, &GpuCaps { level: false, ..caps }, "collide with the scene");
}

// ── The solver, on a GPU ────────────────────────────────────────────────

const RADIUS: f32 = 0.025;
const SPACING: f32 = 2.0 * RADIUS;

/// `count` particles dropped at once at rest density, as a block against one
/// wall of a closed box, whose floor is as wide as it takes for the liquid to
/// settle half a metre deep: 1 m for 4000.
pub(super) fn dam(count: u32, fluid: bool) -> VfxAsset {
    let floor = (count as f32 * SPACING.powi(3) / 0.5).sqrt();
    let (side, height) = (floor * 0.5, 1.0);
    let mut asset = simple_effect(
        &[
            ("spawn_rate", f(0.0)),
            ("burst_count", f(count as f32)),
            ("burst_cycles", f(1.0)),
            ("lifetime", f(1.0e6)),
            ("gravity", v3(0.0, -9.81, 0.0)),
        ],
        vec![
            VfxNode::new(2, "shape/box").with("size", v3(side, height, floor)),
            VfxNode::new(3, "math/add").with("b", v3(-0.5 * side, height * 0.5, 0.0)),
            VfxNode::new(4, "collide/box")
                .with("inside", PinValue::Bool(true))
                .with("center", v3(0.0, 50.0, 0.0))
                .with("size", v3(floor, 100.0, floor))
                .with("bounce", f(0.0))
                .with("friction", f(0.0)),
        ],
        vec![Connection::new(2, "position", 3, "a"), Connection::new(3, "value", 1, "position")],
    );
    let e = &mut asset.emitters[0];
    e.capacity = count;
    e.backend = Backend::Gpu;
    e.fluid = Fluid { enabled: fluid, radius: RADIUS, ..default() };
    asset
}

/// One frame, and the GPU's part of it. Nothing paces these frames to a
/// display, so left alone they queue up faster than they are drawn.
pub(super) fn step(app: &mut App) {
    app.update();
    let device = app.world().resource::<RenderDevice>();
    device.poll(PollType::wait_indefinitely()).expect("the GPU answers");
}

pub(super) struct Tank {
    pub(super) app: App,
}

impl Tank {
    pub(super) fn new(asset: VfxAsset) -> Option<Self> {
        let app = renzora_test_harness::gpu_app_with(|app| {
            app.add_plugins((crate::ParticlesPlugin, bevy::render::diagnostic::RenderDiagnosticsPlugin));
        })?;
        Some(Self::with(app, asset))
    }

    /// `asset` playing in an app that has the plugins already.
    pub(super) fn with(mut app: App, asset: VfxAsset) -> Self {
        renzora_test_harness::with_manual_time(&mut app, 60.0);
        let handle = app.world_mut().resource_mut::<Assets<VfxAsset>>().add(asset);
        app.world_mut().spawn(crate::from_handle(handle));
        Self { app }
    }

    pub(super) fn run(&mut self, frames: usize) {
        for _ in 0..frames {
            step(&mut self.app);
        }
    }

    /// Run until something is born: nothing is until the kernels have compiled,
    /// however many frames that takes.
    pub(super) fn start(&mut self) {
        let begun = std::time::Instant::now();
        self.run(10);
        while self.particles().is_empty() {
            assert!(begun.elapsed().as_secs() < 30, "the emitter never started");
        }
    }

    /// How long each frame from here on takes, in milliseconds.
    fn frame_time(&mut self, ms: f32) {
        let took = std::time::Duration::from_secs_f32(ms / 1000.0);
        self.app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(took));
    }

    /// Put the effect at `place`.
    pub(super) fn place(&mut self, place: Transform) {
        let world = self.app.world_mut();
        let effect = world.query_filtered::<Entity, With<crate::component::ParticlePlayback>>().single(world).expect("one effect");
        world.entity_mut(effect).insert(place);
    }

    fn print_times(&mut self, count: u32) {
        self.run(240);
        let mut ms = Vec::new();
        for _ in 0..200 {
            self.run(1);
            let store = self.app.world().resource::<DiagnosticsStore>();
            let gpu = store.iter().find(|d| d.path().as_str().ends_with("particles_gpu/elapsed_gpu"));
            ms.extend(gpu.and_then(|d| d.value()));
        }
        ms.sort_by(f64::total_cmp);
        // Another program's work on the same card lands inside the reading, so
        // the median says how busy the card was and the low end what this cost.
        let at = |part: f64| ms.get((ms.len() as f64 * part) as usize).copied().unwrap_or(f64::NAN);
        println!("{count} particles: {:.2} ms of GPU a frame at best, 10% {:.2}, median {:.2}", at(0.0), at(0.1), at(0.5));
    }

    /// Live particles' positions and velocities.
    pub(super) fn particles(&mut self) -> Vec<(Vec3, Vec3)> {
        let world = self.app.world_mut();
        let pool = world.query::<&GpuEmitterLink>().single(world).expect("one GPU emitter").particles.clone();
        let got: Arc<Mutex<Option<Vec<u8>>>> = default();
        let sink = got.clone();
        let reader = world
            .spawn(Readback::buffer(pool))
            .observe(move |e: On<ReadbackComplete>| *sink.lock().unwrap() = Some(e.data.clone()))
            .id();
        // By the clock and not by frames: nothing paces these frames to a
        // display, so the GPU may have seconds of them still to do.
        let begun = std::time::Instant::now();
        while begun.elapsed().as_secs() < 20 {
            step(&mut self.app);
            if got.lock().unwrap().is_some() {
                break;
            }
        }
        self.app.world_mut().despawn(reader);
        let data = got.lock().unwrap().take().expect("the pool came back");
        data.chunks_exact(PARTICLE_STRIDE as usize)
            .map(|p| std::array::from_fn::<f32, 8, _>(|i| f32::from_le_bytes(p[i * 4..i * 4 + 4].try_into().unwrap())))
            // Free is below zero; zero is a pool the reset has not reached yet.
            .filter(|p| p[7] > 0.0)
            .map(|p| (Vec3::new(p[0], p[1], p[2]), Vec3::new(p[4], p[5], p[6])))
            .collect()
    }
}

fn mean(values: impl Iterator<Item = f32>) -> f32 {
    let (n, sum) = values.fold((0, 0.0), |(n, s), v| (n + 1, s + v));
    sum / n as f32
}

/// The density the solver holds to 1, summed over every pair, for the
/// particles deep enough to have neighbours all round.
fn inner_density(at: &[Vec3]) -> f32 {
    let p = GpuFluidParams::new(&Fluid { radius: RADIUS, ..default() }, at.len() as u32);
    let h = p.scale.x;
    let top = at.iter().map(|x| x.y).fold(0.0, f32::max);
    let inner = |x: &&Vec3| x.x.abs() < 0.5 - h && x.z.abs() < 0.5 - h && x.y > h && x.y < top - h;
    mean(at.iter().filter(inner).map(|x| {
        at.iter().map(|y| x.distance_squared(*y)).filter(|r2| *r2 < p.scale.y).map(|r2| p.kernel.x * (p.scale.y - r2).powi(3)).sum()
    }))
}

#[test]
fn a_dam_break_settles_into_a_level_pool() {
    const COUNT: u32 = 4000;
    let Some(mut tank) = Tank::new(dam(COUNT, true)) else { return };
    tank.run(600);
    let pool = tank.particles();
    assert_eq!(pool.len(), COUNT as usize, "every particle born and none lost");
    assert!(pool.iter().all(|(x, v)| x.is_finite() && v.is_finite()));
    let e = 1e-3;
    assert!(
        pool.iter().all(|(x, _)| x.x.abs() <= 0.5 + e && x.z.abs() <= 0.5 + e && x.y >= -e),
        "the box holds the liquid"
    );
    let at: Vec<Vec3> = pool.iter().map(|p| p.0).collect();
    let density = inner_density(&at);
    let height = mean(at.iter().map(|x| x.y));
    let (left, right) = (
        mean(at.iter().filter(|x| x.x < 0.0).map(|x| x.y)),
        mean(at.iter().filter(|x| x.x >= 0.0).map(|x| x.y)),
    );
    let speed = mean(pool.iter().map(|p| p.1.length()));
    println!("density {density:.3}, mean height {height:.3}, left {left:.3} right {right:.3}, mean speed {speed:.3}");
    // Without the walls' own density (fluid_walls.wgsl) the lowest layer held
    // 1.8 times what it should.
    let lowest = at.iter().filter(|x| x.y < 2.0 * SPACING).count() as f32 / 800.0;
    assert!((0.8..1.25).contains(&lowest), "packed at the floor: {lowest}");
    // 4000 particles at rest spacing fill the 1 m floor half a metre deep.
    assert!((0.9..1.15).contains(&density), "density {density}");
    assert!((0.2..0.3).contains(&height), "mean height {height}");
    assert!((left - right).abs() < 0.03, "level: {left} against {right}");
    assert!(speed < 0.05, "at rest, and not simmering: {speed}");
}

#[test]
fn the_same_dam_without_the_fluid_lies_flat() {
    let Some(mut tank) = Tank::new(dam(4000, false)) else { return };
    tank.run(600);
    let height = mean(tank.particles().iter().map(|(x, _)| x.y));
    assert!(height < 0.01, "ordinary particles do not stack: {height}");
}

#[test]
fn a_pool_born_at_one_point_spreads_without_blowing_up() {
    let mut asset = dam(4000, true);
    asset.emitters[0].graph.connections.clear();
    let Some(mut tank) = Tank::new(asset) else { return };
    tank.run(600);
    let pool = tank.particles();
    assert_eq!(pool.len(), 4000);
    assert!(pool.iter().all(|(x, v)| x.is_finite() && v.length() < 20.0));
    let height = mean(pool.iter().map(|(x, _)| x.y));
    println!("born at a point: mean height {height:.3}");
    assert!((0.1..1.0).contains(&height), "{height}");
}

#[test]
fn the_water_preset_fills_its_tank() {
    let preset = crate::presets::PRESETS.iter().find(|p| p.name == "Water").unwrap();
    let Some(mut tank) = Tank::new(parse_vfx(preset.source).unwrap()) else { return };
    // The jet near its nozzle, above anything that splashes up from the floor.
    // It leaves level, 0.225 m either side of the middle, so what is much
    // wider or higher has been thrown.
    // Nothing is born until the kernels have compiled, however long that takes.
    let begun = std::time::Instant::now();
    tank.run(10);
    while tank.particles().is_empty() {
        assert!(begun.elapsed().as_secs() < 30, "the emitter never started");
    }
    tank.run(30);
    let jet: Vec<_> = tank.particles().into_iter().filter(|(x, _)| x.y > 1.3).collect();
    let thrown = jet.iter().filter(|(x, _)| x.z.abs() > 0.35 || x.y > 2.2).count() as f32 / jet.len() as f32;
    let sideways = mean(jet.iter().map(|(_, v)| v.z.abs()));
    println!("water: {:.1}% of the jet thrown, {sideways:.3} m/s sideways", thrown * 100.0);
    assert!(thrown < 0.02, "the jet sprays: {thrown}");
    tank.run(900);
    let pool = tank.particles();
    assert!((14_000..18_000).contains(&pool.len()), "{}", pool.len());
    assert!(pool.iter().all(|(x, v)| x.is_finite() && v.is_finite() && x.y > -1e-3));
    let height = mean(pool.iter().map(|(x, _)| x.y));
    println!("water: {} alive, mean height {height:.3}", pool.len());
    assert!((0.3..0.8).contains(&height), "{height}");
}

// ── In a level ──────────────────────────────────────────────────────────

/// A sheet of no thickness from `corner` along `u` and `v`, cut `n` by `n`.
fn sheet(mesh: &mut TriMeshData, corner: Vec3, u: Vec3, v: Vec3, n: u32) {
    let base = mesh.vertices.len() as u32;
    let row = n + 1;
    for j in 0..row {
        for i in 0..row {
            mesh.vertices.push(corner + u * (i as f32 / n as f32) + v * (j as f32 / n as f32));
        }
    }
    for j in 0..n {
        for i in 0..n {
            let a = base + j * row + i;
            mesh.indices.extend([[a, a + 1, a + row + 1], [a, a + row + 1, a + row]]);
        }
    }
}

/// An open box standing on y = 0, `half` from its middle to its walls, all of
/// it sheets.
fn basin(half: f32) -> ResolvedCollider {
    let mut mesh = TriMeshData::default();
    let (w, h) = (2.0 * half, 3.0);
    let low = Vec3::new(-half, 0.0, -half);
    sheet(&mut mesh, low, Vec3::X * w, Vec3::Z * w, 9);
    for (corner, along) in [(low, Vec3::X), (low, Vec3::Z), (-low, Vec3::NEG_X), (-low, Vec3::NEG_Z)] {
        sheet(&mut mesh, corner, along * w, Vec3::Y * h, 2);
    }
    ResolvedCollider::new(ResolvedShape::TriMesh(Arc::new(mesh)))
}

/// `asset` with its box swapped for the level.
fn in_level(mut asset: VfxAsset, space: SimulationSpace) -> VfxAsset {
    let e = &mut asset.emitters[0];
    e.space = space;
    e.graph.nodes.retain(|n| n.node_type != "collide/box");
    e.graph.nodes.push(VfxNode::new(4, "collide/scene").with("bounce", f(0.0)).with("friction", f(0.0)));
    asset
}

#[test]
fn a_dam_break_in_a_level_of_thin_walls_stays_in_and_settles() {
    const COUNT: u32 = 4000;
    const HALF: f32 = 0.55;
    // Turned and far from the origin, so a Local emitter's trip to the world
    // and back is held to account.
    let place = Transform::from_xyz(30.0, -7.0, 12.0).with_rotation(Quat::from_rotation_y(0.6));
    for space in [SimulationSpace::Local, SimulationSpace::World] {
        let Some(mut tank) = Tank::new(in_level(dam(COUNT, true), space)) else { return };
        tank.place(place);
        tank.app.world_mut().spawn((basin(HALF), place));
        tank.start();
        tank.run(600);
        let pool = tank.particles();
        assert_eq!(pool.len(), COUNT as usize);
        let home = place.compute_affine().inverse();
        let at: Vec<Vec3> = pool
            .iter()
            .map(|(x, _)| if space == SimulationSpace::World { home.transform_point3(*x) } else { *x })
            .collect();
        let out = at.iter().filter(|x| x.x.abs() > HALF || x.z.abs() > HALF || x.y < 0.0).count();
        let height = mean(at.iter().map(|x| x.y));
        let (left, right) = (
            mean(at.iter().filter(|x| x.x < 0.0).map(|x| x.y)),
            mean(at.iter().filter(|x| x.x >= 0.0).map(|x| x.y)),
        );
        let speed = mean(pool.iter().map(|p| p.1.length()));
        println!("{space:?}: {out} out, mean height {height:.3}, left {left:.3} right {right:.3}, speed {speed:.3}");
        assert_eq!(out, 0, "{space:?}: through a wall");
        // Half a cubic metre on 1.21 square metres is 0.41 m deep.
        assert!((0.17..0.25).contains(&height), "{space:?}: mean height {height}");
        assert!((left - right).abs() < 0.03, "{space:?}: {left} against {right}");
        assert!(speed < 0.05, "{space:?}: {speed}");
    }
}

#[test]
fn a_fast_jet_does_not_go_through_a_sheet() {
    let mut asset = in_level(dam(4000, true), SimulationSpace::World);
    let out = &mut asset.emitters[0].graph.nodes[0];
    out.input_values.insert("velocity".into(), v3(30.0, 0.0, 0.0));
    let Some(mut tank) = Tank::new(asset) else { return };
    let mut mesh = TriMeshData::default();
    sheet(&mut mesh, Vec3::new(1.5, -20.0, -20.0), Vec3::Y * 40.0, Vec3::Z * 40.0, 1);
    let wall = ResolvedCollider::new(ResolvedShape::TriMesh(Arc::new(mesh)));
    tank.app.world_mut().spawn((wall, Transform::default()));
    tank.start();
    tank.run(40);
    let pool = tank.particles();
    let furthest = pool.iter().map(|(x, _)| x.x).fold(f32::MIN, f32::max);
    println!("jet: furthest {furthest:.3}");
    assert!(furthest > 1.3 && furthest < 1.5, "{furthest}");
}

#[test]
fn a_liquid_notices_the_level_change_and_ignores_what_moves() {
    let mut asset = in_level(dam(4000, true), SimulationSpace::World);
    // Rough, or with nothing round it the liquid runs off the edge.
    asset.emitters[0].graph.nodes.last_mut().unwrap().input_values.insert("friction".into(), f(1.0));
    let Some(mut tank) = Tank::new(asset) else { return };
    let floor = || ResolvedCollider::new(ResolvedShape::Cuboid { half_extents: Vec3::new(20.0, 0.5, 20.0) });
    let at = |y: f32| Transform::from_xyz(0.0, y - 0.5, 0.0);
    let world = tank.app.world_mut();
    let upper = world.spawn((floor(), at(0.0))).id();
    world.spawn((floor(), at(-3.0)));
    // A trigger volume and a loose crate's collider, neither of which holds it.
    world.spawn((ResolvedCollider { sensor: true, ..floor() }, at(0.5)));
    world.spawn((floor(), at(0.4), PhysicsBodyData::default()));
    tank.start();
    // Six seconds in one go, which must not outrun what was gathered of the
    // level.
    let world = tank.app.world_mut();
    world.query::<&mut crate::component::ParticlePlayback>().single_mut(world).unwrap().seek(6.0);
    tank.run(120);
    let lowest = |pool: &[(Vec3, Vec3)]| pool.iter().map(|(x, _)| x.y).fold(f32::MAX, f32::min);
    let pool = tank.particles();
    assert_eq!(pool.len(), 4000);
    let (low, mean_y) = (lowest(&pool), mean(pool.iter().map(|(x, _)| x.y)));
    assert!((0.0..0.05).contains(&low) && mean_y < 0.2, "on the upper floor: {low}, {mean_y}");
    tank.app.world_mut().despawn(upper);
    tank.run(120);
    let pool = tank.particles();
    let (low, mean_y) = (lowest(&pool), mean(pool.iter().map(|(x, _)| x.y)));
    assert!((-3.0..-2.95).contains(&low) && mean_y < -2.8, "on the lower one: {low}, {mean_y}");
}

/// Two metres deep, a pool gives under its own weight, by how much depending on
/// the step. With steps cut from uneven frames it rose and fell by 57 mm.
#[test]
fn a_deep_pool_lies_still_when_frames_are_uneven() {
    let mut asset = dam(8000, true);
    let nodes = &mut asset.emitters[0].graph.nodes;
    // A column one metre wide, filled two metres deep from the start.
    for (id, pin, value) in [
        (2, "size", v3(0.98, 2.0, 0.48)),
        (3, "b", v3(0.0, 1.0, 0.0)),
        (4, "size", v3(1.0, 100.0, 0.5)),
    ] {
        nodes.iter_mut().find(|n| n.id == id).unwrap().input_values.insert(pin.into(), value);
    }
    let Some(mut tank) = Tank::new(asset) else { return };
    tank.start();
    let times = [18.0, 16.2, 19.5, 16.4, 17.9, 16.5, 21.0, 16.0];
    let frame = |tank: &mut Tank, k: usize| {
        tank.frame_time(times[k % times.len()]);
        tank.run(1);
    };
    for k in 0..500 {
        frame(&mut tank, k);
    }
    let (mut lo, mut hi, mut speed) = (f32::MAX, f32::MIN, 0.0);
    for k in 0..24 {
        frame(&mut tank, k);
        let pool = tank.particles();
        let mut ys: Vec<f32> = pool.iter().map(|(x, _)| x.y).collect();
        ys.sort_by(f32::total_cmp);
        let level = ys[ys.len() * 98 / 100];
        (lo, hi) = (lo.min(level), hi.max(level));
        speed += mean(pool.iter().map(|(_, v)| v.length())) / 24.0;
    }
    println!("deep: level {hi:.3}, swing {:.1} mm, speed {speed:.4}", (hi - lo) * 1000.0);
    assert!(hi - lo < 0.004 && speed < 0.015, "swing {} m, speed {speed}", hi - lo);
}

/// A tank in World space is a container: turned, its liquid runs to the low
/// side and lies level in the world, and is carried along when it is moved.
#[test]
fn a_liquid_stays_level_in_a_tank_that_is_turned_and_moved() {
    const COUNT: u32 = 4000;
    let mut asset = dam(COUNT, true);
    asset.emitters[0].space = SimulationSpace::World;
    let Some(mut tank) = Tank::new(asset) else { return };
    tank.start();
    tank.run(240);
    let tilt = |t: f32| Transform::from_rotation(Quat::from_rotation_z(t.to_radians()));
    let check = |tank: &mut Tank, place: Transform, what: &str| {
        let pool = tank.particles();
        assert_eq!(pool.len(), COUNT as usize, "{what}: some died");
        let home = place.compute_affine().inverse();
        let out = pool.iter().map(|(x, _)| home.transform_point3(*x)).filter(|x| x.x.abs() > 0.51 || x.z.abs() > 0.51 || x.y < -0.01).count();
        // The surface: the highest particle of each column, away from the walls.
        let x0 = mean(pool.iter().map(|(x, _)| x.x));
        let top = |lo: f32, hi: f32| {
            pool.iter().filter(|(x, _)| (lo..hi).contains(&(x.x - x0))).map(|(x, _)| x.y).fold(f32::MIN, f32::max)
        };
        let (left, right) = (top(-0.3, -0.1), top(0.1, 0.3));
        let speed = mean(pool.iter().map(|(_, v)| v.length()));
        println!("{what}: {out} out, surface {left:.3} {right:.3}, speed {speed:.3}");
        (out, (left - right).abs(), speed)
    };
    // Turned by hand, over a second.
    for k in 1..=60 {
        tank.place(tilt(k as f32 * 0.5));
        tank.run(1);
    }
    check(&mut tank, tilt(30.0), "just tilted");
    tank.run(400);
    let (out, slope, speed) = check(&mut tank, tilt(30.0), "tilted");
    // Glued to the tank it would slope by 0.23 over this width.
    assert!(out == 0 && slope < 0.06 && speed < 0.2);

    // A quarter turn typed into the inspector, and a drag across the room.
    let far = Transform::from_xyz(3.0, 1.0, 0.0);
    tank.place(tilt(-30.0));
    tank.run(5);
    check(&mut tank, tilt(-30.0), "snapped over");
    for k in 1..=30 {
        tank.place(Transform::from_translation(far.translation * (k as f32 / 30.0)));
        tank.run(1);
    }
    check(&mut tank, far, "just moved");
    tank.run(400);
    let (out, slope, speed) = check(&mut tank, far, "moved");
    assert!(out == 0 && slope < 0.06 && speed < 0.2);
}

/// [`fluid_frame_times`] with the tank made of the level's triangles.
#[test]
fn level_frame_times() {
    for count in [20_000, 100_000] {
        let floor = (count as f32 * SPACING.powi(3) / 0.5).sqrt();
        let Some(mut tank) = Tank::new(in_level(dam(count, true), SimulationSpace::World)) else { return };
        tank.app.world_mut().spawn((basin(floor * 0.5 + 0.05), Transform::default()));
        tank.print_times(count);
    }
}

/// The Pouring Water effect in a real level, whose detail no made-up one has:
/// `RENZORA_LEVEL_TRIANGLES` names a file of world triangles, nine little-endian
/// floats each, and `RENZORA_LEVEL_AT` where to pour, as `x,y,z`.
#[test]
fn pouring_water_in_a_given_level() {
    let Ok(file) = std::env::var("RENZORA_LEVEL_TRIANGLES") else { return };
    let at = std::env::var("RENZORA_LEVEL_AT").unwrap_or_default();
    let at: Vec<f32> = at.split(',').filter_map(|v| v.trim().parse().ok()).collect();
    let at = <[f32; 3]>::try_from(at).map(Vec3::from_array).unwrap_or_default();
    let bytes = std::fs::read(file).expect("the triangles");
    let vertices: Vec<Vec3> = bytes
        .chunks_exact(12)
        .map(|v| Vec3::from_array(std::array::from_fn(|i| f32::from_le_bytes(v[i * 4..i * 4 + 4].try_into().unwrap()))))
        .collect();
    let indices = (0..vertices.len() as u32 / 3).map(|t| [t * 3, t * 3 + 1, t * 3 + 2]).collect();
    let mesh = TriMeshData { vertices, indices };

    let preset = crate::presets::PRESETS.iter().find(|p| p.name == "Pouring Water").unwrap();
    let Some(mut tank) = Tank::new(parse_vfx(preset.source).unwrap()) else { return };
    tank.place(Transform::from_translation(at));
    tank.app.world_mut().spawn((ResolvedCollider::new(ResolvedShape::TriMesh(Arc::new(mesh))), Transform::default()));
    tank.start();
    tank.run(500);
    tank.print_times(22_000);

    let pool = tank.particles();
    let world = tank.app.world_mut();
    let Level::Ready(words) = world.query::<&GpuEmitterLink>().single(world).unwrap().level.clone() else { panic!() };
    // How many share a smoothing radius: a crowd costs the solver its square.
    let h = 0.12f32;
    let mut cells = std::collections::HashMap::<IVec3, Vec<Vec3>>::new();
    for (x, _) in &pool {
        cells.entry((*x / h).floor().as_ivec3()).or_default().push(*x);
    }
    let mut fullest: Vec<(usize, IVec3)> = cells.iter().map(|(c, v)| (v.len(), *c)).collect();
    fullest.sort_by_key(|c| std::cmp::Reverse(c.0));
    println!("{} cells, fullest {:?}", cells.len(), &fullest[..8]);
    let mut read: Vec<u32> = pool.iter().map(|(x, _)| super::level::listed(&words, *x)).collect();
    read.sort_unstable();
    let mut low: Vec<f32> = pool.iter().map(|(x, _)| x.y).collect();
    low.sort_by(f32::total_cmp);
    let n = pool.len();
    println!(
        "{n} alive, triangles read: median {}, 90% {}, most {}; lowest {:.2}, 1% {:.2}, median {:.2}; speed {:.2}; {} MB",
        read[n / 2], read[n * 9 / 10], read[n - 1], low[0], low[n / 100], low[n / 2],
        mean(pool.iter().map(|(_, v)| v.length())), words.len() >> 18,
    );
}

/// Prints the GPU time of a frame; asserts nothing, since it depends on the
/// card and on what else is using it.
#[test]
fn fluid_frame_times() {
    for count in [20_000, 50_000, 100_000] {
        let Some(mut tank) = Tank::new(dam(count, true)) else { return };
        tank.print_times(count);
    }
}
