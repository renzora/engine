//! The cloud deck in each camera's sky, marched at half resolution.
//!
//! The deck used to be the material of a sphere centred on the camera, a way
//! to run the march once per sky pixel. At full resolution that was the most
//! expensive thing on screen whenever the camera looked up: up to 42 view
//! steps per pixel, each with a march toward the sun, took a sky-filling view
//! from about 8 ms a frame to 20. It was also invisible to the profiler, being
//! one draw inside the transparent pass.
//!
//! Two steps per camera now:
//!
//! 1. [`march_cloud_sky`], a compute pass named `clouds`, marches one ray per
//!    2x2 block of screen pixels into a texture of its own (`lowres.wesl`).
//!    It runs after the prepass and before the main pass, and skips every
//!    texel the prepass depth shows the scene hides.
//! 2. [`DrawCloudSky`], a fullscreen item at the front of the transparent pass
//!    (where the dome drew), filters that texture back up over the sky
//!    (`composite.wesl`). Its depth test passes only where nothing was drawn,
//!    so edges against buildings stay at full resolution.
//!
//! The march already moves its start every frame for the temporal AA to
//! average, and at half resolution that same averaging fills in the detail the
//! smaller texture leaves out.
//!
//! Drawn for every 3D camera that sees the default render layer, as the dome
//! was; the editor's preview rigs on their own layers get no sky.

use bevy::asset::{load_embedded_asset, AssetServer};
use bevy::camera::{visibility::RenderLayers, MainPassResolutionOverride};
use bevy::core_pipeline::{
    prepass::ViewPrepassTextures,
    core_3d::{Transparent3d, TransparentSortingInfo3d},
    Core3d, Core3dSystems, FullscreenShader,
};
use bevy::ecs::{
    query::ROQueryItem,
    system::{lifetimeless::Read, SystemParamItem},
};
use bevy::prelude::*;
use bevy::render::{
    camera::ExtractedCamera,
    diagnostic::RecordDiagnostics,
    render_asset::RenderAssets,
    render_phase::{
        AddRenderCommand, DrawFunctions, PhaseItem, PhaseItemExtraIndex, RenderCommand,
        RenderCommandResult, SetItemPipeline, TrackedRenderPass, ViewSortedRenderPhases,
    },
    render_resource::{
        binding_types::{sampler, texture_2d, texture_depth_2d, texture_storage_2d, uniform_buffer},
        encase::UniformBuffer,
        AddressMode, BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries,
        BlendState, BufferInitDescriptor, BufferUsages, CachedComputePipelineId, ColorTargetState,
        ColorWrites, CompareFunction, ComputePassDescriptor, ComputePipelineDescriptor,
        DepthStencilState, Extent3d, FilterMode, FragmentState, MultisampleState, PipelineCache,
        PrimitiveState, RenderPipelineDescriptor, Sampler, SamplerBindingType, SamplerDescriptor,
        ShaderStages, ShaderType, SpecializedRenderPipeline, SpecializedRenderPipelines,
        StorageTextureAccess, TextureDescriptor, TextureDimension, TextureFormat, TextureSampleType,
        TextureUsages, TextureView, TextureViewDescriptor,
    },
    renderer::{RenderContext, RenderDevice, ViewQuery},
    texture::{GpuImage, TextureCache},
    view::{ExtractedView, Msaa},
    Render, RenderApp, RenderSystems,
};

use crate::probe::CloudProbeInputs;

/// Workgroup edge in `lowres.wesl`.
const WORKGROUP: u32 = 8;

/// The march shader: `clouds.wesl` with the sky pass's entry appended.
pub(crate) fn lowres_source() -> String {
    crate::compute_shader_source(include_str!("lowres.wesl"))
}

/// Registered from `CloudsPlugin::build`, as an embedded asset must be.
pub(crate) fn build(app: &mut App) {
    bevy::asset::embedded_asset!(app, "composite.wesl");
}

