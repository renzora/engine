//! The gas solver's render-world half: each gas emitter's grids, the kernels
//! that step them (`gas.wgsl`), and the light in them. `super::gas_draw` draws
//! what comes out.
//!
//! It runs once a frame, after the particles have stepped and before any camera
//! draws. The particles are read where the frame left them, so every step of a
//! frame is fed from the same places: at most [`MAX_GAS_STEPS`] a thirtieth of a
//! second long, which nobody sees.
//!
//! A seek or an edit replays the particles from the start but not the gas,
//! which would be hundreds of solves. It starts again from clear air and fills
//! in as the effect plays on.

use std::collections::HashMap;
use std::num::NonZeroU64;

use bevy::asset::AssetId;
use bevy::camera::visibility::RenderLayers;
use bevy::light::{Atmosphere, GlobalAmbientLight};
use bevy::math::{UVec3, UVec4};
use bevy::prelude::*;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{
    sampler, storage_buffer_read_only_sized, storage_buffer_sized, texture_3d, texture_storage_3d, uniform_buffer,
};
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, Buffer, BufferDescriptor, BufferUsages,
    CachedComputePipelineId, ComputePass, ComputePassDescriptor, ComputePipeline, DynamicUniformBuffer, Extent3d, FilterMode,
    PipelineCache, Sampler, SamplerBindingType, SamplerDescriptor, ShaderStages, ShaderType, StorageTextureAccess, Texture,
    TextureDescriptor, TextureDimension, TextureFormat, TextureSampleType, TextureUsages, TextureView, TextureViewDescriptor,
    UniformBuffer,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderGraph, RenderGraphSystems, RenderQueue};
use bevy::render::storage::{GpuShaderBuffer, ShaderBuffer};
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderSystems};

use super::layout::PARTICLE_STRIDE;
use super::render::queue;
use super::runtime::GpuEmitterLink;
use crate::gas::{Gas, GasFrame, GasGrid, GasLight, GasUniform, MAX_GAS_STEPS};

pub(super) const FORMAT: TextureFormat = TextureFormat::Rgba16Float;
/// Workgroup edge of the grid kernels.
const EDGE: u32 = 4;
/// `BLOCK` in `gas.wgsl`. Every side of the grid is a multiple of it.
const BLOCK: u32 = 4;
/// Rounds on the smallest pressure grid, which is a few cells across.
const COARSEST_ROUNDS: usize = 8;

pub fn gas_source() -> &'static str {
    include_str!("gas.wgsl")
}

/// The kernels by entry point. The order is the one [`Kernel`] counts in.
const KERNELS: [&str; 21] = [
    "scatter", "gather", "carry", "sharpen", "react", "turning", "force", "move_air", "gathering", "relax_red", "relax_black",
    "coarsen", "refine", "settle", "light", "spread_x", "spread_y", "spread_z", "empty", "reach", "forget",
];

#[derive(Clone, Copy)]
enum Kernel {
    Scatter,
    Gather,
    Carry,
    Sharpen,
    React,
    Turning,
    Force,
    MoveAir,
    Gathering,
    RelaxRed,
    RelaxBlack,
    Coarsen,
    Refine,
    Settle,
    Light,
    SpreadX,
    SpreadY,
    SpreadZ,
    Empty,
    Reach,
    Forget,
}

#[derive(Resource, Clone)]
struct GasShader(Handle<Shader>);

/// What the tests look at: the newest gas's grids, and why a pipeline failed.
/// The render world is out of their reach, being on a thread of its own.
#[cfg(test)]
#[derive(Resource, Clone, Default)]
pub(super) struct GasProbe(pub std::sync::Arc<std::sync::Mutex<Probed>>);

#[cfg(test)]
#[derive(Default)]
pub(super) struct Probed {
    pub grids: Option<(GasGrid, Texture, Buffer, Buffer)>,
    pub broken: String,
}

#[cfg(test)]
fn probe(probe: Res<GasProbe>, gases: Res<Gases>, cache: Res<PipelineCache>) {
    use bevy::render::render_resource::{CachedPipelineState, PipelineDescriptor};
    let label = |d: &PipelineDescriptor| match d {
        PipelineDescriptor::RenderPipelineDescriptor(d) => d.label.clone(),
        PipelineDescriptor::ComputePipelineDescriptor(d) => d.label.clone(),
        PipelineDescriptor::MeshPipelineDescriptor(d) => d.label.clone(),
    };
    let mut probed = probe.0.lock().unwrap();
    probed.grids = gases
        .list
        .values()
        .filter_map(|g| g.volume.as_ref())
        .find(|v| v.filled)
        .map(|v| (v.grid, v.gas.texture.clone(), v.pressure.clone(), v.wanted.clone()));
    let stuck = cache.pipelines().filter(|p| !matches!(p.state, CachedPipelineState::Ok(_)));
    probed.broken = stuck.map(|p| format!("\n{:?}: {:?}", label(&p.descriptor), p.state)).collect();
}

