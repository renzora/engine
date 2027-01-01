//! Renzora Solari: hardware-raytraced global illumination, built into the engine.
//!
//! Wraps Bevy's experimental `bevy_solari` (`SolariPlugins`: realtime raytraced
//! direct + indirect lighting, fully dynamic, no baking) behind Renzora's plugin
//! contract. It is an in-workspace plugin behind `renzora_runtime`'s `solari`
//! feature, so every build carries it; the inspector entry lives in the nested
//! `renzora_solari_editor` crate. It used to be a marketplace plugin, and moved
//! in because Solari is meant to be the engine's standard lighting path.
//!
//! ## Why this needs a host capability flag
//!
//! Solari requires ray-tracing wgpu features (`EXPERIMENTAL_RAY_QUERY` +
//! acceleration structures) enabled on the `RenderDevice` *at creation time*.
//! The device's feature set is decided before any plugin's `build()` runs, so
//! this plugin cannot turn them on itself. The host (`renzora_runtime`) probes
//! the GPU at startup, requests the features when supported, and records the
//! result in [`renzora_render_api::GpuRaytracing`] before the plugin list is installed. We
//! read that here and install `SolariPlugins` ONLY when ray tracing is
//! available, because adding RT render nodes on an incapable GPU would crash the
//! engine. Flag absent/false means inert (warn + no-op), so the engine still
//! boots on non-RT GPUs.
//!
//! ## Authoring
//!
//! [`renzora_solari_api::SolariGi`] is authored on the "World Environment" source entity
//! and routed to cameras via [`renzora_scene_api::EffectRouting`]. While enabled we attach Bevy's `SolariLighting` to each
//! routed camera (which pulls in the required HDR + prepass components) with
//! `Msaa::Off`, and mirror every *conforming* mesh into the ray-tracing scene
//! via `RaytracingMesh3d`. Solari's BLAS builder takes exactly positions,
//! normals, UVs and tangents with 32-bit indices, so a mesh missing any of the
//! last four is traced through a repaired copy; only geometry that is not an
//! indexed triangle list is skipped (and marked so we don't re-check it every
//! frame) rather than crashing.
//!
//! ## What gets mirrored, and why the filter is not optional
//!
//! Bevy's ray-tracing scene has no notion of visibility or render layers:
//! `prepare_raytracing_scene_bindings` puts *every* entity carrying
//! `RaytracingMesh3d` into the TLAS at full ray mask. The editor, meanwhile,
//! keeps a lot of geometry in the same `World` that the viewport never shows
//! (offscreen thumbnail/preview rigs and gizmo meshes, separated only by
//! `RenderLayers`), so mirroring indiscriminately turns all of it into invisible
//! shadow casters standing in the middle of the level. See
//! [`in_raytraced_scene`].

use bevy::light::AtmosphereEnvironmentMapLight;
use bevy::prelude::*;
use bevy::camera::visibility::{InheritedVisibility, RenderLayers, VisibilitySystems};
use bevy::camera::CameraMainTextureUsages;
use bevy::core_pipeline::prepass::DeferredPrepass;
use bevy::ecs::system::SystemParam;
use bevy::light::{
    EnvironmentMapLight, GeneratedEnvironmentMapLight, PointLight, SpotLight, VolumetricFog, VolumetricLight,
};
use bevy::mesh::{Indices, MeshRaytracingFlags, MeshVertexAttributeId, PrimitiveTopology};
use bevy::platform::collections::{HashMap, HashSet};
use bevy::pbr::{
    prepare_lights, DefaultOpaqueRendererMethod, ExtractedDirectionalLight, ExtractedPointLight,
};
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::{Render, RenderApp, RenderSystems};
use bevy::render::render_resource::TextureUsages;
use bevy::render::view::Msaa;
use bevy::solari::realtime::SolariLighting;
use bevy::solari::scene::{RaytracingAtRest, RaytracingMesh3d};
use bevy::solari::SolariPlugins;
use bevy::tasks::{block_on, poll_once, AsyncComputeTaskPool, Task};
use renzora_scene_api::EffectRouting;
use renzora_render_api::{
    GpuRaytracing, SolariShadedTransparent, TracedGeometry, TracedGeometryWanted, TracedStandIn,
    TracedStandInsWanted,
};
use renzora_solari_api::{SolariGi, SolariQuality};

mod diagnostics;
mod dlss;
mod glass_ready;
mod movers;


#[derive(Default)]
pub struct SolariPlugin;

impl Plugin for SolariPlugin {
    fn build(&self, app: &mut App) {
        // Always register the type so `SolariGi` round-trips through scene
        // save/load even on a machine where ray tracing is unavailable (a scene
        // authored on an RT box must still load on a non-RT box).
        app.register_type::<SolariGi>();

        let rt = app
            .world()
            .get_resource::<GpuRaytracing>()
            .map(|r| r.enabled)
            .unwrap_or(false);
        if !rt {
            warn!(
                "[runtime] SolariPlugin loaded but GPU ray tracing is unavailable, so \
                 Solari is inert. (Needs an RT-capable GPU on the Vulkan/DX12/Metal \
                 backend; see renzora_render_api::GpuRaytracing.)"
            );
            // Still report DLSS: Super Resolution, the anti-aliasing method,
            // needs no ray tracing, so it can run where Solari cannot.
            dlss::register_support(app, false);
            return;
        }

        info!("[runtime] SolariPlugin (GI: Bevy Solari hardware ray tracing)");
        // `bevy_solari`'s plugin globally flips `DefaultOpaqueRendererMethod` to
        // deferred in its `build()`. In Renzora that crashes EVERY camera lacking
        // a deferred prepass (previews, thumbnails, multi-viewport) the instant
        // the plugin loads: `queue_prepass_material_meshes` unwraps the missing
        // deferred phase. Put back whatever was there before it;
        // `manage_solari_render_mode` switches to deferred only while Solari is
        // actually active, and then gives every 3d camera the deferred prepass so
        // the phase exists.
        //
        // Put back, not reset to forward: the runtime sets the project's
        // rendering mode in its own `build()`, which runs before this one. A
        // hard reset threw a Deferred project's choice away, and a game then
        // drew forward materials through deferred cameras with Solari off, so
        // its geometry rendered black under a lit sky. The editor hid it by
        // re-syncing the mode from the project when it opens; a game never
        // does. Forward is the fallback only when nothing had set a method.
        let before = app
            .world()
            .get_resource::<DefaultOpaqueRendererMethod>()
            .cloned()
            .unwrap_or_else(DefaultOpaqueRendererMethod::forward);
        app.add_plugins(SolariPlugins);
        app.insert_resource(before);
        app.init_resource::<SolariActive>();
        app.init_resource::<RaytracingProxies>();
        app.init_resource::<TracedTwins>();
        app.init_resource::<LightProxies>();
        app.init_resource::<diagnostics::CoverageTally>();
        dlss::register(app);
        diagnostics::register(app);
        glass_ready::register(app);
        // Observers apply the per-camera setup the INSTANT the component is
        // inserted (by our sync, a scene load, or the play-mode scene clone),
        // with no Update-system frame lag. That lag was the cause of the Play /
        // project-load crashes: a camera rendered one frame in deferred mode
        // without a deferred prepass (or without the STORAGE_BINDING texture)
        // before a lagging system could fix it, and Bevy crashes hard on that.
        app.add_observer(on_solari_lighting_inserted);
        app.add_observer(on_solari_lighting_removed);
        app.add_observer(on_camera3d_inserted);
        // With no `SolariGi` and no `SolariLighting` anywhere, and nothing left
        // switched on from last time, these find nothing to add or take away.
        app.add_systems(
            Update,
            (
                sync_solari_cameras.run_if(
                    any_with_component::<SolariGi>.or_else(any_with_component::<SolariLighting>),
                ),
                manage_solari_render_mode.run_if(
                    any_with_component::<SolariLighting>
                        .or_else(|state: Res<SolariActive>| state.0),
                ),
                sync_shadow_map_suppression.run_if(
                    any_with_component::<SolariLighting>
                        .or_else(|suppress: Res<SuppressShadowMaps>| suppress.0),
                ),
                // Also run on the frame the last camera goes, so the remembered
                // sun is cleared and a camera that comes back resets its history.
                reset_history_on_sun_change.run_if(
                    any_with_component::<SolariLighting>
                        .or_eager(any_component_removed::<SolariLighting>),
                ),
                // A probe needs restoring only once it is edited or a camera
                // stops being traced; either is newer than this system's last run.
                restore_filtered_sky_probe.run_if(
                    any_match_filter::<Changed<AtmosphereEnvironmentMapLight>>
                        .or_eager(any_component_removed::<SolariLighting>)
                        .or_eager(any_component_removed::<bevy::solari::pathtracer::Pathtracer>),
                ),
            ),
        );
        app.init_resource::<SuppressShadowMaps>();
        app.add_plugins(ExtractResourcePlugin::<SuppressShadowMaps>::default());
        // Applied in the render world, to the *extracted* lights, so the main
        // world's light components are never written. See `SuppressShadowMaps`.
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app.add_systems(
                Render,
                suppress_shadow_maps
                    .in_set(RenderSystems::CreateViews)
                    .before(prepare_lights),
            );
        }
        // The mesh systems READ `InheritedVisibility`, which Bevy writes in
        // `PostUpdate`/`VisibilityPropagate`. Run them in `Update` and every
        // value is a frame stale. Worse, an entity spawned this frame has
        // never been propagated at all, so it still holds the `HIDDEN` default.
        // A scene load would then look entirely hidden on its first frame and
        // mirror nothing. Ordering after the propagation removes both problems.
        app.add_systems(
            PostUpdate,
            (
                movers::leave_out_movers,
                invalidate_stale_proxies,
                retrace_changed_geometry,
                mirror_raytracing_meshes,
                sync_traced_twins,
                sync_see_through_markers,
                unmirror_out_of_scene_meshes,
                unmirror_when_idle,
                sync_light_proxies,
                log_solari_coverage,
                warn_unsupported_lights,
                warn_missing_sky_light,
            )
                .chain()
                .after(VisibilitySystems::VisibilityPropagate),
        );
        // Clear a one-shot `reset` request the frame after it's extracted (the
        // editor "Reset Temporal History" button sets it). `First` runs before
        // the inspector touches it, so the value survives to the render extract.
        app.add_systems(First, clear_solari_reset);
        // `Last`: after `AssetEventSystems` has published this frame's mesh
        // events (PostUpdate) and before the render world extracts the meshes.
        app.add_systems(Last, withhold_blas_while_idle);
    }
}

/// While nothing is ray traced, take the BLAS request off every mesh that is
/// new or edited, before the render world first sees it.
///
/// Bevy gives every `Mesh` `raytracing: OPAQUE` by default, and Solari builds
/// a BLAS for every compatible mesh that asks, traced or not. It also frees a
/// replaced or removed BLAS only after two TLAS builds, and it builds a TLAS
/// only while a camera is lit by it. So with Solari installed but switched off
/// (the usual case: `SolariGi` is off by default) every BLAS it ever retired
/// stayed allocated. A scene of 2,500 blockout bodies, each with its own mesh,
/// gave up 2,500 of them on every Simulate: about 7,500 GPU allocations and
/// 150 MB a cycle, until the editor ran out of GPU memory. Building them cost
/// 45 to 60 ms of GPU time on each reload too, for structures nothing read.
///
/// The write is untracked on purpose: a tracked one would mark the mesh
/// modified and upload it a second time next frame. When Solari comes on,
/// [`traceable_mesh`] sets the flag again on each mesh it mirrors (a tracked
/// write, so that mesh is uploaded once more with its BLAS), which is exactly
/// the set that needs one.
///
/// "Something is traced" counts an enabled [`SolariGi`] as well as a lit
/// camera: on the frame a Solari scene loads its meshes arrive before the
/// camera has `SolariLighting`, and clearing them then would only make the
/// mirror upload every one of them again a frame later.
fn withhold_blas_while_idle(
    mut events: MessageReader<AssetEvent<Mesh>>,
    mut meshes: ResMut<Assets<Mesh>>,
    state: Res<SolariActive>,
    gi: Query<&SolariGi>,
    pathtracers: Query<(), With<bevy::solari::pathtracer::Pathtracer>>,
) {
    let traced = state.0 || !pathtracers.is_empty() || gi.iter().any(|gi| gi.enabled);
    if traced {
        // Read past them, so switching off later doesn't revisit stale events.
        events.clear();
        return;
    }
    for event in events.read() {
        let (AssetEvent::Added { id } | AssetEvent::Modified { id }) = event else {
            continue;
        };
        if let Some(mesh) = meshes.get_mut_untracked(*id) {
            mesh.raytracing = bevy::mesh::MeshRaytracingFlags::empty();
        }
    }
}

/// Whether Solari is currently active on any camera. Maintained by
/// [`manage_solari_render_mode`] and read by [`on_camera3d_inserted`] so a
/// camera spawned mid-session is force-converted to the deferred prepass the
/// moment it appears (the global renderer method is deferred while active).
///
/// `restore` is the renderer method that was in force before Solari switched it
/// to deferred, put back when Solari goes idle. It used to put back *forward*
/// unconditionally, which in a project set to Deferred left the whole editor on
/// the wrong method after one off/on of Solari, fighting the engine's own
/// deferred setup on every camera.
#[derive(Resource, Default)]
struct SolariActive(bool, Option<DefaultOpaqueRendererMethod>);

/// Camera setup Solari requires but doesn't auto-`require`: `Msaa::Off` and a
/// `STORAGE_BINDING` main texture. Applied the instant `SolariLighting` is
/// inserted (which covers our sync, scene load, and the play-mode scene clone), so a
/// Solari camera never renders a frame without them (which fails
/// `solari_lighting_bind_group` creation and hard-crashes the renderer).
fn on_solari_lighting_inserted(trigger: On<Insert<SolariLighting>>, mut commands: Commands) {
    commands.entity(trigger.entity).try_insert((
        Msaa::Off,
        CameraMainTextureUsages::default().with(TextureUsages::STORAGE_BINDING),
        // Tells crates that stand aside for Solari (SSAO) that this camera is
        // ray traced, however `SolariLighting` got here.
        renzora_render_api::SolariLit,
    ));
}

/// Undo what Solari did to a camera when it stops lighting it: the
/// [`renzora_render_api::SolariLit`] marker goes, and the sky probe is filtered again.
///
/// Bevy's Solari switches a camera's `AtmosphereEnvironmentMapLight` to
/// unfiltered while it runs (it reads the raw cube) and never switches it back.
/// Left that way, the ordinary renderer took the raw sky cube as both its
/// specular and its diffuse map once Solari was off: every rough wall mirrored
/// a sharp sky and looked wet, and the sky light skipped the irradiance
/// convolution it is meant to have. Re-inserting with `filtered: true` makes
/// Bevy's observer rebuild the filtered maps, the way the camera started.
fn on_solari_lighting_removed(
    trigger: On<Remove<SolariLighting>>,
    probes: Query<&AtmosphereEnvironmentMapLight>,
    mut commands: Commands,
) {
    let Ok(mut ec) = commands.get_entity(trigger.entity) else {
        return;
    };
    ec.try_remove::<(renzora_render_api::SolariLit, renzora_render_api::ReflectsParticles)>();
    if let Ok(probe) = probes.get(trigger.entity) {
        if !probe.filtered {
            ec.try_insert(AtmosphereEnvironmentMapLight {
                filtered: true,
                ..probe.clone()
            });
        }
    }
}

