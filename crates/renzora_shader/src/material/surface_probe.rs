//! Measuring what a node graph looks like, for the ray tracer.
//!
//! A ray hit cannot run a graph's generated shader, so it is shaded from the
//! graph's `StandardMaterial` stand-in (see `traced_stand_in`). The graph can
//! only fill that in where a pin holds a constant, a parameter or a plain
//! texture. A colour computed by maths, noise or custom code left the stand-in
//! white, and a town built of such materials bounced light as if it were made
//! of snow: shadows filled in and every colour washed out.
//!
//! Nothing on the CPU can evaluate a graph, but the GPU can: draw the material
//! once with its lighting left out ([`codegen::probe_shader`]) and read back
//! the average of what it computed. Bounced light is spread over whole
//! surfaces, so an average is what it mostly sees anyway. What is lost is
//! pattern in sharp reflections, where such a surface shows as its flat mean
//! colour.
//!
//! Each material is drawn on a cube seen corner-on, which shows a floor and two
//! walls at once: graphs often treat the two differently (dust, moss, a tiled
//! top). The cubes stand in one level row at the world origin, because a
//! graph that reads world height should be measured at the height of a street,
//! not wherever a grid would have put it.
//!
//! Runs only while a ray tracer wants stand-ins, on a layer and camera of its
//! own, and only for the pins the approximation could not fill
//! ([`ComputedPins`]).

use std::collections::VecDeque;
use std::marker::PhantomData;

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::RenderLayers;
use bevy::camera::{Hdr, RenderTarget, ScalingMode};
use bevy::core_pipeline::tonemapping::{DebandDither, Tonemapping};
use bevy::material::OpaqueRendererMethod;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::gpu_readback::{Readback, ReadbackComplete};
use bevy::render::render_resource::{TextureFormat, TextureUsages};
use renzora_render_api::TracedStandInsWanted;
use renzora_scene_api::{HideInHierarchy, IsolatedCamera};
use renzora_viewport_api::SURFACE_PROBE_LAYER;
use uuid::Uuid;

use super::codegen;
use super::surface_ext::{ComputedPins, GraphMaterial, SurfaceGraphExt};

/// Pixels across one material's cell. A multiple of 16 keeps the row length a
/// multiple of 256 bytes, which a texture copy needs.
const CELL: usize = 32;
/// Materials measured in one draw.
const BATCH: usize = 32;
/// Metres across one cell. A 2 m cube seen corner-on is 2.83 wide and 3.27
/// high, so it fits with a gap.
const CELL_METRES: f32 = 3.4;
/// Give up on a batch this long after its last result. Generous because the
/// wait is for shaders to compile, behind everything else the scene needs.
const PATIENCE: f32 = 60.0;
/// Seconds between batches, so dragging a material's slider measures it now
/// and then rather than every frame.
const REST: f32 = 0.5;
/// What a computed colour stands in as until it is measured: a middle grey,
/// close to most surfaces. White would flood the light cache first.
const UNMEASURED: LinearRgba = LinearRgba::rgb(0.2, 0.2, 0.2);

/// What a blended material's computed alpha stands in as until then. Its base
/// says 1, which would wall every window up.
const UNMEASURED_ALPHA: f32 = 0.3;

/// The mean of what a graph computed over its cube.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SurfaceAverage {
    base_color: Vec3,
    alpha: f32,
    roughness: f32,
    metallic: f32,
    emissive: Vec3,
}

/// Everything a measurement depends on. A material is reported as changed for
/// plenty of reasons that leave it looking the same (a new render method, an
/// inspector writing back what it read), and each must not cost a draw.
#[derive(Clone, PartialEq)]
struct ProbeKey {
    shader: Uuid,
    params: [Vec4; super::surface_ext::SURFACE_GRAPH_PARAM_SLOTS],
    textures: Vec<Option<AssetId<Image>>>,
}

