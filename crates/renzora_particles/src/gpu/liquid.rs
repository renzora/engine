//! Drawing a fluid as a liquid surface, in screen space.
//!
//! The particles are never turned into a mesh. Per camera, per liquid:
//!
//! 1. each particle is drawn as a ball at half size, keeping the nearest one's
//!    distance, and again at quarter size, added up, for how much liquid a ray
//!    passes (`liquid_splat.wesl`);
//! 2. the distances are smoothed into one sheet (`liquid_smooth.wgsl`);
//! 3. the scene so far is copied, and a fullscreen draw shades the sheet over
//!    it: normals from the distances, the copy refracted and tinted, and the
//!    camera's own lights and reflections (`liquid_shade.wesl`).
//!
//! It costs by the pixels covered rather than by the volume, and works at any
//! place and size, which a surface mesh from a grid would not.
//!
//! It runs between the opaque and the transparent pass and writes the camera's
//! depth, so smoke and glass in front of the water draw over it and what is
//! behind it does not. What is behind it and transparent is not seen through
//! it, since that has not been drawn yet.
//!
//! The liquid has no mesh in the scene, so it casts no shadow, and the ray
//! traced renderer does not see it: `super::particle_reflect` puts it in that
//! one's reflections.

use std::collections::HashMap;
use std::num::NonZeroU64;

use bevy::asset::{AssetId, AssetServer};
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::RenderLayers;
use bevy::camera::{MainPassResolutionOverride, Viewport};
use bevy::core_pipeline::core_3d::{main_opaque_pass_3d, main_transparent_pass_3d};
use bevy::core_pipeline::prepass::ViewPrepassTextures;
use bevy::core_pipeline::{Core3d, Core3dSystems};
use bevy::pbr::deferred::DeferredLightingLayout;
use bevy::pbr::{main_transmissive_pass_3d, MeshPipelineKey, MeshViewBindGroup, ViewKeyCache};
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{
    sampler, storage_buffer_read_only_sized, texture_2d, texture_depth_2d, texture_storage_2d, uniform_buffer,
};
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BlendComponent, BlendFactor,
    BlendOperation, BlendState, CachedComputePipelineId, CachedRenderPipelineId, ColorTargetState, ColorWrites,
    CompareFunction, ComputePassDescriptor, DepthStencilState, Extent3d, FilterMode, FragmentState, LoadOp,
    MultisampleState, Operations, PipelineCache, PrimitiveState, RenderPassColorAttachment,
    RenderPassDepthStencilAttachment, RenderPassDescriptor, RenderPipelineDescriptor, Sampler, SamplerBindingType,
    SamplerDescriptor, ShaderStages, ShaderType, SpecializedRenderPipeline,
    StorageTextureAccess, StoreOp, Texture, TextureDescriptor, TextureDimension, TextureFormat,
    TextureSampleType, TextureUsages, TextureView, TextureViewDescriptor, UniformBuffer, VertexState,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::storage::{GpuShaderBuffer, ShaderBuffer};
use bevy::render::texture::TextureCache;
use bevy::render::view::{ExtractedView, ViewDepthStencilTexture, ViewTarget, ViewUniform, ViewUniformOffset, ViewUniforms};
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderSystems};
use bevy::shader::ShaderDefVal;

use super::layout::PARTICLE_STRIDE;
use super::render::queue;
use super::runtime::GpuEmitterLink;
use crate::fluid::Fluid;

/// Workgroup edge in `liquid_smooth.wgsl`.
const WORKGROUP: u32 = 8;
/// Times the distances are smoothed each way, before a last narrow round.
/// Separated into directions the filter leaves streaks, which a second round
/// removes.
const ROUNDS: usize = 2;

/// The distance, and how covered the pixel is, which is where the outline is.
const DISTANCE: TextureFormat = TextureFormat::Rg32Float;
const THICKNESS: TextureFormat = TextureFormat::Rgba16Float;
const DEPTH: TextureFormat = TextureFormat::Depth32Float;

