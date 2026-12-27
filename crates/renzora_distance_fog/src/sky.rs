//! Distance fog over the sky.
//!
//! Bevy's `DistanceFog` is applied by each mesh to itself, so the sky, which is
//! no mesh, never got any: a mountain faded to a flat grey shape with a crisp
//! blue sky and sharp clouds standing behind it. This draws the same fog over
//! the sky as one full-screen triangle at the far plane.
//!
//! The sky has no distance to fade by, so the fog is taken to be a layer lying
//! on the ground: a ray leaves it soon looking up and never looking along the
//! horizon. The sky therefore closes in at the horizon first, where the land
//! has faded too, and stays clearest overhead.

use bevy::asset::{load_embedded_asset, AssetServer};
use bevy::core_pipeline::{
    core_3d::{Transparent3d, TransparentSortingInfo3d},
    FullscreenShader,
};
use bevy::ecs::{
    query::ROQueryItem,
    system::{lifetimeless::Read, SystemParamItem},
};
use bevy::prelude::*;
use bevy::render::{
    extract_component::{ExtractComponent, ExtractComponentPlugin},
    render_phase::{
        AddRenderCommand, DrawFunctions, PhaseItem, PhaseItemExtraIndex, RenderCommand,
        RenderCommandResult, SetItemPipeline, TrackedRenderPass, ViewSortedRenderPhases,
    },
    render_resource::{
        binding_types::uniform_buffer, encase::UniformBuffer, BindGroup, BindGroupEntries,
        BindGroupLayoutDescriptor, BindGroupLayoutEntries, BlendState, Buffer, BufferInitDescriptor,
        BufferUsages, ColorTargetState, ColorWrites, CompareFunction, DepthStencilState,
        FragmentState, MultisampleState, PipelineCache, PrimitiveState, RenderPipelineDescriptor,
        ShaderStages, ShaderType, SpecializedRenderPipeline, SpecializedRenderPipelines,
        TextureFormat,
    },
    renderer::RenderDevice,
    view::{ExtractedView, Msaa},
    Render, RenderApp, RenderSystems,
};

/// How deep the layer of fog is overhead, in metres. Deep enough that thick fog
/// hides the sky altogether, shallow enough that a haze over a few kilometres
/// of land leaves the sky above it blue.
pub(crate) const LAYER_DEPTH: f32 = 300.0;

/// What one camera's fog looks like where Bevy does not draw it, on the camera
/// while its fog is on: over the sky, and over the surfaces a ray tracer lit
/// (see [`crate::surfaces`]).
///
/// Unlike `DistanceFog` this is in no shared layout, so it can come and go.
#[derive(Component, Clone, Copy, Debug, PartialEq, ExtractComponent)]
#[extract_app(RenderApp)]
pub struct SkyFog {
    /// Linear, exposed: as bright as the scene's own fog.
    pub color: Vec3,
    /// The glow toward the sun at its strongest, linear and exposed.
    pub glow: Vec3,
    pub glow_exponent: f32,
    /// Unit vector from the scene toward the sun.
    pub toward_sun: Vec3,
    /// Loss of what is behind the fog, per metre.
    pub extinction: Vec3,
    /// Gain of the fog's colour, per metre.
    pub inscattering: Vec3,
    /// The section's mode, then where Linear fog starts and ends, in metres.
    /// For surfaces only: the sky has no distance to measure.
    pub falloff: Vec3,
}

/// As `surfaces.wesl` declares it; `sky.wesl` declares all but the last.
#[derive(ShaderType)]
pub(crate) struct SkyFogUniform {
    ray_from_clip: Mat4,
    color: Vec4,
    glow: Vec4,
    toward_sun: Vec4,
    extinction: Vec4,
    inscattering: Vec4,
    falloff: Vec4,
}

pub(crate) fn build(app: &mut App) {
    bevy::asset::embedded_asset!(app, "sky.wesl");
    app.add_plugins(ExtractComponentPlugin::<SkyFog>::default());
}

/// Deferred to `finish`: the pipeline needs the render world's resources.
pub(crate) fn finish(app: &mut App) {
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
        return;
    };
    render_app
        .init_resource::<SkyFogPipeline>()
        .init_resource::<SpecializedRenderPipelines<SkyFogPipeline>>()
        .add_render_command::<Transparent3d, DrawSkyFog>()
        .add_systems(
            Render,
            (
                queue_sky_fog.in_set(RenderSystems::Queue),
                prepare_sky_fog.in_set(RenderSystems::PrepareBindGroups),
            ),
        );
}

#[derive(Resource)]
struct SkyFogPipeline {
    layout: BindGroupLayoutDescriptor,
    shader: Handle<Shader>,
    fullscreen_shader: FullscreenShader,
}

impl FromWorld for SkyFogPipeline {
    fn from_world(world: &mut World) -> Self {
        Self {
            layout: BindGroupLayoutDescriptor::new(
                "sky_fog_layout",
                &BindGroupLayoutEntries::single(ShaderStages::FRAGMENT, uniform_buffer::<SkyFogUniform>(false)),
            ),
            shader: load_embedded_asset!(world.resource::<AssetServer>(), "sky.wesl"),
            fullscreen_shader: world.resource::<FullscreenShader>().clone(),
        }
    }
}

#[derive(Hash, PartialEq, Eq, Clone, Copy)]
struct SkyFogKey {
    target_format: TextureFormat,
    sample_count: u32,
}

impl SpecializedRenderPipeline for SkyFogPipeline {
    type Key = SkyFogKey;

