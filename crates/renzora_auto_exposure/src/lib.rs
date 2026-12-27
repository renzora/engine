//! Auto exposure: drives Bevy's `bevy_post_process::auto_exposure::AutoExposure`
//! from the camera's [`AutoExposureSettings`].
//!
//! Bevy's auto exposure is histogram-based with percentile filtering: it builds
//! a 64-bin luminance histogram each frame, ignores the darkest N% and brightest
//! M% of pixels, and animates the camera's exposure so the remaining "metered"
//! pixels average to middle grey. That handles dark or sparse scenes properly,
//! where a log-average meter would max out exposure on a mostly empty frame and
//! blow it to white.
//!
//! Because it *always* targets middle grey, a genuinely dark night scene gets
//! lifted toward daylight: correct eye adaptation, but not what a night scene
//! wants. The fix is Bevy's exposure **compensation curve**, which maps metered
//! brightness to an exposure offset. This builds one that is flat (no change)
//! for bright daytime metering and ramps negative for dark metering, so night
//! stays dark and day is untouched. See [`build_compensation_curve`].
//!
//! # Why this is an engine crate
//!
//! It was a marketplace plugin from 2026-08-29 to 2026-11-20, but its settings
//! component stayed in the contract crate (the level presets put it on every new
//! scene camera, switched on). So a build without the plugin saved and showed
//! "Auto Exposure: on" and did nothing, and the camera fell back to its manual
//! EV100: a scene authored at 9.7 rendered about fourteen times too bright with
//! nothing to say why. Exposure decides how every 3D scene looks, so the code
//! that acts on the setting ships wherever the setting does.
//!
//! A copy of the old plugin still installed beside the editor is not guarded
//! against: it registers the same inspector id (the registry keeps one), adds
//! Bevy's plugin only if it is missing, and writes the same `AutoExposure` onto
//! the same cameras, so the picture is unchanged and the only cost is the
//! duplicated work. Uninstalling it is the user's call.
//!
//! # Independent of the manual EV100
//!
//! The settings are in the units Bevy metered in until bevyengine/bevy#26210:
//! log2 of the rendered (exposure-scaled) luminance, authored against a camera
//! at [`REFERENCE_EV100`]. Saved scenes carry those numbers, so they stay.
//!
//! Bevy now meters the scene's own luminance in absolute EV100, dividing the
//! camera's manual `Exposure` out of every pixel first. The two scales differ
//! by a constant, [`METERING_OFFSET`], so the range and the curve are moved by
//! it and a saved scene looks as it did. The manual EV100 no longer enters into
//! it at all: Bevy cancels it, which is what this crate used to do by hand (a
//! scene saved at 9.7 had metered 3.8 stops brighter than at 13.5 and rendered
//! washed out). It still takes effect when auto exposure is off.

use bevy::camera::Exposure;
use bevy::curve::cubic_splines::LinearSpline;
use bevy::math::vec2;
use bevy::post_process::auto_exposure::{
    AutoExposure, AutoExposureCompensationCurve, AutoExposurePlugin as BevyAePlugin,
};
use bevy::prelude::*;
use bevy::render::sync_world::SyncToRenderWorld;

/// The authored settings live in the **contract crate**: the level presets
/// insert them on new cameras and the debugger reads them for its EV readout,
/// and scenes store them under that path. Re-exported so
/// `renzora_auto_exposure::AutoExposureSettings` resolves too.
pub use renzora_render_api::AutoExposureSettings;

/// The manual EV100 the range and keep-dark settings are expressed against: a
/// new camera's default. See the module doc.
pub const REFERENCE_EV100: f32 = 13.5;

/// What to add to a setting to get Bevy's absolute EV100. A camera at `ev100`
/// renders luminance `L` as `L * 2^-ev100 / 1.2`, and Bevy's EV100 of `L` is
/// `log2(L) + 3`, so the old metered value plus `ev100 + log2(1.2) + 3` is the
/// new one, taken at the reference camera.
pub const METERING_OFFSET: f32 = REFERENCE_EV100 + 3.0 + LOG2_1_2;

/// `log2(1.2)`: Bevy's `Exposure` divides by 1.2 (its lens and sensor term).
/// Written out because `f32::log2` is not usable in a `const`.
const LOG2_1_2: f32 = 0.263_034_4;