pub fn smooth_source() -> &'static str {
    include_str!("liquid_smooth.wgsl")
}

/// `Liquid` in the three shaders.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct LiquidUniform {
    pub world_from_sim: Mat4,
    pub size: Vec4,
    pub look: Vec4,
    pub viewport: Vec4,
    pub camera: Vec4,
}

impl LiquidUniform {
    /// `viewport` is the drawn rectangle of the target, corner and size.
    pub fn new(fluid: &Fluid, world_from_sim: Mat4, viewport: Vec4, clip_from_view: &Mat4, scene_depth: bool) -> Self {
        let fluid = fluid.sanitized();
        let s = fluid.surface;
        // One number for a scale that may differ by axis: the volume's.
        let scale = world_from_sim.determinant().abs().cbrt();
        let spacing = 2.0 * fluid.radius * if scale.is_finite() { scale } else { 1.0 };
        // Balls wide enough to leave no hole between neighbours, which sit up
        // to 0.71 spacings from the middle of a gap.
        let ball = 0.8 * spacing;
        // A ball of this chord through its middle holds the cube of liquid a
        // particle stands for, so the thickness is in metres.
        let chord = 1.5 / std::f32::consts::PI * spacing;
        let ortho = clip_from_view.w_axis.w == 1.0;
        Self {
            world_from_sim,
            size: Vec4::new(ball, spacing, chord, 2.0 * s.smoothing * spacing),
            look: Vec4::new(s.clarity, s.cloudiness, s.refraction, s.roughness),
            viewport,
            camera: Vec4::new(
                clip_from_view.y_axis.y * 0.5 * viewport.w * 0.5,
                f32::from(u8::from(ortho)),
                f32::from(u8::from(scene_depth)),
                0.0,
            ),
        }
    }
}

/// Whether a box is wholly outside the camera's view. The bounds are padded by
/// the runtime for being a frame late.
pub fn out_of_view(clip_from_local: &Mat4, bounds: &Aabb) -> bool {
    let (c, h) = (Vec3::from(bounds.center), Vec3::from(bounds.half_extents));
    let corners: [Vec4; 8] = std::array::from_fn(|i| {
        let side = Vec3::new(
            if i & 1 == 0 { -1.0 } else { 1.0 },
            if i & 2 == 0 { -1.0 } else { 1.0 },
            if i & 4 == 0 { -1.0 } else { 1.0 },
        );
        *clip_from_local * (c + h * side).extend(1.0)
    });
    // The far plane is at infinity, so it hides nothing.
    let outside: [fn(&Vec4) -> bool; 5] =
        [|p| p.x < -p.w, |p| p.x > p.w, |p| p.y < -p.w, |p| p.y > p.w, |p| p.z > p.w];
    outside.iter().any(|out| corners.iter().all(out))
}

struct ExtractedLiquid {
    entity: Entity,
    particles: AssetId<ShaderBuffer>,
    capacity: u32,
    fluid: Fluid,
    world: Mat4,
    to_mesh: Mat4,
    bounds: Aabb,
    layers: RenderLayers,
}

#[derive(Resource, Default)]
struct Liquids(Vec<ExtractedLiquid>);

/// Register the liquid pass. The two `.wesl` files are embedded by the crate's
/// plugin, with its other shaders.
pub(super) fn build(app: &mut App) {
    if app.get_sub_app(RenderApp).is_none() {
        return;
    }
    let Some(mut shaders) = app.world_mut().get_resource_mut::<Assets<Shader>>() else { return };
    let smooth = shaders.add(renzora_shader_api::shader_source::shader(
        smooth_source().to_string(),
        "renzora_particles/gpu/liquid_smooth.wgsl",
    ));
    let server = app.world().resource::<AssetServer>();
    let handles = LiquidShaders {
        splat: server.load("embedded://renzora_particles/shaders/liquid_splat.wesl"),
        shade: server.load("embedded://renzora_particles/shaders/liquid_shade.wesl"),
        smooth,
    };
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
    render_app
        .insert_resource(handles)
        .init_resource::<Liquids>()
        .add_systems(ExtractSchedule, extract_liquids)
        .add_systems(Render, prepare_liquids.in_set(RenderSystems::PrepareBindGroups))
        .add_systems(
            Core3d,
            draw_liquids
                .after(main_opaque_pass_3d)
                .after(main_transmissive_pass_3d)
                .before(main_transparent_pass_3d)
                .in_set(Core3dSystems::MainPass),
        );
}