/// Put the sky probe back to filtered on any camera Solari is not lighting.
///
/// [`on_solari_lighting_removed`] does this the moment `SolariLighting` goes,
/// but it can lose a race: Bevy's Solari makes the probe unfiltered with a
/// queued command, and when `SolariLighting` came and went within a frame or
/// two (a scene switch from a Solari scene to one without), the observer read
/// the probe as still filtered, did nothing, and the queued command then landed.
/// The probe stayed unfiltered with Solari off, and every rough surface mirrored
/// the raw sky: the apartment's satin chairs showed sharp blue and beige
/// patches. A per-frame check cannot be outrun that way, and costs a query.
fn restore_filtered_sky_probe(
    // The reference path tracer wants the raw cube too (the quality tests use
    // it); left out, or the two would rebuild the probe every frame.
    probes: Query<
        (Entity, &AtmosphereEnvironmentMapLight),
        (Without<SolariLighting>, Without<bevy::solari::pathtracer::Pathtracer>),
    >,
    mut commands: Commands,
) {
    for (entity, probe) in &probes {
        if !probe.filtered {
            commands.entity(entity).try_insert(AtmosphereEnvironmentMapLight {
                filtered: true,
                ..probe.clone()
            });
        }
    }
}

/// While Solari is active, give any newly-inserted `Camera3d` (play camera,
/// preview/thumbnail cameras, extra viewports) the deferred prepass immediately.
/// The global renderer method is deferred while active, and a camera that
/// renders deferred materials without a deferred phase panics in
/// `queue_prepass_material_meshes`. Doing this in an observer (not an Update
/// system) closes the one-frame gap that crashed on Play / project load.
///
/// A camera that already has a deferred prepass is left alone and NOT marked, so
/// going idle never strips a prepass the engine put there itself.
///
/// The viewport overlay cameras are left out (here and in
/// [`manage_solari_render_mode`]): they see only gizmo lines and the
/// alpha-blended gizmo handles, never a deferred material, so the panic cannot
/// happen there, and a deferred prepass would add a full-screen lighting pass
/// to every overlay redraw.
fn on_camera3d_inserted(
    trigger: On<Insert<Camera3d>>,
    state: Res<SolariActive>,
    has_deferred: Query<Has<DeferredPrepass>>,
    overlays: Query<(), With<renzora_scene_api::ViewportOverlayCamera>>,
    mut commands: Commands,
) {
    if state.0
        && !has_deferred.get(trigger.entity).unwrap_or(false)
        && !overlays.contains(trigger.entity)
    {
        commands
            .entity(trigger.entity)
            .try_insert((DeferredPrepass, Msaa::Off, SolariForcedDeferred));
    }
}

/// Marker on entities whose mesh can't be ray-traced (not an indexed
/// `TriangleList`, or no positions). Keeps [`mirror_raytracing_meshes`]
/// from re-inspecting the same mesh every frame. Cleared when Solari goes idle
/// so the mesh is re-evaluated if Solari is re-enabled later.
#[derive(Component)]
struct SolariMeshSkip;

/// Route [`SolariGi`] from the World-Environment source onto each camera: while
/// enabled, give the camera Bevy's `SolariLighting` (its `#[require]`s pull in
/// HDR + the deferred/depth/motion prepasses) and force `Msaa::Off`, which
/// Solari mandates. Presence-checked so we don't churn the component every frame.
///
/// The quality preset is written in place on a camera that already has
/// `SolariLighting`, and only when it differs, so picking a preset neither
/// re-runs the insert observer nor marks the component changed every frame.
fn sync_solari_cameras(
    mut commands: Commands,
    sources: Query<&SolariGi>,
    mut cameras: Query<&mut SolariLighting>,
    reflecting: Query<(), With<renzora_render_api::ReflectsParticles>>,
    routing: Res<EffectRouting>,
) {
    for (target, source_list) in routing.iter() {
        let target = *target;
        // First source entity that carries SolariGi wins.
        let gi = source_list.iter().find_map(|&s| sources.get(s).ok());
        let enabled = gi.is_some_and(|gi| gi.enabled);
        let quality = gi.map(|gi| gi.quality).unwrap_or_default();
        let restir = gi.map(SolariGi::restir_enabled).unwrap_or(quality != SolariQuality::Low);
        // The built-in denoiser's switch; it still stands aside on its own
        // wherever DLSS is attached (see `dlss.rs`).
        let denoise = gi.is_none_or(|gi| gi.denoiser_choice().wants_built_in());
        let see_through = gi.is_none_or(|gi| gi.glass_reflections);
        // Honoured only under the built-in denoiser; Bevy's Solari traces at
        // full size wherever it does not run (see `SolariLighting::lighting_scale`).
        let lighting_scale = gi.map_or(1.0, |gi| gi.resolution.scale());
        let present = cameras.get(target).is_ok();

        // A marker and not part of `SolariLighting`, which is Bevy's.
        // `on_solari_lighting_removed` takes it away with the lighting.
        let particles = gi.is_none_or(|gi| gi.particle_reflections);
        if enabled && particles != reflecting.contains(target) {
            if let Ok(mut ec) = commands.get_entity(target) {
                if particles {
                    ec.try_insert(renzora_render_api::ReflectsParticles);
                } else {
                    ec.try_remove::<renzora_render_api::ReflectsParticles>();
                }
            }
        }

        if enabled && !present {
            if let Ok(mut ec) = commands.get_entity(target) {
                // `on_solari_lighting_inserted` adds Msaa::Off + the
                // STORAGE_BINDING main-texture usage the moment this lands.
                ec.try_insert(SolariLighting {
                    denoise,
                    restir,
                    see_through,
                    lighting_scale,
                    ..solari_lighting_for(quality)
                });
            }
        } else if enabled {
            if let Ok(mut lighting) = cameras.get_mut(target) {
                let wanted = SolariLighting {
                    denoise,
                    restir,
                    see_through,
                    lighting_scale,
                    ..solari_lighting_for(quality)
                };
                if !same_preset(&lighting, &wanted) {
                    // `wanted.reset` is true, so the old preset's temporal
                    // history is dropped rather than blended into the new one.
                    *lighting = wanted;
                }
            }
        } else if !enabled && present {
            if let Ok(mut ec) = commands.get_entity(target) {
                ec.try_remove::<SolariLighting>();
                // Only restore the main-texture usage here. MSAA + the forced
                // deferred prepass are restored together by
                // `manage_solari_render_mode` once no camera is active, so they
                // flip back in the SAME frame; otherwise restoring MSAA while a
                // camera still has DeferredPrepass triggers Bevy's
                // "MSAA incompatible with deferred rendering" warning.
                ec.try_insert(CameraMainTextureUsages::default());
            }
        }
    }
}

/// Bevy's `SolariLighting` for a [`SolariQuality`] preset.
///
/// ReSTIR is on for everything above `Low`, and that is the setting that
/// matters: Bevy 0.19 always ran it, while 0.20 made it optional and off by
/// default, expecting DLSS Ray Reconstruction to denoise instead. This build has
/// no DLSS, so Bevy's default left the raw, grainy samples on screen. `High` is
/// Bevy's own defaults with ReSTIR on, which is what the plugin rendered before
/// presets existed.
fn solari_lighting_for(quality: SolariQuality) -> SolariLighting {
    let base = SolariLighting::default();
    match quality {
        SolariQuality::Low => SolariLighting {
            restir: false,
            primary_local_light_samples: 2,
            secondary_local_light_samples: 1,
            max_bounces: 1,
            world_cache_local_light_sample_count: 8,
            world_cache_max_cell_updates_per_frame: 10_000,
            ..base
        },
        SolariQuality::Medium => SolariLighting {
            restir: true,
            primary_local_light_samples: 4,
            secondary_local_light_samples: 2,
            max_bounces: 2,
            world_cache_local_light_sample_count: 16,
            world_cache_max_cell_updates_per_frame: 20_000,
            ..base
        },
        SolariQuality::High => SolariLighting {
            restir: true,
            ..base
        },
        SolariQuality::Ultra => SolariLighting {
            restir: true,
            primary_local_light_samples: 16,
            secondary_local_light_samples: 8,
            max_bounces: 4,
            world_cache_max_temporal_samples: 64.0,
            world_cache_local_light_sample_count: 64,
            world_cache_max_cell_updates_per_frame: 80_000,
            ..base
        },
    }
}

/// Whether `current` already carries every field a preset sets, plus the
/// denoiser toggle. `reset` is left out: it is a one-shot request, not part of
/// the preset.
fn same_preset(current: &SolariLighting, wanted: &SolariLighting) -> bool {
    current.restir == wanted.restir
        && current.denoise == wanted.denoise
        && current.see_through == wanted.see_through
        && current.lighting_scale == wanted.lighting_scale
        && current.primary_local_light_samples == wanted.primary_local_light_samples
        && current.secondary_local_light_samples == wanted.secondary_local_light_samples
        && current.max_bounces == wanted.max_bounces
        && current.world_cache_max_temporal_samples == wanted.world_cache_max_temporal_samples
        && current.world_cache_local_light_sample_count
            == wanted.world_cache_local_light_sample_count
        && current.world_cache_max_cell_updates_per_frame
            == wanted.world_cache_max_cell_updates_per_frame
}

/// 3D cameras Solari may give a deferred prepass: not ones with one already,
/// and not the viewport overlay cameras (see [`on_camera3d_inserted`]).
type UnforcedCameras = (
    With<Camera3d>,
    Without<DeferredPrepass>,
    Without<renzora_scene_api::ViewportOverlayCamera>,
);

/// Marker on cameras we forced into the deferred prepass while Solari is active,
/// so they can be reverted when it goes idle.
#[derive(Component)]
struct SolariForcedDeferred;

/// Solari needs **deferred** materials (it reads the G-buffer), and Bevy's
/// renderer method is **global**, so while Solari is active EVERY 3d camera must
/// carry a deferred prepass, or it panics in `queue_prepass_material_meshes`
/// (a deferred material with no deferred phase). This flips
/// `DefaultOpaqueRendererMethod` to deferred and forces the deferred prepass (+
/// `Msaa::Off`) onto every `Camera3d` that lacks one while any camera runs
/// Solari, then restores the previous method, and undoes only the cameras it
/// changed, when none do.
///
/// Consequence: the whole viewport (and any preview/thumbnail cameras) render
/// deferred while Solari is on. That is inherent to how Bevy Solari works (it
/// sets the global deferred method itself); we only scope it to "while active"
/// and make it consistent across cameras so nothing crashes.
fn manage_solari_render_mode(
    mut commands: Commands,
    mut method: ResMut<DefaultOpaqueRendererMethod>,
    mut state: ResMut<SolariActive>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    active: Query<(), With<SolariLighting>>,
    // Cameras with no deferred prepass yet. One that already has one, such as
    // the editor camera in a Deferred project, is the engine's and must not be
    // marked, or going idle would strip its prepass.
    unforced_cameras: Query<Entity, UnforcedCameras>,
    forced_cameras: Query<Entity, With<SolariForcedDeferred>>,
) {
    if !active.is_empty() {
        if !state.0 {
            state.1 = Some(method.clone());
            *method = DefaultOpaqueRendererMethod::deferred();
            state.0 = true;
            force_material_respecialization(&mut materials);
            // Ask the material crate for stand-ins for materials Solari can't
            // read; `sync_traced_twins` traces those meshes with them.
            commands.insert_resource(TracedStandInsWanted);
            // And virtual geometry for the full detail behind its coarse
            // meshes (see `traced_source`).
            commands.insert_resource(TracedGeometryWanted);
        }
        // Sweep every EXISTING 3d camera on activation (the observer handles ones
        // spawned later) so none renders deferred materials without a deferred
        // phase. Only DeferredPrepass (the deferred phase keys on it) + Msaa::Off
        // and DON'T touch DepthPrepass, which Renzora manages for SSAO/SSR.
        for cam in &unforced_cameras {
            commands
                .entity(cam)
                .try_insert((DeferredPrepass, Msaa::Off, SolariForcedDeferred));
        }
    } else if state.0 {
        *method = state.1.take().unwrap_or_else(DefaultOpaqueRendererMethod::forward);
        state.0 = false;
        force_material_respecialization(&mut materials);
        commands.remove_resource::<TracedStandInsWanted>();
        commands.remove_resource::<TracedGeometryWanted>();
        for cam in &forced_cameras {
            // try_* variants: a camera may despawn between query and apply.
            commands
                .entity(cam)
                .try_remove::<(DeferredPrepass, SolariForcedDeferred)>();
            commands.entity(cam).try_insert(Msaa::default());
        }
    }
}

/// Mark every `StandardMaterial` modified so Bevy re-runs `prepare_materials` and
/// re-resolves each material's render method against the CURRENT
/// [`DefaultOpaqueRendererMethod`].
///
/// Bevy caches the forward/deferred choice when a material is first prepared and
/// does NOT revisit it when the global default changes. So flipping the method
/// leaves already-loaded materials specialized the old way: forward-specialized
/// materials never write Solari's G-buffer (the "no materials until you toggle
/// SSR" bug on load), and deferred-specialized materials stay broken after Solari
/// is turned off. Re-touching them is exactly what toggling SSR did by hand.
fn force_material_respecialization(materials: &mut Assets<StandardMaterial>) {
    let n = materials.iter_mut().count();
    debug!("[solari] re-specialized {n} StandardMaterials for the new render method");
}

/// Whether an entity's geometry belongs in the ray-traced scene at all.
///
/// Bevy's ray-tracing scene is *global and unfiltered*: `extract_raytracing_scene`
/// and `prepare_raytracing_scene_bindings` query on `RaytracingMesh3d` alone,
/// build every instance with ray mask `0xFF`, and never look at `Visibility`,
/// `ViewVisibility` or `RenderLayers`. Whatever we mirror occludes and bounces
/// light, whether or not any camera draws it.
///
/// That collides head-on with how the editor stages offscreen work. Layer 0 is
/// the scene; layer 1 and up are overlays and rigs living in the *same* `World`
/// at, or right next to, the world origin:
///
/// * `renzora_asset_browser`'s model thumbnails spawn whole GLBs into capture
///   cells, and cell 0 is exactly `(0, 0, 0)`;
/// * `renzora_hub`'s material viewer and `renzora_animation_editor`'s studio
///   preview park a subject plus a backdrop plane around the origin;
/// * `renzora_gizmo` draws its handle meshes on layers 1 and up.
///
/// Mirrored unfiltered, those become solid invisible geometry sitting inside the
/// level: a fixed dark blotch that the scene slides under as you drag it, which
/// reads exactly like baked-in shadowing. Hence both gates:
///
/// * **`InheritedVisibility`**: hierarchy-propagated `Visibility`, deliberately
///   *not* `ViewVisibility`. Off-screen geometry must stay in the BVH; shadowing
///   and bounce from outside the frustum is the entire point of ray tracing, so
///   frustum culling must never remove an instance. Only an explicit
///   `Visibility::Hidden` (the hierarchy eye toggle, the drag-and-drop model
///   ghost) may.
/// * **layer 0**: the scene layer, which drops every preview rig and gizmo mesh.
fn in_raytraced_scene(visibility: &InheritedVisibility, layers: Option<&RenderLayers>) -> bool {
    visibility.get() && layers.is_none_or(|l| l.intersects(&RenderLayers::default()))
}

