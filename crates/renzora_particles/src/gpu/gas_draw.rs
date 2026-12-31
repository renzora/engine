//! Drawing a gas: each camera walks its rays through the box of every gas it
//! sees (`shaders/gas_draw.wesl`).
//!
//! Each gas is one item of Bevy's transparent phase, sorted by the middle of its
//! box, and not a pass of its own. That puts it in order with glass and with
//! other particles, and after the sky: Bevy draws the atmosphere over whatever
//! has no depth, which a gas has not, in a system that nothing outside
//! `bevy_pbr` can name to be ordered after. As a pass of its own the gas was
//! painted over wherever the sky was behind it.
//!
//! Like a liquid it has no mesh in the scene, so it casts no shadow and the ray
//! traced renderer does not see it: `super::gas_reflect` puts it in that one's
//! reflections.

use std::collections::HashMap;

use bevy::asset::AssetServer;
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::RenderLayers;
use bevy::camera::MainPassResolutionOverride;
use bevy::core_pipeline::core_3d::{Transparent3d, TransparentSortingInfo3d};
use bevy::pbr::deferred::DeferredLightingLayout;
use bevy::pbr::{MeshPipelineKey, MeshViewBindGroup, ViewKeyCache};
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::diagnostic::{DiagnosticsRecorder, RecordDiagnostics};
use bevy::render::render_phase::{
    Draw, DrawError, DrawFunctionId, DrawFunctions, PhaseItem, PhaseItemExtraIndex, TrackedRenderPass, ViewSortedRenderPhases,
};
use bevy::render::render_resource::binding_types::{sampler, texture_3d, uniform_buffer};
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BlendState, CachedRenderPipelineId, FilterMode,
    PipelineCache, Sampler, SamplerBindingType, SamplerDescriptor, ShaderStages, TextureSampleType, UniformBuffer,
};
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::sync_world::MainEntity;
use bevy::render::view::ExtractedView;
use bevy::render::{Render, RenderApp, RenderSystems};

use super::gas::Gases;
use super::liquid::{out_of_view, shade_pipeline};
use crate::gas::GasUniform;

#[derive(Resource, Clone)]
struct GasDrawShader(Handle<Shader>);

#[derive(Resource, Clone, Copy)]
struct GasDrawFunction(DrawFunctionId);

pub(super) fn build(app: &mut App) {
    if app.get_sub_app(RenderApp).is_none() {
        return;
    }
    let shader =
        GasDrawShader(app.world().resource::<AssetServer>().load("embedded://renzora_particles/shaders/gas_draw.wesl"));
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
    // Bevy's own plugin makes this as well; whichever comes first.
    render_app.init_resource::<DrawFunctions<Transparent3d>>();
    let draw = GasDrawFunction(render_app.world().resource::<DrawFunctions<Transparent3d>>().write().add(DrawGas));
    render_app
        .insert_resource(shader)
        .insert_resource(draw)
        .init_resource::<Shared>()
        .add_systems(Render, queue_gases.in_set(RenderSystems::Queue))
        .add_systems(Render, prepare_views.in_set(RenderSystems::PrepareBindGroups));
}

#[derive(Resource)]
pub(super) struct Shared {
    /// Of the groups in [`ViewGases`].
    pub layout: BindGroupLayoutDescriptor,
    sampler: Option<Sampler>,
    /// By the camera's lighting key.
    pipelines: HashMap<MeshPipelineKey, CachedRenderPipelineId>,
}

impl Default for Shared {
    fn default() -> Self {
        let held = || texture_3d(TextureSampleType::Float { filterable: true });
        Self {
            layout: BindGroupLayoutDescriptor::new(
                "renzora_particles:gas:draw",
                &BindGroupLayoutEntries::sequential(
                    ShaderStages::VERTEX_FRAGMENT | ShaderStages::COMPUTE,
                    (
                        uniform_buffer::<GasUniform>(false),
                        uniform_buffer::<Vec4>(false),
                        held(),
                        held(),
                        sampler(SamplerBindingType::Filtering),
                    ),
                ),
            ),
            sampler: None,
            pipelines: HashMap::new(),
        }
    }
}

/// What a camera draws each gas with, by the gas's entity: every one there is,
/// since one behind the camera can still be seen in a mirror.
#[derive(Component)]
pub(super) struct ViewGases {
    pub groups: HashMap<Entity, BindGroup>,
    /// The camera's viewport in the pixels it is drawn at.
    #[cfg_attr(not(feature = "solari"), allow(dead_code))]
    pub size: UVec2,
}

type SeeingView = (Entity, &'static ExtractedView, Option<&'static RenderLayers>);