/// Register the solver. The picture is registered by `super::gas_draw`.
pub(super) fn build(app: &mut App) {
    if app.get_sub_app(RenderApp).is_none() {
        return;
    }
    let Some(mut shaders) = app.world_mut().get_resource_mut::<Assets<Shader>>() else { return };
    let shader =
        GasShader(shaders.add(renzora_shader_api::shader_source::shader(gas_source().to_string(), "renzora_particles/gpu/gas.wgsl")));
    #[cfg(test)]
    let shared = app.world_mut().get_resource_or_insert_with(GasProbe::default).clone();
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
    #[cfg(test)]
    render_app.insert_resource(shared).add_systems(Render, probe.in_set(RenderSystems::Cleanup));
    render_app
        .insert_resource(shader)
        .init_resource::<Gases>()
        .add_systems(ExtractSchedule, extract_gases)
        .add_systems(Render, prepare_gases.in_set(RenderSystems::PrepareResources))
        .add_systems(
            RenderGraph,
            solve
                .in_set(RenderGraphSystems::Render)
                .after(super::render::dispatch)
                .before(bevy::core_pipeline::schedule::camera_driver),
        );
}

/// One emitter's gas as the render world keeps it between frames.
pub(super) struct RenderGas {
    pub gas: Gas,
    pub frame: GasFrame,
    pub light: GasLight,
    pub world: Mat4,
    pub layers: RenderLayers,
    pub visible: bool,
    pub volume: Option<GasVolume>,
    particles: AssetId<ShaderBuffer>,
    capacity: u32,
    last_frame: u64,
    reset: bool,
    seen: bool,
}

#[derive(Resource, Default)]
pub(super) struct Gases {
    pub list: HashMap<Entity, RenderGas>,
    shared: Option<Shared>,
    records: DynamicUniformBuffer<GasUniform>,
}

pub(super) type SunItem<'a> = (&'a DirectionalLight, &'a GlobalTransform, &'a InheritedVisibility, Option<&'a RenderLayers>);

/// The light an effect on `layers` stands in: the brightest sun it shares a
/// layer with, and a sky to go with it. `atmosphere` is whether the scene has
/// one, whose air takes from a low sun as it does on everything else.
pub(super) fn light_on<'a>(
    layers: &RenderLayers,
    suns: impl Iterator<Item = SunItem<'a>>,
    ambient: Option<&GlobalAmbientLight>,
    atmosphere: bool,
) -> GasLight {
    let brightest = suns
        .filter(|(sun, _, visible, on)| visible.get() && sun.illuminance > 0.0 && on.cloned().unwrap_or_default().intersects(layers))
        .max_by(|a, b| a.0.illuminance.total_cmp(&b.0.illuminance));
    let mut light = GasLight::default();
    if let Some(ambient) = ambient {
        light.sky += ambient.color.to_linear().to_vec3() * ambient.brightness;
    }
    if let Some((sun, at, _, _)) = brightest {
        light.to_sun = Vec3::from(at.back());
        // One that has set is still in the scene, shining up through the ground.
        let risen = ((light.to_sun.y + 0.05) / 0.1).clamp(0.0, 1.0);
        light.sun = sun.color.to_linear().to_vec3() * sun.illuminance * risen;
        // A clear sky is about this share of the sun, and blue. The real one is
        // the camera's, which a volume shared by every camera cannot read.
        light.sky += Vec3::new(0.65, 0.8, 1.0) * sun.illuminance * 0.05 * light.to_sun.y.max(0.0).sqrt();
        if atmosphere {
            light.sun *= through_air(light.to_sun.y);
        }
    }
    light
}

/// The share of a sun this high (the sine of its elevation) that the Earth's air
/// lets through at a red, a green and a blue. An evening sun is a third as
/// bright as at noon and orange, and smoke lit by it without this was white
/// against the walls round it.
fn through_air(height: f32) -> Vec3 {
    // How much air is in the way, 1 straight up (Kasten and Young 1989).
    let height = height.clamp(0.0, 1.0);
    let degrees = height.asin().to_degrees();
    let mass = 1.0 / (height + 0.505_72 * (degrees + 6.079_95).powf(-1.6364));
    (-mass * Vec3::new(0.06, 0.12, 0.28)).exp()
}