/// Whether a material may go into the ray-traced scene. Every alpha mode may.
///
/// Blended materials were once held back, because Solari traced every instance
/// as solid: glass cast hard black shadows. Renzora's copy of `bevy_solari` now
/// gives a blended material's instances their own ray mask, which shadow and
/// bounce rays ignore, and lights them in a pass of their own (see
/// [`is_see_through`]). An emissive one stays solid whatever its alpha mode,
/// since it is a light: neon tubes and lamp glass must stay where rays reach.
///
/// `Mask` and `AlphaToCoverage` are traced as solid: a cutout leaf traced as a
/// full quad over-shadows, but dropping it removes tree shadows altogether,
/// which reads worse. Doing it properly needs alpha-tested any-hit shaders.
fn material_is_raytraceable(_material: &StandardMaterial) -> bool {
    true
}

/// Whether Solari shades a material as see-through: a blended alpha mode and
/// no emission. The same test `bevy_solari`'s binder makes when it gives an
/// instance the see-through ray mask (`material_blend` in its `assets.rs`).
fn is_see_through(material: &StandardMaterial) -> bool {
    !is_emissive(material)
        && matches!(
            material.alpha_mode,
            AlphaMode::Blend | AlphaMode::Premultiplied | AlphaMode::Add | AlphaMode::Multiply
        )
}

/// Keep [`SolariShadedTransparent`] on exactly the meshes Solari lights as
/// see-through while it is active, so the raster passes leave them to it.
///
/// A mesh qualifies when its traced copy is in the scene with a see-through
/// material: its own `RaytracingMesh3d`, or a traced twin carrying its
/// [`TracedStandIn`]. Only once traced, so a mesh still waiting on its BLAS or
/// textures stays drawn the old way rather than vanishing; and only once the
/// pass itself can run ([`glass_ready`]), for the same reason.
fn sync_see_through_markers(
    mut commands: Commands,
    ready: Res<glass_ready::GlassReady>,
    active: Query<&SolariLighting>,
    materials: Res<Assets<StandardMaterial>>,
    twins: Res<TracedTwins>,
    meshes: Query<
        (
            Entity,
            Has<RaytracingMesh3d>,
            Option<&MeshMaterial3d<StandardMaterial>>,
            Option<&TracedStandIn>,
            Has<SolariShadedTransparent>,
        ),
        With<Mesh3d>,
    >,
) {
    // With glass reflections off the see-through pass does not run, so the
    // forward pass must draw these surfaces again: unmarked, they are.
    let solari = ready.get() && active.iter().any(|lighting| lighting.see_through);
    for (entity, mirrored, own, stand_in, marked) in &meshes {
        let traced_material = match (own, stand_in) {
            (Some(own), _) if mirrored => Some(&own.0),
            (None, Some(stand_in)) if twins.0.contains_key(&entity) => Some(&stand_in.0),
            _ => None,
        };
        let wanted = solari
            && traced_material
                .and_then(|m| materials.get(m))
                .is_some_and(is_see_through);
        if wanted && !marked {
            commands.entity(entity).try_insert(SolariShadedTransparent::default());
        } else if !wanted && marked {
            commands.entity(entity).try_remove::<SolariShadedTransparent>();
        }
    }
}

/// Matches the test `bevy_solari`'s binder uses to decide whether a mesh becomes
/// an emissive area light.
fn is_emissive(material: &StandardMaterial) -> bool {
    let emissive = material.emissive;
    emissive.red != 0.0 || emissive.green != 0.0 || emissive.blue != 0.0
}

/// Both eligibility gates in one verdict, or `None` while the material asset is
/// still loading and the question can't be answered yet.
///
/// The three callers want different things from that `None`, which is why it
/// isn't collapsed to a bool here: the mirror retries next frame, the un-mirror
/// leaves an existing instance in place (asset churn shouldn't make the BVH
/// flicker), and the diagnostic doesn't count it either way.
fn is_raytraceable_instance(
    materials: &Assets<StandardMaterial>,
    material: &MeshMaterial3d<StandardMaterial>,
    visibility: &InheritedVisibility,
    layers: Option<&RenderLayers>,
) -> Option<bool> {
    if !in_raytraced_scene(visibility, layers) {
        return Some(false);
    }
    Some(material_is_raytraceable(materials.get(&material.0)?))
}

/// The query data [`is_raytraceable_instance`] needs. Aliased because all three
/// systems below fetch exactly this, and spelled out inline it trips clippy's
/// `type_complexity` (which CI runs as `-D warnings`).
type SceneSet = (
    &'static MeshMaterial3d<StandardMaterial>,
    &'static InheritedVisibility,
    Option<&'static RenderLayers>,
);

/// Meshes eligible to be mirrored but not mirrored yet: not already in the BVH,
/// not known-bad geometry, and not left out by a setting.
type Unmirrored = (Without<RaytracingMesh3d>, Without<SolariMeshSkip>, Without<movers::LeftOut>);

/// The complement of [`Unmirrored`]: meshes we have already made a decision
/// about, either way.
type Decided = Or<(With<RaytracingMesh3d>, With<SolariMeshSkip>)>;


/// [`SceneSet`] minus the material, for lights: same visibility and layer
/// reasoning, but a light has no material to check.
type SceneSetLight = (
    &'static InheritedVisibility,
    Option<&'static RenderLayers>,
);

/// While Solari is active on any camera, mirror conforming meshes into the
/// ray-tracing scene. `RaytracingMesh3d` coexists with the rasterized `Mesh3d`;
/// Solari builds a BLAS from it. Meshes that don't meet Solari's requirements
/// are marked [`SolariMeshSkip`] and left out (rather than crashing the BLAS
/// builder). Not-yet-loaded meshes are retried next frame.
///
/// [`in_raytraced_scene`] and [`material_is_raytraceable`] gate what is eligible
/// at all. Those two are checked fresh every frame rather than cached behind
/// [`SolariMeshSkip`], because both are things the user changes while the editor
/// is running: unhiding an entity or switching a material off `Blend` has to put
/// the mesh back into the BVH. [`unmirror_out_of_scene_meshes`] handles the
/// other direction.
fn mirror_raytracing_meshes(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut proxies: ResMut<RaytracingProxies>,
    materials: Res<Assets<StandardMaterial>>,
    active: Query<(), With<SolariLighting>>,
    candidates: Query<(Entity, &Mesh3d, Option<&TracedGeometry>, SceneSet, movers::Moves), Unmirrored>,
) {
    if active.is_empty() {
        return;
    }
    let budget = PrepareBudget::start();
    for (entity, mesh3d, geometry, (material, visibility, layers), moves) in &candidates {
        // Anything but a definite yes is left alone WITHOUT `SolariMeshSkip`:
        // ineligible is re-checked every frame, and a still-loading material is
        // simply retried, same as a not-yet-loaded mesh below.
        if is_raytraceable_instance(&materials, material, visibility, layers) != Some(true) {
            continue;
        }
        // Loaded: `is_raytraceable_instance` answered from it.
        let Some(kind) = materials.get(&material.0).map(blas_kind) else {
            continue;
        };
        let Some(source) = traced_source(mesh3d, geometry) else {
            continue;
        };
        match traceable_mesh(source, kind, &mut meshes, &mut proxies, &budget) {
            // try_insert: the entity may despawn between this query and command
            // apply (scene reloads / asset streaming churn entities constantly
            // in the editor); a plain insert would panic on the dead entity.
            Traceable::Ready(traced) => {
                // In the same insert or before: Solari reads it with the mesh.
                if movers::moves(moves) {
                    commands.entity(entity).try_insert((RaytracingAtRest, RaytracingMesh3d(traced)));
                } else {
                    commands.entity(entity).try_insert(RaytracingMesh3d(traced));
                }
            }
            Traceable::Loading => {}
            Traceable::Never => {
                commands.entity(entity).try_insert(SolariMeshSkip);
            }
        }
    }
}

/// The geometry to trace for a mesh: its `Mesh3d`, unless that is a coarse
/// stand-in for full detail drawn another way ([`TracedGeometry`]), when it is
/// the full detail, or `None` until that exists.
///
/// Tracing the stand-in meanwhile would be worse than leaving the mesh out for
/// a frame or two: its surface sits a little off the drawn one, and every ray
/// leaving the drawn surface from underneath it hits it straight away, which
/// shows as black polygon-shaped patches all over the model.
fn traced_source<'a>(mesh3d: &'a Mesh3d, geometry: Option<&'a TracedGeometry>) -> Option<&'a Handle<Mesh>> {
    match geometry {
        Some(TracedGeometry(full)) => full.as_ref(),
        None => Some(&mesh3d.0),
    }
}

/// Trace a mesh again when what it should be traced as changes: its `Mesh3d`
/// swapped, or its full detail arriving or going ([`TracedGeometry`]).
///
/// [`mirror_raytracing_meshes`] decides once per mesh, so without this a mesh
/// mirrored before virtual geometry marked it as a stand-in went on tracing
/// the stand-in, and one whose `Mesh3d` was replaced traced the old geometry.
fn retrace_changed_geometry(
    mut commands: Commands,
    changed: Query<Entity, (Or<(Changed<Mesh3d>, Changed<TracedGeometry>)>, Decided)>,
    mut removed: RemovedComponents<TracedGeometry>,
    decided: Query<(), Decided>,
) {
    let removed = removed.read().filter(|&e| decided.contains(e));
    for entity in changed.iter().chain(removed) {
        commands
            .entity(entity)
            .try_remove::<(RaytracingMesh3d, SolariMeshSkip)>();
    }
}

/// Marks a traced-only twin: an entity carrying another mesh's geometry and a
/// [`TracedStandIn`] material, real to the ray tracer and invisible to the
/// rasterizer. Owned entirely by [`sync_traced_twins`].
#[derive(Component)]
struct SolariTracedTwin;

/// One twin, and what it was built from, so a change to either respawns it.
struct Twin {
    entity: Entity,
    /// What it traces: the source's geometry, or a copy of it.
    mesh: AssetId<Mesh>,
    material: AssetId<StandardMaterial>,
    /// The source's geometry and the BLAS its material wanted, for
    /// [`sync_traced_twins`]'s check that nothing has changed.
    source: AssetId<Mesh>,
    kind: MeshRaytracingFlags,
    /// The source's `GlobalTransform` when the twin was last placed.
    ///
    /// Compared against instead of the twin's own `GlobalTransform`: the twin
    /// is placed through a `Transform` decomposed from the source's, and
    /// propagation rebuilds its global from that, which comes back slightly
    /// different (exactly so for non-uniform scale under a rotation). Compared
    /// against the twin, every such twin was rewritten every frame, which kept
    /// the viewport's render-on-change from ever idling with Solari on.
    placed_from: GlobalTransform,
}

/// Source mesh entity to its twin.
#[derive(Resource, Default)]
struct TracedTwins(HashMap<Entity, Twin>);

/// The asset stores geometry preparation writes through, grouped so
/// [`sync_traced_twins`] stays under clippy's argument limit.
#[derive(SystemParam)]
struct TraceGeometry<'w> {
    meshes: ResMut<'w, Assets<Mesh>>,
    proxies: ResMut<'w, RaytracingProxies>,
}

/// What [`sync_traced_twins`] reads off a source mesh.
type TwinSource = (
    Entity,
    &'static Mesh3d,
    Option<&'static TracedGeometry>,
    &'static TracedStandIn,
    &'static GlobalTransform,
    &'static InheritedVisibility,
    Option<&'static RenderLayers>,
    movers::Moves,
);

/// Put meshes drawn with a material Solari can't read into the ray-traced scene,
/// using the [`TracedStandIn`] the material crate keeps for them.
///
/// The obvious move, adding `RaytracingMesh3d` and the stand-in as
/// `MeshMaterial3d<StandardMaterial>` to the mesh itself, would also make the
/// rasterizer draw it a second time with the stand-in. So the mesh gets a
/// separate root entity carrying `RaytracingMesh3d` and the stand-in but no
/// `Mesh3d`, the same trick the light proxies use: Solari's extraction never
/// looks for `Mesh3d`, and the rasterizer never looks at anything else.
///
/// Solari reads an instance's material once, when `RaytracingMesh3d` is added,
/// so a twin is respawned rather than edited when its mesh or stand-in handle
/// changes. Edits to the stand-in asset itself flow through on their own.
///
/// This is how node-graph materials (`renzora_shader`'s `GraphMaterial`) cast
/// shadows, bounce light and appear in reflections. Reflections and bounces see
/// the graph's `StandardMaterial` approximation, not the graph: a ray hit has no
/// way to run a generated shader. What the camera sees directly is the graph's
/// own output, since that reaches Solari through the G-buffer.
fn sync_traced_twins(
    mut commands: Commands,
    mut twins: ResMut<TracedTwins>,
    mut trace: TraceGeometry,
    materials: Res<Assets<StandardMaterial>>,
    active: Query<(), With<SolariLighting>>,
    sources: Query<TwinSource, (Without<MeshMaterial3d<StandardMaterial>>, Without<movers::LeftOut>)>,
) {
    if active.is_empty() {
        for (_, twin) in twins.0.drain() {
            commands.entity(twin.entity).try_despawn();
        }
        return;
    }

    let budget = PrepareBudget::start();
    let mut live: HashSet<Entity> = HashSet::new();
    for (source, mesh3d, geometry, stand_in, transform, visibility, layers, moves) in &sources {
        if !in_raytraced_scene(visibility, layers) {
            continue;
        }
        let existing = twins.0.get(&source);
        // Undecided while an asset loads: keep a twin that is already there
        // rather than let the BVH flicker, the same call
        // `unmirror_out_of_scene_meshes` makes.
        let Some(material) = materials.get(&stand_in.0) else {
            if existing.is_some() {
                live.insert(source);
            }
            continue;
        };
        if !material_is_raytraceable(material) {
            continue;
        }
        let source_mesh = traced_source(mesh3d, geometry);
        let kind = blas_kind(material);

        // Nothing changed since its twin was made: follow it and move on.
        // Asking `traceable_mesh` again for every source every frame cost
        // 13 ms a frame with Bistro in the scene, for an answer that had not
        // changed. Still checked here: the geometry (a stale copy is dropped
        // from `copies`, so a twin tracing one is rebuilt) and the BLAS kind,
        // which an edit to the stand-in's alpha mode changes.
        if let (Some(twin), Some(src)) = (existing, source_mesh) {
            let traces_current = twin.mesh == src.id()
                || trace.proxies.copies.get(&src.id()).is_some_and(|copy| copy.as_ref().is_some_and(|h| h.id() == twin.mesh));
            if twin.source == src.id() && twin.material == stand_in.0.id() && twin.kind == kind && traces_current {
                live.insert(source);
                if twin.placed_from != *transform {
                    commands.entity(twin.entity).try_insert((Transform::from(*transform), *transform));
                    if let Some(twin) = twins.0.get_mut(&source) {
                        twin.placed_from = *transform;
                    }
                }
                continue;
            }
        }

        let traced = match source_mesh.map(|m| traceable_mesh(m, kind, &mut trace.meshes, &mut trace.proxies, &budget)) {
            Some(Traceable::Ready(handle)) => handle,
            // Waiting on full detail is like waiting on an asset, and so is
            // waiting for a frame with budget left.
            None | Some(Traceable::Loading) => {
                if existing.is_some() {
                    live.insert(source);
                }
                continue;
            }
            Some(Traceable::Never) => continue,
        };
        live.insert(source);

        if let Some(twin) =
            existing.filter(|t| t.mesh == traced.id() && t.material == stand_in.0.id())
        {
            // Written only on a change: a moved `GlobalTransform` is what makes
            // Solari re-upload the instance's transform.
            if twin.placed_from != *transform {
                commands
                    .entity(twin.entity)
                    .try_insert((Transform::from(*transform), *transform));
                if let Some(twin) = twins.0.get_mut(&source) {
                    twin.placed_from = *transform;
                }
            }
            continue;
        }
        if let Some(stale) = twins.0.remove(&source) {
            commands.entity(stale.entity).try_despawn();
        }
        // A root with its `GlobalTransform` written directly: these systems run
        // after transform propagation, and a child would pollute the user's
        // hierarchy. `HideInHierarchy` keeps it out of scene saves and, in a
        // running game, away from `reject_unnamed_entities`: without it that
        // guard despawned every twin two frames after it was made, while
        // `TracedTwins` went on counting them, so buildings with node-graph
        // materials cast no traced shadow and the sun shone through them.
        let twin = commands
            .spawn((
                SolariTracedTwin,
                renzora_scene_api::HideInHierarchy,
                RaytracingMesh3d(traced.clone()),
                MeshMaterial3d(stand_in.0.clone()),
                Transform::from(*transform),
                *transform,
            ))
            .id();
        if movers::moves(moves) {
            commands.entity(twin).insert(RaytracingAtRest);
        }
        twins.0.insert(
            source,
            Twin {
                entity: twin,
                mesh: traced.id(),
                material: stand_in.0.id(),
                // `traced` came from a source, so there is one.
                source: source_mesh.map_or(traced.id(), Handle::id),
                kind,
                placed_from: *transform,
            },
        );
    }

    // Sources that were despawned, hidden, moved off layer 0, blended, or lost
    // their stand-in.
    twins.0.retain(|source, twin| {
        let keep = live.contains(source);
        if !keep {
            commands.entity(twin.entity).try_despawn();
        }
        keep
    });
}

