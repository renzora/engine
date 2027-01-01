//! The render-world half: extraction, the GPU scene, per-view resources and
//! the passes. See `passes.rs` for how a frame runs.

pub(crate) mod counts;
pub(crate) mod debug;
pub(crate) mod masked;
pub(crate) mod materials;
pub(crate) mod occlusion;
pub(crate) mod passes;
pub(crate) mod pipelines;
pub(crate) mod pool;
pub(crate) mod scene;
pub(crate) mod streaming;
pub(crate) mod tiles;
pub(crate) mod transparent;
pub(crate) mod view;

use bevy::core_pipeline::core_3d::main_opaque_pass_3d;
use bevy::core_pipeline::prepass::node::early_prepass;
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::{ExtractSchedule, Render, RenderApp, RenderStartup, RenderSystems};

/// Install the renderer. False when the app has no render world.
pub(crate) fn build(app: &mut App) -> bool {
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
        return false;
    };
    render_app
        .init_resource::<scene::ExtractedScene>()
        .init_resource::<scene::GpuScene>()
        .init_resource::<view::VgViewBuffers>()
        .init_resource::<debug::VgDebug>()
        .init_resource::<masked::MaskedDraws>()
        .init_resource::<scene::VgSkinBindGroup>()
        .init_resource::<transparent::TransparentPipelines>()
        .add_systems(RenderStartup, (pipelines::init, debug::init, transparent::init))
        .add_systems(
            ExtractSchedule,
            (scene::extract, view::extract_settings, debug::extract, counts::extract),
        )
        .add_systems(
            Render,
            (
                // Before the queue systems, not with Bevy's `PrepareResources`
                // (which runs after them): they read this frame's buckets and
                // materials, and must see the same ones the buffers and bind
                // groups are built from. Built after them, a model removed this
                // frame left a draw pointing past the end of the new buffers.
                //
                // As soon as the prepared assets it reads are there, not with
                // the views below. Down there the whole render side stood
                // still for it; here it runs beside Bevy's window, light and
                // specialize steps, which touch nothing of ours.
                scene::prepare
                    .after(RenderSystems::PrepareAssets)
                    .before(view::prepare),
                // The last frame's requests, sent for at the start of this one
                // rather than in `Cleanup`, where the end of the frame waited
                // for it. Its commands are submitted by now, and this frame's
                // are not begun, so it copies and clears the same bits. Before
                // `scene::prepare`, which can replace the buffers it reads.
                scene::read_back
                    .after(RenderSystems::ExtractCommands)
                    .before(scene::prepare),
                // The same for what is counted, before the buffers can be
                // replaced by larger ones.
                counts::read_back
                    .after(RenderSystems::ExtractCommands)
                    .before(view::prepare),
                // After Bevy's view targets, which come after DLSS chooses the
                // size it draws at: the material tiles are laid out for that
                // size, and one frame laid out for the last one has holes.
                (view::prepare, debug::prepare)
                    .chain()
                    .after(bevy::render::view::prepare_view_targets)
                    .in_set(RenderSystems::PrepareViews),
                (view::prepare_bind_groups, scene::prepare_skin_bind_group)
                    .in_set(RenderSystems::PrepareBindGroups),
                // After Bevy rebuilds material bind groups, not in
                // `QueueMeshes` (which runs before it). These capture each
                // material's bind group, and Bevy clears a bindless slab's
                // group whenever a material joins or leaves it, rebuilding it
                // in `PrepareBindGroups`. Queued earlier, any frame a material
                // arrived found every material sharing its slab with no group,
                // skipped their shading, and left their pixels unshaded:
                // whole districts drew black for as long as models kept
                // streaming in. Bevy's own meshes never saw it because they
                // fetch the group at draw time.
                (materials::queue, masked::queue, transparent::queue)
                    .in_set(RenderSystems::PrepareBindGroups)
                    .after(bevy::render::material_bind_groups::prepare_material_bind_groups),
            ),
        )
        .add_systems(
            Core3d,
            (
                (passes::raster, passes::prepass)
                    .chain()
                    .before(early_prepass)
                    .in_set(Core3dSystems::Prepass),
                passes::main_opaque
                    .before(main_opaque_pass_3d)
                    .in_set(Core3dSystems::MainPass),
            ),
        );
    debug::add_pass(render_app);
    counts::install(app);
    true
}