#[allow(clippy::type_complexity)]
fn extract_gases(
    mut gases: ResMut<Gases>,
    links: Extract<Query<(Entity, &GpuEmitterLink, &GlobalTransform, &InheritedVisibility, Option<&RenderLayers>)>>,
    suns: Extract<Query<(&DirectionalLight, &GlobalTransform, &InheritedVisibility, Option<&RenderLayers>)>>,
    ambient: Extract<Option<Res<GlobalAmbientLight>>>,
    skies: Extract<Query<(), With<Atmosphere>>>,
) {
    let atmosphere = !skies.is_empty();
    for g in gases.list.values_mut() {
        g.seen = false;
    }
    for (entity, link, at, visible, layers) in &links {
        let Some((gas, frame)) = &link.gas else { continue };
        let layers = layers.cloned().unwrap_or_default();
        let g = gases.list.entry(entity).or_insert_with(|| RenderGas {
            gas: *gas,
            frame: *frame,
            light: GasLight::default(),
            world: Mat4::IDENTITY,
            layers: layers.clone(),
            visible: true,
            volume: None,
            particles: link.particles.id(),
            capacity: link.capacity,
            last_frame: 0,
            reset: false,
            seen: true,
        });
        g.seen = true;
        g.gas = *gas;
        g.frame = *frame;
        // A batch already taken has nothing more to run.
        if link.frame == g.last_frame {
            g.frame.steps = 0;
        }
        g.last_frame = link.frame;
        g.reset |= link.reset;
        g.world = at.to_matrix();
        g.visible = visible.get();
        g.light = light_on(&layers, suns.iter(), ambient.as_deref(), atmosphere);
        g.layers = layers;
    }
    gases.list.retain(|_, g| g.seen);
}

/// `Level` in `gas.wgsl`.
#[derive(Clone, Copy, Default, ShaderType)]
struct LevelUniform {
    fine: UVec4,
    coarse: UVec4,
}

/// What every gas shares, made the first time there is one.
struct Shared {
    layout0: BindGroupLayoutDescriptor,
    layout1: BindGroupLayoutDescriptor,
    kernels: [CachedComputePipelineId; KERNELS.len()],
    sampler: Sampler,
}

impl Shared {
    fn new(cache: &PipelineCache, device: &RenderDevice, shader: &Handle<Shader>) -> Self {
        let word = NonZeroU64::new(4);
        let layout0 = BindGroupLayoutDescriptor::new(
            "renzora_particles:gas:group0",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::COMPUTE,
                (
                    uniform_buffer::<GasUniform>(true),
                    storage_buffer_read_only_sized(false, NonZeroU64::new(PARTICLE_STRIDE)),
                    storage_buffer_sized(false, word),
                    storage_buffer_sized(false, word),
                    storage_buffer_sized(false, word),
                    sampler(SamplerBindingType::Filtering),
                    uniform_buffer::<LevelUniform>(true),
                    storage_buffer_sized(false, word),
                ),
            ),
        );
        let held = || texture_3d(TextureSampleType::Float { filterable: true });
        let layout1 = BindGroupLayoutDescriptor::new(
            "renzora_particles:gas:group1",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::COMPUTE,
                (held(), held(), held(), held(), texture_storage_3d(FORMAT, StorageTextureAccess::WriteOnly)),
            ),
        );
        let kernels = KERNELS.map(|entry| queue(cache, entry, vec![layout0.clone(), layout1.clone()], shader, entry));
        Self {
            layout0,
            layout1,
            kernels,
            sampler: device.create_sampler(&SamplerDescriptor {
                label: Some("gas"),
                mag_filter: FilterMode::Linear,
                min_filter: FilterMode::Linear,
                ..default()
            }),
        }
    }
}

struct Grid {
    #[cfg_attr(not(test), allow(dead_code))]
    texture: Texture,
    view: TextureView,
}

