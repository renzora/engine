//! Draws the bakes, and builds each live cascade from its bake plus what moves.
//!
//! All of it hangs off Bevy's own shadow pass, from outside:
//!
//! - **The live cascades** keep the views Bevy made for them, under a different
//!   [`RetainedViewEntity`]. That id is what a view's list of casters, render
//!   phase and pipelines are filed under, so with an id of ours the view draws
//!   the list we give it and Bevy's list of everything is never binned.
//! - **A bake** is one more shadow view on the camera, whose depth attachment is
//!   our texture. It exists only while a bake is being drawn.
//! - **The bake is laid down** in the live cascade before Bevy's pass. That first
//!   use of the attachment is the one that clears, so Bevy's pass then loads.
//!
//! Bevy drops everything filed under an id it did not make at the start of each
//! frame (`prepare_lights`), so ours are taken out before that and put back
//! after. See [`ShadowViews`].

use std::sync::atomic::{AtomicBool, Ordering};

use bevy::asset::embedded_asset;
use bevy::camera::primitives::Frustum;
use bevy::camera::visibility::RenderLayers;
use bevy::core_pipeline::{Core3d, FullscreenShader};
use bevy::ecs::change_detection::Tick;
use bevy::ecs::system::SystemChangeTick;
use bevy::pbr::{
    check_views_lights_need_specialization, per_view_shadow_pass, prepare_lights, LightEntity, LightKeyCache,
    MeshPipelineKey, PbrPlugin, PendingShadowQueues, Shadow, ShadowView, SpecializedShadowMaterialPipelineCache,
    SpecializedShadowMaterialViewPipelineCache, ViewLightEntities, CORE_3D_SHADOW_MAP_FORMAT, EARLY_SHADOW_PASS,
};
use bevy::platform::collections::{HashMap, HashSet};
use bevy::prelude::*;
use bevy::render::batching::gpu_preprocessing::{GpuPreprocessingMode, GpuPreprocessingSupport};
use bevy::render::diagnostic::RecordDiagnostics;
use bevy::render::render_phase::{BinnedRenderPhase, ViewBinnedRenderPhases};
use bevy::render::render_resource::binding_types::texture_depth_2d;
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, CachedRenderPipelineId,
    CompareFunction, DepthStencilState, Extent3d, FragmentState, PipelineCache, RenderPassDescriptor,
    RenderPipelineDescriptor, ShaderStages, StoreOp, TextureDescriptor, TextureDimension, TextureUsages, TextureView,
    TextureViewDescriptor,
};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::sync_world::MainEntity;
use bevy::render::texture::{DepthStencilViewAttachment, DepthStencilViews};
use bevy::render::view::{
    ExtractedView, NoIndirectDrawing, RenderShadowMapVisibleEntities, RenderVisibleEntities, RetainedViewEntity,
};
use bevy::render::{Extract, ExtractSchedule, GpuResourceAppExt, Render, RenderApp, RenderSystems};
use bevy::shape::{HalfSpace, ViewFrustum};

use super::cells::{Cell, CellId, FinishedBakes, ShadowPlan};

/// Added to a cascade's index to make the id its live view is filed under, and
/// the id of its bake. Well clear of Bevy's, which are 0 to 3.
const LIVE: u32 = 16;
const BAKE: u32 = 32;

/// Frames to wait for a caster whose mesh or material is not there before the
/// bake goes ahead without it. It is then drawn live instead.
const PATIENCE: u32 = 90;

pub(super) fn finish(app: &mut App) {
    // One cascade, no storage buffers and no depth clamp on WebGL2, and a
    // browser's frame is not where this map's cost was measured.
    if cfg!(target_arch = "wasm32") {
        return;
    }
    let Some(finished) = app.world().get_resource::<FinishedBakes>().cloned() else {
        return;
    };
    // A headless server or test app has no shadow maps to bake.
    if !app.is_plugin_added::<PbrPlugin>() || app.get_sub_app(RenderApp).is_none() {
        return;
    }
    embedded_asset!(app, "lay_down.wesl");
    let shader = app.world().resource::<AssetServer>().load("embedded://renzora_lighting/baked/lay_down.wesl");
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
        return;
    };
    render_app
        .insert_resource(finished)
        .insert_resource(LayDownShader(shader))
        .init_resource::<Planned>()
        // These hold GPU objects, or mirror ones of Bevy's that do, so they
        // start afresh with them if the graphics device is lost.
        .init_gpu_resource::<LayDown>()
        .init_gpu_resource::<ShadowViews>()
        .init_gpu_resource::<Bakes>()
        .add_systems(ExtractSchedule, extract_plan)
        .add_systems(
            Render,
            (
                take_our_views_out.in_set(RenderSystems::CreateViews).before(prepare_lights),
                make_our_views.in_set(RenderSystems::CreateViews).after(prepare_lights),
                publish_casters
                    .in_set(RenderSystems::Specialize)
                    .before(check_views_lights_need_specialization),
                take_casters_back.in_set(RenderSystems::QueueSweep),
                check_bakes.in_set(RenderSystems::PrepareBindGroups),
                report_bakes.in_set(RenderSystems::Cleanup),
            ),
        )
        .add_systems(Core3d, lay_down_bakes.before(per_view_shadow_pass::<EARLY_SHADOW_PASS>));
}