/// Deferred to `finish`, because it adds to `Assets<Shader>` and needs the
/// render device.
pub(crate) fn finish(app: &mut App) {
    let march = app
        .world_mut()
        .resource_mut::<Assets<Shader>>()
        .add(renzora_shader_api::shader_source::shader(lowres_source(), "renzora_clouds/lowres.wgsl"));
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
        return;
    };
    render_app
        .insert_resource(MarchShader(march))
        .init_resource::<CloudSkyPipelines>()
        .init_resource::<SpecializedRenderPipelines<CloudSkyPipelines>>()
        .add_render_command::<Transparent3d, DrawCloudSky>()
        .add_systems(
            Render,
            (
                queue_cloud_sky.in_set(RenderSystems::Queue),
                prepare_cloud_sky.in_set(RenderSystems::PrepareBindGroups),
            ),
        )
        // After the prepass, whose depth tells the march which texels the
        // scene hides; before the main pass, beside the atmosphere's own
        // lookup tables.
        .add_systems(
            Core3d,
            march_cloud_sky
                .after(Core3dSystems::Prepass)
                .before(Core3dSystems::MainPass),
        );
}

#[derive(Resource)]
struct MarchShader(Handle<Shader>);

/// The march's per-camera inputs, as `lowres.wesl` declares them.
#[derive(ShaderType)]
struct CloudViewUniform {
    ray_from_clip: Mat4,
    eye: Vec4,
    viewport: Vec4,
    depth: Vec4,
}

/// Clip space to world axes centred on the eye: the view transform with its
/// translation dropped.
///
/// The march wants a direction per pixel, and used to get it by putting a point
/// of the near plane in the world and subtracting the eye. The near plane is
/// ten centimetres away, and a few kilometres from the origin a float only
/// resolves a fraction of a millimetre, so whole blocks of pixels rounded to
/// the same direction and the clouds came out as large squares, worse the
/// further the camera flew. Leaving the position out leaves nothing to round.
fn ray_from_clip(world_from_view: &GlobalTransform, clip_from_view: &Mat4) -> Mat4 {
    Mat4::from_mat3(world_from_view.affine().matrix3.into()) * clip_from_view.inverse()
}

/// How many pixels the main pass draws for a camera, which is what the clouds
/// are marched and laid out for.
///
/// Fewer than its viewport under DLSS, which draws small into a corner of the
/// target and enlarges the result afterwards. Sized for the whole viewport, the
/// clouds came out magnified from the top-left corner, so they slid past the
/// scene as the camera turned.
fn drawn_size(viewport: UVec2, drawn_at: Option<&MainPassResolutionOverride>) -> UVec2 {
    drawn_at.map_or(viewport, |size| size.0)
}

/// The composite's per-camera inputs, as `composite.wesl` declares them.
#[derive(ShaderType)]
struct CompositeUniform {
    viewport: Vec4,
}

/// A camera's clouds for this frame: the march's bind groups and the texture
/// it fills, read by the composite.
#[derive(Component)]
pub(crate) struct CloudSky {
    deck: BindGroup,
    march: BindGroup,
    composite: BindGroup,
    texels: UVec2,
}

#[derive(Resource)]
struct CloudSkyPipelines {
    deck_layout: BindGroupLayoutDescriptor,
    march_layout: BindGroupLayoutDescriptor,
    march: CachedComputePipelineId,
    composite_layout: BindGroupLayoutDescriptor,
    composite_shader: Handle<Shader>,
    fullscreen_shader: FullscreenShader,
    sampler: Sampler,
    /// The march's depth binding for a camera with no usable prepass depth.
    no_depth: TextureView,
}

