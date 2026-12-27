//! Distance fog on surfaces lit by a ray tracer.
//!
//! Bevy fogs a deferred surface in its deferred lighting pass. Solari lights
//! the G-buffer itself and puts `SkipDeferredLighting` on its cameras, which
//! drops that pass and the fog with it: switching Solari on cleared the fog off
//! everything but the sky. This draws the same fog over those surfaces.
//!
//! It keys on `SkipDeferredLighting` rather than on Solari, because that is the
//! component that takes the fog away, and a game without Solari then links
//! nothing extra.

use bevy::asset::{load_embedded_asset, AssetServer};
use bevy::camera::{MainPassResolutionOverride, Viewport};
use bevy::core_pipeline::{
    core_3d::{main_opaque_pass_3d, main_transparent_pass_3d},
    prepass::ViewPrepassTextures,
    Core3d, Core3dSystems, FullscreenShader,
};
use bevy::pbr::deferred::SkipDeferredLighting;
use bevy::prelude::*;
use bevy::render::{
    camera::ExtractedCamera,
    render_resource::{
        binding_types::{texture_2d, texture_depth_2d, uniform_buffer},
        BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BlendComponent,
        BlendFactor, BlendOperation, BlendState, CachedRenderPipelineId, ColorTargetState,
        ColorWrites, FragmentState, PipelineCache, RenderPassDescriptor, RenderPipelineDescriptor,
        ShaderStages, SpecializedRenderPipeline, SpecializedRenderPipelines, TextureFormat,
        TextureSampleType,
    },
    renderer::{RenderContext, ViewQuery},
    view::{ExtractedView, ViewTarget},
    Render, RenderApp, RenderSystems,
};

use crate::sky::{SkyFog, SkyFogUniform, SkyFogView};

pub(crate) fn build(app: &mut App) {
    bevy::asset::embedded_asset!(app, "surfaces.wesl");
}

/// Deferred to `finish`: the pipeline needs the render world's resources.
pub(crate) fn finish(app: &mut App) {
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
        return;
    };
    render_app
        .init_resource::<SurfaceFogPipeline>()
        .init_resource::<SpecializedRenderPipelines<SurfaceFogPipeline>>()
        .add_systems(Render, queue_surface_fog.in_set(RenderSystems::Queue))
        // Where a forward mesh's own fog lands too: under the clouds, glass
        // and particles, all of which are drawn later.
        .add_systems(
            Core3d,
            surface_fog
                .after(main_opaque_pass_3d)
                .before(main_transparent_pass_3d)
                .in_set(Core3dSystems::MainPass),
        );
}

#[derive(Resource)]
struct SurfaceFogPipeline {
    layout: BindGroupLayoutDescriptor,
    shader: Handle<Shader>,
    fullscreen_shader: FullscreenShader,
}

impl FromWorld for SurfaceFogPipeline {
    fn from_world(world: &mut World) -> Self {
        Self {
            layout: BindGroupLayoutDescriptor::new(
                "surface_fog_layout",
                &BindGroupLayoutEntries::sequential(
                    ShaderStages::FRAGMENT,
                    (
                        uniform_buffer::<SkyFogUniform>(false),
                        texture_depth_2d(),
                        texture_2d(TextureSampleType::Uint),
                    ),
                ),
            ),
            shader: load_embedded_asset!(world.resource::<AssetServer>(), "surfaces.wesl"),
            fullscreen_shader: world.resource::<FullscreenShader>().clone(),
        }
    }
}

/// The two draws; see `surfaces.wesl`.
#[derive(Hash, PartialEq, Eq, Clone, Copy)]
enum Draw {
    Keep,
    Gain,
}

impl SpecializedRenderPipeline for SurfaceFogPipeline {
    type Key = (Draw, TextureFormat);