/// How long [`mirror_raytracing_meshes`] and [`sync_traced_twins`] may each
/// spend in a frame changing meshes for the ray tracer.
///
/// Turning Solari on with Bistro Exterior in the scene froze the editor for
/// 5.6 seconds: every mesh in the scene was given tangents, 32-bit indices or a
/// stripped copy in the one frame, and each mesh changed then had to be
/// uploaded again, which cost the next frame 136 ms more. Within a budget the
/// same work spreads over a few seconds of smooth frames, and the scene fills
/// into the ray tracer as it goes.
const PREPARE_BUDGET: std::time::Duration = std::time::Duration::from_millis(3);

/// One frame's share of [`PREPARE_BUDGET`].
struct PrepareBudget {
    until: bevy::platform::time::Instant,
}

impl PrepareBudget {
    fn start() -> Self {
        Self { until: bevy::platform::time::Instant::now() + PREPARE_BUDGET }
    }

    /// Whether this frame's time is used up. Checked before a mesh's work
    /// starts, so each frame does at least one mesh however large.
    fn spent(&self) -> bool {
        bevy::platform::time::Instant::now() >= self.until
    }
}

/// What [`traceable_mesh`] made of a mesh.
enum Traceable {
    /// The geometry to hand Solari: the source itself, or a stripped copy.
    Ready(Handle<Mesh>),
    /// The asset hasn't loaded, or this frame's [`PrepareBudget`] is spent;
    /// ask again next frame.
    Loading,
    /// The geometry can never be traced (see [`SolariMeshSkip`]).
    Never,
}

/// Which BLAS a mesh drawn with `material` needs: Solari builds an opaque one,
/// and a non-opaque one whose hits are alpha tested for masked materials
/// (foliage, fences). A blended material is traced through an opaque BLAS:
/// only the see-through pass's rays reach it, and they shade the blend
/// themselves. The same split Solari's binder makes, so a mesh declares the
/// BLAS its material will look for.
fn blas_kind(material: &StandardMaterial) -> MeshRaytracingFlags {
    match material.alpha_mode {
        AlphaMode::Mask(_) | AlphaMode::AlphaToCoverage => MeshRaytracingFlags::NON_OPAQUE,
        _ => MeshRaytracingFlags::OPAQUE,
    }
}

/// Geometry Solari's BLAS builder will accept for the mesh `handle`, declaring
/// the `kind` of BLAS its material needs ([`blas_kind`]). A mesh shared by
/// opaque and masked materials ends up declaring both.
///
/// Two routes. Prefer repairing the source in place (it costs no extra memory
/// and is all most GLBs need), and fall back to a stripped copy for meshes whose
/// *extra* attributes are the problem, since those can't be dropped from the
/// shared asset without breaking the rasterized draw.
fn traceable_mesh(
    handle: &Handle<Mesh>,
    kind: MeshRaytracingFlags,
    meshes: &mut Assets<Mesh>,
    proxies: &mut RaytracingProxies,
    budget: &PrepareBudget,
) -> Traceable {
    let Some(mesh) = meshes.get(handle) else {
        return Traceable::Loading;
    };
    if !mesh_base_raytraceable(mesh) {
        return Traceable::Never;
    }

    if source_can_conform(mesh) {
        // Decide (immutably) what's missing, so we only take the mutable
        // borrow (and trigger asset re-extraction) when there's work to do.
        let needs_tangents = mesh.attribute(Mesh::ATTRIBUTE_TANGENT).is_none();
        let needs_u32 = matches!(mesh.indices(), Some(Indices::U16(_)));
        let needs_flag = !mesh.raytracing.contains(kind);

        if needs_tangents || needs_u32 {
            return conform_in_background(handle, kind, meshes, proxies, budget);
        }
        if needs_flag {
            // Even a flag alone costs: the change uploads the mesh again.
            if budget.spent() {
                return Traceable::Loading;
            }
            if let Some(mut mesh) = meshes.get_mut(handle) {
                mesh.raytracing |= kind;
            }
        }
        return Traceable::Ready(handle.clone());
    }

    if let Some(task) = proxies.copying.get_mut(&handle.id()) {
        let Some(done) = block_on(poll_once(task)) else {
            return Traceable::Loading;
        };
        proxies.copying.remove(&handle.id());
        let Some(mut proxy) = done else {
            warn!("[solari] mesh excluded from ray tracing: no BLAS-compatible copy could be built");
            proxies.copies.insert(handle.id(), None);
            return Traceable::Never;
        };
        proxy.raytracing = kind;
        let proxy = meshes.add(proxy);
        proxies.copies.insert(handle.id(), Some(proxy.clone()));
        return Traceable::Ready(proxy);
    }

    if let Some(cached) = proxies.copies.get(&handle.id()).cloned() {
        // A cached `None` is a source we already failed to convert; don't
        // retry (and re-warn about) it every frame.
        let Some(proxy) = cached else {
            return Traceable::Never;
        };
        // The copy was made for the first material that used it; a second
        // material may need the other kind of BLAS as well. Checked before the
        // mutable borrow, which would re-extract the mesh every frame.
        if meshes.get(&proxy).is_some_and(|m| !m.raytracing.contains(kind)) {
            if budget.spent() {
                return Traceable::Loading;
            }
            if let Some(mut m) = meshes.get_mut(&proxy) {
                m.raytracing |= kind;
            }
        }
        return Traceable::Ready(proxy);
    }
    if budget.spent() {
        return Traceable::Loading;
    }
    // The copy is built on a worker thread from a copy of the source, and
    // picked up above on a later frame.
    let source = mesh.clone();
    let task = AsyncComputeTaskPool::get().spawn(bevy::log::tracing::Instrument::instrument(
        async move { build_raytracing_proxy(&source) },
        bevy::log::info_span!("task", name = "solari ray tracing proxy"),
    ));
    proxies.copying.insert(handle.id(), task);
    Traceable::Loading
}

/// Give the mesh `handle` the tangents and 32-bit indices the BLAS builder
/// needs, on a worker thread, and swap the result in when it is done.
///
/// On the main thread, a large mesh's tangents took about 300 ms, all in one
/// frame however the frame was budgeted: Bistro's biggest meshes made a frame
/// of 300 to 800 ms each when Solari came on. Here the frame only copies the
/// mesh out (counted against the [`PrepareBudget`]) and later moves the
/// finished one back in.
///
/// Generating the tangents from UVs and normals rather than skipping the mesh:
/// most imported GLBs lack tangents, and without them the ray-traced scene is
/// near empty and renders almost black. Where the UVs are degenerate, tangents
/// come from the normals instead.
fn conform_in_background(
    handle: &Handle<Mesh>,
    kind: MeshRaytracingFlags,
    meshes: &mut Assets<Mesh>,
    proxies: &mut RaytracingProxies,
    budget: &PrepareBudget,
) -> Traceable {
    let id = handle.id();
    if let Some(task) = proxies.conforming.get_mut(&id) {
        let Some(done) = block_on(poll_once(task)) else {
            return Traceable::Loading;
        };
        proxies.conforming.remove(&id);
        let Some(mut conformed) = done else {
            return Traceable::Never;
        };
        let Some(mut mesh) = meshes.get_mut(handle) else {
            return Traceable::Loading;
        };
        conformed.raytracing |= mesh.raytracing | kind;
        *mesh = conformed;
        return Traceable::Ready(handle.clone());
    }
    if budget.spent() {
        return Traceable::Loading;
    }
    let Some(source) = meshes.get(handle).cloned() else {
        return Traceable::Loading;
    };
    let task = AsyncComputeTaskPool::get().spawn(bevy::log::tracing::Instrument::instrument(
        async move { conform(source) },
        bevy::log::info_span!("task", name = "solari mesh conform"),
    ));
    proxies.conforming.insert(id, task);
    Traceable::Loading
}

/// `mesh` with 32-bit indices and tangents, or `None` when no tangents can be
/// made for it at all.
fn conform(mut mesh: Mesh) -> Option<Mesh> {
    promote_indices_to_u32(&mut mesh);
    if mesh.attribute(Mesh::ATTRIBUTE_TANGENT).is_none() && mesh.generate_tangents().is_err() {
        let tangents = tangents_from_normals(&mesh)?;
        mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, tangents);
    }
    Some(mesh)
}

/// Throw away a cached proxy when its source mesh changes, and un-mirror the
/// entities using it so [`mirror_raytracing_meshes`] rebuilds from the new
/// geometry.
///
/// Without this a sculpted or procedurally regenerated mesh would keep tracing
/// against the copy taken the first time it was seen: the raster view would
/// update and the lighting would not. Meshes repaired in place don't need this:
/// they and the BLAS both follow the asset, so only the proxy path is affected.
///
/// `SolariMeshSkip` is cleared too, since a mesh edit can perfectly well turn
/// unusable geometry into usable geometry.
fn invalidate_stale_proxies(
    mut commands: Commands,
    mut events: MessageReader<AssetEvent<Mesh>>,
    mut proxies: ResMut<RaytracingProxies>,
    mirrored: Query<(Entity, &Mesh3d, Option<&TracedGeometry>), Decided>,
) {
    let changed: Vec<(AssetId<Mesh>, bool)> = events
        .read()
        .filter_map(|event| match event {
            AssetEvent::Modified { id } => Some((*id, false)),
            AssetEvent::Removed { id } => Some((*id, true)),
            _ => None,
        })
        .collect();
    let mut stale: Vec<AssetId<Mesh>> = Vec::new();
    for (id, removed) in changed {
        // A mesh gone has no use for work in progress on it. One only
        // modified keeps its work: meshes are modified all the time (this
        // crate's own repairs, streaming), and dropping the job on each
        // would starve it.
        if removed {
            proxies.conforming.remove(&id);
            proxies.copying.remove(&id);
        }
        // Only meshes we actually made a copy of; everything else is either
        // repaired in place or was never traced.
        if proxies.copies.remove(&id).is_some() {
            stale.push(id);
        }
    }
    if stale.is_empty() {
        return;
    }
    for (entity, mesh3d, geometry) in &mirrored {
        if traced_source(mesh3d, geometry).is_some_and(|m| stale.contains(&m.id())) {
            commands
                .entity(entity)
                .try_remove::<(RaytracingMesh3d, SolariMeshSkip)>();
        }
    }
}

/// Drop the ray-tracing mirror from anything that has stopped qualifying for it
/// while Solari is still running: an entity hidden with the hierarchy eye, one
/// moved off layer 0, or a material switched to a blended alpha mode.
///
/// [`mirror_raytracing_meshes`] can't do this itself: it filters on
/// `Without<RaytracingMesh3d>`, so once a mesh is mirrored it never looks at it
/// again. Without this counterpart, hiding an object would leave it casting
/// ray-traced shadows for the rest of the session.
fn unmirror_out_of_scene_meshes(
    mut commands: Commands,
    materials: Res<Assets<StandardMaterial>>,
    active: Query<(), With<SolariLighting>>,
    mirrored: Query<(Entity, SceneSet), (With<RaytracingMesh3d>, Without<SolariLightProxy>)>,
) {
    if active.is_empty() {
        return;
    }
    for (entity, (material, visibility, layers)) in &mirrored {
        // Only a definite no un-mirrors. An unloaded material is transient asset
        // churn, not an authoring change, and dropping the instance for those
        // frames would make the BVH flicker;
        // `prepare_raytracing_scene_bindings` already skips it meanwhile.
        if is_raytraceable_instance(&materials, material, visibility, layers) == Some(false) {
            commands.entity(entity).try_remove::<RaytracingMesh3d>();
        }
    }
}

/// When Solari is no longer active on any camera, drop the ray-tracing mirror so
/// the BLAS resources are freed and meshes are re-evaluated if it's re-enabled.
fn unmirror_when_idle(
    mut commands: Commands,
    mut proxies: ResMut<RaytracingProxies>,
    active: Query<(), With<SolariLighting>>,
    mirrored: Query<Entity, With<RaytracingMesh3d>>,
    skipped: Query<Entity, With<SolariMeshSkip>>,
) {
    if !active.is_empty() {
        return;
    }
    // Dropping the handles frees the duplicated vertex buffers; they are rebuilt
    // if Solari is switched back on. Work still out on a worker thread is
    // dropped too, which cancels it: nothing would collect it.
    if !proxies.copies.is_empty() || !proxies.conforming.is_empty() || !proxies.copying.is_empty() {
        proxies.copies.clear();
        proxies.conforming.clear();
        proxies.copying.clear();
    }
    for e in &mirrored {
        commands.entity(e).try_remove::<RaytracingMesh3d>();
    }
    for e in &skipped {
        commands.entity(e).try_remove::<SolariMeshSkip>();
    }
}

