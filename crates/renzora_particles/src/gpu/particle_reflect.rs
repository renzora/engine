//! Particles in the reflections of a camera Solari lights
//! (`shaders/particle_reflect.wesl`).
//!
//! `super::gas_reflect` for everything that is drawn as particles: cards,
//! ribbons, tubes and mesh copies, from either backend. A gas is one box, which
//! a ray can be tested against by itself. Here there are thousands of small
//! things, so before the cameras draw, each emitter's particles are written out
//! with a box round each (`gather`), and the GPU builds a ray tracing structure
//! of the boxes. Then each shiny pixel looks along its reflection through that,
//! as far as the first solid thing Solari's own scene has there.
//!
//! Boxes and not triangles, because a card turns to whoever looks at it, and a
//! mirror looks from somewhere else than the camera does. What is in a box is
//! worked out for each ray, and coloured by `particle3d.wesl`'s own functions.
//!
//! ## Where the particles come from
//!
//! The GPU backend's are read from the pool by the fetch the camera's vertex
//! shader uses. The CPU backend's are read back out of the mesh they were
//! written to ([`list_points`]): it is what the camera draws, so whatever a
//! renderer hides, sizes or turns is the same in both.
//!
//! ## Liquids
//!
//! A liquid's particles are gathered the same way, and `liquid_reflect.wesl`
//! finds the surface they make where each ray meets it.
//!
//! ## What is not the same
//!
//! - A lit particle has the sun and the sky on it, and no other light.
//! - A project material runs a shader of its own that nothing here can call: its
//!   particles have its plain colour and texture.
//! - An emitter's particles past [`MOST_BOXES`] are left out.
//! - What is seen through a liquid is tinted but not bent.
//!
//! ## What it costs
//!
//! It is all skipped while no camera asks for it. While one does, `gather` also
//! finds the box round all of each emitter's particles, and `mirror_tiles.wesl`
//! goes over the picture once and lists, for each emitter, the tiles with a
//! mirror ray that meets its box. So an effect costs by how much of the mirrors
//! it is seen in, and not by how many mirrors there are.

use std::collections::HashMap;
use std::sync::Arc;

use bevy::asset::AssetServer;
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::RenderLayers;
use bevy::camera::MainPassResolutionOverride;
use bevy::core_pipeline::core_3d::{main_opaque_pass_3d, main_transparent_pass_3d};
use bevy::core_pipeline::prepass::ViewPrepassTextures;
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::ecs::system::SystemParam;
use bevy::light::Atmosphere;
use bevy::math::{Affine3A, UVec4};
use bevy::mesh::{Indices, VertexAttributeValues};
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::globals::{GlobalsBuffer, GlobalsUniform};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{
    acceleration_structure, sampler, storage_buffer_read_only_sized, storage_buffer_sized, texture_2d, texture_depth_2d,
    texture_storage_2d, uniform_buffer,
};
use bevy::render::render_resource::{
    AccelerationStructureFlags, AccelerationStructureGeometryFlags, AccelerationStructureUpdateMode, BindGroup, BindGroupEntries,
    BindGroupLayoutDescriptor, BindGroupLayoutEntries, Blas, BlasBuildEntry, BlasGeometries, BlasGeometrySizeDescriptors,
    BlasTriangleGeometry, BlasTriangleGeometrySizeDescriptor, Buffer, BufferDescriptor, BufferUsages, CachedComputePipelineId,
    ComputePassDescriptor, ComputePipelineDescriptor, CreateBlasDescriptor, CreateTlasDescriptor, IndexFormat, PipelineCache,
    SamplerBindingType, ShaderStages, ShaderType, StorageBuffer, StorageTextureAccess, TextureFormat, TextureSampleType, Tlas,
    TlasInstance, UniformBuffer, VertexFormat,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderGraph, RenderGraphSystems, RenderQueue, ViewQuery};
use bevy::render::storage::{GpuShaderBuffer, ShaderBuffer};
use bevy::render::texture::{FallbackImage, GpuImage};
use bevy::render::view::{ExtractedView, ViewTarget, ViewUniform, ViewUniformOffset, ViewUniforms};
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderSystems};
use bevy::solari::prelude::SolariLighting;
use bevy::solari::scene::RaytracingSceneBindings;
use renzora_render_api::ReflectsParticles;
use wgpu::{BlasAABBGeometrySizeDescriptor, BlasAabbGeometry, AABB_GEOMETRY_MIN_STRIDE};

use super::gas::{light_on, SunItem};
use super::gas_reflect::{reflect_gases, Reflecting};
use super::liquid::LiquidUniform;
use super::material::GpuParticleMaterial3d;
use super::runtime::GpuEmitterLink;
use crate::gas::GasLight;
use crate::render::material::ParticleMaterialParams;
use crate::render::{
    MeshParticles, MeshTemplate, ParticleMaterial3d, ParticleRenderer, ATTRIBUTE_PARTICLE_AXIS, ATTRIBUTE_PARTICLE_EXTRA,
    ATTRIBUTE_PARTICLE_PARAMS,
};

/// The most of one emitter's particles, or stretches of ribbon, that reflect.
/// A pool may hold a million, whose boxes would take some hundreds of megabytes
/// and longer to build than the picture takes to draw.
pub const MOST_BOXES: u32 = 1 << 17;

/// How much of the ambient light Bevy has a rough surface give back, seen
/// straight on: `EnvBRDFApprox` of white at roughness 1.
const AMBIENT_SHARE: f32 = 0.45;

/// How far a liquid's particle has a say in where the surface is, in spaces
/// between particles: `REACH` in `liquid_reflect.wesl`.
const LIQUID_REACH: f32 = 2.0;

/// Pixels to a side of what mirrors are listed by: `TILE` in
/// `mirror_tiles.wesl`.
const TILE: u32 = 16;

/// Threads in a workgroup of `gather`.
const GATHER_THREADS: u32 = 64;

/// Bytes of a `Bounds` in the shaders: two corners.
const BOUNDS_SIZE: u64 = 24;

/// Emitters with a list of tiles of their own: 32 * WORDS in `mirror_tiles.wesl`.
/// The rest share the one after, which has every shiny tile in it. A list has
/// room for the whole picture, so one each for all that a script may spawn could
/// come to a gigabyte.
const TOLD_APART: u32 = 256;

/// Bytes of a `Found` in `mirror_tiles.wesl`: an indirect dispatch, and a count.
const FOUND_SIZE: u64 = 16;