#[derive(Resource, Clone)]
struct LiquidShaders {
    splat: Handle<Shader>,
    shade: Handle<Shader>,
    smooth: Handle<Shader>,
}

type LiquidItem = (
    Entity,
    &'static GpuEmitterLink,
    &'static GlobalTransform,
    &'static Aabb,
    &'static InheritedVisibility,
    Option<&'static RenderLayers>,
);

fn extract_liquids(mut liquids: ResMut<Liquids>, links: Extract<Query<LiquidItem>>) {
    liquids.0.clear();
    for (entity, link, transform, bounds, visible, layers) in &links {
        let Some(fluid) = link.fluid.filter(|f| f.draws_surface() && visible.get()) else { continue };
        liquids.0.push(ExtractedLiquid {
            entity,
            particles: link.particles.id(),
            capacity: link.capacity,
            fluid,
            world: transform.to_matrix(),
            to_mesh: Mat4::from(link.to_mesh),
            bounds: *bounds,
            layers: layers.cloned().unwrap_or_default(),
        });
    }
    // The same order every frame: where two liquids overlap, the later one
    // sees the earlier through it.
    liquids.0.sort_by_key(|l| l.entity);
}

/// Pipelines that do not depend on the camera.
#[derive(Clone, Copy)]
struct FixedPipelines {
    surface: CachedRenderPipelineId,
    thickness: CachedRenderPipelineId,
    /// Along x, then along y.
    smooth: [CachedComputePipelineId; 2],
    tidy: [CachedComputePipelineId; 2],
    blur: [CachedComputePipelineId; 2],
}

/// What every camera's liquids share, made the first time one is seen.
struct Shared {
    pipelines: FixedPipelines,
    splat_layout: BindGroupLayoutDescriptor,
    smooth_layout: BindGroupLayoutDescriptor,
    shade_layout: BindGroupLayoutDescriptor,
    /// The final draw's pipelines, by the camera's lighting key.
    shade: HashMap<MeshPipelineKey, CachedRenderPipelineId>,
    sampler: Sampler,
    /// Bound for the scene's depth when a camera has none to read.
    no_depth: TextureView,
}