/// Flip `SolariLighting.reset` back off after a reset was requested (the editor
/// "Reset Temporal History" button sets it true). Runs in `First` so the flag is
/// still set when the render world extracts it at the end of the frame it was
/// pressed, then clears the next frame: a single one-shot reset. Only writes
/// when set, to avoid per-frame change-detection churn.
fn clear_solari_reset(mut cameras: Query<&mut SolariLighting>) {
    for mut s in &mut cameras {
        if s.reset {
            s.reset = false;
        }
    }
}

/// One directional light as [`reset_history_on_sun_change`] compares it.
#[derive(Clone, Copy, PartialEq, Debug)]
struct SunState {
    entity: Entity,
    /// The direction the light travels in, normalized.
    direction: Vec3,
    /// Illuminance times colour, so a colour change counts like a dimming.
    lux: Vec3,
}

/// How far a directional light has to move, in radians, before Solari's
/// history is thrown away: about three degrees.
const SUN_RESET_ANGLE: f32 = 0.05;

/// How much a directional light's illuminance has to change, as a fraction of
/// the brighter of the two, before Solari's history is thrown away.
const SUN_RESET_LUX_FRACTION: f32 = 0.2;

/// Whether the lighting moved from `before` to `now` by enough that Solari's
/// cached light no longer describes the scene.
fn sun_changed(before: &[SunState], now: &[SunState]) -> bool {
    if before.len() != now.len() {
        return true;
    }
    before.iter().zip(now).any(|(a, b)| {
        if a.entity != b.entity {
            return true;
        }
        let brighter = a.lux.max_element().max(b.lux.max_element());
        let dimmed = brighter > 0.0 && (a.lux - b.lux).abs().max_element() > brighter * SUN_RESET_LUX_FRACTION;
        dimmed || a.direction.angle_between(b.direction) > SUN_RESET_ANGLE
    })
}

/// Throw away Solari's temporal history when the sun changes a lot.
///
/// Solari keeps lighting it has already computed: a world cache of indirect
/// light per patch of surface, and reservoirs of light samples reused across
/// frames. That is what makes it converge, and it is also why moving the sun
/// below the horizon left the street lit grey by light that was no longer
/// there, until Solari was toggled off and on (which rebuilds the history).
/// The cache does not age stale light out on any useful timescale.
///
/// So a large change to a directional light (a few degrees of rotation, a fifth
/// of its illuminance, or switching on or off) requests the same reset as the
/// inspector's "Reset Temporal History" button. Small changes are left to
/// converge on their own, so dragging the sun slowly resets every few degrees
/// rather than every frame, which would show raw, unconverged noise throughout.
///
/// Only lights in the traced scene count: a thumbnail rig's lights spawning and
/// despawning off on their own layer must not keep wiping the history.
fn reset_history_on_sun_change(
    lights: Query<(Entity, &DirectionalLight, &GlobalTransform, SceneSetLight)>,
    mut cameras: Query<&mut SolariLighting>,
    mut at_last_reset: Local<Vec<SunState>>,
) {
    if cameras.is_empty() {
        at_last_reset.clear();
        return;
    }
    let mut now: Vec<SunState> = lights
        .iter()
        .filter(|(_, _, _, (visibility, layers))| in_raytraced_scene(visibility, *layers))
        .map(|(entity, light, transform, _)| {
            let colour = LinearRgba::from(light.color);
            SunState {
                entity,
                direction: transform.forward().as_vec3(),
                lux: Vec3::new(colour.red, colour.green, colour.blue) * light.illuminance,
            }
        })
        .collect();
    now.sort_by_key(|s| s.entity);
    if !sun_changed(&at_last_reset, &now) {
        return;
    }
    *at_last_reset = now;
    for mut lighting in &mut cameras {
        if !lighting.reset {
            lighting.reset = true;
        }
    }
}

/// Whether shadow-map rendering should be suppressed this frame: Solari is
/// lighting, and the user hasn't turned the [`SolariGi::suppress_shadow_maps`]
/// toggle off.
///
/// Extracted to the render world, where [`suppress_shadow_maps`] acts on it.
#[derive(Resource, Clone, Copy, Default, ExtractResource)]
#[extract_app(RenderApp)]
struct SuppressShadowMaps(bool);

/// Track whether shadow maps should be suppressed, for the render world to read.
///
/// Suppression needs *both* halves to be true. Solari being active isn't enough
/// on its own, because the toggle exists precisely so you can keep raster
/// shadows and compare.
///
/// When suppression ends, every light is marked changed (its value untouched).
/// Bevy re-extracts a light only when one of its components changes, and the
/// extracted copy keeps the `false` [`suppress_shadow_maps`] wrote, so turning
/// Solari off used to leave every light without shadows until it was edited.
/// Marking them re-extracts each with its own setting.
fn sync_shadow_map_suppression(
    active: Query<(), With<SolariLighting>>,
    sources: Query<&SolariGi>,
    mut suppress: ResMut<SuppressShadowMaps>,
    mut directional: Query<&mut DirectionalLight>,
    mut point: Query<&mut PointLight>,
    mut spot: Query<&mut SpotLight>,
) {
    let want = !active.is_empty()
        && sources
            .iter()
            .any(|gi| gi.enabled && gi.suppress_shadow_maps);
    // Only write on a change; this resource is extracted every frame and a
    // needless write would mark it changed for every consumer.
    if suppress.0 != want {
        suppress.0 = want;
        if !want {
            directional.iter_mut().for_each(|mut l| l.set_changed());
            point.iter_mut().for_each(|mut l| l.set_changed());
            spot.iter_mut().for_each(|mut l| l.set_changed());
        }
    }
}

/// Clear `shadow_maps_enabled` on the extracted lights so Bevy queues no shadow
/// passes at all while Solari is lighting.
///
/// Solari traces visibility instead of sampling shadow maps, and a Solari camera
/// carries `SkipDeferredLighting`, which removes the only pass that would read
/// one. So without this every directional cascade and every point-light cubemap
/// is rendered in full and then discarded. Bevy's `SolariLightingPlugin` docs
/// say as much: "it's highly recommended to set `shadow_maps_enabled: false` on
/// all lights, as Solari replaces traditional shadow mapping."
///
/// **Why the render world and not the main world.** Flipping the real
/// `PointLight`/`DirectionalLight` components would also skip the main-world
/// per-light mesh culling, which is a bigger saving, but those components are
/// serialized, so a scene saved while Solari happened to be on would silently
/// persist shadows-off and stay broken after Solari was turned back off. The
/// extracted copies are never written to disk, so acting on them is free of
/// that whole class of problem. They are kept between frames, though, and
/// re-extracted only when a light changes, which is why
/// [`sync_shadow_map_suppression`] marks every light changed when suppression
/// ends.
///
/// Solari's own lighting is unaffected: its binder reads colour, illuminance,
/// transform and sun-disk size from `ExtractedDirectionalLight`, never
/// `shadow_maps_enabled`.
///
/// Note this is global rather than per-camera, in the same way Solari's deferred
/// renderer method is: while it's on, no camera renders shadow maps.
///
/// **Why `Render` and not `ExtractSchedule`.** Bevy 0.20's `extract_lights`
/// inserts each extracted light through `Commands`, which only apply at the end
/// of the extract schedule. This used to run there, after `extract_lights`, and
/// so edited the previous frame's copies a moment before the queued insert
/// replaced them with `shadow_maps_enabled: true`. Every cubemap kept rendering
/// under Solari (about 18 ms a frame for the lit Bistro on an RTX 3060) and
/// nothing said so. `prepare_lights` is what turns the flag into shadow views,
/// so running just before it is the one point that is both after the inserts
/// and early enough.
///
/// `Option` because the resource is extracted through `Commands` too, so it does
/// not exist in the render world until the first extract has applied.
/// Suppression is off by default, so the missing frame reads as "not
/// suppressed", which is right.
///
/// A light with `VolumetricLight` keeps its shadow map while a view draws
/// volumetric fog. That fog is drawn by Bevy's own pass, not by Solari, and it
/// reads the light's shadow map to know which parts of the fog are in shade.
/// Without one, every part of the fog was sunlit, inside walls included, and
/// from outside a building its interior disappeared behind a bright wash that
/// looked like lost textures.
///
/// Only while a view draws fog, though: `VolumetricLight` on its own reads
/// nothing. A sun carries it by default so god rays work the moment fog is
/// added, and keeping the map for that alone rendered every cascade under
/// Solari for no reader, 1.9 ms of GPU time a frame in the Bistro. The fog
/// pass runs only for views carrying `VolumetricFog`, so that is the test.
fn suppress_shadow_maps(
    suppress: Option<Res<SuppressShadowMaps>>,
    fog_views: Query<(), With<VolumetricFog>>,
    mut directional: Query<(&mut ExtractedDirectionalLight, Has<VolumetricLight>)>,
    mut point: Query<(&mut ExtractedPointLight, Has<VolumetricLight>)>,
) {
    if !suppress.is_some_and(|s| s.0) {
        return;
    }
    let fog_reads_shadows = !fog_views.is_empty();
    for (mut light, volumetric) in &mut directional {
        if light.shadow_maps_enabled && !(volumetric && fog_reads_shadows) {
            light.shadow_maps_enabled = false;
        }
    }
    // Spot lights extract as `ExtractedPointLight` with `spot_light_angles` set,
    // so this covers them too.
    for (mut light, volumetric) in &mut point {
        if light.shadow_maps_enabled && !(volumetric && fog_reads_shadows) {
            light.shadow_maps_enabled = false;
        }
    }
}

/// Marks an emissive sphere standing in for a point or spot light. Owned
/// entirely by [`sync_light_proxies`]; nothing else should touch these.
#[derive(Component)]
struct SolariLightProxy;

/// The traced-only spheres standing in for point and spot lights, and the unit
/// sphere mesh they all share.
#[derive(Resource, Default)]
struct LightProxies {
    sphere: Option<Handle<Mesh>>,
    /// light entity -> (proxy entity, its emissive material, where it was last
    /// placed). The placement is compared against rather than the proxy's own
    /// `GlobalTransform`, which propagation rebuilds from the `Transform` and
    /// can come back a little different; see `Twin::placed_from`.
    proxies: HashMap<Entity, (Entity, Handle<StandardMaterial>, GlobalTransform)>,
}

/// The smallest sphere we will stand in for a light, in metres.
///
/// Radiance goes as `1/r²`, so a light left at Bevy's default `radius: 0.0`
/// would need infinite radiance to carry its power. Clamping to a plausible
/// bulb size keeps the conversion finite and the sampling well-conditioned.
const MIN_PROXY_RADIUS: f32 = 0.02;

/// Emissive radiance, in cd/m², for a sphere of `radius` carrying `lumens` of
/// luminous power in `colour`.
///
/// Bevy stores `PointLight::intensity` and `SpotLight::intensity` as luminous
/// power in lumens and converts to luminous intensity with `Φ / 4π`
/// (`bevy_pbr`'s `extract_lights`). A uniformly-emitting sphere of radius `r`
/// and radiance `L` has intensity `I = L · π r²` in every direction, so
/// matching the two gives:
///
/// ```text
///   L · π r² = Φ / 4π      =>      L = Φ / (4 π² r²)
/// ```
///
/// The result is a real photometric quantity, which is what Solari wants:
/// `StandardMaterial::emissive` is used directly as radiance, and the view's
/// exposure is applied afterwards exactly as it is for the sun.
fn proxy_emissive(colour: LinearRgba, lumens: f32, radius: f32) -> LinearRgba {
    let radiance = lumens / (4.0 * core::f32::consts::PI * core::f32::consts::PI * radius * radius);
    LinearRgba::rgb(
        colour.red * radiance,
        colour.green * radiance,
        colour.blue * radiance,
    )
}

/// A unit sphere that satisfies Solari's BLAS rules exactly.
fn build_proxy_sphere() -> Option<Mesh> {
    let mut mesh = Sphere::new(1.0).mesh().ico(2).ok()?;
    promote_indices_to_u32(&mut mesh);
    if mesh.attribute(Mesh::ATTRIBUTE_TANGENT).is_none() && mesh.generate_tangents().is_err() {
        return None;
    }
    mesh.raytracing = MeshRaytracingFlags::OPAQUE;
    Some(mesh)
}

/// Stand each point and spot light up as an emissive sphere in the ray-tracing
/// scene, so Solari has something to sample.
///
/// Solari knows two light kinds (directional, and emissive mesh), and a Solari
/// camera carries `SkipDeferredLighting`, which removes Bevy's clustered-light
/// pass along with the deferred lighting it does. Between them, a `PointLight`
/// contributes nothing at all: not dimmed, not approximated, absent. An emissive
/// mesh, though, is a first-class area light, so we give each light one.
///
/// The proxy carries `RaytracingMesh3d` **without** `Mesh3d`. That is the whole
/// trick: `RaytracingMesh3d` requires only a material, a transform and
/// `SyncToRenderWorld`, so the sphere is real to the ray tracer and does not
/// exist as far as the rasterizer is concerned: no glowing ball appears in the
/// viewport, and nothing is added to the user's scene.
///
/// Proxies are spawned as roots, not as children of the light, so the user's
/// hierarchy is never modified; the light's `GlobalTransform` is copied across
/// instead. They carry no `Name` but `HideInHierarchy`, so scene saves ignore
/// them and a running game's unnamed-entity guard leaves them alone.
///
/// Approximations worth knowing: a spot light becomes omnidirectional, since a
/// sphere can't carry a cone. Bevy applies the cone as an angular mask on top
/// of the same `Φ / 4π` intensity, so the in-cone brightness is right and the
/// out-of-cone spill is new. `AmbientLight` has no equivalent at all: it would
/// need an enclosing emissive dome, which would then occlude the sun.
fn sync_light_proxies(
    mut commands: Commands,
    mut store: LightProxyStore,
    active: Query<(), With<SolariLighting>>,
    sources: Query<&SolariGi>,
    point_lights: Query<(Entity, &PointLight, &GlobalTransform, SceneSetLight)>,
    spot_lights: Query<(Entity, &SpotLight, &GlobalTransform, SceneSetLight)>,
) {
    let wanted = !active.is_empty() && sources.iter().any(|gi| gi.enabled && gi.light_proxies);
    if !wanted {
        if !store.proxies.proxies.is_empty() {
            for (proxy, _, _) in store.proxies.proxies.values() {
                commands.entity(*proxy).try_despawn();
            }
            store.proxies.proxies.clear();
        }
        return;
    }

    if store.proxies.sphere.is_none() {
        let Some(sphere) = build_proxy_sphere() else {
            warn!("[solari] could not build the light-proxy sphere; point/spot lights stay unlit");
            return;
        };
        let handle = store.meshes.add(sphere);
        store.proxies.sphere = Some(handle);
    }

    let mut live = Vec::new();
    for (entity, light, transform, (visibility, layers)) in &point_lights {
        if upsert_light_proxy(
            &mut store,
            &mut commands,
            entity,
            light.color.into(),
            light.intensity,
            light.radius,
            transform,
            visibility,
            layers,
        ) {
            live.push(entity);
        }
    }
    for (entity, light, transform, (visibility, layers)) in &spot_lights {
        if upsert_light_proxy(
            &mut store,
            &mut commands,
            entity,
            light.color.into(),
            light.intensity,
            light.radius,
            transform,
            visibility,
            layers,
        ) {
            live.push(entity);
        }
    }

    // Drop proxies whose light was deleted, hidden, or moved off layer 0.
    store.proxies.proxies.retain(|light, (proxy, _, _)| {
        let keep = live.contains(light);
        if !keep {
            commands.entity(*proxy).try_despawn();
        }
        keep
    });
}