impl ProbeKey {
    fn of(ext: &SurfaceGraphExt) -> Option<Self> {
        let id = |h: &Option<Handle<Image>>| h.as_ref().map(Handle::id);
        let mut textures: Vec<_> = ext.d2_slots().into_iter().map(id).collect();
        textures.extend([id(&ext.cube_0), id(&ext.array_0), id(&ext.volume_0)]);
        Some(Self { shader: ext.shader_uuid?, params: ext.params.slots, textures })
    }
}

struct Measured {
    key: ProbeKey,
    /// `None` when the material could not be drawn, so it is not tried again
    /// until it changes.
    average: Option<SurfaceAverage>,
}

struct Cell {
    material: AssetId<GraphMaterial>,
    key: ProbeKey,
    done: bool,
}

struct Batch {
    entities: Vec<Entity>,
    readout: Entity,
    shaders: Vec<Uuid>,
    cells: Vec<Cell>,
    /// The latest image, not looked at yet.
    image: Option<Vec<u8>>,
    /// When a cell was last filled, on the real clock.
    progress: f32,
}

/// The measurements, by graph material.
#[derive(Resource, Default)]
pub(super) struct SurfaceProbes {
    measured: HashMap<AssetId<GraphMaterial>, Measured>,
    queue: VecDeque<AssetId<GraphMaterial>>,
    batch: Option<Batch>,
    rest_until: f32,
    changed: Vec<AssetId<GraphMaterial>>,
}

impl SurfaceProbes {
    /// The material's stand-in: its base, with the measured values in place of
    /// the ones the base could not hold. Asks for a measurement when there is
    /// none, or the material has changed since.
    pub(super) fn stand_in(&mut self, id: AssetId<GraphMaterial>, graph: &GraphMaterial) -> StandardMaterial {
        let mut standard = graph.base.clone();
        let computed = graph.extension.computed;
        if !computed.any() {
            return standard;
        }
        let known = self.measured.get(&id);
        let current = ProbeKey::of(&graph.extension);
        if current.is_some() && known.map(|m| &m.key) != current.as_ref() && !self.queue.contains(&id) {
            self.queue.push_back(id);
        }
        // An outdated measurement is still a better guess than grey.
        match known.and_then(|m| m.average) {
            Some(average) => average.apply(computed, &mut standard),
            None => {
                if computed.base_color {
                    standard.base_color = UNMEASURED.with_alpha(standard.base_color.alpha()).into();
                }
                if computed.alpha {
                    standard.base_color.set_alpha(UNMEASURED_ALPHA);
                }
            }
        }
        standard
    }

    pub(super) fn forget(&mut self, id: AssetId<GraphMaterial>) {
        self.measured.remove(&id);
        self.queue.retain(|q| *q != id);
    }

    /// The materials measured since this was last asked.
    pub(super) fn take_changed(&mut self) -> Vec<AssetId<GraphMaterial>> {
        std::mem::take(&mut self.changed)
    }
}

impl SurfaceAverage {
    fn apply(self, computed: ComputedPins, standard: &mut StandardMaterial) {
        if computed.base_color {
            let c = self.base_color.clamp(Vec3::ZERO, Vec3::ONE);
            standard.base_color = Color::linear_rgba(c.x, c.y, c.z, standard.base_color.alpha());
        }
        if computed.alpha {
            standard.base_color.set_alpha(self.alpha.clamp(0.0, 1.0));
        }
        if computed.roughness {
            standard.perceptual_roughness = self.roughness.clamp(0.0, 1.0);
        }
        if computed.metallic {
            standard.metallic = self.metallic.clamp(0.0, 1.0);
        }
        if computed.emissive {
            let e = self.emissive.max(Vec3::ZERO);
            standard.emissive = LinearRgba::rgb(e.x, e.y, e.z);
        }
    }