/// The main world's plan for one cascade, by main-world entity.
struct PlannedView {
    light: MainEntity,
    camera: MainEntity,
    cascade: u32,
    current: Option<CellId>,
    next: Option<Cell>,
    casters: Vec<(Entity, MainEntity)>,
}

impl PlannedView {
    fn id(&self, base: u32) -> RetainedViewEntity {
        RetainedViewEntity::new(self.light, Some(self.camera), base + self.cascade)
    }
}

#[derive(Resource, Default)]
struct Planned {
    views: Vec<PlannedView>,
    kept: HashSet<CellId>,
}

/// Meshes have no render-world entity; Bevy files them under this one.
fn as_caster(entity: &Entity) -> (Entity, MainEntity) {
    (Entity::PLACEHOLDER, MainEntity::from(*entity))
}

fn extract_plan(plan: Extract<Res<ShadowPlan>>, mut planned: ResMut<Planned>) {
    planned.kept.clear();
    planned.kept.extend(plan.bakes());
    let mut spare: Vec<_> = planned.views.drain(..).map(|v| v.casters).collect();
    planned.views.extend(plan.cascades().map(|c| {
        let mut casters = spare.pop().unwrap_or_default();
        casters.clear();
        casters.extend(c.casters.iter().map(as_caster));
        PlannedView {
            light: c.key.light.into(),
            camera: c.key.camera.into(),
            cascade: c.key.cascade,
            current: c.current,
            next: c.next.cloned(),
            casters,
        }
    }));
}

/// One of our shadow views, and all that the renderer remembers about it from
/// frame to frame.
///
/// Kept and dropped as one. The list of casters is what the additions to the
/// phase are worked out from, so a phase that came back empty beside a list
/// that did not would never be filled.
#[derive(Default)]
struct ViewState {
    /// The render-world light its list is published on.
    light: Option<Entity>,
    casters: RenderVisibleEntities,
    phase: Option<BinnedRenderPhase<Shadow>>,
    key: Option<MeshPipelineKey>,
    pipelines: Option<SpecializedShadowMaterialViewPipelineCache>,
    /// Drawn this frame. One that skips a frame is dropped: it has missed the
    /// news of what changed meanwhile.
    used: bool,
}

#[derive(Resource, Default)]
struct ShadowViews(HashMap<RetainedViewEntity, ViewState>);

fn take_our_views_out(
    mut views: ResMut<ShadowViews>,
    mut phases: ResMut<ViewBinnedRenderPhases<Shadow>>,
    mut keys: ResMut<LightKeyCache>,
    mut pipelines: ResMut<SpecializedShadowMaterialPipelineCache>,
) {
    views.0.retain(|id, view| {
        view.phase = phases.remove(id);
        view.key = keys.remove(id);
        view.pipelines = pipelines.remove(id);
        std::mem::take(&mut view.used)
    });
}

/// A baked shadow map.
struct Baked {
    view: TextureView,
    bind_group: BindGroup,
    texels: u32,
    /// Every caster that will be drawn can be: nothing left to load or compile.
    ready: bool,
    /// Handed to the main world. It is not drawn again.
    reported: bool,
    /// Those that could not be drawn in time.
    missing: Vec<Entity>,
    waited: u32,
    /// The render-world view that draws it, while it is being drawn.
    drawer: Option<Entity>,
    id: RetainedViewEntity,
    /// Set by the pass itself. A camera can be prepared and then not drawn (its
    /// window is minimised), and a bake must not be used on the strength of
    /// having been meant.
    drawn: AtomicBool,
}