/// Put every gas a camera sees among what is transparent there.
#[allow(clippy::too_many_arguments)]
fn queue_gases(
    mut shared: ResMut<Shared>,
    gases: Res<Gases>,
    shader: Res<GasDrawShader>,
    draw_function: Res<GasDrawFunction>,
    lighting: Option<Res<DeferredLightingLayout>>,
    keys: Option<Res<ViewKeyCache>>,
    cache: Res<PipelineCache>,
    phases: Option<ResMut<ViewSortedRenderPhases<Transparent3d>>>,
    views: Query<SeeingView, With<ExtractedCamera>>,
) {
    let (Some(lighting), Some(keys), Some(mut phases)) = (lighting, keys, phases) else { return };
    for (view_entity, view, layers) in &views {
        let Some(phase) = phases.get_mut(&view.retained_view_entity) else { continue };
        let Some(&key) = keys.get(&view.retained_view_entity) else { continue };
        let layers = layers.cloned().unwrap_or_default();
        let clip_from_world = view.clip_from_view * view.world_from_view.to_matrix().inverse();
        for (&entity, g) in gases.list.iter().filter(|(_, g)| g.visible && g.layers.intersects(&layers)) {
            let Some(v) = g.volume.as_ref().filter(|v| v.filled) else { continue };
            let bounds = Aabb::from_min_max(v.grid.origin, v.grid.origin + v.grid.size());
            if out_of_view(&(clip_from_world * g.world), &bounds) {
                continue;
            }
            let Shared { layout, pipelines, .. } = &mut *shared;
            let pipeline = *pipelines.entry(key).or_insert_with(|| {
                let mut p = shade_pipeline(&lighting, layout, &shader.0, key);
                p.label = Some("gas_draw".into());
                if let Some(Some(target)) = p.fragment.as_mut().and_then(|f| f.targets.first_mut()) {
                    target.blend = Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING);
                }
                if let Some(depth) = &mut p.depth_stencil {
                    depth.depth_write_enabled = Some(false);
                }
                cache.queue_render_pipeline(p)
            });
            phase.add_transient(Transparent3d {
                sorting_info: TransparentSortingInfo3d::Sorted {
                    mesh_center: g.world.transform_point3(bounds.center.into()),
                    depth_bias: 0.0,
                },
                // Worked out from the above when the phase is sorted.
                distance: 0.0,
                pipeline,
                entity: (view_entity, MainEntity::from(entity)),
                draw_function: draw_function.0,
                batch_range: 0..1,
                extra_index: PhaseItemExtraIndex::None,
                indexed: false,
            });
        }
    }
}

type GasView = (Entity, &'static ExtractedView, Option<&'static MainPassResolutionOverride>, Has<ViewGases>);

fn prepare_views(
    mut commands: Commands,
    mut shared: ResMut<Shared>,
    gases: Res<Gases>,
    cache: Res<PipelineCache>,
    device: Res<RenderDevice>,
    render_queue: Res<RenderQueue>,
    views: Query<GasView, With<ExtractedCamera>>,
) {
    let filled = || gases.list.iter().filter(|(_, g)| g.visible).filter_map(|(e, g)| Some((*e, g.volume.as_ref().filter(|v| v.filled)?)));
    for (entity, view, drawn_at, had) in &views {
        let rect = view.main_pass_viewport(drawn_at);
        if rect.z == 0 || rect.w == 0 || filled().next().is_none() {
            // The render world keeps a view's components between frames.
            if had {
                commands.entity(entity).remove::<ViewGases>();
            }
            continue;
        }
        let mut viewport = UniformBuffer::from(rect.as_vec4());
        viewport.write_buffer(&device, &render_queue);
        let layout = cache.get_bind_group_layout(&shared.layout);
        let sampler = shared.sampler.get_or_insert_with(|| {
            device.create_sampler(&SamplerDescriptor {
                label: Some("gas_draw"),
                mag_filter: FilterMode::Linear,
                min_filter: FilterMode::Linear,
                ..default()
            })
        });
        let groups = filled()
            .filter_map(|(gas_entity, v)| {
                let (gas, light) = v.views();
                let entries = BindGroupEntries::sequential((v.uniform.binding()?, viewport.binding()?, gas, light, &*sampler));
                Some((gas_entity, device.create_bind_group("gas_draw", &layout, &entries)))
            })
            .collect();
        commands.entity(entity).insert(ViewGases { groups, size: rect.zw() });
    }
}

struct DrawGas;

impl Draw<Transparent3d> for DrawGas {
    fn draw<'w>(
        &mut self,
        world: &'w World,
        pass: &mut TrackedRenderPass<'w>,
        view: Entity,
        item: &Transparent3d,
    ) -> Result<(), DrawError> {
        // An error would end the whole phase, and with it everything else that
        // is transparent. A gas that is not ready is only left out.
        let (Some(gases), Some(lighting)) = (world.get::<ViewGases>(view), world.get::<MeshViewBindGroup>(view)) else {
            return Ok(());
        };
        let Some(group) = gases.groups.get(&item.main_entity().id()) else { return Ok(()) };
        let Some(pipeline) = world.resource::<PipelineCache>().get_render_pipeline(item.pipeline) else { return Ok(()) };
        let diagnostics = world.get_resource::<DiagnosticsRecorder>();
        // A time span and not a pass span: the phase has one of those open, and
        // the GPU counts the statistics of only one at a time.
        let span = diagnostics.time_span(pass, "gas_draw");
        pass.set_render_pipeline(pipeline);
        pass.set_bind_group(0, &lighting.main, &lighting.main_offsets);
        pass.set_bind_group(1, &lighting.binding_array, &[]);
        pass.set_bind_group(2, group, &[]);
        // The box's rectangle on the screen, worked out in the vertex shader.
        pass.draw(0..6, 0..1);
        span.end(pass);
        Ok(())
    }
}