    /// Average cell `cell` of a batch's image (rows of `f32` RGBA), or `None`
    /// while nothing has been drawn there. Which value a pixel holds follows
    /// [`codegen::probe_shader`].
    fn read(image: &[u8], cell: usize) -> Option<Self> {
        let mut colour = (Vec3::ZERO, 0.0);
        let mut surface = (Vec3::ZERO, 0.0);
        let mut emissive = (Vec3::ZERO, 0.0);
        for y in 0..CELL {
            for x in cell * CELL..(cell + 1) * CELL {
                let at = (y * CELL * BATCH + x) * 16;
                let texel = image.get(at..at + 16)?;
                let f = |i: usize| f32::from_le_bytes([texel[i * 4], texel[i * 4 + 1], texel[i * 4 + 2], texel[i * 4 + 3]]);
                let (rgb, alpha) = (Vec3::new(f(0), f(1), f(2)), f(3));
                // One division by zero in a graph must not blacken the mean.
                if !rgb.is_finite() || !alpha.is_finite() || alpha <= 0.0 {
                    continue;
                }
                let (sum, weight) = match (x + y) % 3 {
                    0 => &mut colour,
                    1 => &mut surface,
                    _ => &mut emissive,
                };
                *sum += rgb * alpha;
                *weight += alpha;
            }
        }
        if surface.1 <= 0.0 || emissive.1 <= 0.0 {
            return None;
        }
        let mean = |(sum, weight): (Vec3, f32)| if weight > 0.0 { sum / weight } else { Vec3::ZERO };
        // The other two kinds are written with an alpha of 1, so their weight
        // counts the pixels the cube covers, of which each kind has a third.
        let alpha = colour.1 / (0.5 * (surface.1 + emissive.1));
        let (surface, emissive) = (mean(surface), mean(emissive));
        Some(Self { base_color: mean(colour), alpha, roughness: surface.x, metallic: surface.y, emissive })
    }
}

/// On the cubes, so [`super::traced_stand_in`] does not make stand-ins of the
/// materials being measured.
#[derive(Component)]
pub(super) struct SurfaceProbeCube;

/// Collect the running batch's results, and start the next one.
#[allow(clippy::too_many_arguments)]
pub(super) fn run_surface_probes(
    mut commands: Commands,
    wanted: Option<Res<TracedStandInsWanted>>,
    mut probes: ResMut<SurfaceProbes>,
    time: Option<Res<Time<Real>>>,
    mut graphs: ResMut<Assets<GraphMaterial>>,
    shaders: Option<ResMut<Assets<Shader>>>,
    images: Option<ResMut<Assets<Image>>>,
    meshes: Option<ResMut<Assets<Mesh>>>,
) {
    // Missing only in a test app with no renderer, which has nothing to draw.
    let (Some(time), Some(mut shaders), Some(mut images), Some(mut meshes)) = (time, shaders, images, meshes) else {
        return;
    };
    let now = time.elapsed_secs();
    let probes = &mut *probes;

    if wanted.is_none() {
        probes.queue.clear();
        if let Some(batch) = probes.batch.take() {
            clear(&mut commands, &mut shaders, batch);
        }
        return;
    }

    if let Some(batch) = &mut probes.batch {
        if let Some(image) = batch.image.take() {
            for (index, cell) in batch.cells.iter_mut().enumerate().filter(|(_, c)| !c.done) {
                let Some(average) = SurfaceAverage::read(&image, index) else {
                    continue;
                };
                cell.done = true;
                batch.progress = now;
                probes.measured.insert(cell.material, Measured { key: cell.key.clone(), average: Some(average) });
                probes.changed.push(cell.material);
            }
        }
        let finished = batch.cells.iter().all(|c| c.done);
        if !finished && now - batch.progress < PATIENCE {
            return;
        }
        if let Some(batch) = probes.batch.take() {
            let missed = batch.cells.iter().filter(|c| !c.done).count();
            if missed > 0 {
                warn!("[material] {missed} node-graph materials could not be measured for ray tracing; bounced light sees them as grey");
            }
            for cell in batch.cells.iter().filter(|c| !c.done) {
                probes.measured.insert(cell.material, Measured { key: cell.key.clone(), average: None });
            }
            debug!("[material] measured {} node-graph materials for ray tracing", batch.cells.len() - missed);
            clear(&mut commands, &mut shaders, batch);
        }
        probes.rest_until = now + REST;
    }

    if probes.queue.is_empty() || now < probes.rest_until {
        return;
    }
    probes.batch = start(&mut commands, now, probes, &mut graphs, &mut shaders, &mut images, &mut meshes);
}