/// Cached compensation-curve asset, rebuilt only when the curve-shaping
/// settings change, so an asset is not churned every frame.
#[derive(Resource, Default)]
struct AeCompensation {
    handle: Handle<AutoExposureCompensationCurve>,
    key: Option<(u32, u32, u32, u32)>,
}

/// Where the curve's two points go, in Bevy's absolute EV100:
/// `(range_min, compensation at the dark end)` and `(pivot, 0)`, each moved by
/// [`METERING_OFFSET`].
///
/// Split out of [`build_compensation_curve`] so the shape can be tested without
/// an `App`.
fn curve_points(s: &AutoExposureSettings) -> [Vec2; 2] {
    let lo = s.range_min;
    let top = s.range_max.max(lo + 0.002);
    let pivot = s.keep_dark_pivot_ev.clamp(lo + 0.001, top);
    let strength = s.keep_dark_strength.max(0.0);
    let comp_lo = -strength * (pivot - lo);
    // Moved along the metering axis only: the compensation for a given scene
    // is the same, it is just read at a different metered value.
    [vec2(lo + METERING_OFFSET, comp_lo), vec2(pivot + METERING_OFFSET, 0.0)]
}

/// (Re)build the exposure-compensation curve when its shaping inputs change.
///
/// The curve maps metered scene log-luminance (EV-100, x) to exposure
/// compensation in F-stops (y): flat `0` from `keep_dark_pivot_ev` upward
/// (daytime metering untouched), ramping down to `-strength*(pivot-range_min)`
/// at the dark end so dark scenes are not lifted to middle grey. A larger
/// `keep_dark_strength` darkens night harder; a higher `keep_dark_pivot_ev`
/// pulls more of the dim range down.
fn build_compensation_curve(
    sources: Query<&AutoExposureSettings>,
    routing: Res<renzora_scene_api::EffectRouting>,
    mut curves: ResMut<Assets<AutoExposureCompensationCurve>>,
    mut comp: ResMut<AeCompensation>,
) {
    // One source drives the look: the one `sync_auto_exposure` applies to the
    // first routed camera that has any. Not simply any settings in the world,
    // because the editor always holds a spare set (`FallbackCameraLook`), whose
    // defaults would otherwise replace the scene camera's own curve.
    let Some(s) = routing
        .iter()
        .find_map(|(_, list)| list.iter().find_map(|&src| sources.get(src).ok()))
    else {
        return;
    };
    let key = (
        s.keep_dark_strength.to_bits(),
        s.keep_dark_pivot_ev.to_bits(),
        s.range_min.to_bits(),
        s.range_max.to_bits(),
    );
    if comp.key == Some(key) {
        return;
    }

    // A SINGLE linear segment. The compensation curve clamps metered values to
    // its x-range, so one segment already gives "flat above the pivot, ramp
    // below". One segment is also what keeps `from_curve` happy: its
    // discontinuity check compares consecutive segment joins with exact float
    // equality, which a multi-segment curve with off-round values trips with
    // `DiscontinuityFound`.
    let points = curve_points(s).to_vec();
    match AutoExposureCompensationCurve::from_curve(LinearSpline::new(points)) {
        Ok(curve) => {
            comp.handle = curves.add(curve);
            comp.key = Some(key);
        }
        Err(e) => warn!("[auto_exposure] compensation curve build failed: {e:?}"),
    }
}

/// Route [`AutoExposureSettings`] from its source onto every camera that renders
/// it. When disabled, Bevy's `AutoExposure` is removed and the camera reverts to
/// its manual `Exposure.ev100`.
fn sync_auto_exposure(
    mut commands: Commands,
    sources: Query<(Entity, Ref<AutoExposureSettings>)>,
    routing: Res<renzora_scene_api::EffectRouting>,
    comp: Res<AeCompensation>,
) {
    let routing_changed = routing.is_changed();
    // Re-apply when the compensation curve was rebuilt too, otherwise a tuning
    // change would not reach the camera until the settings themselves changed.
    let comp_changed = comp.is_changed();
    for (target, source_list) in routing.iter() {
        let mut found = false;
        for &src in source_list {
            if let Ok((_, settings)) = sources.get(src) {
                if !routing_changed && !comp_changed && !settings.is_changed() {
                    found = true;
                    break;
                }
                if settings.enabled {
                    commands.entity(*target).insert(AutoExposure {
                        range: (settings.range_min + METERING_OFFSET)
                            ..=(settings.range_max + METERING_OFFSET),
                        filter: settings.filter_low..=settings.filter_high,
                        speed_brighten: settings.speed_brighten,
                        speed_darken: settings.speed_darken,
                        exponential_transition_distance: settings
                            .exponential_transition_distance,
                        compensation_curve: comp.handle.clone(),
                        ..default()
                    });
                } else {
                    commands.entity(*target).remove::<AutoExposure>();
                }
                found = true;
                break;
            }
        }
        if !found && routing_changed {
            if let Ok(mut ec) = commands.get_entity(*target) {
                ec.remove::<AutoExposure>();
            }
        }
    }
}

