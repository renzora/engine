//! Gases in the reflections of a camera Solari lights
//! (`shaders/gas_reflect.wesl`).
//!
//! Solari traces solid meshes, so a fire was missing from a chrome ball beside
//! it. Nothing outside `bevy_solari` can add to what its rays see, but the scene
//! it traces is open to any compute pass. So this is one of ours, over its
//! finished image: each shiny pixel looks along its reflection for the gas, as
//! far as the first solid thing in the way.
//!
//! It runs before the transparent phase, so that glass, the gas itself and other
//! particles in front of a mirror still cover it. Only what is in the G-buffer
//! reflects a gas: not glass, and not a mirror seen in another mirror.
//!
//! `super::particle_reflect` does the same for ordinary particles.

use bevy::asset::AssetServer;
use bevy::camera::visibility::RenderLayers;
use bevy::core_pipeline::core_3d::{main_opaque_pass_3d, main_transparent_pass_3d};
use bevy::core_pipeline::prepass::ViewPrepassTextures;
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::render_resource::binding_types::{texture_2d, texture_depth_2d, texture_storage_2d, uniform_buffer};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, CachedComputePipelineId, ComputePassDescriptor,
    ComputePipelineDescriptor, PipelineCache, ShaderStages, StorageTextureAccess, TextureFormat, TextureSampleType,
};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::sync_world::RenderEntity;
use bevy::render::view::{ExtractedView, ViewTarget, ViewUniform, ViewUniformOffset, ViewUniforms};
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderSystems};
use bevy::solari::prelude::SolariLighting;
use bevy::solari::scene::RaytracingSceneBindings;
use renzora_render_api::ReflectsParticles;

use super::gas::Gases;
use super::gas_draw::{Shared, ViewGases};

/// Workgroup edge of the kernel.
const EDGE: u32 = 8;

#[derive(Resource, Clone)]
struct GasReflectShader(Handle<Shader>);

/// Made the first time a camera with Solari sees a gas: on a GPU that cannot
/// ray trace, and in a project without Solari, it never is.
#[derive(Resource, Default)]
pub(super) struct Reflector(Option<(BindGroupLayoutDescriptor, CachedComputePipelineId)>);

pub(super) fn build(app: &mut App) {
    if app.get_sub_app(RenderApp).is_none() {
        return;
    }
    let shader =
        GasReflectShader(app.world().resource::<AssetServer>().load("embedded://renzora_particles/shaders/gas_reflect.wesl"));
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
    render_app
        .insert_resource(shader)
        .init_resource::<Reflector>()
        .add_systems(ExtractSchedule, extract_reflecting)
        .add_systems(Render, prepare_reflector.in_set(RenderSystems::Queue))
        .add_systems(
            Core3d,
            reflect_gases.after(main_opaque_pass_3d).before(main_transparent_pass_3d).in_set(Core3dSystems::MainPass),
        );
}

/// [`ReflectsParticles`] on the camera's render-world half, which keeps its
/// components from frame to frame.
#[derive(Component)]
pub(super) struct Reflecting;

fn extract_reflecting(
    mut commands: Commands,
    cameras: Extract<Query<(RenderEntity, Has<ReflectsParticles>), With<Camera>>>,
    reflecting: Query<(), With<Reflecting>>,
) {
    for (camera, wanted) in &cameras {
        if wanted == reflecting.contains(camera) {
            continue;
        }
        let Ok(mut camera) = commands.get_entity(camera) else { continue };
        if wanted {
            camera.insert(Reflecting);
        } else {
            camera.remove::<Reflecting>();
        }
    }
}

fn prepare_reflector(
    mut reflector: ResMut<Reflector>,
    shared: Res<Shared>,
    gases: Res<Gases>,
    shader: Res<GasReflectShader>,
    scene: Option<Res<RaytracingSceneBindings>>,
    cache: Res<PipelineCache>,
    views: Query<(), (With<ExtractedCamera>, With<SolariLighting>, With<Reflecting>)>,
) {
    let Some(scene) = scene else { return };
    if reflector.0.is_some() || gases.list.is_empty() || views.is_empty() {
        return;
    }
    let layout = BindGroupLayoutDescriptor::new(
        "renzora_particles:gas:reflect",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
                texture_storage_2d(TextureFormat::Rgba16Float, StorageTextureAccess::ReadWrite),
                texture_2d(TextureSampleType::Uint),
                texture_depth_2d(),
                uniform_buffer::<ViewUniform>(true),
            ),
        ),
    );
    let pipeline = cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("gas_reflect".into()),
        layout: vec![scene.bind_group_layout.clone(), layout.clone(), shared.layout.clone()],
        shader: shader.0.clone(),
        shader_defs: vec!["RAY_TRACED".into()],
        entry_point: Some("reflect_gas".into()),
        ..default()
    });
    reflector.0 = Some((layout, pipeline));
}

type MirroringView = (
    &'static ViewGases,
    &'static ViewTarget,
    &'static ViewPrepassTextures,
    &'static ViewUniformOffset,
    &'static ExtractedView,
    Option<&'static RenderLayers>,
);

#[allow(clippy::too_many_arguments)]
pub(super) fn reflect_gases(
    view: ViewQuery<MirroringView, (With<SolariLighting>, With<Reflecting>)>,
    reflector: Res<Reflector>,
    gases: Res<Gases>,
    scene: Option<Res<RaytracingSceneBindings>>,
    cache: Res<PipelineCache>,
    view_uniforms: Res<ViewUniforms>,
    device: Res<RenderDevice>,
    mut ctx: RenderContext,
) {
    let (held, target, prepass, view_offset, extracted, layers) = view.into_inner();
    let (Some((layout, pipeline)), Some(scene)) = (&reflector.0, scene) else { return };
    let (Some(pipeline), Some(scene), Some(gbuffer), Some(depth), Some(uniforms)) = (
        cache.get_compute_pipeline(*pipeline),
        &scene.bind_group,
        prepass.deferred_view(),
        prepass.depth_only_view(),
        view_uniforms.uniforms.binding(),
    ) else {
        return;
    };
    // The farthest from the camera first, as the transparent phase has them. A
    // mirror can see them the other way about, which shows only where two gases
    // overlap in it.
    let layers = layers.cloned().unwrap_or_default();
    let eye = extracted.world_from_view.translation();
    let mut order: Vec<_> = held
        .groups
        .iter()
        .filter_map(|(entity, group)| {
            let g = gases.list.get(entity).filter(|g| g.layers.intersects(&layers))?;
            let middle = g.volume.as_ref().map(|v| v.grid.origin + v.grid.size() / 2.0)?;
            Some((g.world.transform_point3(middle).distance_squared(eye), group))
        })
        .collect();
    if order.is_empty() {
        return;
    }
    order.sort_by(|a, b| b.0.total_cmp(&a.0));

    let group = device.create_bind_group(
        "gas_reflect",
        &cache.get_bind_group_layout(layout),
        &BindGroupEntries::sequential((target.get_unsampled_color_attachment().view, gbuffer, depth, uniforms)),
    );
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let mut pass =
        ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor { label: Some("gas_reflect"), timestamp_writes: None });
    let span = diagnostics.time_span(&mut pass, "gas_reflect");
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, scene, &[]);
    pass.set_bind_group(1, &group, &[view_offset.offset]);
    for (_, gas) in order {
        pass.set_bind_group(2, gas, &[]);
        pass.dispatch_workgroups(held.size.x.div_ceil(EDGE), held.size.y.div_ceil(EDGE), 1);
    }
    span.end(&mut pass);
}