impl FromWorld for CloudSkyPipelines {
    fn from_world(world: &mut World) -> Self {
        let filterable = || TextureSampleType::Float { filterable: true };
        let deck_layout = crate::probe::deck_layout("cloud_sky_deck_layout");
        let march_layout = BindGroupLayoutDescriptor::new(
            "cloud_sky_march_layout",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::COMPUTE,
                (
                    uniform_buffer::<CloudViewUniform>(false),
                    texture_storage_2d(TextureFormat::Rgba16Float, StorageTextureAccess::WriteOnly),
                    texture_depth_2d(),
                ),
            ),
        );
        // Bound in place of the prepass depth for a camera that has none (a
        // forward camera without `DepthPrepass`, or a multisampled one), with
        // the uniform telling the march not to read it. A binding cannot be
        // left empty, and a 1x1 texture costs nothing.
        let no_depth = world
            .resource::<RenderDevice>()
            .create_texture(&TextureDescriptor {
                label: Some("cloud_sky_no_depth"),
                size: Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: TextureFormat::Depth32Float,
                usage: TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&TextureViewDescriptor::default());
        let composite_layout = BindGroupLayoutDescriptor::new(
            "cloud_sky_composite_layout",
            &BindGroupLayoutEntries::sequential(
                ShaderStages::FRAGMENT,
                (
                    texture_2d(filterable()),
                    sampler(SamplerBindingType::Filtering),
                    uniform_buffer::<CompositeUniform>(false),
                ),
            ),
        );

        let march_shader = world.resource::<MarchShader>().0.clone();
        let march = world
            .resource::<PipelineCache>()
            .queue_compute_pipeline(ComputePipelineDescriptor {
                label: Some("cloud_sky_march".into()),
                layout: vec![deck_layout.clone(), march_layout.clone()],
                shader: march_shader,
                entry_point: Some("lowres_main".into()),
                ..default()
            });
        let composite_shader = load_embedded_asset!(world.resource::<AssetServer>(), "composite.wesl");
        let fullscreen_shader = world.resource::<FullscreenShader>().clone();
        // Bilinear, clamped: a filtered half-resolution sky, with the last
        // texel standing in past the edge rather than wrapping to the far side.
        let sampler = world.resource::<RenderDevice>().create_sampler(&SamplerDescriptor {
            label: Some("cloud_sky"),
            address_mode_u: AddressMode::ClampToEdge,
            address_mode_v: AddressMode::ClampToEdge,
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..default()
        });

        Self {
            deck_layout,
            march_layout,
            march,
            composite_layout,
            composite_shader,
            fullscreen_shader,
            sampler,
            no_depth,
        }
    }
}

#[derive(Hash, PartialEq, Eq, Clone, Copy)]
struct CompositeKey {
    target_format: TextureFormat,
    sample_count: u32,
}

impl SpecializedRenderPipeline for CloudSkyPipelines {
    type Key = CompositeKey;