/// Mark `AutoExposure` changed when its camera gets a render entity again.
///
/// Bevy builds a view's auto exposure buffers only on a frame where
/// `AutoExposure` changed, and skips the pass, silently, for a view without
/// them. `renzora_runtime::idle_cameras` takes the render entity off a camera
/// that has been inactive for two seconds, which the viewport cameras are while
/// the launcher is up. The settings were then routed while there was no render
/// entity to build buffers for, so a project opened from the launcher rendered
/// at the manual EV100: a daylight scene saved without one (9.7) came up almost
/// white until something touched the settings.
///
/// An observer rather than a system, so the change lands before the same
/// frame's extraction and the first frame drawn is already metered.
fn remeter_on_render_sync(
    synced: On<Add<SyncToRenderWorld>>,
    mut cameras: Query<&mut AutoExposure>,
) {
    if let Ok(mut auto_exposure) = cameras.get_mut(synced.entity) {
        auto_exposure.set_changed();
    }
}

/// Route the source camera's manual `Exposure.ev100` onto every viewport target
/// camera.
///
/// In the editor the entity being edited (the scene camera) is the *source*,
/// while the camera that actually renders is a separate viewport *target*, so
/// an edit to `Exposure` on the source has no visible effect unless it is copied
/// across, exactly as bloom and tonemapping are routed. In a shipped game the
/// source *is* the render camera (`src == target`), so it is skipped: the edit
/// already landed on it, and re-inserting `Exposure` onto itself would spin
/// change detection forever (same component type in and out, unlike the
/// `*Settings` wrappers).
fn sync_exposure(
    sources: Query<Ref<Exposure>>,
    routing: Res<renzora_scene_api::EffectRouting>,
    mut commands: Commands,
) {
    let routing_changed = routing.is_changed();
    for (target, source_list) in routing.iter() {
        for &src in source_list {
            if src == *target {
                break;
            }
            if let Ok(exposure) = sources.get(src) {
                if !routing_changed && !exposure.is_changed() {
                    break;
                }
                commands
                    .entity(*target)
                    .insert(Exposure { ev100: exposure.ev100 });
                break;
            }
        }
    }
}

fn cleanup_auto_exposure(
    mut commands: Commands,
    mut removed: RemovedComponents<AutoExposureSettings>,
    routing: Res<renzora_scene_api::EffectRouting>,
    alive: Query<()>,
) {
    // Only a removal from an entity that still exists. A despawned source
    // changes the routing, and `sync_auto_exposure` then applies the next
    // source or removes the component; cleaning up here as well could undo what
    // it applied, leaving a scene whose camera was deleted at the manual EV100.
    if removed.read().any(|e| alive.contains(e)) {
        for (target, _) in routing.iter() {
            if let Ok(mut ec) = commands.get_entity(*target) {
                ec.remove::<AutoExposure>();
            }
        }
    }
}

/// Mirror the camera's `Exposure.ev100` into `CameraExposureState` so scripts
/// (the `camera_ev` global) and HUDs can display it.
///
/// This is the *manual* EV: with auto exposure active the metering result lives
/// in a GPU buffer, and reading it back is not worth a GPU-to-CPU copy for a
/// HUD number.
fn mirror_camera_ev(
    cameras: Query<&Exposure, With<Camera3d>>,
    mut state: ResMut<renzora_scene_api::CameraExposureState>,
) {
    if let Some(exposure) = cameras.iter().next() {
        if (state.ev100 - exposure.ev100).abs() > 1e-4 {
            state.ev100 = exposure.ev100;
        }
    }
}