/// A particle, or one end of a stretch of ribbon: `Point` in the shader.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct Point {
    /// `w` the width.
    pub center: Vec4,
    /// What it lies along, `w` the height.
    pub axis: Vec4,
    pub color: Vec4,
    /// Seed, life, frame, and `w` the turn, or how far along its ribbon.
    pub extra: Vec4,
}

/// What an emitter's points are, as the shader numbers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Kind {
    Quads = 0,
    Ribbon = 1,
    Tube = 2,
    Meshes = 3,
    Liquid = 4,
}

impl Kind {
    fn of(params: &ParticleMaterialParams) -> Self {
        if params.shape.x > 0.5 {
            Self::Meshes
        } else if params.mode.y > 3.5 {
            Self::Tube
        } else if params.mode.y > 2.5 {
            Self::Ribbon
        } else {
            Self::Quads
        }
    }

    fn is_strip(self) -> bool {
        matches!(self, Self::Ribbon | Self::Tube)
    }

    /// Points to one box.
    fn ends(self) -> u32 {
        if self.is_strip() {
            2
        } else {
            1
        }
    }
}

#[derive(Clone, Copy, Default, ShaderType)]
struct Gathering {
    world_from_mesh: Mat4,
    eye: Vec4,
    counts: UVec4,
    reach: Vec4,
}

#[derive(Clone, Copy, Default, ShaderType)]
struct Look {
    to_sun: Vec4,
    sun: Vec4,
    sky: Vec4,
    tint: Vec4,
    turn: Mat4,
    what: UVec4,
}

#[derive(Resource, Clone)]
struct ReflectShaders {
    particles: Handle<Shader>,
    liquid: Handle<Shader>,
    tiles: Handle<Shader>,
}

pub(super) fn build(app: &mut App) {
    if app.get_sub_app(RenderApp).is_none() {
        return;
    }
    let server = app.world().resource::<AssetServer>();
    let shaders = ReflectShaders {
        particles: server.load("embedded://renzora_particles/shaders/particle_reflect.wesl"),
        liquid: server.load("embedded://renzora_particles/shaders/liquid_reflect.wesl"),
        tiles: server.load("embedded://renzora_particles/shaders/mirror_tiles.wesl"),
    };
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
    render_app
        .insert_resource(shaders)
        .init_resource::<Reflected>()
        .init_resource::<Pipelines>()
        .add_systems(ExtractSchedule, extract_particles)
        .add_systems(Render, prepare_particles.in_set(RenderSystems::PrepareBindGroups))
        .add_systems(
            RenderGraph,
            gather_particles
                .in_set(RenderGraphSystems::Render)
                .after(super::render::dispatch)
                .before(bevy::core_pipeline::schedule::camera_driver),
        )
        .add_systems(
            Core3d,
            // Over the gases: embers and sparks are mostly in front of a fire.
            reflect_particles
                .after(main_opaque_pass_3d)
                .after(reflect_gases)
                .before(main_transparent_pass_3d)
                .in_set(Core3dSystems::MainPass),
        );
}

// ── From the main world ─────────────────────────────────────────────────

/// Where an emitter's particles are to be had.
enum Source {
    /// The CPU's, in the render child's space: a point to each, two to a stretch
    /// of ribbon.
    Listed(Vec<Point>),
    /// The simulation's own buffers.
    Pool { particles: AssetId<ShaderBuffer>, state: AssetId<ShaderBuffer>, capacity: u32 },
}

struct Emitter {
    seen: bool,
    layers: RenderLayers,
    world: Affine3A,
    /// The middle of what it draws, in the world.
    middle: Vec3,
    params: ParticleMaterialParams,
    texture: Option<AssetId<Image>>,
    tint: Vec4,
    light: GasLight,
    kind: Kind,
    source: Source,
    template: Option<Arc<MeshTemplate>>,
    /// How far a liquid's particle reaches, and the radius of its ball.
    liquid: Vec2,
    /// Made when it is first seen, and again when it has outgrown them.
    boxes: Option<Boxes>,
    given: StorageBuffer<Vec<Point>>,
    ready: Option<Ready>,
}

#[derive(Resource, Default)]
struct Reflected {
    emitters: HashMap<Entity, Emitter>,
    /// By the template's address, which the template held in each keeps from
    /// being used again.
    meshes: HashMap<usize, OneMesh>,
    /// The box round each emitter's particles, by [`Ready::slot`].
    bounds: Option<Bounds>,
}

/// Room for a box round each of `slots` emitters.
struct Bounds {
    slots: u32,
    buffer: Buffer,
}

impl Bounds {
    fn new(device: &RenderDevice, slots: u32) -> Self {
        let buffer = device.create_buffer(&BufferDescriptor {
            label: Some("boxes round reflected emitters"),
            size: u64::from(slots) * BOUNDS_SIZE,
            usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self { slots, buffer }
    }
}

/// How an emitter's particles look.
struct Worn {
    params: ParticleMaterialParams,
    texture: Option<AssetId<Image>>,
    tint: Vec4,
}

type WearerItem<'a> = (
    Option<&'a MeshMaterial3d<ParticleMaterial3d>>,
    Option<&'a MeshMaterial3d<GpuParticleMaterial3d>>,
    WornMaterial<'a>,
);

#[cfg(feature = "material_graph")]
type WornMaterial<'a> = (
    Option<&'a MeshMaterial3d<crate::render::surface::ParticleGraphMaterial>>,
    Option<&'a MeshMaterial3d<crate::render::surface::GpuParticleGraphMaterial>>,
);
#[cfg(not(feature = "material_graph"))]
type WornMaterial<'a> = ();

/// Every material a particle may wear.
#[derive(SystemParam)]
struct Wardrobe<'w, 's> {
    cpu: Extract<'w, 's, Option<Res<'static, Assets<ParticleMaterial3d>>>>,
    gpu: Extract<'w, 's, Option<Res<'static, Assets<GpuParticleMaterial3d>>>>,
    #[cfg(feature = "material_graph")]
    cpu_graph: Extract<'w, 's, Option<Res<'static, Assets<crate::render::surface::ParticleGraphMaterial>>>>,
    #[cfg(feature = "material_graph")]
    gpu_graph: Extract<'w, 's, Option<Res<'static, Assets<crate::render::surface::GpuParticleGraphMaterial>>>>,
}