impl Grid {
    fn new(device: &RenderDevice, label: &'static str, cells: UVec3) -> Self {
        let texture = device.create_texture(&TextureDescriptor {
            label: Some(label),
            size: Extent3d { width: cells.x, height: cells.y, depth_or_array_layers: cells.z },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D3,
            format: FORMAT,
            usage: TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        Self { view: texture.create_view(&TextureViewDescriptor::default()), texture }
    }
}

/// Which textures each kernel reads and writes. The air and the gas are always
/// left in the first of their textures, so nothing has to know the parity.
struct Groups {
    gather: BindGroup,
    carry: BindGroup,
    sharpen: BindGroup,
    react: BindGroup,
    turning: BindGroup,
    force: BindGroup,
    move_air: BindGroup,
    pressure: BindGroup,
    settle: BindGroup,
    light: BindGroup,
    spread: [BindGroup; 3],
    empty: [BindGroup; 2],
}

/// The grids of one gas.
pub(super) struct GasVolume {
    shape: Gas,
    pub grid: GasGrid,
    gas: Grid,
    light: Grid,
    pressure: Buffer,
    wanted: Buffer,
    deposits: Buffer,
    /// Which blocks have gas in or near them.
    busy: Buffer,
    levels: DynamicUniformBuffer<LevelUniform>,
    level_offsets: Vec<u32>,
    groups: Groups,
    /// This frame's settings, for the picture.
    pub uniform: UniformBuffer<GasUniform>,
    /// Group 0 against this frame's records, their offsets, and the light's.
    work: Option<Work>,
    /// What the light in it was last worked out for.
    lit: Option<GasUniform>,
    /// Whether the grids have held anything worth drawing.
    pub filled: bool,
}

struct Work {
    group0: BindGroup,
    steps: Vec<u32>,
    light: u32,
    reset: bool,
    capacity: u32,
    cycles: u32,
}

impl GasVolume {
    /// Whether the light in it is worked out again this frame.
    #[cfg_attr(not(feature = "solari"), allow(dead_code))]
    pub fn relit(&self) -> bool {
        self.work.is_some()
    }

    /// The gas and the light in it.
    pub fn views(&self) -> (&TextureView, &TextureView) {
        (&self.gas.view, &self.light.view)
    }

    fn new(device: &RenderDevice, render_queue: &RenderQueue, cache: &PipelineCache, shared: &Shared, gas: &Gas) -> Self {
        let grid = gas.grid();
        let (levels, cells) = grid.levels();
        let make = |label, size| Grid::new(device, label, size);
        let air = [make("gas_air", grid.air + 1), make("gas_air_next", grid.air + 1)];
        let held = ["gas", "gas_carried", "gas_sharpened"].map(|label| make(label, grid.fine()));
        let [turn, push, source] = ["gas_turning", "gas_force", "gas_source"].map(|label| make(label, grid.air));
        let lights = [make("gas_light", grid.air / 2), make("gas_light_spread", grid.air / 2)];
        let buffer = |label, words: u32| {
            device.create_buffer(&BufferDescriptor {
                label: Some(label),
                size: u64::from(words) * 4,
                usage: BufferUsages::STORAGE | BufferUsages::COPY_DST | BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            })
        };
        let mut level_uniforms = DynamicUniformBuffer::default();
        let level_offsets = (0..levels.len())
            .map(|i| {
                let coarse = levels.get(i + 1).copied().unwrap_or_default();
                level_uniforms.push(&LevelUniform { fine: levels[i], coarse })
            })
            .collect();
        level_uniforms.write_buffer(device, render_queue);

        let layout = cache.get_bind_group_layout(&shared.layout1);
        let group = |air: &Grid, held: &Grid, extra: &Grid, source: &Grid, out: &Grid| {
            device.create_bind_group(
                "renzora_particles:gas:group1",
                &layout,
                &BindGroupEntries::sequential((&air.view, &held.view, &extra.view, &source.view, &out.view)),
            )
        };
        let [now, next] = &air;
        let [gas_now, carried, sharp] = &held;
        // A kernel that has no use for one of the inputs still binds something
        // there, which may not be what it writes.
        let groups = Groups {
            gather: group(now, gas_now, &turn, &turn, &source),
            carry: group(now, gas_now, &turn, &source, carried),
            sharpen: group(now, gas_now, carried, &source, sharp),
            react: group(now, sharp, carried, &source, gas_now),
            turning: group(now, gas_now, &push, &source, &turn),
            force: group(now, gas_now, &turn, &source, &push),
            move_air: group(now, gas_now, &push, &source, next),
            pressure: group(next, gas_now, &push, &source, carried),
            settle: group(next, gas_now, &push, &source, now),
            light: group(now, gas_now, &push, &source, &lights[0]),
            spread: [
                group(now, gas_now, &lights[0], &source, &lights[1]),
                group(now, gas_now, &lights[1], &source, &lights[0]),
                group(now, gas_now, &lights[0], &source, &lights[1]),
            ],
            empty: [group(next, carried, &push, &source, now), group(next, carried, &push, &source, gas_now)],
        };
        let [gas_now, ..] = held;
        let [_, light] = lights;
        Self {
            shape: gas.shape(),
            grid,
            gas: gas_now,
            light,
            pressure: buffer("gas_pressure", cells),
            wanted: buffer("gas_wanted", cells),
            deposits: buffer("gas_deposits", grid.air.element_product() * 4),
            busy: buffer("gas_busy", (grid.air / BLOCK).element_product() * 2),
            levels: level_uniforms,
            level_offsets,
            groups,
            uniform: UniformBuffer::default(),
            work: None,
            lit: None,
            filled: false,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn prepare_gases(
    mut gases: ResMut<Gases>,
    shader: Res<GasShader>,
    cache: Res<PipelineCache>,
    buffers: Res<RenderAssets<GpuShaderBuffer>>,
    device: Res<RenderDevice>,
    render_queue: Res<RenderQueue>,
) {
    let Gases { list, shared, records } = &mut *gases;
    if list.is_empty() {
        return;
    }
    let shared = shared.get_or_insert_with(|| Shared::new(&cache, &device, &shader.0));
    let ready = shared.kernels.iter().all(|id| cache.get_compute_pipeline(*id).is_some());
    records.clear();
    let mut planned: Vec<(Entity, Vec<u32>, u32)> = Vec::new();
    for (entity, g) in list.iter_mut() {
        if let Some(v) = &mut g.volume {
            v.work = None;
        }
        // Steps from before the kernels have compiled are dropped: the gas
        // starts from clear air whenever it starts.
        if !ready || buffers.get(g.particles).is_none() {
            continue;
        }
        if g.volume.as_ref().is_none_or(|v| v.shape != g.gas.shape()) {
            g.volume = Some(GasVolume::new(&device, &render_queue, &cache, shared, &g.gas));
        }
        let mut frame = g.frame;
        let steps: Vec<u32> = (0..frame.steps.min(MAX_GAS_STEPS))
            .map(|i| {
                if i > 0 {
                    // The box has made its move.
                    frame.was_from_box = Mat4::IDENTITY;
                    frame.time += frame.dt;
                }
                records.push(&GasUniform::new(&g.gas, &frame, &g.light, g.capacity))
            })
            .collect();
        let uniform = GasUniform::new(&g.gas, &frame, &g.light, g.capacity);
        if let Some(v) = &mut g.volume {
            // The picture's, which a camera or a mirror may draw even from a gas
            // that rests.
            v.uniform.set(uniform);
            v.uniform.write_buffer(&device, &render_queue);
            // Nothing moved and nothing shines on it differently.
            if steps.is_empty() && !g.reset && (frame.resting || v.lit == Some(uniform)) {
                continue;
            }
            v.lit = Some(uniform);
        }
        let light = records.push(&uniform);
        planned.push((*entity, steps, light));
    }
    records.write_buffer(&device, &render_queue);
    let Some(record) = records.binding() else { return };
    for (entity, steps, light) in planned {
        let Some(g) = list.get_mut(&entity) else { continue };
        let (Some(v), Some(pool)) = (&mut g.volume, buffers.get(g.particles)) else { continue };
        let Some(level) = v.levels.binding() else { continue };
        let group0 = device.create_bind_group(
            "renzora_particles:gas:group0",
            &cache.get_bind_group_layout(&shared.layout0),
            &BindGroupEntries::sequential((
                record.clone(),
                pool.buffer.as_entire_binding(),
                v.deposits.as_entire_binding(),
                v.pressure.as_entire_binding(),
                v.wanted.as_entire_binding(),
                &shared.sampler,
                level,
                v.busy.as_entire_binding(),
            )),
        );
        let reset = std::mem::take(&mut g.reset);
        v.filled = (v.filled && !reset) || !steps.is_empty();
        v.work = Some(Work { group0, steps, light, reset, capacity: g.capacity, cycles: g.gas.sanitized().cycles });
    }
}

/// Encodes one gas's kernels.
struct Encoder<'a, 'p> {
    pass: &'a mut ComputePass<'p>,
    kernels: &'a [&'p ComputePipeline],
    group0: &'p BindGroup,
    level_offsets: &'a [u32],
    record: u32,
}

impl<'p> Encoder<'_, 'p> {
    fn run(&mut self, kernel: Kernel, group: &'p BindGroup, cells: UVec3) {
        self.run_at(kernel, group, cells, 0);
    }

    fn run_at(&mut self, kernel: Kernel, group: &'p BindGroup, cells: UVec3, level: usize) {
        let offset = self.level_offsets.get(level).copied().unwrap_or(0);
        self.pass.set_pipeline(self.kernels[kernel as usize]);
        self.pass.set_bind_group(0, self.group0, &[self.record, offset]);
        self.pass.set_bind_group(1, group, &[]);
        let n = cells.map(|n| n.div_ceil(EDGE).max(1));
        self.pass.dispatch_workgroups(n.x, n.y, n.z);
    }

    /// One round of the pressure solve, down the grids and up again.
    fn cycle(&mut self, group: &'p BindGroup, levels: &[UVec4]) {
        let relax = |s: &mut Self, level: usize, rounds: usize| {
            let cells = levels[level].truncate();
            let half = UVec3::new(cells.x.div_ceil(2), cells.y, cells.z);
            for _ in 0..rounds {
                s.run_at(Kernel::RelaxRed, group, half, level);
                s.run_at(Kernel::RelaxBlack, group, half, level);
            }
        };
        let last = levels.len() - 1;
        for level in 0..last {
            relax(self, level, 1);
            self.run_at(Kernel::Coarsen, group, levels[level + 1].truncate(), level);
        }
        relax(self, last, COARSEST_ROUNDS);
        for level in (0..last).rev() {
            self.run_at(Kernel::Refine, group, levels[level].truncate(), level);
            relax(self, level, 2);
        }
    }
}

pub(super) fn solve(mut ctx: RenderContext, gases: Res<Gases>, cache: Res<PipelineCache>) {
    let Some(shared) = &gases.shared else { return };
    if gases.list.values().all(|g| g.volume.as_ref().is_none_or(|v| v.work.is_none())) {
        return;
    }
    let Some(kernels) = shared.kernels.iter().map(|id| cache.get_compute_pipeline(*id)).collect::<Option<Vec<_>>>() else { return };
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let encoder = ctx.command_encoder();
    let volumes = || gases.list.values().filter_map(|g| g.volume.as_ref());
    for v in volumes().filter(|v| v.work.as_ref().is_some_and(|w| w.reset)) {
        encoder.clear_buffer(&v.pressure, 0, None);
        encoder.clear_buffer(&v.deposits, 0, None);
        encoder.clear_buffer(&v.busy, 0, None);
    }
    let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor { label: Some("gas"), timestamp_writes: None });
    let span = diagnostics.pass_span(&mut pass, "gas_solve");
    for v in volumes() {
        let Some(work) = &v.work else { continue };
        let g = &v.groups;
        let (levels, _) = v.grid.levels();
        let (air, fine) = (v.grid.air, v.grid.fine());
        let mut e =
            Encoder { pass: &mut pass, kernels: &kernels, group0: &work.group0, level_offsets: &v.level_offsets, record: work.light };
        if work.reset {
            e.run(Kernel::Empty, &g.empty[0], air + 1);
            e.run(Kernel::Empty, &g.empty[1], fine);
        }
        if let Some(first) = work.steps.first() {
            e.record = *first;
            // Its workgroups are lines of 64 particles and not cubes of cells.
            e.run(Kernel::Scatter, &g.gather, UVec3::new(work.capacity.div_ceil(64) * EDGE, 1, 1));
            e.run(Kernel::Gather, &g.gather, air);
        }
        for step in &work.steps {
            e.record = *step;
            e.run(Kernel::Carry, &g.carry, fine);
            e.run(Kernel::Sharpen, &g.sharpen, fine);
            e.run(Kernel::Forget, &g.react, air / BLOCK);
            e.run(Kernel::React, &g.react, fine);
            e.run(Kernel::Reach, &g.react, air / BLOCK);
            e.run(Kernel::Turning, &g.turning, air);
            e.run(Kernel::Force, &g.force, air);
            e.run(Kernel::MoveAir, &g.move_air, air + 1);
            e.run(Kernel::Gathering, &g.pressure, air);
            for _ in 0..work.cycles {
                e.cycle(&g.pressure, &levels);
            }
            e.run(Kernel::Settle, &g.settle, air + 1);
        }
        e.record = work.light;
        e.run(Kernel::Light, &g.light, air / 2);
        for (kernel, group) in [Kernel::SpreadX, Kernel::SpreadY, Kernel::SpreadZ].into_iter().zip(&g.spread) {
            e.run(kernel, group, air / 2);
        }
    }
    span.end(&mut pass);
}