/// The asset stores [`sync_light_proxies`] writes through, grouped so the system
/// stays under clippy's argument limit.
#[derive(SystemParam)]
struct LightProxyStore<'w> {
    meshes: ResMut<'w, Assets<Mesh>>,
    materials: ResMut<'w, Assets<StandardMaterial>>,
    proxies: ResMut<'w, LightProxies>,
}

/// Create or refresh one light's proxy. Returns whether the light should have
/// one at all; `false` means any existing proxy is due to be dropped.
#[expect(
    clippy::too_many_arguments,
    reason = "one call site; splitting the light's photometric parameters into a \
              struct would only move the noise"
)]
fn upsert_light_proxy(
    store: &mut LightProxyStore,
    commands: &mut Commands,
    light: Entity,
    colour: LinearRgba,
    lumens: f32,
    radius: f32,
    transform: &GlobalTransform,
    visibility: &InheritedVisibility,
    layers: Option<&RenderLayers>,
) -> bool {
    // A hidden light, or one on a preview rig's layer, must not light the scene,
    // for the same reasoning as `in_raytraced_scene`.
    if !in_raytraced_scene(visibility, layers) {
        return false;
    }
    let Some(sphere) = store.proxies.sphere.clone() else {
        return false;
    };

    let radius = radius.max(MIN_PROXY_RADIUS);
    let emissive = proxy_emissive(colour, lumens, radius);
    // Scale the unit sphere to the light's radius, positioned where it is.
    let placement = transform.mul_transform(Transform::from_scale(Vec3::splat(radius)));

    match store.proxies.proxies.get_mut(&light) {
        Some((proxy, material_handle, placed)) => {
            // Read before taking it mutably: `get_mut` alone marks the asset
            // modified, so a static light re-uploaded its material every frame
            // (Solari re-uploads every `StandardMaterial` that changes) and the
            // viewport never idled.
            if store.materials.get(&*material_handle).is_some_and(|m| m.emissive != emissive) {
                if let Some(mut material) = store.materials.get_mut(&*material_handle) {
                    material.emissive = emissive;
                }
            }
            // Only when the light moved: a moving lamp drags its proxy with it,
            // and `GlobalTransform` too, because ours is a root entity whose
            // propagation has already run by the time we get here.
            if *placed != placement {
                commands
                    .entity(*proxy)
                    .try_insert((Transform::from(placement), placement));
                *placed = placement;
            }
        }
        None => {
            let material = store.materials.add(StandardMaterial {
                // Black, so the sphere reflects nothing; it is a light, not a
                // surface. Opaque keeps it in the BVH unconditionally, and the
                // alpha it ignores tells glass that nothing draws this sphere
                // (`is_stand_in` in transparent.wesl): a window reflected it
                // as a white ball.
                base_color: Color::NONE,
                emissive,
                alpha_mode: AlphaMode::Opaque,
                ..default()
            });
            let proxy = commands
                .spawn((
                    SolariLightProxy,
                    // Or a running game despawns it as an unnamed scene entity
                    // and the lamp stops lighting anything (see the twins).
                    renzora_scene_api::HideInHierarchy,
                    RaytracingMesh3d(sphere),
                    MeshMaterial3d(material.clone()),
                    Transform::from(placement),
                    placement,
                ))
                .id();
            store.proxies.proxies.insert(light, (proxy, material, placement));
        }
    }
    true
}

/// Diagnostic: name the lights Solari silently ignores.
///
/// `bevy_solari` 0.19 knows exactly two kinds of light; see
/// `LIGHT_SOURCE_KIND_DIRECTIONAL` and `LIGHT_SOURCE_KIND_EMISSIVE_MESH` in its
/// `raytracing_scene_bindings.wgsl`. **Point and spot lights contribute
/// nothing.** They are not dimmed or approximated; the binder never looks at
/// them.
///
/// There is no way for a user to discover that from the viewport: a street full
/// of lamp posts simply comes out dark, and the obvious conclusion is that GI is
/// broken rather than that the lamps aren't lights any more. Hence a warning
/// that says so and points at the one workaround that does work: an emissive
/// material on the bulb geometry, which Solari samples as a real area light.
fn warn_unsupported_lights(
    active: Query<(), With<SolariLighting>>,
    sources: Query<&SolariGi>,
    directional: Query<(), With<DirectionalLight>>,
    point: Query<(), With<PointLight>>,
    spot: Query<(), With<SpotLight>>,
    proxies: Res<LightProxies>,
    mut last: Local<Option<(usize, usize, usize, usize)>>,
) {
    if active.is_empty() {
        return;
    }
    let proxied = proxies.proxies.len();
    let now = (
        directional.iter().count(),
        point.iter().count(),
        spot.iter().count(),
        proxied,
    );
    if *last == Some(now) {
        return;
    }
    *last = Some(now);

    let proxies_on = sources.iter().any(|gi| gi.enabled && gi.light_proxies);
    if now.1 + now.2 > 0 {
        if proxies_on {
            info!(
                "[solari] {} point + {} spot lights stood up as emissive area lights ({} \
                 proxies). Solari samples no point/spot lights of its own; a spot's cone is \
                 lost in the conversion.",
                now.1, now.2, now.3
            );
        } else {
            warn!(
                "[solari] {} point + {} spot lights contribute NOTHING: Solari samples only \
                 directional lights and emissive meshes, and light proxies are turned off. \
                 Enable \"Point/Spot Light Proxies\" on the World Environment, or give the \
                 lamp geometry an emissive material.",
                now.1, now.2
            );
        }
    }
    if now.0 == 0 {
        warn!(
            "[solari] no directional light in the scene. With no sun and no emissive meshes, \
             Solari has nothing to light from and the view will be black."
        );
    }
}

/// Warn when Solari has no sky light, and once about `AmbientLight`, which it
/// never uses.
///
/// Since Bevy 0.20, Solari's sky is the camera's environment map: a ray that
/// misses the scene samples it, scaled by its `intensity`. Bevy prefers the
/// `GeneratedEnvironmentMapLight` (Renzora's baked atmosphere) and falls back to
/// an `EnvironmentMapLight`. With neither, or at zero intensity (the World
/// Environment's Environment Map switched off), everything not facing the sun is
/// lit by bounce alone and facades go close to black while sunlit ground looks
/// right, which reads as broken GI rather than a missing sky. 0.19 had no sky
/// term at all, and this used to warn about the opposite.
///
/// `AmbientLight` is still dropped: it is applied in the deferred lighting pass,
/// which a Solari camera's `SkipDeferredLighting` removes.
///
/// Says nothing while every sun is below the horizon. A night sky has no light
/// to give, so the baked map is black by design, and telling the user to turn
/// on an environment map that is already on sent them looking for a fault
/// every time a day/night cycle reached dusk.
/// How long the sky must stay missing before [`warn_missing_sky_light`] says so:
/// half a second at 60 FPS, longer than any environment swap takes.
const SKY_MISSING_FRAMES: u32 = 30;

fn warn_missing_sky_light(
    sky: Query<
        (
            Option<&GeneratedEnvironmentMapLight>,
            Option<&EnvironmentMapLight>,
        ),
        With<SolariLighting>,
    >,
    ambient: Query<&AmbientLight, With<SolariLighting>>,
    suns: Query<&renzora_world_api::Sun>,
    mut warned_sky: Local<bool>,
    mut warned_ambient: Local<bool>,
    // Frames in a row the sky has been missing. Deleting or replacing the
    // World Environment takes the sky light away a frame or two before Solari
    // leaves the camera, and warning on that passing moment told the user to
    // turn on an environment map that was about to stop mattering.
    mut missing_for: Local<u32>,
) {
    if sky.is_empty() {
        *warned_sky = false;
        *warned_ambient = false;
        *missing_for = 0;
        return;
    }
    let night = !suns.is_empty() && suns.iter().all(|sun| sun.elevation <= 0.0);
    // Same precedence as `bevy_solari`'s `extract_raytracing_environment_map_light`.
    let has_sky = sky.iter().any(|(generated, map)| match (generated, map) {
        (Some(generated), _) => generated.intensity > 0.0,
        (None, Some(map)) => map.intensity > 0.0,
        (None, None) => false,
    });
    *missing_for = if has_sky { 0 } else { missing_for.saturating_add(1) };
    if has_sky {
        // Re-arm, so switching the sky off again later warns again.
        *warned_sky = false;
    } else if !night && !*warned_sky && *missing_for >= SKY_MISSING_FRAMES {
        *warned_sky = true;
        warn!(
            "[solari] no sky light: Solari lights the sky from the environment map, and this \
             camera has none or has it at zero intensity. Everything not facing the sun is lit \
             by bounce alone. Turn on Environment Map on the World Environment (intensity 1.0 \
             is the physically correct sky)."
        );
    }
    if !*warned_ambient && ambient.iter().any(|a| a.brightness > 0.0) {
        *warned_ambient = true;
        warn!("[solari] AmbientLight is ignored while Solari is on; use the environment map instead.");
    }
}

/// Diagnostic: log the ray-tracing scene coverage whenever the tallies change
/// while Solari is active. Three numbers, because a dark or wrongly-lit scene
/// usually shows up in exactly one of them:
///
/// * **mirrored**: instances actually in the TLAS.
/// * **skipped**: geometry Solari's BLAS builder can't take (not an indexed
///   triangle list). A high count means an
///   under-populated BVH, which renders as an almost-black scene.
/// * **excluded**: geometry deliberately held back by [`in_raytraced_scene`] /
///   [`material_is_raytraceable`]: hidden or off layer 0. Watch this
///   one while the asset browser is generating thumbnails: that is the count
///   which used to be silently *mirrored*, putting invisible models at the world
///   origin as solid shadow casters.
fn log_solari_coverage(
    active: Query<(), With<SolariLighting>>,
    materials: Res<Assets<StandardMaterial>>,
    mirrored: Query<(), With<RaytracingMesh3d>>,
    skipped: Query<(), With<SolariMeshSkip>>,
    candidates: Query<SceneSet, (With<Mesh3d>, Unmirrored)>,
    proxies: Res<RaytracingProxies>,
    twins: Res<TracedTwins>,
    mut tally: ResMut<diagnostics::CoverageTally>,
    mut last: Local<Option<(usize, usize, usize, usize, usize)>>,
) {
    if active.is_empty() {
        return;
    }
    let excluded = candidates
        .iter()
        .filter(|(material, visibility, layers)| {
            is_raytraceable_instance(&materials, material, visibility, *layers) == Some(false)
        })
        .count();
    let now = (
        mirrored.iter().count(),
        proxies.copies.values().flatten().count(),
        skipped.iter().count(),
        excluded,
        twins.0.len(),
    );
    if *last == Some(now) {
        return;
    }
    *last = Some(now);
    // The same tally, for the Ray Tracing panel (diagnostics.rs).
    tally.0 = renzora_solari_api::SolariCoverage {
        mirrored: now.0,
        stripped_copies: now.1,
        stand_ins: now.4,
        skipped: now.2,
        excluded: now.3,
    };

    if now.0 == 0 {
        // Worth a warning rather than a number: with no instances the scene bind
        // group is never created, `solari_lighting` returns early, and the
        // camera's `SkipDeferredLighting` means nothing else lights the
        // G-buffer. Every opaque surface renders pure black while forward-path
        // geometry (blended foliage, glass, the sky) still looks lit, which
        // reads as a broken scene rather than as missing GI.
        warn!(
            "[solari] ray-tracing scene is EMPTY ({} skipped, {} excluded): every opaque \
             surface will render black. Solari lights only from the G-buffer, and with no \
             acceleration structure there is no lighting pass at all.",
            now.2, now.3
        );
        return;
    }

    info!(
        "[solari] ray-tracing scene: {} meshes mirrored ({} via stripped copies, {} via \
         material stand-ins), {} skipped, {} excluded (hidden / off-layer)",
        now.0, now.1, now.4, now.2, now.3
    );
}

/// The exact attribute list `bevy_solari`'s BLAS builder demands, in the order
/// it demands. Order matters because `Mesh` stores attributes in a `BTreeMap`
/// keyed by id, so iteration is id-sorted: POSITION 0, NORMAL 1, UV_0 2,
/// **UV_1 3**, TANGENT 4, COLOR 5, JOINT_WEIGHT 6, JOINT_INDEX 7.
const BLAS_ATTRIBUTES: [MeshVertexAttributeId; 4] = [
    Mesh::ATTRIBUTE_POSITION.id,
    Mesh::ATTRIBUTE_NORMAL.id,
    Mesh::ATTRIBUTE_UV_0.id,
    Mesh::ATTRIBUTE_TANGENT.id,
];

/// The requirements Solari's BLAS builder needs that we can't synthesize:
/// indexed `TriangleList` geometry with positions. Normals, UVs, tangents and
/// 32-bit indices are all made up when missing (see [`build_raytracing_proxy`]),
/// so they're intentionally NOT checked here.
///
/// Normals and UVs were once required too, which quietly left out exactly the
/// meshes that matter most to the see-through pass: an untextured car's clear
/// coat and windows commonly ship with no UVs at all, so they stayed out of the
/// traced scene and went on reflecting only the sky.
fn mesh_base_raytraceable(mesh: &Mesh) -> bool {
    mesh.primitive_topology() == PrimitiveTopology::TriangleList
        && mesh.indices().is_some()
        && mesh.attribute(Mesh::ATTRIBUTE_POSITION).is_some()
}