    fn specialize(&self, key: Self::Key) -> RenderPipelineDescriptor {
        RenderPipelineDescriptor {
            label: Some("sky_fog".into()),
            layout: vec![self.layout.clone()],
            vertex: self.fullscreen_shader.to_vertex_state(),
            primitive: PrimitiveState::default(),
            // The triangle sits at depth 0, the far plane under reverse-Z, so
            // this passes only where the scene left the depth clear: the sky.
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
                shader: self.shader.clone(),
                targets: vec![Some(ColorTargetState {
                    format: key.target_format,
                    blend: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: ColorWrites::ALL,
                })],
                ..Default::default()
            }),
            ..Default::default()
        }
    }
}

fn queue_sky_fog(
    pipeline_cache: Res<PipelineCache>,
    draw_functions: Res<DrawFunctions<Transparent3d>>,
    pipeline: Res<SkyFogPipeline>,
    mut specialized: ResMut<SpecializedRenderPipelines<SkyFogPipeline>>,
    mut phases: ResMut<ViewSortedRenderPhases<Transparent3d>>,
    views: Query<(Entity, &ExtractedView, &Msaa), With<SkyFog>>,
) {
    let Some(draw_function) = draw_functions.read().get_id::<DrawSkyFog>() else {
        return;
    };
    for (entity, view, msaa) in &views {
        let Some(phase) = phases.get_mut(&view.retained_view_entity) else {
            continue;
        };
        phase.add_transient(Transparent3d {
            pipeline: specialized.specialize(
                &pipeline_cache,
                &pipeline,
                SkyFogKey {
                    target_format: view.target_format,
                    sample_count: msaa.samples(),
                },
            ),
            // A phase holds one item per pair. The clouds queue theirs under
            // the camera and its main entity, and the same pair here replaced
            // it: switching fog on took the clouds out of the sky.
            entity: (entity, Entity::PLACEHOLDER.into()),
            draw_function,
            distance: f32::MIN,
            batch_range: 0..1,
            extra_index: PhaseItemExtraIndex::None,
            indexed: false,
            // The clouds sort at minus infinity. The lowest finite value is
            // just after them, so the fog covers the clouds, and still before
            // every other transparent.
            sorting_info: TransparentSortingInfo3d::Sorted {
                mesh_center: Vec3::ZERO,
                depth_bias: f32::MIN,
            },
        });
    }
}

/// One view's fog on the GPU.
#[derive(Component)]
pub(crate) struct SkyFogView {
    pub uniform: Buffer,
    bind_group: BindGroup,
}

fn prepare_sky_fog(
    mut commands: Commands,
    render_device: Res<RenderDevice>,
    pipeline_cache: Res<PipelineCache>,
    pipeline: Res<SkyFogPipeline>,
    views: Query<(Entity, &ExtractedView, &SkyFog)>,
) {
    for (entity, view, fog) in &views {
        let mut bytes = UniformBuffer::new(Vec::<u8>::new());
        let written = bytes.write(&SkyFogUniform {
            ray_from_clip: Mat4::from_mat3(view.world_from_view.affine().matrix3.into())
                * view.clip_from_view.inverse(),
            color: fog.color.extend(0.0),
            glow: fog.glow.extend(fog.glow_exponent),
            toward_sun: fog.toward_sun.extend(0.0),
            extinction: fog.extinction.extend(LAYER_DEPTH),
            inscattering: fog.inscattering.extend(0.0),
            falloff: fog.falloff.extend(0.0),
        });
        if written.is_err() {
            continue;
        }
        let buffer = render_device.create_buffer_with_data(&BufferInitDescriptor {
            label: Some("sky_fog"),
            contents: bytes.as_ref(),
            usage: BufferUsages::UNIFORM,
        });
        let bind_group = render_device.create_bind_group(
            "sky_fog",
            &pipeline_cache.get_bind_group_layout(&pipeline.layout),
            &BindGroupEntries::single(buffer.as_entire_binding()),
        );
        commands.entity(entity).insert(SkyFogView { uniform: buffer, bind_group });
    }
}

struct DrawSkyFogCommand;

impl<P: PhaseItem> RenderCommand<P> for DrawSkyFogCommand {
    type Param = ();
    type ViewQuery = Option<Read<SkyFogView>>;
    type ItemQuery = ();

    #[inline]
    fn render<'w>(
        _item: &P,
        view: ROQueryItem<'w, '_, Self::ViewQuery>,
        _entity: Option<ROQueryItem<'w, '_, Self::ItemQuery>>,
        _param: SystemParamItem<'w, '_, Self::Param>,
        pass: &mut TrackedRenderPass<'w>,
    ) -> RenderCommandResult {
        let Some(view) = view else {
            return RenderCommandResult::Skip;
        };
        pass.set_bind_group(0, &view.bind_group, &[]);
        pass.draw(0..3, 0..1);
        RenderCommandResult::Success
    }
}

type DrawSkyFog = (SetItemPipeline, DrawSkyFogCommand);

#[cfg(test)]
mod tests {
    #[test]
    fn the_sky_fog_shader_compiles() {
        let stub = "struct FullscreenVertexOutput {\n@builtin(position) position: vec4<f32>,\n@location(0) uv: vec2<f32>,\n}\n";
        let body: Vec<&str> = include_str!("sky.wesl").lines().filter(|l| !l.starts_with("import ")).collect();
        renzora_shader_api::wgsl::check(&format!("{stub}{}", body.join("\n"))).unwrap_or_else(|e| panic!("{e}"));
    }
}