impl Shared {
    fn new(cache: &PipelineCache, device: &RenderDevice, shaders: &LiquidShaders) -> Self {
        let splat_layout = BindGroupLayoutDescriptor::new(
            "renzora_particles:liquid:splat",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::VERTEX_FRAGMENT,
                (
                    uniform_buffer::<ViewUniform>(true),
                    uniform_buffer::<LiquidUniform>(false),
                    storage_buffer_read_only_sized(false, NonZeroU64::new(PARTICLE_STRIDE)),
                    texture_depth_2d(),
                ),
            ),
        );
        let smooth_layout = BindGroupLayoutDescriptor::new(
            "renzora_particles:liquid:smooth",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::COMPUTE,
                (
                    uniform_buffer::<LiquidUniform>(false),
                    texture_2d(TextureSampleType::Float { filterable: false }),
                    texture_storage_2d(DISTANCE, StorageTextureAccess::WriteOnly),
                    texture_2d(TextureSampleType::Float { filterable: true }),
                    texture_storage_2d(THICKNESS, StorageTextureAccess::WriteOnly),
                ),
            ),
        );
        let splat = |label: &'static str, vertex: &'static str, fragment: &'static str, target, depth| {
            cache.queue_render_pipeline(RenderPipelineDescriptor {
                label: Some(label.into()),
                layout: vec![splat_layout.clone()],
                vertex: VertexState { shader: shaders.splat.clone(), entry_point: Some(vertex.into()), ..default() },
                primitive: PrimitiveState::default(),
                depth_stencil: depth,
                multisample: MultisampleState::default(),
                fragment: Some(FragmentState {
                    shader: shaders.splat.clone(),
                    entry_point: Some(fragment.into()),
                    targets: vec![Some(target)],
                    ..default()
                }),
                ..default()
            })
        };
        let add = BlendComponent { src_factor: BlendFactor::One, dst_factor: BlendFactor::One, operation: BlendOperation::Add };
        let compute = |entry| queue(cache, entry, vec![smooth_layout.clone()], &shaders.smooth, entry);
        let pipelines = FixedPipelines {
            surface: splat(
                "liquid_surface",
                "surface_vertex",
                "surface",
                ColorTargetState { format: DISTANCE, blend: None, write_mask: ColorWrites::ALL },
                Some(DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(CompareFunction::Greater),
                    stencil: default(),
                    bias: default(),
                }),
            ),
            thickness: splat(
                "liquid_thickness",
                "thickness_vertex",
                "thickness",
                ColorTargetState { format: THICKNESS, blend: Some(BlendState { color: add, alpha: add }), write_mask: ColorWrites::ALL },
                None,
            ),
            smooth: ["smooth_x", "smooth_y"].map(compute),
            tidy: ["tidy_x", "tidy_y"].map(compute),
            blur: ["blur_x", "blur_y"].map(compute),
        };
        Self {
            pipelines,
            shade_layout: shade_layout(),
            shade: HashMap::new(),
            sampler: device.create_sampler(&SamplerDescriptor {
                label: Some("liquid_thickness"),
                mag_filter: FilterMode::Linear,
                min_filter: FilterMode::Linear,
                ..default()
            }),
            no_depth: device
                .create_texture(&texture("liquid_no_depth", UVec2::ONE, DEPTH, TextureUsages::TEXTURE_BINDING))
                .create_view(&TextureViewDescriptor::default()),
            splat_layout,
            smooth_layout,
        }
    }
}

fn shade_layout() -> BindGroupLayoutDescriptor {
    BindGroupLayoutDescriptor::new(
        "renzora_particles:liquid:shade",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                uniform_buffer::<LiquidUniform>(false),
                texture_2d(TextureSampleType::Float { filterable: false }),
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                texture_2d(TextureSampleType::Float { filterable: false }),
            ),
        ),
    )
}

/// The final draw: Bevy's deferred lighting pipeline for the camera, with the
/// liquid's shader, its own group 2, and the camera's depth.
///
/// Built from Bevy's own descriptor because the shader defines have to match
/// the camera's bind group exactly, and that list is Bevy's to change.
pub(super) fn shade_pipeline(
    lighting: &DeferredLightingLayout,
    layout: &BindGroupLayoutDescriptor,
    shader: &Handle<Shader>,
    key: MeshPipelineKey,
) -> RenderPipelineDescriptor {
    let mut pipeline = lighting.specialize(key);
    pipeline.label = Some("liquid_shade".into());
    pipeline.layout.truncate(2);
    pipeline.layout.push(layout.clone());
    let multisampled = key.msaa_samples() > 1;
    let fix = |defs: &mut Vec<ShaderDefVal>| {
        // Bevy's screen space reflections read the G-buffer, which the liquid
        // is not in: with this set it would leave its reflections to them and
        // have none.
        defs.retain(|d| *d != ShaderDefVal::from("SCREEN_SPACE_REFLECTIONS"));
        // Deferred cameras are never multisampled, so Bevy's list has no word
        // for one that is.
        if multisampled {
            defs.push("MULTISAMPLED".into());
        }
    };
    pipeline.vertex.shader = shader.clone();
    fix(&mut pipeline.vertex.shader_defs);
    if let Some(fragment) = &mut pipeline.fragment {
        fragment.shader = shader.clone();
        fix(&mut fragment.shader_defs);
    }
    pipeline.multisample.count = key.msaa_samples();
    pipeline.depth_stencil = Some(DepthStencilState {
        format: DEPTH,
        depth_write_enabled: Some(true),
        depth_compare: Some(CompareFunction::GreaterEqual),
        stencil: default(),
        bias: default(),
    });
    pipeline
}