/// Whether the mesh asset itself can be made BLAS-compatible in place, i.e. its
/// attribute set is already exactly [`BLAS_ATTRIBUTES`] or that set minus the
/// tangents we can generate.
///
/// This is the check that has to be exact, and getting it wrong is silent and
/// expensive. `bevy_solari`'s `is_mesh_raytracing_compatible` gates on
/// `mesh.attributes().map(|(a, _)| a.id).eq([POSITION, NORMAL, UV_0, TANGENT])`,
/// an ordered comparison of the **whole** attribute list, not a subset test. A
/// mesh carrying anything extra fails it: a second UV set (lightmap UVs, and
/// `renzora_wind` reads UV_1), vertex colours, or skinning weights. Bevy then
/// builds no BLAS for it, logs nothing, and `prepare_raytracing_scene_bindings`
/// quietly drops every instance of it from the TLAS.
///
/// That failure mode is far worse than it sounds. If enough meshes fall out, the
/// TLAS ends up empty, the scene bind group is never created, and
/// `solari_lighting` returns early. Because a Solari camera also carries
/// `SkipDeferredLighting`, *nothing else* lights the G-buffer. Every opaque
/// surface renders pure black while forward-path geometry (blended foliage,
/// glass, the sky) still looks perfectly lit. See
/// [`build_raytracing_proxy`] for what we do about it.
fn source_can_conform(mesh: &Mesh) -> bool {
    let Ok(attributes) = mesh.try_attributes() else {
        return false; // data already moved to the render world
    };
    let ids: Vec<_> = attributes.map(|(attribute, _)| attribute.id).collect();
    ids == BLAS_ATTRIBUTES[..] || ids == BLAS_ATTRIBUTES[..3]
}

/// Promote 16-bit indices to the 32-bit ones the BLAS builder requires.
fn promote_indices_to_u32(mesh: &mut Mesh) {
    if let Some(Indices::U16(u16s)) = mesh.indices() {
        let u32s: Vec<u32> = u16s.iter().map(|&i| i as u32).collect();
        mesh.insert_indices(Indices::U32(u32s));
    }
}

/// Build a ray-tracing-only copy of a mesh whose *extra* attributes are what
/// disqualify it (see [`source_can_conform`]).
///
/// We can't strip those attributes from the shared asset: the rasterized draw
/// still needs them (UV_1 feeds `renzora_wind`, vertex colours tint materials,
/// joint weights drive skinning), and `Mesh3d` and `RaytracingMesh3d` point at
/// the same handle by default. But they don't *have* to. `RaytracingMesh3d`
/// carries its own `Handle<Mesh>`, so we hand Solari a stripped copy and leave
/// the original untouched.
///
/// The copy costs one extra position/normal/uv/tangent buffer per distinct
/// source asset, cached in [`RaytracingProxies`] so instances share it, and
/// dropped when Solari goes idle.
///
/// Attributes the source lacks are made up, since the BLAS builder takes only
/// the exact set: smooth normals from the triangles, UVs of zero (an untextured
/// surface never reads them; a textured one has its own), and tangents from the
/// UVs, or from the normals alone where the UVs cannot give any (missing, or
/// degenerate). Returns `None` only if the mesh data is already gone to the
/// render world.
fn build_raytracing_proxy(source: &Mesh) -> Option<Mesh> {
    let mut proxy = source.clone();

    let extra: Vec<MeshVertexAttributeId> = proxy
        .try_attributes()
        .ok()?
        .map(|(attribute, _)| attribute.id)
        .filter(|id| !BLAS_ATTRIBUTES.contains(id))
        .collect();
    for id in extra {
        proxy.try_remove_attribute(id).ok()?;
    }

    promote_indices_to_u32(&mut proxy);
    if proxy.attribute(Mesh::ATTRIBUTE_NORMAL).is_none() {
        proxy.compute_smooth_normals();
    }
    let vertices = proxy.count_vertices();
    let had_uvs = proxy.attribute(Mesh::ATTRIBUTE_UV_0).is_some();
    if !had_uvs {
        proxy.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0f32, 0.0]; vertices]);
    }
    if proxy.attribute(Mesh::ATTRIBUTE_TANGENT).is_none() && (!had_uvs || proxy.generate_tangents().is_err()) {
        let tangents = tangents_from_normals(&proxy)?;
        proxy.insert_attribute(Mesh::ATTRIBUTE_TANGENT, tangents);
    }
    // The caller declares the kind of BLAS (`traceable_mesh`); opaque unless
    // told otherwise.
    proxy.raytracing = MeshRaytracingFlags::OPAQUE;
    Some(proxy)
}

/// A tangent for each vertex made from its normal alone: any direction at
/// right angles to it. Without UVs there is no "along the texture" for a
/// tangent to point, and nothing that reads one (a normal map) can apply.
fn tangents_from_normals(mesh: &Mesh) -> Option<Vec<[f32; 4]>> {
    let Some(bevy::mesh::VertexAttributeValues::Float32x3(normals)) = mesh.attribute(Mesh::ATTRIBUTE_NORMAL) else {
        return None;
    };
    Some(
        normals
            .iter()
            .map(|&n| {
                let n = Vec3::from(n).normalize_or(Vec3::Z);
                let t = n.any_orthonormal_vector();
                [t.x, t.y, t.z, 1.0]
            })
            .collect(),
    )
}

/// What [`traceable_mesh`] keeps between frames: the copies it made, and the
/// meshes being repaired on a worker thread.
#[derive(Resource, Default)]
struct RaytracingProxies {
    /// Ray-tracing-only copies of meshes that can't be repaired in place,
    /// keyed by the source asset so every instance of a mesh shares one copy.
    ///
    /// A `None` entry records a source we already failed to convert, so a mesh
    /// with degenerate UVs isn't retried (and re-warned about) every frame.
    copies: HashMap<AssetId<Mesh>, Option<Handle<Mesh>>>,
    /// Meshes being given tangents and 32-bit indices on a worker thread, by
    /// the asset they will replace. `None` from a task means the mesh can
    /// never be traced.
    conforming: HashMap<AssetId<Mesh>, Task<Option<Mesh>>>,
    /// Copies being built on a worker thread, by their source asset.
    copying: HashMap<AssetId<Mesh>, Task<Option<Mesh>>>,
}


#[cfg(test)]
mod tests {
    use super::*;

    /// What visibility propagation would have written for an entity that is (or
    /// isn't) visible once its whole ancestor chain is taken into account.
    fn inherited(visible: bool) -> InheritedVisibility {
        if visible {
            InheritedVisibility::VISIBLE
        } else {
            InheritedVisibility::HIDDEN
        }
    }

    #[test]
    fn hidden_geometry_stays_out_of_the_ray_traced_scene() {
        // The hierarchy eye toggle and the drag-and-drop model ghost both work
        // by setting `Visibility::Hidden`. Solari's TLAS ignores visibility
        // entirely, so if we mirrored these they would keep casting shadows.
        assert!(!in_raytraced_scene(&inherited(false), None));
        assert!(in_raytraced_scene(&inherited(true), None));
    }

    #[test]
    fn only_layer_zero_is_the_scene() {
        // Layer 0 is the scene; 1+ are gizmos and the editor's offscreen rigs
        // (model thumbnails at the world origin, material viewer, studio
        // preview). Those must never occlude the level.
        let vis = inherited(true);
        assert!(in_raytraced_scene(&vis, Some(&RenderLayers::layer(0))));
        assert!(!in_raytraced_scene(&vis, Some(&RenderLayers::layer(1))));
        assert!(!in_raytraced_scene(&vis, Some(&RenderLayers::layer(8))));
        assert!(!in_raytraced_scene(&vis, Some(&RenderLayers::layer(14))));
        // A camera-overlay mesh that also draws in the scene still counts.
        assert!(in_raytraced_scene(
            &vis,
            Some(&RenderLayers::from_layers(&[0, 1]))
        ));
        // No component at all means the Bevy default, which is layer 0.
        assert!(in_raytraced_scene(&vis, None));
    }

    #[test]
    fn visibility_and_layer_are_both_required() {
        assert!(!in_raytraced_scene(
            &inherited(false),
            Some(&RenderLayers::layer(0))
        ));
    }

    #[test]
    fn blended_materials_are_traced_as_see_through_not_solid() {
        // Every alpha mode goes into the ray-traced scene, but only the blended
        // ones get the see-through mask that shadow and bounce rays ignore: glass
        // must reflect the world without casting a hard black shadow. Cutouts
        // stay solid (a leaf card over-shadows, but no shadow at all is worse).
        let with = |mode| StandardMaterial {
            alpha_mode: mode,
            ..default()
        };
        for mode in [
            AlphaMode::Opaque,
            AlphaMode::Mask(0.5),
            AlphaMode::AlphaToCoverage,
            AlphaMode::Blend,
            AlphaMode::Premultiplied,
            AlphaMode::Add,
            AlphaMode::Multiply,
        ] {
            assert!(material_is_raytraceable(&with(mode)));
        }
        assert!(!is_see_through(&with(AlphaMode::Opaque)));
        assert!(!is_see_through(&with(AlphaMode::Mask(0.5))));
        assert!(!is_see_through(&with(AlphaMode::AlphaToCoverage)));
        assert!(is_see_through(&with(AlphaMode::Blend)));
        assert!(is_see_through(&with(AlphaMode::Premultiplied)));
        assert!(is_see_through(&with(AlphaMode::Add)));
        assert!(is_see_through(&with(AlphaMode::Multiply)));
    }

    #[test]
    fn an_emissive_surface_is_kept_whatever_its_alpha_mode() {
        // A blended emissive surface (a neon tube, lamp glass) is an area
        // LIGHT to Solari, but only while it is a live TLAS instance. Excluding
        // it would delete the light, not just stop it occluding, and with no
        // point-light support those are often all a night scene has.
        let neon = StandardMaterial {
            alpha_mode: AlphaMode::Blend,
            emissive: LinearRgba::rgb(4.0, 0.2, 0.2),
            ..default()
        };
        assert!(is_emissive(&neon));
        assert!(material_is_raytraceable(&neon));
        assert!(!is_see_through(&neon));
    }

