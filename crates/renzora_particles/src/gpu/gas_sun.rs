//! The level's shadow on a gas where Solari lights the scene
//! (`shaders/gas_sun.wesl`).
//!
//! A camera asks its shadow maps what shades the smoke (`gas_march.wesl`), and
//! Solari turns those off. So smoke in a ray traced street stood in full sun
//! behind whatever building was in the way: tan, where the same smoke without
//! ray tracing was dark.
//!
//! One ray from each lit cell of the gas's light volume, whenever that has been
//! worked out again. The camera's picture and the reflections both read it, so
//! neither traces rays for this at every pixel.

use bevy::asset::AssetServer;
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::render_resource::binding_types::{texture_storage_3d, uniform_buffer};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, CachedComputePipelineId, ComputePassDescriptor,
    ComputePipelineDescriptor, PipelineCache, ShaderStages, StorageTextureAccess,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderGraph, RenderGraphSystems};
use bevy::render::{Render, RenderApp, RenderSystems};
use bevy::solari::prelude::SolariLighting;
use bevy::solari::scene::RaytracingSceneBindings;

use super::gas::{Gases, FORMAT};
use crate::gas::GasUniform;

/// Workgroup edge of the kernel.
const EDGE: u32 = 4;

#[derive(Resource, Clone)]
struct GasSunShader(Handle<Shader>);

/// Made the first time a camera with Solari could see a gas, as the
/// reflections' pipeline is.
#[derive(Resource, Default)]
struct SunShade(Option<(BindGroupLayoutDescriptor, CachedComputePipelineId)>);

pub(super) fn build(app: &mut App) {
    if app.get_sub_app(RenderApp).is_none() {
        return;
    }
    let shader = GasSunShader(app.world().resource::<AssetServer>().load("embedded://renzora_particles/shaders/gas_sun.wesl"));
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
    render_app
        .insert_resource(shader)
        .init_resource::<SunShade>()
        .add_systems(Render, prepare_shade.in_set(RenderSystems::Queue))
        .add_systems(
            RenderGraph,
            // Solari's scene is built in the set before this one.
            shade_gases
                .in_set(RenderGraphSystems::Render)
                .after(super::gas::solve)
                .before(bevy::core_pipeline::schedule::camera_driver),
        );
}

type TracedViews<'w, 's> = Query<'w, 's, (), (With<ExtractedCamera>, With<SolariLighting>)>;

fn prepare_shade(
    mut shade: ResMut<SunShade>,
    gases: Res<Gases>,
    shader: Res<GasSunShader>,
    scene: Option<Res<RaytracingSceneBindings>>,
    cache: Res<PipelineCache>,
    views: TracedViews,
) {
    let Some(scene) = scene else { return };
    if shade.0.is_some() || gases.list.is_empty() || views.is_empty() {
        return;
    }
    let layout = BindGroupLayoutDescriptor::new(
        "renzora_particles:gas:sun",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (uniform_buffer::<GasUniform>(false), texture_storage_3d(FORMAT, StorageTextureAccess::ReadWrite)),
        ),
    );
    let pipeline = cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("gas_sun".into()),
        layout: vec![scene.bind_group_layout.clone(), layout.clone()],
        shader: shader.0.clone(),
        shader_defs: vec!["RAY_TRACED".into()],
        entry_point: Some("shade".into()),
        ..default()
    });
    shade.0 = Some((layout, pipeline));
}

fn shade_gases(
    mut ctx: RenderContext,
    shade: Res<SunShade>,
    gases: Res<Gases>,
    scene: Option<Res<RaytracingSceneBindings>>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    views: TracedViews,
) {
    // A camera with shadow maps has asked them, and must not be told twice.
    if views.is_empty() {
        return;
    }
    let (Some((layout, pipeline)), Some(scene)) = (&shade.0, scene) else { return };
    let (Some(pipeline), Some(scene)) = (cache.get_compute_pipeline(*pipeline), &scene.bind_group) else { return };
    let layout = cache.get_bind_group_layout(layout);
    let lit: Vec<_> = gases
        .list
        .values()
        .filter(|g| g.light.sun != Vec3::ZERO)
        .filter_map(|g| g.volume.as_ref().filter(|v| v.relit()))
        .filter_map(|v| {
            let entries = BindGroupEntries::sequential((v.uniform.binding()?, v.views().1));
            Some((device.create_bind_group("gas_sun", &layout, &entries), v.grid.air / 2))
        })
        .collect();
    if lit.is_empty() {
        return;
    }
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let mut pass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor { label: Some("gas_sun"), timestamp_writes: None });
    let span = diagnostics.time_span(&mut pass, "gas_sun");
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, scene, &[]);
    for (group, cells) in &lit {
        pass.set_bind_group(1, group, &[]);
        let n = cells.map(|n| n.div_ceil(EDGE));
        pass.dispatch_workgroups(n.x, n.y, n.z);
    }
    span.end(&mut pass);
}