#[derive(Resource, Default)]
struct Bakes {
    maps: HashMap<CellId, Baked>,
    /// One map that is no longer shown, kept for the next bake: they are
    /// replaced about once a second while walking, at 16 MB each.
    spare: Option<(TextureView, BindGroup, u32)>,
    /// What to lay down in each live view this frame.
    laid: HashMap<Entity, BindGroup>,
}

impl Bakes {
    fn drawing(&self) -> impl Iterator<Item = &Baked> {
        self.maps.values().filter(|b| b.drawer.is_some())
    }
}

type LiveView = (
    &'static LightEntity,
    &'static mut ExtractedView,
    &'static RenderLayers,
    Has<NoIndirectDrawing>,
);

#[allow(clippy::too_many_arguments)]
fn make_our_views(
    mut commands: Commands,
    planned: Res<Planned>,
    mut views: ResMut<ShadowViews>,
    mut bakes: ResMut<Bakes>,
    mut phases: ResMut<ViewBinnedRenderPhases<Shadow>>,
    mut keys: ResMut<LightKeyCache>,
    mut pipelines: ResMut<SpecializedShadowMaterialPipelineCache>,
    mut cameras: Query<(&MainEntity, &mut ViewLightEntities)>,
    mut live_views: Query<LiveView>,
    preprocessing: Res<GpuPreprocessingSupport>,
    device: Res<RenderDevice>,
    pipeline_cache: Res<PipelineCache>,
    lay_down: Res<LayDown>,
) {
    let bakes = &mut *bakes;
    bakes.laid.clear();
    // Let go of the maps nothing shows any more, and of last frame's drawers.
    bakes.maps.retain(|id, map| {
        if let Some(drawer) = map.drawer.take() {
            commands.entity(drawer).despawn();
        }
        let keep = planned.kept.contains(id);
        if !keep {
            bakes.spare = Some((map.view.clone(), map.bind_group.clone(), map.texels));
        }
        keep
    });

    let mut use_view = |id: RetainedViewEntity,
                        light: Entity,
                        mode: GpuPreprocessingMode,
                        instead_of: Option<RetainedViewEntity>| {
        // Bevy goes on working out what came and went for its own id, and
        // nothing bins it while the view goes by ours. What it had binned
        // before would be wrong by the time the view goes back to it, with
        // casters binned twice (a panic) or not at all. Without a key the view
        // counts as new, and is filled from the whole list.
        if let Some(bevys) = instead_of {
            phases.remove(&bevys);
            keys.remove(&bevys);
            pipelines.remove(&bevys);
        }
        let view = views.0.entry(id).or_default();
        view.used = true;
        view.light = Some(light);
        if let Some(phase) = view.phase.take() {
            phases.insert(id, phase);
        }
        phases.prepare_for_new_frame(id, mode);
        if let Some(key) = view.key.take() {
            keys.insert(id, key);
        }
        if let Some(cache) = view.pipelines.take() {
            pipelines.insert(id, cache);
        }
    };

    for (camera, mut lights) in &mut cameras {
        let mut drawers = Vec::new();
        for &live_entity in &lights.lights {
            let Ok((light, mut live, layers, no_indirect)) = live_views.get_mut(live_entity) else {
                continue;
            };
            let LightEntity::Directional { light_entity, .. } = light else {
                continue;
            };
            let Some(plan) = planned.views.iter().find(|p| p.camera == *camera && p.id(0) == live.retained_view_entity)
            else {
                continue;
            };
            let mode = preprocessing.min(if no_indirect {
                GpuPreprocessingMode::PreprocessingOnly
            } else {
                GpuPreprocessingMode::Culling
            });
            live.retained_view_entity = plan.id(LIVE);
            use_view(plan.id(LIVE), *light_entity, mode, Some(plan.id(0)));
            if let Some(map) = plan.current.and_then(|id| bakes.maps.get(&id)) {
                bakes.laid.insert(live_entity, map.bind_group.clone());
            }

            let Some(next) = &plan.next else { continue };
            let map = bakes.maps.entry(next.id).or_insert_with(|| {
                let (view, bind_group) = match bakes.spare.take_if(|s| s.2 == next.texels) {
                    Some((view, bind_group, _)) => (view, bind_group),
                    None => new_map(&device, &pipeline_cache, &lay_down, next.texels),
                };
                Baked {
                    view,
                    bind_group,
                    texels: next.texels,
                    ready: false,
                    reported: false,
                    missing: Vec::new(),
                    waited: 0,
                    drawer: None,
                    id: plan.id(BAKE),
                    drawn: AtomicBool::new(false),
                }
            });
            if map.reported {
                continue;
            }
            let cascade = &next.cascade;
            let mut frustum = Frustum(ViewFrustum::from_clip_from_world(&cascade.clip_from_world));
            // Open toward the sun, as Bevy's are.
            let near = &mut frustum.half_spaces[ViewFrustum::NEAR_PLANE_IDX];
            *near = HalfSpace::new(near.normal().extend(f32::INFINITY));
            let mut drawer = commands.spawn((
                ShadowView {
                    depth_attachment: DepthStencilViewAttachment::new(
                        DepthStencilViews::DepthOnly { depth_view: map.view.clone() },
                        Some(0.0),
                        None,
                    ),
                    pass_name: format!("bake_shadow_cascade_{}", plan.cascade),
                },
                ExtractedView {
                    retained_view_entity: plan.id(BAKE),
                    viewport: UVec4::new(0, 0, next.texels, next.texels),
                    world_from_view: GlobalTransform::from(cascade.world_from_cascade),
                    clip_from_view: cascade.clip_from_cascade,
                    clip_from_world: Some(cascade.clip_from_world),
                    target_format: live.target_format,
                    color_grading: default(),
                    invert_culling: false,
                },
                frustum,
                LightEntity::Directional {
                    light_entity: *light_entity,
                    cascade_index: plan.cascade as usize,
                },
                layers.clone(),
            ));
            if no_indirect {
                drawer.insert(NoIndirectDrawing);
            }
            map.drawer = Some(drawer.id());
            drawers.push(drawer.id());
            use_view(plan.id(BAKE), *light_entity, mode, None);
        }
        lights.lights.extend(drawers);
    }
}