    /// A minimal indexed triangle with the attributes named, in insertion order
    /// (which is irrelevant: `Mesh` sorts them by attribute id).
    fn mesh_with(attributes: &[&str]) -> Mesh {
        use bevy::asset::RenderAssetUsages;
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
        for name in attributes {
            match *name {
                "position" => mesh.insert_attribute(
                    Mesh::ATTRIBUTE_POSITION,
                    vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                ),
                "normal" => mesh.insert_attribute(
                    Mesh::ATTRIBUTE_NORMAL,
                    vec![[0.0, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0]],
                ),
                "uv0" => mesh.insert_attribute(
                    Mesh::ATTRIBUTE_UV_0,
                    vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
                ),
                "uv1" => mesh.insert_attribute(
                    Mesh::ATTRIBUTE_UV_1,
                    vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
                ),
                "tangent" => mesh.insert_attribute(
                    Mesh::ATTRIBUTE_TANGENT,
                    vec![[1.0, 0.0, 0.0, 1.0]; 3],
                ),
                "color" => mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0; 4]; 3]),
                other => panic!("unknown attribute {other}"),
            }
        }
        mesh.insert_indices(Indices::U32(vec![0, 1, 2]));
        mesh
    }

    /// The exact rule `bevy_solari`'s BLAS builder applies, replicated here so
    /// the test fails if our copy ever drifts from it.
    fn bevy_would_build_a_blas(mesh: &Mesh) -> bool {
        !mesh.raytracing.is_empty()
            && mesh.primitive_topology() == PrimitiveTopology::TriangleList
            && mesh
                .attributes()
                .map(|(attribute, _)| attribute.id)
                .eq(BLAS_ATTRIBUTES)
            && matches!(mesh.indices(), Some(Indices::U32(..)))
    }

    /// Frames calling `traceable_mesh` until it answers other than `Loading`,
    /// as the systems do while a worker thread prepares the mesh.
    fn frames_until_answered(
        handle: &Handle<Mesh>,
        meshes: &mut Assets<Mesh>,
        proxies: &mut RaytracingProxies,
    ) -> Traceable {
        for _ in 0..500 {
            let budget = PrepareBudget::start();
            match traceable_mesh(handle, MeshRaytracingFlags::OPAQUE, meshes, proxies, &budget) {
                Traceable::Loading => std::thread::sleep(std::time::Duration::from_millis(2)),
                answer => return answer,
            }
        }
        panic!("the mesh was never prepared");
    }

    /// Mesh work starts only in a frame with budget left and is done on a
    /// worker thread, the mesh untouched until it is swapped in; a mesh that
    /// needs nothing is ready even with the budget spent, so a scene already
    /// prepared never waits.
    #[test]
    fn mesh_work_waits_for_budget_and_runs_off_the_frame() {
        bevy::tasks::AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);
        let mut meshes = Assets::<Mesh>::default();
        let mut proxies = RaytracingProxies::default();
        let spent = PrepareBudget { until: bevy::platform::time::Instant::now() };
        let kind = MeshRaytracingFlags::OPAQUE;

        let needs_tangents = meshes.add(mesh_with(&["position", "normal", "uv0"]));
        assert!(matches!(traceable_mesh(&needs_tangents, kind, &mut meshes, &mut proxies, &spent), Traceable::Loading));
        assert!(proxies.conforming.is_empty(), "no budget, so no job started");
        assert!(matches!(traceable_mesh(&needs_tangents, kind, &mut meshes, &mut proxies, &PrepareBudget::start()), Traceable::Loading));
        assert!(meshes.get(&needs_tangents).unwrap().attribute(Mesh::ATTRIBUTE_TANGENT).is_none(), "untouched meanwhile");
        assert!(matches!(frames_until_answered(&needs_tangents, &mut meshes, &mut proxies), Traceable::Ready(_)));
        let prepared = meshes.get(&needs_tangents).unwrap();
        assert!(prepared.attribute(Mesh::ATTRIBUTE_TANGENT).is_some() && prepared.raytracing.contains(kind));

        // Prepared: nothing left to do, so no wait.
        assert!(matches!(traceable_mesh(&needs_tangents, kind, &mut meshes, &mut proxies, &spent), Traceable::Ready(_)));

        // A copy is building work too, and lands as a new asset.
        let needs_copy = meshes.add(mesh_with(&["position", "normal", "uv0", "color"]));
        assert!(matches!(traceable_mesh(&needs_copy, kind, &mut meshes, &mut proxies, &spent), Traceable::Loading));
        assert!(proxies.copying.is_empty() && proxies.copies.is_empty());
        match frames_until_answered(&needs_copy, &mut meshes, &mut proxies) {
            Traceable::Ready(copy) => assert_ne!(copy.id(), needs_copy.id()),
            _ => panic!("the copy should be ready"),
        }
        assert_eq!(proxies.copies.len(), 1);
    }

    #[test]
    fn an_extra_attribute_disqualifies_the_source_mesh() {
        // The trap: Solari compares the WHOLE attribute list, in id order, so a
        // second UV set or vertex colours silently costs you the BLAS. UV_1 sits
        // at id 3, between UV_0 and TANGENT, and `renzora_wind` uses it.
        assert!(source_can_conform(&mesh_with(&["position", "normal", "uv0"])));
        assert!(source_can_conform(&mesh_with(&[
            "position", "normal", "uv0", "tangent"
        ])));
        assert!(!source_can_conform(&mesh_with(&[
            "position", "normal", "uv0", "uv1", "tangent"
        ])));
        assert!(!source_can_conform(&mesh_with(&[
            "position", "normal", "uv0", "tangent", "color"
        ])));
        // Insertion order must not matter: `Mesh` sorts by attribute id.
        assert!(source_can_conform(&mesh_with(&[
            "tangent", "uv0", "normal", "position"
        ])));
    }

    #[test]
    fn a_proxy_makes_an_over_attributed_mesh_traceable() {
        // The whole point: the source keeps UV_1 for the rasterized draw, and
        // the copy we hand Solari is stripped down to what its BLAS accepts.
        let source = mesh_with(&["position", "normal", "uv0", "uv1", "color"]);
        assert!(!source_can_conform(&source));

        let proxy = build_raytracing_proxy(&source).expect("proxy should build");
        assert!(bevy_would_build_a_blas(&proxy));
        assert!(proxy.attribute(Mesh::ATTRIBUTE_UV_1).is_none());
        assert!(proxy.attribute(Mesh::ATTRIBUTE_COLOR).is_none());
        // Tangents were generated, not copied; the source never had any.
        assert!(proxy.attribute(Mesh::ATTRIBUTE_TANGENT).is_some());
        // The source is untouched, so wind and vertex colours still work, and
        // it did NOT gain the generated tangents (that would mark the shared
        // asset modified and re-extract it every reload).
        assert!(source.attribute(Mesh::ATTRIBUTE_UV_1).is_some());
        assert!(source.attribute(Mesh::ATTRIBUTE_COLOR).is_some());
        assert!(source.attribute(Mesh::ATTRIBUTE_TANGENT).is_none());
    }

    #[test]
    fn a_mesh_with_no_uvs_or_normals_is_still_traced() {
        // Untextured glass and clear coat often ship like this; left out, a
        // car's windows went on reflecting only the sky.
        let source = mesh_with(&["position"]);
        assert!(mesh_base_raytraceable(&source));
        let proxy = build_raytracing_proxy(&source).expect("proxy should build");
        assert!(bevy_would_build_a_blas(&proxy));
        let Some(bevy::mesh::VertexAttributeValues::Float32x4(tangents)) = proxy.attribute(Mesh::ATTRIBUTE_TANGENT) else {
            panic!("the proxy has no tangents");
        };
        assert!(tangents.iter().all(|t| t.iter().all(|v| v.is_finite())));
    }

    #[test]
    fn sixteen_bit_indices_are_promoted() {
        let mut source = mesh_with(&["position", "normal", "uv0", "uv1"]);
        source.insert_indices(Indices::U16(vec![0, 1, 2]));

        let proxy = build_raytracing_proxy(&source).expect("proxy should build");
        assert!(matches!(proxy.indices(), Some(Indices::U32(..))));
        assert!(bevy_would_build_a_blas(&proxy));
    }

    #[test]
    fn the_proxy_sphere_satisfies_solaris_blas_rules() {
        // If this sphere doesn't conform, Bevy builds no BLAS for it and every
        // light proxy is silently missing from the TLAS: the exact failure
        // mode that made the buildings render black.
        let sphere = build_proxy_sphere().expect("sphere should build");
        assert!(bevy_would_build_a_blas(&sphere));
    }

    #[test]
    fn proxy_emissive_matches_the_lights_luminous_intensity() {
        // Bevy converts a light's luminous power to intensity with `I = P / 4pi`
        // (bevy_pbr `extract_lights`). A sphere of radius r and radiance L has
        // `I = L * pi * r^2` in every direction, so a correct proxy satisfies
        // `L * pi * r^2 == P / 4pi`. Checking that identity rather than the
        // formula means the test still fails if the derivation is wrong.
        let pi = core::f32::consts::PI;
        for (lumens, radius) in [(800.0_f32, 0.05_f32), (12000.0, 0.25), (40.0, 0.02)] {
            let emissive = proxy_emissive(LinearRgba::WHITE, lumens, radius);
            let intensity_from_proxy = emissive.red * pi * radius * radius;
            let intensity_from_bevy = lumens / (4.0 * pi);
            assert!(
                (intensity_from_proxy - intensity_from_bevy).abs() < intensity_from_bevy * 1e-4,
                "{lumens} lm at r={radius}: proxy {intensity_from_proxy} cd vs bevy {intensity_from_bevy} cd"
            );
        }
    }

    #[test]
    fn proxy_emissive_carries_the_light_colour() {
        let warm = LinearRgba::rgb(1.0, 0.6, 0.3);
        let emissive = proxy_emissive(warm, 800.0, 0.05);
        // Ratios preserved, magnitude scaled.
        assert!((emissive.green / emissive.red - 0.6).abs() < 1e-4);
        assert!((emissive.blue / emissive.red - 0.3).abs() < 1e-4);
        assert!(emissive.red > 1.0);
    }

    #[test]
    fn a_zero_radius_light_cannot_produce_infinite_radiance() {
        // Bevy's default `radius` is 0.0 and radiance goes as 1/r^2, so the
        // clamp is what stops a default point light becoming a NaN/inf emitter
        // that poisons the whole estimate.
        let radius = 0.0_f32.max(MIN_PROXY_RADIUS);
        let emissive = proxy_emissive(LinearRgba::WHITE, 800.0, radius);
        assert!(emissive.red.is_finite() && emissive.red > 0.0);
    }

    #[test]
    fn shadow_suppression_needs_solari_active_and_the_toggle_on() {
        // Mirrors `sync_shadow_map_suppression`'s condition. Solari being active
        // is not enough on its own: the toggle exists so raster shadows can be
        // kept while comparing backends.
        let want = |active: bool, sources: &[SolariGi]| {
            active
                && sources
                    .iter()
                    .any(|gi| gi.enabled && gi.suppress_shadow_maps)
        };
        let on = SolariGi::default();
        let toggled_off = SolariGi {
            suppress_shadow_maps: false,
            ..default()
        };
        let disabled = SolariGi {
            enabled: false,
            ..default()
        };

        assert!(want(true, std::slice::from_ref(&on)));
        assert!(!want(false, std::slice::from_ref(&on)));
        assert!(!want(true, &[toggled_off]));
        assert!(!want(true, &[disabled]));
        assert!(!want(true, &[]));
    }

    #[test]
    fn restir_follows_the_preset_until_overridden() {
        let at = |quality, restir| SolariGi { quality, restir, ..default() };
        assert!(!at(SolariQuality::Low, None).restir_enabled());
        assert!(at(SolariQuality::Medium, None).restir_enabled());
        assert!(at(SolariQuality::Low, Some(true)).restir_enabled());
        assert!(!at(SolariQuality::Ultra, Some(false)).restir_enabled());
        // A scene saved before the toggle existed follows its preset.
        assert_eq!(SolariGi::default().restir, None);
    }

    #[test]
    fn a_scene_saved_with_the_old_toggles_keeps_its_denoiser() {
        use renzora_solari_api::SolariDenoiser;
        let saved = |denoise, dlss| SolariGi {
            denoise,
            dlss,
            // A scene from before the choice existed loads it at its default.
            denoiser: SolariDenoiser::default(),
            ..default()
        };
        assert_eq!(saved(true, true).denoiser_choice(), SolariDenoiser::Auto);
        assert_eq!(saved(true, false).denoiser_choice(), SolariDenoiser::BuiltIn);
        assert_eq!(saved(false, true).denoiser_choice(), SolariDenoiser::Off);
        assert_eq!(saved(false, false).denoiser_choice(), SolariDenoiser::Off);

        // Choosing one afterwards wins over whatever the old toggles said.
        let mut gi = saved(false, false);
        gi.set_denoiser(SolariDenoiser::Auto);
        assert_eq!(gi.denoiser_choice(), SolariDenoiser::Auto);
        assert!(SolariDenoiser::Auto.wants_dlss() && SolariDenoiser::Auto.wants_built_in());
        assert!(!SolariDenoiser::BuiltIn.wants_dlss());
        assert!(!SolariDenoiser::Off.wants_built_in());
    }

    #[test]
    fn shadow_suppression_defaults_on_for_scenes_saved_before_the_field_existed() {
        // `#[reflect(default = ...)]` / `#[serde(default = ...)]` point at
        // `shadow_map_suppression_default`, NOT `bool::default()`; otherwise an
        // older scene would load with `false` and quietly keep paying for shadow
        // maps nothing reads.
        assert!(SolariGi::default().suppress_shadow_maps);
    }

    #[test]
    fn a_still_loading_material_is_undecided_not_excluded() {
        // `None` keeps a mirrored instance in place through asset churn (a
        // texture-tier swap shouldn't make the BVH flicker) and makes the mirror
        // retry next frame instead of marking the mesh permanently skipped.
        let materials = Assets::<StandardMaterial>::default();
        let missing = MeshMaterial3d::<StandardMaterial>(Handle::default());
        assert_eq!(
            is_raytraceable_instance(&materials, &missing, &inherited(true), None),
            None
        );
        // Hidden still short-circuits to a definite no; no material needed.
        assert_eq!(
            is_raytraceable_instance(&materials, &missing, &inherited(false), None),
            Some(false)
        );
    }

    /// The sun dropping below the horizon (illuminance to 0) or swinging round
    /// must wipe Solari's history; a sliver of movement must not, or dragging
    /// the sun would show unconverged noise the whole time.
    #[test]
    fn only_a_large_sun_change_resets_the_history() {
        let entity = Entity::from_raw_u32(7).unwrap();
        let noon = SunState {
            entity,
            direction: Vec3::NEG_Y,
            lux: Vec3::splat(40_000.0),
        };
        let set = SunState { lux: Vec3::ZERO, ..noon };
        let nudged = SunState {
            direction: Quat::from_rotation_x(0.01) * Vec3::NEG_Y,
            ..noon
        };
        let swung = SunState {
            direction: Quat::from_rotation_x(0.2) * Vec3::NEG_Y,
            ..noon
        };
        let dimmed = SunState { lux: Vec3::splat(38_000.0), ..noon };

        assert!(sun_changed(&[noon], &[set]), "sunset must reset");
        assert!(sun_changed(&[noon], &[swung]), "a large swing must reset");
        assert!(!sun_changed(&[noon], &[nudged]), "a sliver of movement must not");
        assert!(!sun_changed(&[noon], &[dimmed]), "a 5% dimming must not");
        assert!(sun_changed(&[], &[noon]), "a sun appearing must reset");
        assert!(!sun_changed(&[set], &[set]), "night staying night must not");
    }

    /// A mesh drawn with a material Solari can't read (a node graph) is traced
    /// through a separate twin carrying its stand-in, never by giving the mesh
    /// itself a `StandardMaterial`, which would rasterize it a second time. The
    /// twin goes when Solari does.
    #[test]
    fn a_stand_in_material_is_traced_through_a_twin() {
        let mut app = App::new();
        app.init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<RaytracingProxies>()
            .init_resource::<TracedTwins>()
            .add_systems(Update, sync_traced_twins);

        let mesh = app
            .world_mut()
            .resource_mut::<Assets<Mesh>>()
            .add(mesh_with(&["position", "normal", "uv0", "tangent"]));
        let stand_in = app
            .world_mut()
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial::default());
        let camera = app.world_mut().spawn(SolariLighting::default()).id();
        let source = app
            .world_mut()
            .spawn((
                Mesh3d(mesh.clone()),
                TracedStandIn(stand_in.clone()),
                GlobalTransform::from_xyz(1.0, 2.0, 3.0),
                inherited(true),
            ))
            .id();

        app.update();
        let twin = app.world().resource::<TracedTwins>().0.get(&source).map(|t| t.entity);
        let twin = twin.expect("the source should have a twin");
        let world = app.world();
        assert_eq!(world.get::<RaytracingMesh3d>(twin).map(|m| m.0.id()), Some(mesh.id()));
        assert_eq!(
            world.get::<MeshMaterial3d<StandardMaterial>>(twin).map(|m| m.0.id()),
            Some(stand_in.id())
        );
        assert!(world.get::<Mesh3d>(twin).is_none(), "the twin must not rasterize");
        assert!(
            world.get::<renzora_scene_api::HideInHierarchy>(twin).is_some(),
            "a running game despawns unnamed entities without this marker"
        );
        assert!(
            world.get::<MeshMaterial3d<StandardMaterial>>(source).is_none(),
            "the source must not gain a second material"
        );
        assert_eq!(
            world.get::<GlobalTransform>(twin).map(|t| t.translation()),
            Some(Vec3::new(1.0, 2.0, 3.0))
        );

        // Unchanged but moved: the same twin follows, without being rebuilt.
        app.world_mut().entity_mut(source).insert(GlobalTransform::from_xyz(4.0, 5.0, 6.0));
        app.update();
        app.update();
        assert_eq!(app.world().resource::<TracedTwins>().0.get(&source).map(|t| t.entity), Some(twin));
        assert_eq!(
            app.world().get::<GlobalTransform>(twin).map(|t| t.translation()),
            Some(Vec3::new(4.0, 5.0, 6.0))
        );

        app.world_mut().entity_mut(camera).remove::<SolariLighting>();
        app.update();
        assert!(app.world().resource::<TracedTwins>().0.is_empty());
        assert!(app.world().get_entity(twin).is_err(), "the twin outlived Solari");
    }

    /// The camera's marker follows the setting while Solari lights it, and goes
    /// with the lighting.
    #[test]
    fn particle_reflections_follow_the_setting() {
        let mut app = App::new();
        app.add_observer(on_solari_lighting_removed).add_systems(Update, sync_solari_cameras);
        let source = app.world_mut().spawn(SolariGi::default()).id();
        let camera = app.world_mut().spawn_empty().id();
        let mut routing = EffectRouting::default();
        routing.routes.push((camera, vec![source]));
        app.insert_resource(routing);

        let marked = |app: &mut App, change: fn(&mut SolariGi)| {
            change(&mut app.world_mut().get_mut::<SolariGi>(source).unwrap());
            app.update();
            app.world().get::<renzora_render_api::ReflectsParticles>(camera).is_some()
        };
        assert!(marked(&mut app, |_| {}), "on by default");
        assert!(!marked(&mut app, |s| s.particle_reflections = false));
        assert!(app.world().get::<SolariLighting>(camera).is_some(), "Solari itself stays on");
        assert!(marked(&mut app, |s| s.particle_reflections = true));
        assert!(!marked(&mut app, |s| s.enabled = false), "gone with Solari");
    }

    /// With nothing traced, a new mesh stops asking for a BLAS (Solari would
    /// never free it); once Solari is on, meshes keep Bevy's default.
    #[test]
    fn meshes_ask_for_no_blas_while_nothing_is_traced() {
        let mut app = App::new();
        app.init_resource::<Assets<Mesh>>()
            .init_resource::<SolariActive>()
            .add_message::<AssetEvent<Mesh>>()
            .add_systems(Update, withhold_blas_while_idle);

        let add = |app: &mut App| {
            let mesh = mesh_with(&["position", "normal", "uv0", "tangent"]);
            assert!(!mesh.raytracing.is_empty(), "Bevy's default asks for a BLAS");
            let id = app.world_mut().resource_mut::<Assets<Mesh>>().add(mesh).id();
            app.world_mut().write_message(AssetEvent::Added { id });
            app.update();
            app.world().resource::<Assets<Mesh>>().get(id).unwrap().raytracing
        };

        assert!(add(&mut app).is_empty(), "an untraced scene's mesh still asks for a BLAS");

        app.world_mut().spawn(SolariGi { enabled: true, ..default() });
        assert!(!add(&mut app).is_empty(), "a traced scene's mesh lost its BLAS request");
    }
}