impl Wardrobe<'_, '_> {
    fn worn(&self, (cpu, gpu, graph): WearerItem) -> Option<Worn> {
        let plain = |params: &ParticleMaterialParams, texture: &Option<Handle<Image>>| Worn {
            params: *params,
            texture: texture.as_ref().map(Handle::id),
            tint: Vec4::ONE,
        };
        if let Some(m) = cpu.and_then(|h| self.cpu.as_ref()?.get(&h.0)) {
            return Some(plain(&m.params, &m.texture));
        }
        if let Some(m) = gpu.and_then(|h| self.gpu.as_ref()?.get(&h.0)) {
            return Some(plain(&m.params, &m.texture));
        }
        self.worn_material(graph)
    }

    #[cfg(feature = "material_graph")]
    fn worn_material(&self, (cpu, gpu): WornMaterial) -> Option<Worn> {
        if let Some(m) = cpu.and_then(|h| self.cpu_graph.as_ref()?.get(&h.0)) {
            return Some(material_look(&m.base, m.extension.particle));
        }
        let m = gpu.and_then(|h| self.gpu_graph.as_ref()?.get(&h.0))?;
        Some(material_look(&m.base, m.extension.particle))
    }

    #[cfg(not(feature = "material_graph"))]
    fn worn_material(&self, _: WornMaterial) -> Option<Worn> {
        None
    }
}

/// A project material as near as the particle shader comes to it: its colour,
/// its texture and whether it is lit.
#[cfg(feature = "material_graph")]
fn material_look(base: &StandardMaterial, mut params: ParticleMaterialParams) -> Worn {
    let texture = base.base_color_texture.as_ref().map(Handle::id);
    // Never the soft dot: the material fills its card.
    params.mode.z = if texture.is_some() { 1.0 } else { 2.0 };
    // Nor a flame or a puff, which the material draws nothing of.
    params.shading.x = 0.0;
    params.surface.x = if base.unlit { 0.0 } else { 1.0 };
    Worn { params, texture, tint: base.base_color.to_linear().to_vec4() }
}

type EmitterItem<'a> = (
    Entity,
    (&'a GlobalTransform, &'a InheritedVisibility, Option<&'a RenderLayers>, &'a Aabb),
    Option<&'a GpuEmitterLink>,
    Option<&'a ParticleRenderer>,
    Option<&'a MeshParticles>,
    WearerItem<'a>,
);