fn new_map(
    device: &RenderDevice,
    pipeline_cache: &PipelineCache,
    lay_down: &LayDown,
    texels: u32,
) -> (TextureView, BindGroup) {
    let view = device
        .create_texture(&TextureDescriptor {
            label: Some("baked_shadow_map"),
            size: Extent3d { width: texels, height: texels, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: CORE_3D_SHADOW_MAP_FORMAT,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
        .create_view(&TextureViewDescriptor::default());
    let bind_group = device.create_bind_group(
        "baked_shadow_map",
        &pipeline_cache.get_bind_group_layout(&lay_down.layout),
        &BindGroupEntries::single(&view),
    );
    (view, bind_group)
}

/// Hand each of our views its casters, where Bevy looks for them.
///
/// Here and not when the views are made: in between, Bevy adds every GPU-culled
/// mesh to every list published on a light.
fn publish_casters(
    ticks: SystemChangeTick,
    planned: Res<Planned>,
    mut views: ResMut<ShadowViews>,
    mut lights: Query<&mut RenderShadowMapVisibleEntities>,
) {
    let mut bake_list = Vec::new();
    for plan in &planned.views {
        for base in [LIVE, BAKE] {
            let id = plan.id(base);
            let Some(view) = views.0.get_mut(&id).filter(|v| v.used) else {
                continue;
            };
            let casters = match &plan.next {
                Some(next) if base == BAKE => {
                    bake_list.clear();
                    bake_list.extend(next.casters.iter().map(as_caster));
                    &bake_list
                }
                _ => &plan.casters,
            };
            let mut list = std::mem::take(&mut view.casters);
            let meshes = list.classes.entry(std::any::TypeId::of::<Mesh3d>()).or_default();
            meshes.prepare_for_new_frame();
            meshes.update_cpu_culled_entities(casters);
            if let Some(mut light) = view.light.and_then(|l| lights.get_mut(l).ok()) {
                let now: Tick = ticks.this_run();
                light.subviews.insert(id, (now, list));
            }
        }
    }
}

fn take_casters_back(mut views: ResMut<ShadowViews>, mut lights: Query<&mut RenderShadowMapVisibleEntities>) {
    for (id, view) in views.0.iter_mut().filter(|(_, v)| v.used) {
        if let Some((_, list)) = view
            .light
            .and_then(|l| lights.get_mut(l).ok())
            .and_then(|mut l| l.subviews.remove(id))
        {
            view.casters = list;
        }
    }
}

/// Work out whether this frame draws a bake completely. A mesh whose pipeline
/// is still compiling, or whose texture is still loading, is skipped by the
/// draw without a word, and a bake would remember the gap.
fn check_bakes(
    mut bakes: ResMut<Bakes>,
    pending: Res<PendingShadowQueues>,
    pipelines: Res<SpecializedShadowMaterialPipelineCache>,
    pipeline_cache: Res<PipelineCache>,
    lay_down: Res<LayDown>,
) {
    for map in bakes.maps.values_mut().filter(|m| m.drawer.is_some()) {
        map.waited += 1;
        let compiled = pipeline_cache.get_render_pipeline(lay_down.pipeline).is_some()
            && pipelines
                .get(&map.id)
                .is_none_or(|p| p.values().all(|(id, ..)| pipeline_cache.get_render_pipeline(*id).is_some()));
        let waiting = pending.get(&map.id).map(|p| &p.current_frame);
        map.ready = compiled && (map.waited > PATIENCE || waiting.is_none_or(|w| w.is_empty()));
        map.missing.clear();
        if map.ready {
            map.missing.extend(waiting.into_iter().flatten().map(|(_, main)| main.id()));
        }
        map.drawn.store(false, Ordering::Relaxed);
    }
}

fn report_bakes(mut bakes: ResMut<Bakes>, finished: Res<FinishedBakes>) {
    for (id, map) in &mut bakes.maps {
        if map.drawer.is_some() && map.ready && !map.reported && map.drawn.load(Ordering::Relaxed) {
            map.reported = true;
            if let Ok(mut finished) = finished.0.lock() {
                finished.push((*id, std::mem::take(&mut map.missing)));
            }
        }
    }
}

#[derive(Resource)]
struct LayDownShader(Handle<Shader>);

#[derive(Resource)]
struct LayDown {
    layout: BindGroupLayoutDescriptor,
    pipeline: CachedRenderPipelineId,
}

impl FromWorld for LayDown {
    fn from_world(world: &mut World) -> Self {
        let layout = BindGroupLayoutDescriptor::new(
            "lay_down_baked_shadows",
            &BindGroupLayoutEntries::single(ShaderStages::FRAGMENT, texture_depth_2d()),
        );
        let pipeline = world.resource::<PipelineCache>().queue_render_pipeline(RenderPipelineDescriptor {
            label: Some("lay_down_baked_shadows".into()),
            layout: vec![layout.clone()],
            vertex: world.resource::<FullscreenShader>().to_vertex_state(),
            depth_stencil: Some(DepthStencilState {
                format: CORE_3D_SHADOW_MAP_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(CompareFunction::Always),
                stencil: default(),
                bias: default(),
            }),
            fragment: Some(FragmentState {
                shader: world.resource::<LayDownShader>().0.clone(),
                ..default()
            }),
            ..default()
        });
        Self { layout, pipeline }
    }
}

/// Put each live cascade's bake in place, before Bevy draws what moves.
fn lay_down_bakes(
    view: ViewQuery<&ViewLightEntities>,
    shadow_views: Query<&ShadowView>,
    bakes: Res<Bakes>,
    lay_down: Res<LayDown>,
    pipeline_cache: Res<PipelineCache>,
    mut ctx: RenderContext,
) {
    let lights = view.into_inner();
    for map in bakes.drawing() {
        if map.drawer.is_some_and(|d| lights.lights.contains(&d)) {
            map.drawn.store(true, Ordering::Relaxed);
        }
    }
    if !lights.lights.iter().any(|l| bakes.laid.contains_key(l)) {
        return;
    }
    let Some(pipeline) = pipeline_cache.get_render_pipeline(lay_down.pipeline) else {
        return;
    };
    let diagnostics = ctx.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = diagnostics.time_span(ctx.command_encoder(), "baked_shadows");
    for light in &lights.lights {
        let (Some(bind_group), Ok(shadow)) = (bakes.laid.get(light), shadow_views.get(*light)) else {
            continue;
        };
        let mut pass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
            label: Some("lay_down_baked_shadows"),
            color_attachments: &[],
            depth_stencil_attachment: Some(shadow.depth_attachment.get_attachment(StoreOp::Store)),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_render_pipeline(pipeline);
        pass.set_bind_group(0, bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
    span.end(ctx.command_encoder());
}

/// What a test wants to know of the render world: how many maps there are, and
/// how many casters each cascade draws live.
#[cfg(test)]
pub(super) fn state_for_tests(world: &World) -> (usize, Vec<usize>) {
    (
        world.resource::<Bakes>().maps.values().filter(|m| m.reported).count(),
        world.resource::<Planned>().views.iter().map(|v| v.casters.len()).collect(),
    )
}