    fn specialize(&self, key: Self::Key) -> RenderPipelineDescriptor {
        RenderPipelineDescriptor {
            label: Some("cloud_sky_composite".into()),
            layout: vec![self.composite_layout.clone()],
            vertex: self.fullscreen_shader.to_vertex_state(),
            primitive: PrimitiveState::default(),
            // The triangle sits at depth 0, the far plane under reverse-Z, so
            // `GreaterEqual` passes only where the scene left the depth clear:
            // the sky. The dome drew under the same test at its own radius.
            depth_stencil: Some(DepthStencilState {
                format: TextureFormat::Depth32Float,
                depth_write_enabled: Some(false),
                depth_compare: Some(CompareFunction::GreaterEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: MultisampleState {
                count: key.sample_count,
                ..Default::default()
            },
            fragment: Some(FragmentState {
                shader: self.composite_shader.clone(),
                targets: vec![Some(ColorTargetState {
                    format: key.target_format,
                    // The march accumulates premultiplied radiance; see the
                    // integration in `clouds.wesl`.
                    blend: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: ColorWrites::ALL,
                })],
                ..Default::default()
            }),
            ..Default::default()
        }
    }
}

/// Whether a camera gets clouds: one that sees the scene's default layer,
/// which is where the sun the deck is lit by lives too.
fn sees_the_sky(layers: Option<&RenderLayers>) -> bool {
    crate::lights_the_scene(layers)
}

type SkyView = (
    Entity,
    &'static ExtractedView,
    &'static Msaa,
    Option<&'static RenderLayers>,
);

/// Put the composite at the front of every sky camera's transparent pass.
///
/// Queued before [`prepare_cloud_sky`] runs (Bevy queues before it prepares),
/// so this decides from the same inputs and the draw skips a camera whose
/// [`CloudSky`] did not get made.
fn queue_cloud_sky(
    pipeline_cache: Res<PipelineCache>,
    draw_functions: Res<DrawFunctions<Transparent3d>>,
    pipelines: Res<CloudSkyPipelines>,
    mut specialized: ResMut<SpecializedRenderPipelines<CloudSkyPipelines>>,
    inputs: Res<CloudProbeInputs>,
    mut phases: ResMut<ViewSortedRenderPhases<Transparent3d>>,
    views: Query<SkyView, With<ExtractedCamera>>,
) {
    if inputs.0.is_none() {
        return;
    }
    let Some(draw_function) = draw_functions.read().get_id::<DrawCloudSky>() else {
        return;
    };
    for (entity, view, msaa, layers) in &views {
        if !sees_the_sky(layers) {
            continue;
        }
        let Some(phase) = phases.get_mut(&view.retained_view_entity) else {
            continue;
        };
        let pipeline = specialized.specialize(
            &pipeline_cache,
            &pipelines,
            CompositeKey {
                target_format: view.target_format,
                sample_count: msaa.samples(),
            },
        );
        // Transient: dropped at the end of the frame and queued again while
        // the deck lasts, so a deck switched off stops drawing.
        phase.add_transient(Transparent3d {
            pipeline,
            entity: (entity, view.retained_view_entity.main_entity),
            draw_function,
            distance: f32::NEG_INFINITY,
            batch_range: 0..1,
            extra_index: PhaseItemExtraIndex::None,
            indexed: false,
            // The distance is recomputed from this before the sort; an
            // infinite negative bias keeps it first, as the sky behind every
            // other transparent, as the dome's material did.
            sorting_info: TransparentSortingInfo3d::Sorted {
                mesh_center: Vec3::ZERO,
                depth_bias: f32::NEG_INFINITY,
            },
        });
    }
}

type PreparedView = (
    Entity,
    &'static ExtractedView,
    &'static ExtractedCamera,
    Option<&'static RenderLayers>,
    Has<CloudSky>,
    Option<&'static ViewPrepassTextures>,
    Option<&'static MainPassResolutionOverride>,
);

/// Size each sky camera's half-resolution texture and build its bind groups.
///
/// A camera that stops qualifying loses its [`CloudSky`]: the render world
/// keeps a view's components from frame to frame, and a stale one would keep
/// the march dispatching for a deck that is gone.
#[allow(clippy::too_many_arguments)]
fn prepare_cloud_sky(
    mut commands: Commands,
    render_device: Res<RenderDevice>,
    pipeline_cache: Res<PipelineCache>,
    pipelines: Res<CloudSkyPipelines>,
    inputs: Res<CloudProbeInputs>,
    gpu_images: Res<RenderAssets<GpuImage>>,
    phases: Res<ViewSortedRenderPhases<Transparent3d>>,
    mut texture_cache: ResMut<TextureCache>,
    views: Query<PreparedView>,
    mut frame: Local<u32>,
) {
    // The dither's frame number. Wrapped, as the dome's was, so it stays
    // exact as a float.
    *frame = (*frame + 1) % 64;

    let deck = inputs.0.as_ref().and_then(|deck| {
        crate::probe::deck_bind_group(
            &render_device,
            &pipeline_cache,
            &pipelines.deck_layout,
            "cloud_sky_deck",
            &deck.uniform,
            &deck.images(&gpu_images)?,
        )
    });

    for (entity, view, camera, layers, had_sky, prepass, drawn_at) in &views {
        let size = drawn_size(view.viewport.zw(), drawn_at);
        let qualifies = deck.is_some()
            && sees_the_sky(layers)
            && phases.contains_key(&view.retained_view_entity)
            && size.x > 0
            && size.y > 0;
        let Some(deck) = deck.as_ref().filter(|_| qualifies) else {
            if had_sky {
                commands.entity(entity).remove::<CloudSky>();
            }
            continue;
        };

        let texels = UVec2::new(size.x.div_ceil(2), size.y.div_ceil(2));
        let texture = texture_cache.get(
            &render_device,
            TextureDescriptor {
                label: Some("cloud_sky"),
                size: Extent3d {
                    width: texels.x,
                    height: texels.y,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: TextureFormat::Rgba16Float,
                usage: TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            },
        );

        // The prepass depth, when the march can read it: written by the time
        // the march runs (it is ordered after the prepass), and single-sampled,
        // which `texture_depth_2d` needs. A multisampled prepass is the rare
        // case of a forward camera with MSAA on; it just marches every texel,
        // as every camera did before.
        let scene_depth = prepass
            .and_then(|p| p.depth.as_ref())
            .filter(|d| d.texture.texture.sample_count() == 1)
            .and_then(|d| d.depth_stencil_views().depth_only_view());
        let march_uniform = CloudViewUniform {
            ray_from_clip: ray_from_clip(&view.world_from_view, &view.clip_from_view),
            eye: view.world_from_view.translation().extend(camera.exposure),
            viewport: Vec4::new(size.x as f32, size.y as f32, *frame as f32, 0.0),
            depth: Vec4::new(
                view.viewport.x as f32,
                view.viewport.y as f32,
                if scene_depth.is_some() { 1.0 } else { 0.0 },
                0.0,
            ),
        };
        let composite_uniform = CompositeUniform {
            viewport: Vec4::new(
                view.viewport.x as f32,
                view.viewport.y as f32,
                texels.x as f32,
                texels.y as f32,
            ),
        };
        let (Some(march_buffer), Some(composite_buffer)) = (
            uniform_buffer_with(&render_device, "cloud_sky_march", &march_uniform),
            uniform_buffer_with(&render_device, "cloud_sky_composite", &composite_uniform),
        ) else {
            continue;
        };

        let march = render_device.create_bind_group(
            "cloud_sky_march",
            &pipeline_cache.get_bind_group_layout(&pipelines.march_layout),
            &BindGroupEntries::sequential((
                march_buffer.as_entire_binding(),
                &texture.default_view,
                scene_depth.unwrap_or(&pipelines.no_depth),
            )),
        );
        let composite = render_device.create_bind_group(
            "cloud_sky_composite",
            &pipeline_cache.get_bind_group_layout(&pipelines.composite_layout),
            &BindGroupEntries::sequential((
                &texture.default_view,
                &pipelines.sampler,
                composite_buffer.as_entire_binding(),
            )),
        );
        commands.entity(entity).insert(CloudSky {
            deck: deck.clone(),
            march,
            composite,
            texels,
        });
    }
}

/// A uniform buffer holding `value`, or `None` if it would not encode.
fn uniform_buffer_with<T: ShaderType + bevy::render::render_resource::encase::internal::WriteInto>(
    render_device: &RenderDevice,
    label: &'static str,
    value: &T,
) -> Option<bevy::render::render_resource::Buffer> {
    let mut bytes = UniformBuffer::new(Vec::<u8>::new());
    bytes.write(value).ok()?;
    Some(render_device.create_buffer_with_data(&BufferInitDescriptor {
        label: Some(label),
        contents: bytes.as_ref(),
        usage: BufferUsages::UNIFORM,
    }))
}

/// March the deck for the current camera, into its half-resolution texture.
/// Skipped by the schedule for a camera without a [`CloudSky`].
fn march_cloud_sky(
    view: ViewQuery<&CloudSky>,
    pipelines: Res<CloudSkyPipelines>,
    pipeline_cache: Res<PipelineCache>,
    mut ctx: RenderContext,
) {
    let sky = view.into_inner();
    let Some(pipeline) = pipeline_cache.get_compute_pipeline(pipelines.march) else {
        return;
    };
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let encoder = ctx.command_encoder();
    let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor {
        label: Some("clouds"),
        timestamp_writes: None,
    });
    // Named so the profiler times the clouds on their own; as one draw in the
    // transparent pass they had no GPU time of their own.
    let span = diagnostics.pass_span(&mut pass, "clouds");
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &sky.deck, &[]);
    pass.set_bind_group(1, &sky.march, &[]);
    pass.dispatch_workgroups(sky.texels.x.div_ceil(WORKGROUP), sky.texels.y.div_ceil(WORKGROUP), 1);
    span.end(&mut pass);
}

struct DrawCloudSkyCommand;

impl<P: PhaseItem> RenderCommand<P> for DrawCloudSkyCommand {
    type Param = ();
    type ViewQuery = Option<Read<CloudSky>>;
    type ItemQuery = ();

    #[inline]
    fn render<'w>(
        _item: &P,
        sky: ROQueryItem<'w, '_, Self::ViewQuery>,
        _entity: Option<ROQueryItem<'w, '_, Self::ItemQuery>>,
        _param: SystemParamItem<'w, '_, Self::Param>,
        pass: &mut TrackedRenderPass<'w>,
    ) -> RenderCommandResult {
        // Queued before the camera's `CloudSky` is made, so a camera whose
        // inputs were not ready this frame has an item and nothing to draw.
        let Some(sky) = sky else {
            return RenderCommandResult::Skip;
        };
        pass.set_bind_group(0, &sky.composite, &[]);
        pass.draw(0..3, 0..1);
        RenderCommandResult::Success
    }
}

type DrawCloudSky = (SetItemPipeline, DrawCloudSkyCommand);

#[cfg(test)]
mod tests {
    use super::*;