fn clear(commands: &mut Commands, shaders: &mut Assets<Shader>, batch: Batch) {
    for entity in batch.entities {
        commands.entity(entity).try_despawn();
    }
    for uuid in batch.shaders {
        shaders.remove(&Handle::<Shader>::Uuid(uuid, PhantomData));
    }
}

/// Set up a row of cubes for the front of the queue. `None` when nothing in it
/// can be drawn.
fn start(
    commands: &mut Commands,
    now: f32,
    probes: &mut SurfaceProbes,
    graphs: &mut Assets<GraphMaterial>,
    shaders: &mut Assets<Shader>,
    images: &mut Assets<Image>,
    meshes: &mut Assets<Mesh>,
) -> Option<Batch> {
    let layer = RenderLayers::layer(SURFACE_PROBE_LAYER);
    // One metre up, so the row of 2 m cubes stands on the ground.
    let centre = Vec3::Y;
    let view = Transform::from_translation(centre + Vec3::splat(20.0)).looking_at(centre, Vec3::Y);
    let cube = meshes.add(Cuboid::from_length(2.0).mesh().build().with_generated_tangents().ok()?);

    let mut cells = Vec::new();
    let mut entities = Vec::new();
    let mut used = Vec::new();
    while cells.len() < BATCH {
        let Some(id) = probes.queue.pop_front() else { break };
        let Some(graph) = graphs.get(id) else { continue };
        let Some(key) = ProbeKey::of(&graph.extension) else { continue };
        let mut probe = graph.clone();
        let Some(uuid) = probe_shader_for(key.shader, shaders) else {
            probes.measured.insert(id, Measured { key, average: None });
            continue;
        };
        if !used.contains(&uuid) {
            used.push(uuid);
        }
        probe.extension.shader_uuid = Some(uuid);
        // Always the forward pass, whatever the default is: that is the pass
        // the probe shader is written for.
        probe.extension.writes_gbuffer = false;
        probe.extension.virtual_geometry = false;
        probe.base.opaque_render_method = OpaqueRendererMethod::Forward;
        // Drawn solid, so that alpha arrives as a value and is not blended.
        probe.base.alpha_mode = AlphaMode::Opaque;
        probe.base.specular_transmission = 0.0;
        probe.base.diffuse_transmission = 0.0;

        let along = (cells.len() as f32 - (BATCH as f32 - 1.0) / 2.0) * CELL_METRES;
        entities.push(
            commands
                .spawn((
                    Mesh3d(cube.clone()),
                    MeshMaterial3d(graphs.add(probe)),
                    Transform::from_translation(centre + view.right() * along),
                    layer.clone(),
                    HideInHierarchy,
                    SurfaceProbeCube,
                    Name::new("Surface Probe Cube"),
                ))
                .id(),
        );
        cells.push(Cell { material: id, key, done: false });
    }
    if cells.is_empty() {
        return None;
    }

    // Full floats, so a bright glow is not clipped and needs no decoding.
    let mut target =
        Image::new_target_texture((CELL * BATCH) as u32, CELL as u32, TextureFormat::Rgba32Float, None);
    target.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    target.asset_usage = RenderAssetUsages::RENDER_WORLD;
    let target = images.add(target);

    entities.push(
        commands
            .spawn((
                Camera3d::default(),
                Hdr,
                Msaa::Off,
                Tonemapping::None,
                DebandDither::Disabled,
                Camera {
                    clear_color: ClearColorConfig::Custom(Color::NONE),
                    order: -2000,
                    ..default()
                },
                Projection::Orthographic(OrthographicProjection {
                    scaling_mode: ScalingMode::FixedVertical { viewport_height: CELL_METRES },
                    ..OrthographicProjection::default_3d()
                }),
                RenderTarget::Image(target.clone().into()),
                view,
                layer,
                IsolatedCamera,
                HideInHierarchy,
                Name::new("Surface Probe Camera"),
            ))
            .id(),
    );
    let readout = commands
        .spawn((Readback::texture(target), HideInHierarchy, Name::new("Surface Probe Readout")))
        .observe(|event: On<ReadbackComplete>, mut probes: ResMut<SurfaceProbes>| {
            if let Some(batch) = probes.batch.as_mut().filter(|b| b.readout == event.entity) {
                batch.image = Some(event.data.clone());
            }
        })
        .id();
    entities.push(readout);

    Some(Batch { entities, readout, shaders: used, cells, image: None, progress: now })
}