    fn specialize(&self, (draw, format): Self::Key) -> RenderPipelineDescriptor {
        let (entry_point, color) = match draw {
            // What is there, times what the shader wrote.
            Draw::Keep => (
                "keep",
                BlendComponent {
                    src_factor: BlendFactor::Zero,
                    dst_factor: BlendFactor::Src,
                    operation: BlendOperation::Add,
                },
            ),
            Draw::Gain => (
                "gain",
                BlendComponent {
                    src_factor: BlendFactor::One,
                    dst_factor: BlendFactor::One,
                    operation: BlendOperation::Add,
                },
            ),
        };
        RenderPipelineDescriptor {
            label: Some("surface_fog".into()),
            layout: vec![self.layout.clone()],
            vertex: self.fullscreen_shader.to_vertex_state(),
            fragment: Some(FragmentState {
                shader: self.shader.clone(),
                entry_point: Some(entry_point.into()),
                targets: vec![Some(ColorTargetState {
                    format,
                    blend: Some(BlendState {
                        color,
                        alpha: BlendComponent {
                            src_factor: BlendFactor::Zero,
                            dst_factor: BlendFactor::One,
                            operation: BlendOperation::Add,
                        },
                    }),
                    write_mask: ColorWrites::ALL,
                })],
                ..Default::default()
            }),
            ..Default::default()
        }
    }
}

#[derive(Component)]
struct SurfaceFogPipelines {
    keep: CachedRenderPipelineId,
    gain: CachedRenderPipelineId,
}

type RayTracedAndFogged = (With<SkyFog>, With<SkipDeferredLighting>);

fn queue_surface_fog(
    mut commands: Commands,
    pipeline_cache: Res<PipelineCache>,
    pipeline: Res<SurfaceFogPipeline>,
    mut specialized: ResMut<SpecializedRenderPipelines<SurfaceFogPipeline>>,
    views: Query<(Entity, &ExtractedView), RayTracedAndFogged>,
) {
    for (entity, view) in &views {
        let mut id = |draw| specialized.specialize(&pipeline_cache, &pipeline, (draw, view.target_format));
        commands.entity(entity).insert(SurfaceFogPipelines {
            keep: id(Draw::Keep),
            gain: id(Draw::Gain),
        });
    }
}

fn surface_fog(
    view: ViewQuery<
        (
            &ExtractedCamera,
            &ViewTarget,
            &ViewPrepassTextures,
            &SkyFogView,
            &SurfaceFogPipelines,
            Option<&MainPassResolutionOverride>,
        ),
        RayTracedAndFogged,
    >,
    pipeline: Res<SurfaceFogPipeline>,
    pipeline_cache: Res<PipelineCache>,
    mut ctx: RenderContext,
) {
    let (camera, target, prepass, fog, pipelines, resolution_override) = view.into_inner();
    let (Some(depth), Some(lighting_pass), Some(keep), Some(gain)) = (
        prepass.depth_only_view(),
        prepass.deferred_lighting_pass_id.as_ref(),
        pipeline_cache.get_render_pipeline(pipelines.keep),
        pipeline_cache.get_render_pipeline(pipelines.gain),
    ) else {
        return;
    };
    let bind_group = ctx.render_device().create_bind_group(
        "surface_fog",
        &pipeline_cache.get_bind_group_layout(&pipeline.layout),
        &BindGroupEntries::sequential((
            fog.uniform.as_entire_binding(),
            depth,
            &lighting_pass.texture.default_view,
        )),
    );
    let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
        label: Some("surface_fog"),
        color_attachments: &[Some(target.get_color_attachment())],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    // DLSS renders into a corner of the target.
    if let Some(viewport) =
        Viewport::from_viewport_and_override(camera.viewport.as_ref(), resolution_override)
    {
        pass.set_camera_viewport(&viewport);
    }
    pass.set_bind_group(0, &bind_group, &[]);
    for draw in [keep, gain] {
        pass.set_render_pipeline(draw);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_surface_fog_shader_compiles() {
        let stub = "struct FullscreenVertexOutput {\n@builtin(position) position: vec4<f32>,\n@location(0) uv: vec2<f32>,\n}\n";
        let body: Vec<&str> = include_str!("surfaces.wesl").lines().filter(|l| !l.starts_with("import ")).collect();
        renzora_shader_api::wgsl::check(&format!("{stub}{}", body.join("\n"))).unwrap_or_else(|e| panic!("{e}"));
    }
}