#[derive(Default)]
pub struct AutoExposurePlugin;

impl Plugin for AutoExposurePlugin {
    fn build(&self, app: &mut App) {
        // Bevy's auto exposure is opt-in, not part of `DefaultPlugins`; without
        // it an `AutoExposure` component is inert.
        if !app.is_plugin_added::<BevyAePlugin>() {
            app.add_plugins(BevyAePlugin);
        }
        // Registered by Bevy's plugin too; init it here as well (idempotent) so
        // building a curve cannot panic on a missing `Assets` resource.
        app.init_asset::<AutoExposureCompensationCurve>();
        app.init_resource::<renzora_scene_api::CameraExposureState>();
        app.init_resource::<AeCompensation>();
        app.register_type::<AutoExposureSettings>();
        app.add_observer(remeter_on_render_sync);
        // Build the curve before applying it, so a rebuilt curve reaches the
        // camera the same frame.
        //
        // The syncs act only when the routing or what they copy changed (a
        // change made while one is skipped is still newer than its last run).
        // `sync_auto_exposure`'s gate is checked after the curve is built, so a
        // rebuild the same frame opens it. `build_compensation_curve` stays
        // ungated because it returns early when nothing changed, and
        // `mirror_camera_ev` because it reads the *first* camera, which can
        // change with query order alone.
        type Routing = renzora_scene_api::EffectRouting;
        app.add_systems(
            Update,
            (
                build_compensation_curve,
                sync_auto_exposure.run_if(
                    resource_changed::<Routing>
                        .or_eager(resource_changed::<AeCompensation>)
                        .or_eager(any_match_filter::<Changed<AutoExposureSettings>>),
                ),
            )
                .chain(),
        );
        app.add_systems(
            Update,
            (
                cleanup_auto_exposure.run_if(any_component_removed::<AutoExposureSettings>),
                sync_exposure.run_if(
                    resource_changed::<Routing>.or_eager(any_match_filter::<Changed<Exposure>>),
                ),
                mirror_camera_ev,
            ),
        );
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    /// The ramp runs from the range's dark end up to the pivot, reaching zero
    /// there, so daytime metering is left alone.
    #[test]
    fn the_curve_is_flat_above_the_pivot_and_ramps_below() {
        let s = AutoExposureSettings::default();
        let [dark, pivot] = curve_points(&s);
        assert_eq!(dark.x, s.range_min + METERING_OFFSET);
        assert_eq!(pivot, vec2(s.keep_dark_pivot_ev + METERING_OFFSET, 0.0));
        assert!(dark.y < 0.0, "the dark end is pulled down");
    }

    /// A camera whose render side was released and handed back is seen as
    /// changed, which is the only thing that makes Bevy rebuild its buffers.
    #[test]
    fn a_camera_synced_again_is_metered_again() {
        #[derive(Resource, Default)]
        struct Seen(usize);

        let mut app = App::new();
        app.init_resource::<Seen>();
        app.add_observer(remeter_on_render_sync);
        app.add_systems(
            Last,
            |changed: Query<(), Changed<AutoExposure>>, mut seen: ResMut<Seen>| {
                seen.0 = changed.iter().count();
            },
        );
        let camera = app.world_mut().spawn(AutoExposure::default()).id();
        app.update();
        app.update();
        assert_eq!(app.world().resource::<Seen>().0, 0, "settled");

        app.world_mut().entity_mut(camera).insert(SyncToRenderWorld::default());
        app.update();
        assert_eq!(app.world().resource::<Seen>().0, 1);
    }

    /// The offset is exactly the change of units: a luminance `L` seen by a
    /// camera at the reference EV100 meters at `log2(L * 2^-ev100 / 1.2)` in
    /// the settings' units and at `log2(L) + 3` in Bevy's.
    #[test]
    fn the_offset_converts_the_old_meter_to_absolute_ev100() {
        for l in [0.01f32, 1.0, 250.0, 40_000.0] {
            let old = (l * (-REFERENCE_EV100).exp2() / 1.2).log2();
            let new = l.log2() + 3.0;
            assert!((old + METERING_OFFSET - new).abs() < 1e-4, "L = {l}");
        }
    }
}