/// A liquid has no mesh in the scene, and so no material either.
type LiquidItem<'a> =
    (Entity, (&'a GlobalTransform, &'a InheritedVisibility, Option<&'a RenderLayers>, &'a Aabb), &'a GpuEmitterLink);

#[allow(clippy::type_complexity)]
fn extract_particles(
    mut reflected: ResMut<Reflected>,
    cameras: Extract<Query<(), (With<Camera>, With<SolariLighting>, With<ReflectsParticles>)>>,
    skies: Extract<Query<(), (With<Camera>, With<EnvironmentMapLight>)>>,
    emitters: Extract<Query<EmitterItem<'static>, (With<Mesh3d>, Or<(With<GpuEmitterLink>, With<ParticleRenderer>)>)>>,
    liquids: Extract<Query<LiquidItem<'static>, Without<Mesh3d>>>,
    wardrobe: Wardrobe,
    meshes: Extract<Res<Assets<Mesh>>>,
    suns: Extract<Query<SunItem<'static>>>,
    ambient: Extract<Option<Res<GlobalAmbientLight>>>,
    atmospheres: Extract<Query<(), With<Atmosphere>>>,
) {
    if cameras.is_empty() {
        reflected.emitters.clear();
        return;
    }
    for e in reflected.emitters.values_mut() {
        e.seen = false;
    }
    let light_for = |layers: &RenderLayers| {
        // The sky it goes by is a share of the sun, which is right only where the
        // camera's own lit particles have a sky on them.
        let mut light = light_on(layers, suns.iter(), None, !atmospheres.is_empty());
        if skies.is_empty() {
            light.sky = Vec3::ZERO;
        }
        light.sky += ambient.as_ref().map_or(Vec3::ZERO, |a| a.color.to_linear().to_vec3() * a.brightness * AMBIENT_SHARE);
        light
    };
    for (entity, (world, visible, layers, bounds), link, renderer, copies, wearer) in &emitters {
        if !visible.get() || !world.affine().is_finite() {
            continue;
        }
        let Some(worn) = wardrobe.worn(wearer) else { continue };
        let kind = Kind::of(&worn.params);
        let template = copies.and_then(|c| c.template.clone());
        if kind == Kind::Meshes && template.is_none() {
            // Still loading: there is nothing to copy.
            continue;
        }
        let old = reflected.emitters.remove(&entity);
        let source = if let Some(link) = link {
            Source::Pool { particles: link.particles.id(), state: link.state.id(), capacity: link.capacity }
        } else {
            let Some(mesh) = renderer.and_then(|r| meshes.get(&r.mesh)) else { continue };
            let mut points = Vec::new();
            list_points(mesh, kind, template.as_deref().map_or(1, MeshTemplate::vertex_count), &mut points);
            Source::Listed(points)
        };
        let layers = layers.cloned().unwrap_or_default();
        let light = light_for(&layers);
        let (boxes, given) = old.map_or_else(Default::default, |e| (e.boxes, e.given));
        let emitter = Emitter {
            seen: true,
            layers,
            world: world.affine(),
            middle: world.transform_point(bounds.center.into()),
            params: worn.params,
            texture: worn.texture,
            tint: worn.tint,
            light,
            kind,
            source,
            template,
            liquid: Vec2::ZERO,
            boxes,
            given,
            ready: None,
        };
        reflected.emitters.insert(entity, emitter);
    }
    for (entity, (world, visible, layers, bounds), link) in &liquids {
        let Some(fluid) = link.fluid.filter(|f| f.draws_surface() && visible.get()) else { continue };
        let from_sim = world.affine() * link.to_mesh;
        if !from_sim.is_finite() {
            continue;
        }
        // The camera's own measure of it. The view it is for has no part in
        // these two.
        let measure = LiquidUniform::new(&fluid, Mat4::from(from_sim), Vec4::ONE, &Mat4::IDENTITY, false);
        let (ball, spacing) = (measure.size.x, measure.size.y);
        let layers = layers.cloned().unwrap_or_default();
        let light = light_for(&layers);
        let (boxes, given) = reflected.emitters.remove(&entity).map_or_else(Default::default, |e| (e.boxes, e.given));
        let emitter = Emitter {
            seen: true,
            layers,
            world: from_sim,
            middle: world.transform_point(bounds.center.into()),
            params: default(),
            texture: None,
            tint: Vec4::new(measure.look.x, measure.look.y, measure.look.w, spacing),
            light,
            kind: Kind::Liquid,
            source: Source::Pool { particles: link.particles.id(), state: link.state.id(), capacity: link.capacity },
            template: None,
            liquid: Vec2::new(LIQUID_REACH * spacing, ball),
            boxes,
            given,
            ready: None,
        };
        reflected.emitters.insert(entity, emitter);
    }
    reflected.emitters.retain(|_, e| e.seen);
}

/// The particles in a mesh the CPU backend wrote (`crate::render`), up to
/// [`MOST_BOXES`] of them or of their ribbons' stretches. `corners` is how many
/// vertices a mesh copy has.
pub fn list_points(mesh: &Mesh, kind: Kind, corners: usize, points: &mut Vec<Point>) {
    let three = |id| match mesh.try_attribute(id) {
        Ok(VertexAttributeValues::Float32x3(v)) => Some(v),
        _ => None,
    };
    let four = |id| match mesh.try_attribute(id) {
        Ok(VertexAttributeValues::Float32x4(v)) => Some(v),
        _ => None,
    };
    let (Some(center), Some(axis), Some(color), Some(params), Some(extra)) = (
        three(Mesh::ATTRIBUTE_POSITION),
        three(ATTRIBUTE_PARTICLE_AXIS),
        four(Mesh::ATTRIBUTE_COLOR.id),
        four(ATTRIBUTE_PARTICLE_PARAMS.id),
        four(ATTRIBUTE_PARTICLE_EXTRA.id),
    ) else {
        return;
    };
    let Ok(VertexAttributeValues::Float32x2(corner)) = mesh.try_attribute(Mesh::ATTRIBUTE_UV_0) else { return };
    let Some(Indices::U32(indices)) = mesh.indices() else { return };

    let point = |v: usize| {
        let [width, height, turn, frame] = params[v];
        let [seed, life, ..] = extra[v];
        let last = if kind.is_strip() { corner[v][1] } else { turn };
        Point {
            center: Vec3::from(center[v]).extend(width),
            axis: Vec3::from(axis[v]).extend(height),
            color: Vec4::from(color[v]),
            extra: Vec4::new(seed, life, frame, last),
        }
    };
    let most = MOST_BOXES as usize;
    if !kind.is_strip() {
        let corners = if kind == Kind::Quads { 4 } else { corners.max(1) };
        points.extend((0..center.len()).step_by(corners).take(most).map(point));
        return;
    }
    // Each stretch is a row of quads, one across a flat ribbon and one to each
    // side of a tube, from one ring of vertices to the next. The first of them
    // says how many vertices a ring has.
    let Some(ring) = indices.get(5).and_then(|next| next.checked_sub(indices[0])).filter(|&ring| ring >= 2) else { return };
    let stretch = 6 * (ring as usize - 1);
    for first in indices.chunks_exact(stretch).take(most) {
        points.push(point(first[0] as usize));
        points.push(point(first[5] as usize));
    }
}

// ── On the GPU ──────────────────────────────────────────────────────────

/// An emitter's particles in the world, and the structure of their boxes.
struct Boxes {
    room: u32,
    ends: u32,
    boxes: Buffer,
    points: Buffer,
    blas: Blas,
    tlas: Tlas,
}

const DYNAMIC: AccelerationStructureFlags = AccelerationStructureFlags::PREFER_FAST_BUILD;
/// A box asked about twice would be blended twice.
const ONCE: AccelerationStructureGeometryFlags = AccelerationStructureGeometryFlags::NO_DUPLICATE_ANY_HIT_INVOCATION;

/// A structure of one other, where it stands.
fn holding(device: &RenderDevice, blas: &Blas, label: &str, flags: AccelerationStructureFlags) -> Tlas {
    let mut tlas = device.wgpu_device().create_tlas(&CreateTlasDescriptor {
        label: Some(label),
        max_instances: 1,
        flags,
        update_mode: AccelerationStructureUpdateMode::Build,
    });
    tlas[0] = Some(TlasInstance::from_blas_untransformed(blas));
    tlas
}

impl Boxes {
    fn new(device: &RenderDevice, room: u32, ends: u32) -> Self {
        let buffer = |label, size, usage| {
            device.create_buffer(&BufferDescriptor { label: Some(label), size, usage: usage | BufferUsages::STORAGE, mapped_at_creation: false })
        };
        let blas = device.wgpu_device().create_blas(
            &CreateBlasDescriptor {
                label: Some("reflected particles"),
                flags: DYNAMIC,
                update_mode: AccelerationStructureUpdateMode::Build,
            },
            BlasGeometrySizeDescriptors::AABBs { descriptors: vec![Self::size(room)] },
        );
        Self {
            room,
            ends,
            boxes: buffer("reflected particles' boxes", u64::from(room) * AABB_GEOMETRY_MIN_STRIDE, BufferUsages::BLAS_INPUT),
            points: buffer("reflected particles", u64::from(room * ends) * Point::min_size().get(), BufferUsages::empty()),
            tlas: holding(device, &blas, "reflected particles", DYNAMIC),
            blas,
        }
    }

    fn size(count: u32) -> BlasAABBGeometrySizeDescriptor {
        BlasAABBGeometrySizeDescriptor { primitive_count: count, flags: ONCE }
    }
}

/// The mesh an emitter's particles are copies of, for a ray to be tested against
/// in the mesh's own space.
struct OneMesh {
    _template: Arc<MeshTemplate>,
    corners: StorageBuffer<Vec<Vec4>>,
    indices: StorageBuffer<Vec<u32>>,
    size: BlasTriangleGeometrySizeDescriptor,
    blas: Blas,
    tlas: Tlas,
    built: bool,
}

impl OneMesh {
    fn new(device: &RenderDevice, queue: &RenderQueue, template: &Arc<MeshTemplate>) -> Self {
        let t = &**template;
        let rows = |i: usize| [t.positions[i].extend(t.uvs[i].x), t.normals[i].extend(t.uvs[i].y)];
        let mut corners = StorageBuffer::from((0..t.vertex_count()).flat_map(rows).collect::<Vec<_>>());
        let mut indices = StorageBuffer::from(t.indices.clone());
        corners.add_usages(BufferUsages::BLAS_INPUT);
        indices.add_usages(BufferUsages::BLAS_INPUT);
        corners.write_buffer(device, queue);
        indices.write_buffer(device, queue);
        let size = BlasTriangleGeometrySizeDescriptor {
            vertex_format: VertexFormat::Float32x3,
            vertex_count: t.vertex_count() as u32,
            index_format: Some(IndexFormat::Uint32),
            index_count: Some(t.indices.len() as u32),
            flags: ONCE,
        };
        let flags = AccelerationStructureFlags::PREFER_FAST_TRACE;
        let blas = device.wgpu_device().create_blas(
            &CreateBlasDescriptor { label: Some("reflected particle mesh"), flags, update_mode: AccelerationStructureUpdateMode::Build },
            BlasGeometrySizeDescriptors::Triangles { descriptors: vec![size.clone()] },
        );
        Self {
            _template: template.clone(),
            corners,
            indices,
            size,
            tlas: holding(device, &blas, "reflected particle mesh", flags),
            blas,
            built: false,
        }
    }
}

/// An emitter's bind groups for this frame.
struct Ready {
    /// Which of the lists and boxes are its own.
    slot: u32,
    count: u32,
    pooled: bool,
    gather: [BindGroup; 4],
    look: BindGroup,
    worn: BindGroup,
}

/// Made the first time there is something to reflect: on a GPU that cannot ray
/// trace, and in a project without Solari, they never are.
#[derive(Resource, Default)]
struct Pipelines(Option<MadePipelines>);

struct MadePipelines {
    gathering: BindGroupLayoutDescriptor,
    written: BindGroupLayoutDescriptor,
    given: BindGroupLayoutDescriptor,
    pool: BindGroupLayoutDescriptor,
    mirror: BindGroupLayoutDescriptor,
    /// `mirror`, and the list of where to look.
    listed_mirror: BindGroupLayoutDescriptor,
    tiles: BindGroupLayoutDescriptor,
    look: BindGroupLayoutDescriptor,
    look_at_mesh: BindGroupLayoutDescriptor,
    worn: BindGroupLayoutDescriptor,
    gather_given: CachedComputePipelineId,
    gather_pool: CachedComputePipelineId,
    reflect: CachedComputePipelineId,
    reflect_meshes: CachedComputePipelineId,
    reflect_liquid: CachedComputePipelineId,
    find_mirrors: CachedComputePipelineId,
}

impl MadePipelines {
    fn new(cache: &PipelineCache, shaders: &ReflectShaders, scene: &BindGroupLayoutDescriptor) -> Self {
        let layout = |name: &str, entries: &[_]| BindGroupLayoutDescriptor::new(format!("renzora_particles:reflect:{name}"), entries);
        let compute = ShaderStages::COMPUTE;
        let read = || storage_buffer_read_only_sized(false, None);
        let write = || storage_buffer_sized(false, None);
        let gathering =
            layout("gathering", &BindGroupLayoutEntries::sequential(compute, (uniform_buffer::<Gathering>(false), write())));
        let written = layout("written", &BindGroupLayoutEntries::single(compute, write()));
        let given = layout("given", &BindGroupLayoutEntries::single(compute, read()));
        // The places the particle materials bind them, for the fetch they share.
        let pool = layout(
            "pool",
            &BindGroupLayoutEntries::with_indices(
                compute,
                ((0, uniform_buffer::<ParticleMaterialParams>(false)), (3, read()), (4, read())),
            ),
        );
        let mirrors = BindGroupLayoutEntries::sequential(
            compute,
            (
                texture_storage_2d(TextureFormat::Rgba16Float, StorageTextureAccess::ReadWrite),
                texture_2d(TextureSampleType::Uint),
                texture_depth_2d(),
                uniform_buffer::<ViewUniform>(true),
                uniform_buffer::<GlobalsUniform>(false),
                uniform_buffer::<Vec4>(false),
                read(),
            ),
        );
        let listed_mirror = layout("listed_mirror", &mirrors);
        // Without the list, which is being written then.
        let mirror = layout("mirror", &mirrors[..6]);
        let tiles = layout("tiles", &BindGroupLayoutEntries::sequential(compute, (write(), write(), read())));
        let look = layout(
            "look",
            &BindGroupLayoutEntries::sequential(compute, (acceleration_structure(), read(), uniform_buffer::<Look>(false))),
        );
        let look_at_mesh = layout(
            "look_at_mesh",
            &BindGroupLayoutEntries::sequential(
                compute,
                (acceleration_structure(), read(), uniform_buffer::<Look>(false), acceleration_structure(), read(), read()),
            ),
        );
        let worn = layout(
            "worn",
            &BindGroupLayoutEntries::sequential(
                compute,
                (
                    uniform_buffer::<ParticleMaterialParams>(false),
                    texture_2d(TextureSampleType::Float { filterable: true }),
                    sampler(SamplerBindingType::Filtering),
                ),
            ),
        );
        let pipeline = |shader: &Handle<Shader>, label: &'static str, entry: &'static str, layout: Vec<_>, defs: &[&'static str]| {
            cache.queue_compute_pipeline(ComputePipelineDescriptor {
                label: Some(label.into()),
                layout,
                shader: shader.clone(),
                shader_defs: defs.iter().map(|&def| def.into()).collect(),
                entry_point: Some(entry.into()),
                // Not Bevy's default, and without it what was in the memory last
                // is a mirror here and a particle there: every emitter was listed
                // for tiles it was nowhere near, which nothing but the time showed.
                zero_initialize_workgroup_memory: true,
                ..default()
            })
        };
        let gather = |last: &BindGroupLayoutDescriptor| vec![gathering.clone(), written.clone(), written.clone(), last.clone()];
        let trace = |look: &BindGroupLayoutDescriptor| vec![scene.clone(), listed_mirror.clone(), look.clone(), worn.clone()];
        let particles = &shaders.particles;
        Self {
            gather_given: pipeline(particles, "gather_particles", "gather", gather(&given), &["GATHER"]),
            gather_pool: pipeline(particles, "gather_particle_pool", "gather", gather(&pool), &["GATHER", "GPU_PARTICLES"]),
            reflect: pipeline(particles, "particle_reflect", "reflect_particles", trace(&look), &["REFLECTED"]),
            reflect_meshes: pipeline(
                particles,
                "particle_reflect_meshes",
                "reflect_particles",
                trace(&look_at_mesh),
                &["REFLECTED", "MESH_PARTICLES"],
            ),
            reflect_liquid: pipeline(&shaders.liquid, "liquid_reflect", "reflect_liquid", trace(&look), &[]),
            find_mirrors: pipeline(&shaders.tiles, "find_mirrors", "find_mirrors", vec![tiles.clone(), mirror.clone()], &[]),
            gathering,
            written,
            given,
            pool,
            mirror,
            listed_mirror,
            tiles,
            look,
            look_at_mesh,
            worn,
        }
    }
}

type ReflectingView = (With<ExtractedCamera>, With<SolariLighting>, With<Reflecting>);

#[allow(clippy::too_many_arguments)]
fn prepare_particles(
    mut reflected: ResMut<Reflected>,
    mut pipelines: ResMut<Pipelines>,
    shaders: Res<ReflectShaders>,
    scene: Option<Res<RaytracingSceneBindings>>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    buffers: Res<RenderAssets<GpuShaderBuffer>>,
    images: Res<RenderAssets<GpuImage>>,
    fallback: Res<FallbackImage>,
    views: Query<(&ExtractedView, Option<&MainPassResolutionOverride>), ReflectingView>,
) {
    let Some(scene) = scene else { return };
    let Some((view, drawn_at)) = views.iter().next() else {
        reflected.meshes.clear();
        return;
    };
    if reflected.emitters.is_empty() {
        reflected.meshes.clear();
        return;
    }
    let made = pipelines.0.get_or_insert_with(|| MadePipelines::new(&cache, &shaders, &scene.bind_group_layout));
    // A pixel a metre away. Sizes in pixels are the first camera's: particles
    // are gathered once, for every camera there is.
    let pixel = 2.0 / (view.clip_from_view.y_axis.y * view.main_pass_viewport(drawn_at).w.max(1) as f32);
    let eye = view.world_from_view.translation();

    let Reflected { emitters, meshes, bounds } = &mut *reflected;
    meshes.retain(|&at, _| emitters.values().any(|e| e.template.as_ref().is_some_and(|t| Arc::as_ptr(t) as usize == at)));
    let slots = (emitters.len() as u32).min(TOLD_APART + 1);
    if bounds.as_ref().is_none_or(|b| b.slots < slots) {
        // By doubling, so that a script spawning effects is not given a new one
        // for each.
        *bounds = Some(Bounds::new(&device, slots.next_power_of_two().clamp(16, TOLD_APART + 1)));
    }
    let Some(bounds) = bounds else { return };
    for (slot, e) in (0..).zip(emitters.values_mut()) {
        let place = (u32::min(slot, TOLD_APART), &bounds.buffer);
        e.ready = prepare_emitter(e, meshes, made, place, (eye, pixel), &cache, &device, &queue, &buffers, &images, &fallback);
    }
}

#[allow(clippy::too_many_arguments)]
fn prepare_emitter(
    e: &mut Emitter,
    meshes: &mut HashMap<usize, OneMesh>,
    made: &MadePipelines,
    (slot, bounds): (u32, &Buffer),
    (eye, pixel): (Vec3, f32),
    cache: &PipelineCache,
    device: &RenderDevice,
    queue: &RenderQueue,
    buffers: &RenderAssets<GpuShaderBuffer>,
    images: &RenderAssets<GpuImage>,
    fallback: &FallbackImage,
) -> Option<Ready> {
    let ends = e.kind.ends();
    // A trail's points, 1 where a strip is not a slot's own.
    let rows = if e.kind.is_strip() { (e.params.gpu.w as u32).max(1) } else { 1 };
    let count = match &e.source {
        Source::Listed(points) => points.len() as u32 / ends,
        Source::Pool { capacity, .. } => capacity.saturating_mul(rows),
    };
    let count = count.min(MOST_BOXES);
    if count == 0 {
        return None;
    }
    // Asked first, or a texture still loading would be a white card.
    let image = match e.texture {
        Some(id) => images.get(id)?,
        None => &fallback.d2,
    };
    if e.boxes.as_ref().is_none_or(|b| b.room < count || b.ends != ends) {
        // Room for a burst to come, so that an emitter filling up is not given a
        // new structure every frame. A pool never grows.
        let room = if matches!(e.source, Source::Pool { .. }) { count } else { count.next_power_of_two().max(64) };
        e.boxes = Some(Boxes::new(device, room, ends));
    }
    let boxes = e.boxes.as_ref()?;

    let mut worn_params = UniformBuffer::from(e.params);
    worn_params.write_buffer(device, queue);
    let mut gathering = UniformBuffer::from(Gathering {
        world_from_mesh: Mat4::from(e.world),
        eye: eye.extend(if e.params.shape.y > 0.5 { pixel } else { 0.0 }),
        counts: UVec4::new(count, e.kind as u32, rows, slot),
        reach: match &e.template {
            Some(template) => Vec4::splat(template.radius),
            None => e.liquid.extend(0.0).extend(0.0),
        },
    });
    gathering.write_buffer(device, queue);
    let turned = |axis: Vec3| axis.normalize_or_zero().extend(0.0);
    let m = Mat3::from(e.world.matrix3);
    let mut look = UniformBuffer::from(Look {
        to_sun: e.light.to_sun.extend(0.0),
        sun: e.light.sun.extend(0.0),
        sky: e.light.sky.extend(0.0),
        tint: e.tint,
        turn: Mat4::from_cols(turned(m.x_axis), turned(m.y_axis), turned(m.z_axis), Vec4::W),
        what: UVec4::new(e.kind as u32, slot, 0, 0),
    });
    look.write_buffer(device, queue);

    let group = |label, layout: &BindGroupLayoutDescriptor, entries: &[_]| {
        device.create_bind_group(label, &cache.get_bind_group_layout(layout), entries)
    };
    let source = match &mut e.source {
        Source::Listed(points) => {
            // They are listed afresh every frame.
            e.given.set(std::mem::take(points));
            e.given.write_buffer(device, queue);
            group("reflected_given", &made.given, &BindGroupEntries::single(e.given.binding()?))
        }
        Source::Pool { particles, state, .. } => {
            let (particles, state) = (buffers.get(*particles)?, buffers.get(*state)?);
            let entries = BindGroupEntries::with_indices((
                (0, worn_params.binding()?),
                (3, particles.buffer.as_entire_binding()),
                (4, state.buffer.as_entire_binding()),
            ));
            group("reflected_pool", &made.pool, &entries)
        }
    };
    let gather = [
        group(
            "reflected_gathering",
            &made.gathering,
            &BindGroupEntries::sequential((gathering.binding()?, bounds.as_entire_binding())),
        ),
        group("reflected_boxes", &made.written, &BindGroupEntries::single(boxes.boxes.as_entire_binding())),
        group("reflected_points", &made.written, &BindGroupEntries::single(boxes.points.as_entire_binding())),
        source,
    ];
    let (tlas, points, look) = (boxes.tlas.as_binding(), boxes.points.as_entire_binding(), look.binding()?);
    let look = match &e.template {
        Some(template) if e.kind == Kind::Meshes => {
            let mesh = meshes.entry(Arc::as_ptr(template) as usize).or_insert_with(|| OneMesh::new(device, queue, template));
            let entries = BindGroupEntries::sequential((
                tlas,
                points,
                look,
                mesh.tlas.as_binding(),
                mesh.corners.binding()?,
                mesh.indices.binding()?,
            ));
            group("reflected_look_at_mesh", &made.look_at_mesh, &entries)
        }
        _ => group("reflected_look", &made.look, &BindGroupEntries::sequential((tlas, points, look))),
    };
    let worn = group(
        "reflected_worn",
        &made.worn,
        &BindGroupEntries::sequential((worn_params.binding()?, &image.texture_view, &image.sampler)),
    );
    Some(Ready { slot, count, pooled: matches!(e.source, Source::Pool { .. }), gather, look, worn })
}

/// Write out where every particle is, and build the structures of their boxes.
fn gather_particles(mut ctx: RenderContext, mut reflected: ResMut<Reflected>, pipelines: Res<Pipelines>, cache: Res<PipelineCache>) {
    let Some(made) = &pipelines.0 else { return };
    let (Some(given), Some(pool)) =
        (cache.get_compute_pipeline(made.gather_given), cache.get_compute_pipeline(made.gather_pool))
    else {
        return;
    };
    let Reflected { emitters, meshes, bounds } = &mut *reflected;
    let Some(bounds) = bounds else { return };
    let ready: Vec<_> = emitters.values().filter_map(|e| Some((e.ready.as_ref()?, e.boxes.as_ref()?))).collect();
    if ready.is_empty() {
        return;
    }
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let encoder = ctx.command_encoder();
    let span = diagnostics.time_span(encoder, "particle_reflect_build");
    // All of it: a slot nobody has now must not keep the last one's box.
    encoder.clear_buffer(&bounds.buffer, 0, None);
    {
        let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor { label: Some("gather_particles"), timestamp_writes: None });
        for (r, _) in &ready {
            pass.set_pipeline(if r.pooled { pool } else { given });
            for (at, group) in r.gather.iter().enumerate() {
                pass.set_bind_group(at as u32, group, &[]);
            }
            pass.dispatch_workgroups(r.count.div_ceil(GATHER_THREADS), 1, 1);
        }
    }

    let sizes: Vec<_> = ready.iter().map(|(r, _)| Boxes::size(r.count)).collect();
    let mut builds: Vec<_> = ready
        .iter()
        .zip(&sizes)
        .map(|((_, b), size)| BlasBuildEntry {
            blas: &b.blas,
            geometry: BlasGeometries::AabbGeometries(vec![BlasAabbGeometry {
                size,
                stride: AABB_GEOMETRY_MIN_STRIDE,
                aabb_buffer: &b.boxes,
                primitive_offset: 0,
            }]),
        })
        .collect();
    let mut holders: Vec<&Tlas> = ready.iter().map(|(_, b)| &b.tlas).collect();
    for mesh in meshes.values().filter(|m| !m.built) {
        let (Some(corners), Some(indices)) = (mesh.corners.buffer(), mesh.indices.buffer()) else { continue };
        builds.push(BlasBuildEntry {
            blas: &mesh.blas,
            geometry: BlasGeometries::TriangleGeometries(vec![BlasTriangleGeometry {
                size: &mesh.size,
                vertex_buffer: corners,
                first_vertex: 0,
                vertex_stride: 2 * Vec4::min_size().get(),
                index_buffer: Some(indices),
                first_index: Some(0),
                transform_buffer: None,
                transform_buffer_offset: None,
            }]),
        });
        holders.push(&mesh.tlas);
    }
    encoder.build_acceleration_structures(&builds, holders);
    span.end(encoder);
    for mesh in meshes.values_mut() {
        mesh.built = true;
    }
}