fn texture(label: &'static str, size: UVec2, format: TextureFormat, usage: TextureUsages) -> TextureDescriptor<'static> {
    TextureDescriptor {
        label: Some(label),
        size: Extent3d { width: size.x.max(1), height: size.y.max(1), depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
        texture_binding_view_dimension: None,
    }
}

/// One liquid as one camera draws it.
struct LiquidDraw {
    splat: BindGroup,
    /// By round and direction: distances, with the thickness alongside.
    smooth: [BindGroup; 2],
    shade: BindGroup,
    vertices: u32,
}

/// A camera's liquids this frame, and the textures they take turns in.
#[derive(Component)]
pub(super) struct ViewLiquids {
    draws: Vec<LiquidDraw>,
    fixed: FixedPipelines,
    shade: CachedRenderPipelineId,
    /// Size of the distances: half the camera's. The balls overlap many deep
    /// and the smoothing reaches far, so at full size they cost four times as
    /// much for a sheet that is smooth either way.
    half: UVec2,
    /// Size of the thickness, which only tints.
    quarter: UVec2,
    distance: TextureView,
    depth: TextureView,
    thickness: TextureView,
    scene: Texture,
}

type LiquidView = (
    Entity,
    &'static ExtractedView,
    &'static ViewTarget,
    Option<&'static MainPassResolutionOverride>,
    Option<&'static RenderLayers>,
    Option<&'static ViewPrepassTextures>,
    Has<ViewLiquids>,
);

#[allow(clippy::too_many_arguments)]
fn prepare_liquids(
    mut commands: Commands,
    mut shared: Local<Option<Shared>>,
    mut textures: ResMut<TextureCache>,
    liquids: Res<Liquids>,
    shaders: Res<LiquidShaders>,
    lighting: Option<Res<DeferredLightingLayout>>,
    keys: Option<Res<ViewKeyCache>>,
    cache: Res<PipelineCache>,
    buffers: Res<RenderAssets<GpuShaderBuffer>>,
    view_uniforms: Res<ViewUniforms>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    views: Query<LiquidView, With<ExtractedCamera>>,
) {
    for (entity, view, target, drawn_at, layers, prepass, had) in &views {
        let layers = layers.cloned().unwrap_or_default();
        let rect = view.main_pass_viewport(drawn_at);
        let size = rect.zw();
        let clip_from_world = view.clip_from_view * view.world_from_view.to_matrix().inverse();
        let seen: Vec<&ExtractedLiquid> = liquids
            .0
            .iter()
            .filter(|l| l.layers.intersects(&layers) && !out_of_view(&(clip_from_world * l.world), &l.bounds))
            .collect();
        let made = (|| {
            if seen.is_empty() || size.x == 0 || size.y == 0 {
                return None;
            }
            let (lighting, key) = (lighting.as_deref()?, *keys.as_deref()?.get(&view.retained_view_entity)?);
            let view_binding = view_uniforms.uniforms.binding()?;
            let shared = shared.get_or_insert_with(|| Shared::new(&cache, &device, &shaders));
            let pipeline = *shared.shade.entry(key).or_insert_with(|| {
                cache.queue_render_pipeline(shade_pipeline(lighting, &shared.shade_layout, &shaders.shade, key))
            });
            let shared = &*shared;

            let [half, quarter] = [2, 4].map(|by| UVec2::new(size.x.div_ceil(by), size.y.div_ceil(by)));
            let ping = TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING | TextureUsages::STORAGE_BINDING;
            let distance = [0, 1].map(|_| textures.get(&device, texture("liquid_distance", half, DISTANCE, ping)));
            let thickness = [0, 1].map(|_| textures.get(&device, texture("liquid_thickness", quarter, THICKNESS, ping)));
            let depth = textures.get(&device, texture("liquid_depth", half, DEPTH, TextureUsages::RENDER_ATTACHMENT));
            let whole = target.main_texture().size();
            let scene = textures.get(
                &device,
                texture(
                    "liquid_scene",
                    UVec2::new(whole.width, whole.height),
                    target.main_texture().format(),
                    TextureUsages::COPY_DST | TextureUsages::TEXTURE_BINDING,
                ),
            );
            let scene_depth = prepass
                .and_then(|p| p.depth.as_ref())
                .filter(|d| d.texture.texture.sample_count() == 1)
                .and_then(|d| d.depth_stencil_views().depth_only_view());

            let draws = seen
                .iter()
                .filter_map(|l| {
                    let pool = buffers.get(l.particles)?;
                    let mut uniform = UniformBuffer::from(LiquidUniform::new(
                        &l.fluid,
                        l.world * l.to_mesh,
                        rect.as_vec4(),
                        &view.clip_from_view,
                        scene_depth.is_some(),
                    ));
                    uniform.write_buffer(&device, &queue);
                    let uniform = uniform.binding()?;
                    let smooth = [0, 1].map(|from| {
                        device.create_bind_group(
                            "liquid_smooth",
                            &cache.get_bind_group_layout(&shared.smooth_layout),
                            &BindGroupEntries::sequential((
                                uniform.clone(),
                                &distance[from].default_view,
                                &distance[1 - from].default_view,
                                &thickness[from].default_view,
                                &thickness[1 - from].default_view,
                            )),
                        )
                    });
                    Some(LiquidDraw {
                        splat: device.create_bind_group(
                            "liquid_splat",
                            &cache.get_bind_group_layout(&shared.splat_layout),
                            &BindGroupEntries::sequential((
                                view_binding.clone(),
                                uniform.clone(),
                                pool.buffer.as_entire_binding(),
                                scene_depth.unwrap_or(&shared.no_depth),
                            )),
                        ),
                        smooth,
                        shade: device.create_bind_group(
                            "liquid_shade",
                            &cache.get_bind_group_layout(&shared.shade_layout),
                            &BindGroupEntries::sequential((
                                uniform,
                                &distance[0].default_view,
                                &thickness[0].default_view,
                                &shared.sampler,
                                &scene.default_view,
                            )),
                        ),
                        vertices: l.capacity * 6,
                    })
                })
                .collect::<Vec<_>>();
            (!draws.is_empty()).then(|| ViewLiquids {
                draws,
                fixed: shared.pipelines,
                shade: pipeline,
                half,
                quarter,
                distance: distance[0].default_view.clone(),
                depth: depth.default_view.clone(),
                thickness: thickness[0].default_view.clone(),
                scene: scene.texture.clone(),
            })
        })();
        match made {
            Some(made) => {
                commands.entity(entity).insert(made);
            }
            // The render world keeps a view's components between frames.
            None if had => {
                commands.entity(entity).remove::<ViewLiquids>();
            }
            None => {}
        }
    }
}

type DrawnView = (
    &'static ExtractedCamera,
    &'static ViewLiquids,
    &'static ViewUniformOffset,
    &'static MeshViewBindGroup,
    &'static ViewTarget,
    &'static ViewDepthStencilTexture,
    Option<&'static MainPassResolutionOverride>,
);

pub(super) fn draw_liquids(view: ViewQuery<DrawnView>, cache: Res<PipelineCache>, mut ctx: RenderContext) {
    let (camera, liquids, view_offset, lighting, target, view_depth, drawn_at) = view.into_inner();
    let fixed = &liquids.fixed;
    // All or nothing: they compile in the background, and half a liquid is
    // worse than one a few frames late.
    let (Some(surface), Some(thickness), Some(shade)) = (
        cache.get_render_pipeline(fixed.surface),
        cache.get_render_pipeline(fixed.thickness),
        cache.get_render_pipeline(liquids.shade),
    ) else {
        return;
    };
    let ready = |[x, y]: [CachedComputePipelineId; 2]| Some([cache.get_compute_pipeline(x)?, cache.get_compute_pipeline(y)?]);
    let (Some(smooth), Some(tidy), Some(blur)) = (ready(fixed.smooth), ready(fixed.tidy), ready(fixed.blur)) else { return };

    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "liquid_surface");
    let clear = |view| {
        Some(RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: Operations { load: LoadOp::Clear(default()), store: StoreOp::Store },
        })
    };
    for draw in &liquids.draws {
        {
            let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
                label: Some("liquid_surface"),
                color_attachments: &[clear(&liquids.distance)],
                depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
                    view: &liquids.depth,
                    // Reverse Z: the far plane is 0.
                    depth_ops: Some(Operations { load: LoadOp::Clear(0.0), store: StoreOp::Discard }),
                    stencil_ops: None,
                }),
                ..default()
            });
            let span = diagnostics.pass_span(&mut pass, "liquid_balls");
            pass.set_render_pipeline(surface);
            pass.set_bind_group(0, &draw.splat, &[view_offset.offset]);
            pass.draw(0..draw.vertices, 0..1);
            span.end(&mut pass);
        }
        {
            let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
                label: Some("liquid_thickness"),
                color_attachments: &[clear(&liquids.thickness)],
                ..default()
            });
            let span = diagnostics.pass_span(&mut pass, "liquid_thickness");
            pass.set_render_pipeline(thickness);
            pass.set_bind_group(0, &draw.splat, &[view_offset.offset]);
            pass.draw(0..draw.vertices, 0..1);
            span.end(&mut pass);
        }
        {
            let mut pass = ctx
                .command_encoder()
                .begin_compute_pass(&ComputePassDescriptor { label: Some("liquid_smooth"), timestamp_writes: None });
            let span = diagnostics.pass_span(&mut pass, "liquid_smooth");
            let groups = |size: u32| size.div_ceil(WORKGROUP);
            for round in std::iter::repeat_n(smooth, ROUNDS).chain([tidy]) {
                for (kernel, group) in round.into_iter().zip(&draw.smooth) {
                    pass.set_pipeline(kernel);
                    pass.set_bind_group(0, group, &[]);
                    pass.dispatch_workgroups(groups(liquids.half.x), groups(liquids.half.y), 1);
                }
            }
            for (kernel, group) in blur.into_iter().zip(&draw.smooth) {
                pass.set_pipeline(kernel);
                pass.set_bind_group(0, group, &[]);
                pass.dispatch_workgroups(groups(liquids.quarter.x), groups(liquids.quarter.y), 1);
            }
            span.end(&mut pass);
        }
        ctx.command_encoder().copy_texture_to_texture(
            target.main_texture().as_image_copy(),
            liquids.scene.as_image_copy(),
            liquids.scene.size(),
        );
        let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
            label: Some("liquid_shade"),
            color_attachments: &[Some(target.get_color_attachment())],
            depth_stencil_attachment: Some(view_depth.get_attachment(StoreOp::Store)),
            ..default()
        });
        if let Some(viewport) = Viewport::from_viewport_and_override(camera.viewport.as_ref(), drawn_at) {
            pass.set_camera_viewport(&viewport);
        }
        let span = diagnostics.pass_span(&mut pass, "liquid_shade");
        pass.set_render_pipeline(shade);
        pass.set_bind_group(0, &lighting.main, &lighting.main_offsets);
        pass.set_bind_group(1, &lighting.binding_array, &[]);
        pass.set_bind_group(2, &draw.shade, &[]);
        pass.draw(0..3, 0..1);
        span.end(&mut pass);
    }
    span.end(ctx.command_encoder());
}