/// The measuring twin of the compiled shader `source`, added if it is not
/// there. Graphs that share a shader share the twin.
fn probe_shader_for(source: Uuid, shaders: &mut Assets<Shader>) -> Option<Uuid> {
    /// Tells the twin's id from the original's.
    const TWIN: u128 = 0x7065_6f62_7265_0000_7375_7266_6163_6531;
    let uuid = Uuid::from_u128(source.as_u128() ^ TWIN);
    let handle = Handle::<Shader>::Uuid(uuid, PhantomData);
    if !shaders.contains(&handle) {
        let original = shaders.get(&Handle::<Shader>::Uuid(source, PhantomData))?;
        let text = codegen::probe_shader(original.source.as_str())?;
        let shader = renzora_shader_api::shader_source::shader(text, format!("surface_probe/{}.wesl", uuid.simple()));
        let _ = shaders.insert(&handle, shader);
    }
    Some(uuid)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(texel: impl Fn(usize, usize) -> [f32; 4]) -> Vec<u8> {
        let mut data = Vec::new();
        for y in 0..CELL {
            for x in 0..CELL * BATCH {
                data.extend(texel(x, y).into_iter().flat_map(f32::to_le_bytes));
            }
        }
        data
    }

    #[test]
    fn a_cell_is_read_apart_from_its_neighbours() {
        let data = image(|x, y| {
            if x / CELL != 3 {
                return [0.0; 4];
            }
            match (x + y) % 3 {
                0 => [0.5, 0.25, 0.125, 1.0],
                1 => [0.75, 1.0, 0.0, 1.0],
                _ => [900.0, 0.0, 0.0, 1.0],
            }
        });
        assert_eq!(SurfaceAverage::read(&data, 2), None, "nothing is drawn there yet");
        let read = SurfaceAverage::read(&data, 3).expect("a drawn cell");
        assert!(read.base_color.abs_diff_eq(Vec3::new(0.5, 0.25, 0.125), 1e-4), "{read:?}");
        assert!((read.roughness - 0.75).abs() < 1e-4 && (read.metallic - 1.0).abs() < 1e-4, "{read:?}");
        assert!((read.emissive.x - 900.0).abs() < 0.1, "{read:?}");
    }

    /// A cut-out's transparent texels are not part of what it looks like, and
    /// neither is a pixel that came out as NaN.
    #[test]
    fn transparent_and_broken_pixels_do_not_count() {
        let data = image(|x, y| match (x + y) % 3 {
            0 if x % 2 == 0 => [0.0, 0.0, 0.0, 0.0],
            0 => [0.2, 0.6, 0.1, 1.0],
            1 if y == 5 => [f32::NAN, 0.0, 0.0, 1.0],
            1 => [0.5, 0.0, 0.0, 1.0],
            _ => [0.0, 0.0, 0.0, 1.0],
        });
        let read = SurfaceAverage::read(&data, 0).expect("a drawn cell");
        assert!(read.base_color.abs_diff_eq(Vec3::new(0.2, 0.6, 0.1), 1e-4), "{read:?}");
        assert!((read.roughness - 0.5).abs() < 1e-4, "{read:?}");
    }

    #[test]
    fn a_panes_alpha_is_read() {
        let data = image(|x, y| match (x + y) % 3 {
            0 => [0.5, 0.5, 0.5, 0.25],
            _ => [0.1, 0.0, 0.0, 1.0],
        });
        let read = SurfaceAverage::read(&data, 0).expect("a drawn cell");
        assert!((read.alpha - 0.25).abs() < 0.01, "{read:?}");
        assert!(read.base_color.abs_diff_eq(Vec3::splat(0.5), 1e-4), "{read:?}");
    }

    /// The probe edits the builders' own last lines, so a change to those has
    /// to show here and not as a grey town.
    #[test]
    fn every_3d_domain_can_be_measured() {
        use crate::material::graph::{MaterialDomain, MaterialGraph};
        for domain in [MaterialDomain::Surface, MaterialDomain::Unlit, MaterialDomain::Vegetation] {
            let shader = codegen::compile(&MaterialGraph::new("Any", domain)).fragment_shader;
            let probe = codegen::probe_shader(&shader).unwrap_or_else(|| panic!("{domain:?}:\n{shader}"));
            assert!(!probe.contains("apply_pbr_lighting(") && !probe.contains("alpha_discard("), "{probe}");
        }
    }

    /// The whole trip on a real GPU: a graph whose colour, roughness and glow
    /// are all computed ends up with them on its stand-in.
    ///
    /// Opt-in like the other GPU tests: `RENZORA_GPU_TESTS=1`.
    #[test]
    fn a_procedural_material_is_measured_on_the_gpu() {
        use crate::material::graph::{MaterialDomain, MaterialGraph, PinValue};
        use crate::material::runtime::{FallbackTexture, GraphMaterialPlugin};
        use crate::material::surface_ext::new_graph_material;
        use renzora_render_api::TracedStandIn;

        if std::env::var("RENZORA_GPU_TESTS").unwrap_or_default() != "1" {
            return;
        }
        let mut app = App::new();
        app.add_plugins(
            DefaultPlugins
                .build()
                .disable::<bevy::winit::WinitPlugin>()
                .set(WindowPlugin { primary_window: None, exit_condition: bevy::window::ExitCondition::DontExit, ..default() }),
        )
        .add_plugins((GraphMaterialPlugin, crate::material::traced_stand_in::TracedStandInPlugin))
        .insert_resource(TracedStandInsWanted);
        app.finish();
        app.cleanup();

        let mut graph = MaterialGraph::new("Computed", MaterialDomain::Surface);
        let out = graph.output_node().unwrap().id;
        let code = graph.add_node("custom/code", [0.0, 0.0]);
        if let Some(n) = graph.get_node_mut(code) {
            n.input_values.insert("code".into(), PinValue::String("result = vec4<f32>(0.6, 0.3, 0.1, 1.0);".into()));
        }
        graph.connect(code, "result", out, "base_color");
        graph.connect(code, "y", out, "roughness");
        let compiled = codegen::compile(&graph);
        assert!(compiled.errors.is_empty(), "{:?}", compiled.errors);

        let world = app.world_mut();
        let uuid = Uuid::new_v4();
        let shader = renzora_shader_api::shader_source::shader(compiled.fragment_shader, "test/computed.wesl");
        let _ = world.resource_mut::<Assets<Shader>>().insert(&Handle::<Shader>::Uuid(uuid, PhantomData), shader);
        let fallback = world.resource::<FallbackTexture>().clone();
        let mut material = new_graph_material(&fallback);
        material.extension.shader_uuid = Some(uuid);
        material.extension.computed = crate::material::standard_build::computed_pins(&graph);
        let material = world.resource_mut::<Assets<GraphMaterial>>().add(material);
        let mesh = world.spawn(MeshMaterial3d(material)).id();

        let started = std::time::Instant::now();
        let mut last = None;
        while started.elapsed().as_secs() < 50 {
            app.update();
            let world = app.world();
            let Some(stand_in) = world.get::<TracedStandIn>(mesh) else { continue };
            let standard = world.resource::<Assets<StandardMaterial>>().get(&stand_in.0).expect("the stand-in's asset");
            let c = standard.base_color.to_linear();
            last = Some((c, standard.perceptual_roughness));
            if c.red > 0.5 {
                break;
            }
        }
        let (c, roughness) = last.expect("no stand-in was made");
        let near = |a: f32, b: f32| (a - b).abs() < 0.01;
        assert!(near(c.red, 0.6) && near(c.green, 0.3) && near(c.blue, 0.1) && near(roughness, 0.3), "{c:?} {roughness}");
    }
}