type MirroringView = (
    &'static ViewTarget,
    &'static ViewPrepassTextures,
    &'static ViewUniformOffset,
    &'static ExtractedView,
    Option<&'static MainPassResolutionOverride>,
    Option<&'static RenderLayers>,
);

/// Which of a camera's mirrors each emitter may show in, in tiles. One is enough
/// for every camera: they draw one after another, and each lists its own before
/// it looks.
struct MirrorTiles {
    /// Tiles, for every slot together.
    room: u32,
    slots: u32,
    tiles: Buffer,
    /// To each slot an indirect dispatch, and after it how many tiles were found.
    args: Buffer,
    /// `args` before any are found.
    none: Buffer,
}

impl MirrorTiles {
    fn new(device: &RenderDevice, queue: &RenderQueue, room: u32, slots: u32) -> Self {
        let buffer = |label, size, usage| {
            device.create_buffer(&BufferDescriptor {
                label: Some(label),
                size,
                usage: usage | BufferUsages::STORAGE | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let size = u64::from(slots) * FOUND_SIZE;
        let none = buffer("no mirror tiles", size, BufferUsages::COPY_SRC);
        // Four groups to a tile.
        let one = [0u32, 4, 1, 0].map(u32::to_le_bytes);
        queue.write_buffer(&none, 0, &one.as_flattened().repeat(slots as usize));
        Self {
            room,
            slots,
            tiles: buffer("mirror tiles", u64::from(room) * 4, BufferUsages::empty()),
            args: buffer("mirror tile counts", size, BufferUsages::INDIRECT),
            none,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn reflect_particles(
    view: ViewQuery<MirroringView, (With<SolariLighting>, With<Reflecting>)>,
    reflected: Res<Reflected>,
    pipelines: Res<Pipelines>,
    scene: Option<Res<RaytracingSceneBindings>>,
    cache: Res<PipelineCache>,
    view_uniforms: Res<ViewUniforms>,
    globals: Res<GlobalsBuffer>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut mirrors: Local<Option<MirrorTiles>>,
    mut ctx: RenderContext,
) {
    let (target, prepass, view_offset, extracted, drawn_at, layers) = view.into_inner();
    let (Some(made), Some(scene)) = (&pipelines.0, scene) else { return };
    // The gather pipelines too: until they ran there is nothing built to trace.
    let built = [made.gather_given, made.gather_pool].iter().all(|&id| cache.get_compute_pipeline(id).is_some());
    let pipelines = [made.reflect, made.reflect_meshes, made.reflect_liquid, made.find_mirrors].map(|id| cache.get_compute_pipeline(id));
    let ([Some(flat), Some(solid), Some(liquid), Some(find)], true) = (pipelines, built) else { return };
    let rect = extracted.main_pass_viewport(drawn_at);
    let mut viewport = UniformBuffer::from(rect.as_vec4());
    viewport.write_buffer(&device, &queue);
    let (Some(scene), Some(gbuffer), Some(depth), Some(uniforms), Some(globals), Some(viewport)) = (
        &scene.bind_group,
        prepass.deferred_view(),
        prepass.depth_only_view(),
        view_uniforms.uniforms.binding(),
        globals.buffer.binding(),
        viewport.binding(),
    ) else {
        return;
    };
    // The farthest emitter first, as the transparent phase has them.
    let layers = layers.cloned().unwrap_or_default();
    let eye = extracted.world_from_view.translation();
    let mut order: Vec<_> = reflected
        .emitters
        .values()
        .filter(|e| e.layers.intersects(&layers))
        .filter_map(|e| Some((e.middle.distance_squared(eye), e.kind, e.ready.as_ref()?)))
        .collect();
    if order.is_empty() {
        return;
    }
    order.sort_by(|a, b| b.0.total_cmp(&a.0));

    let across = UVec2::new(rect.z, rect.w).map(|side| side.div_ceil(TILE));
    let Some(bounds) = &reflected.bounds else { return };
    let room = across.x * across.y * bounds.slots;
    if room == 0 {
        return;
    }
    if mirrors.as_ref().is_none_or(|m| m.room < room || m.slots != bounds.slots) {
        *mirrors = Some(MirrorTiles::new(&device, &queue, room, bounds.slots));
    }
    let Some(mirrors) = &*mirrors else { return };
    let entries = BindGroupEntries::sequential((
        target.get_unsampled_color_attachment().view,
        gbuffer,
        depth,
        uniforms,
        globals,
        viewport,
        mirrors.tiles.as_entire_binding(),
    ));
    let group = device.create_bind_group("particle_reflect", &cache.get_bind_group_layout(&made.listed_mirror), &entries);
    let find_in = device.create_bind_group("find_mirrors", &cache.get_bind_group_layout(&made.mirror), &entries[..6]);
    let find_to = device.create_bind_group(
        "mirror_tiles",
        &cache.get_bind_group_layout(&made.tiles),
        &BindGroupEntries::sequential((
            mirrors.tiles.as_entire_binding(),
            mirrors.args.as_entire_binding(),
            bounds.buffer.as_entire_binding(),
        )),
    );
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let encoder = ctx.command_encoder();
    encoder.copy_buffer_to_buffer(&mirrors.none, 0, &mirrors.args, 0, u64::from(mirrors.slots) * FOUND_SIZE);
    let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor { label: Some("particle_reflect"), timestamp_writes: None });
    let span = diagnostics.time_span(&mut pass, "particle_reflect");
    let finding = diagnostics.time_span(&mut pass, "particle_reflect_find");
    pass.set_pipeline(find);
    pass.set_bind_group(0, &find_to, &[]);
    pass.set_bind_group(1, &find_in, &[view_offset.offset]);
    pass.dispatch_workgroups(across.x, across.y, 1);
    finding.end(&mut pass);
    for (_, kind, ready) in order {
        pass.set_pipeline(match kind {
            Kind::Meshes => solid,
            Kind::Liquid => liquid,
            Kind::Quads | Kind::Ribbon | Kind::Tube => flat,
        });
        pass.set_bind_group(0, scene, &[]);
        pass.set_bind_group(1, &group, &[view_offset.offset]);
        pass.set_bind_group(2, &ready.look, &[]);
        pass.set_bind_group(3, &ready.worn, &[]);
        pass.dispatch_workgroups_indirect(&mirrors.args, u64::from(ready.slot) * FOUND_SIZE);
    }
    span.end(&mut pass);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asset::{Facing, RenderSettings, RibbonKind};
    use crate::sim::ParticleBuffer;

    fn listed(render: &RenderSettings, kind: Kind) -> Vec<Point> {
        let particles = ParticleBuffer {
            id: (0..5).collect(),
            age: vec![0.5; 5],
            lifetime: vec![1.0; 5],
            position: (0..5).map(|i| Vec3::new(i as f32, 0.0, 0.0)).collect(),
            velocity: vec![Vec3::ZERO; 5],
            base_size: vec![Vec2::new(0.2, 0.4); 5],
            size: vec![Vec2::new(0.2, 0.4); 5],
            rotation: vec![0.0; 5],
            angular_velocity: vec![0.0; 5],
            base_color: vec![Vec4::ONE; 5],
            color: vec![Vec4::ONE; 5],
            generation: vec![0; 5],
            ..default()
        };
        let mut mesh = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, bevy::asset::RenderAssetUsages::default());
        crate::render::write_mesh(&mut mesh, &particles, render, Affine3A::IDENTITY);
        let mut points = Vec::new();
        list_points(&mesh, kind, 1, &mut points);
        points
    }

    #[test]
    fn every_card_in_the_mesh_is_listed_once() {
        let points = listed(&RenderSettings::default(), Kind::Quads);
        let x: Vec<f32> = points.iter().map(|p| p.center.x).collect();
        assert_eq!(x, [0.0, 1.0, 2.0, 3.0, 4.0]);
        assert!(points.iter().all(|p| p.center.w == 0.2 && p.axis.w == 0.4));
    }

    #[test]
    fn a_ribbon_is_listed_as_its_stretches() {
        let mut render = RenderSettings { facing: Facing::Ribbon, ..default() };
        render.ribbon.kind = RibbonKind::Connect;
        for (tube, kind) in [(false, Kind::Ribbon), (true, Kind::Tube)] {
            if tube {
                render.ribbon.shape = crate::asset::RibbonShape::Tube;
            }
            let points = listed(&render, kind);
            // Newest first: from the fifth particle down to the first.
            let x: Vec<f32> = points.iter().map(|p| p.center.x).collect();
            assert_eq!(x, [4.0, 3.0, 3.0, 2.0, 2.0, 1.0, 1.0, 0.0], "tube: {tube}");
            assert_eq!((points[0].extra.w, points[7].extra.w), (-0.5, 0.5));
        }
    }
}