    /// The projection a new camera has.
    fn projection() -> Mat4 {
        use bevy::camera::CameraProjection;
        PerspectiveProjection::default().get_clip_from_view()
    }

    /// The direction `lowres.wesl` gives a pixel, `ndc_x` across the screen.
    fn direction(eye: Vec3, ndc_x: f32) -> Vec3 {
        let view = GlobalTransform::from(Transform::from_translation(eye).looking_to(Vec3::new(0.2, 0.6, -1.0), Vec3::Y));
        let near = ray_from_clip(&view, &projection()) * Vec4::new(ndc_x, 0.3, 1.0, 1.0);
        (near.truncate() / near.w).normalize()
    }

    #[test]
    fn neighbouring_pixels_look_different_ways_however_far_the_camera_is() {
        let far = Vec3::new(30_000.0, 4_000.0, -30_000.0);
        for i in 0..960 {
            let at = |i: i32| i as f32 / 960.0;
            assert_eq!(direction(far, at(i)), direction(Vec3::ZERO, at(i)));
            assert_ne!(direction(far, at(i)), direction(far, at(i + 1)));
        }
    }

    #[test]
    fn the_clouds_fill_the_picture_dlss_draws() {
        let screen = UVec2::new(1920, 1080);
        assert_eq!(drawn_size(screen, None), screen);
        let small = UVec2::new(1114, 626);
        assert_eq!(drawn_size(screen, Some(&MainPassResolutionOverride(small))), small);
    }

    #[test]
    fn the_middle_of_the_screen_looks_where_the_camera_does() {
        let view = GlobalTransform::from(Transform::from_xyz(5.0, 6.0, 7.0).looking_to(Vec3::NEG_X, Vec3::Y));
        let near = ray_from_clip(&view, &projection()) * Vec4::new(0.0, 0.0, 1.0, 1.0);
        assert!((near.truncate() / near.w).normalize().abs_diff_eq(Vec3::NEG_X, 1e-5));
    }
}
