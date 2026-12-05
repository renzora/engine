//! SSAO — the slice-2 piece of the `WorldEnvironment` reconcile. SSAO is now a
//! section of [`renzora_world_api::WorldEnvironment`] (`ssao`); [`reconcile_ssao`] drives
//! `ScreenSpaceAmbientOcclusion` from it.

use bevy::pbr::{ScreenSpaceAmbientOcclusion, ScreenSpaceAmbientOcclusionQualityLevel};
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// Legacy per-effect SSAO settings. Superseded by [`renzora_world_api::WorldEnvironment::ssao`];
/// kept (registered, no longer synced or shown in the inspector) so pre-unification
/// scenes still deserialize.
#[derive(Component, Clone, Debug, Reflect, Serialize, Deserialize)]
#[reflect(Component, Serialize, Deserialize)]
pub struct SsaoSettings {
    pub enabled: bool,
}

impl Default for SsaoSettings {
    fn default() -> Self {
        Self { enabled: true }
    }
}

/// Translate the authored [`renzora_world_api::SsaoQuality`] + custom counts into Bevy's
/// quality enum.
///
/// The `Custom` counts are clamped rather than passed through: Bevy multiplies
/// them into the per-pixel sample count of a full-resolution compute pass, so a
/// zero makes the pass produce nothing and a hand-edited scene file with a large
/// value stalls the GPU. The bounds match the ranges the inspector exposes.
fn quality_level(s: &renzora_world_api::SsaoSection) -> ScreenSpaceAmbientOcclusionQualityLevel {
    use ScreenSpaceAmbientOcclusionQualityLevel as Q;
    match s.quality {
        renzora_world_api::SsaoQuality::Low => Q::Low,
        renzora_world_api::SsaoQuality::Medium => Q::Medium,
        renzora_world_api::SsaoQuality::High => Q::High,
        renzora_world_api::SsaoQuality::Ultra => Q::Ultra,
        renzora_world_api::SsaoQuality::Custom => Q::Custom {
            slice_count: s.slice_count.clamp(1, 16),
            samples_per_slice_side: s.samples_per_slice_side.clamp(1, 8),
        },
    }
}

/// Slice-2 of the `WorldEnvironment` reconcile: drive SSAO on every routed
/// camera from `WorldEnvironment::ssao`.
///
/// Bevy's `ScreenSpaceAmbientOcclusion` has no "no-occlusion" value, so for now
/// this gates by **component presence** (insert when enabled, remove when not) —
/// "off" is therefore zero-cost (no SSAO compute). SSAO's pipeline key reads the
/// component directly (in sync with the bind group), so this toggle should not
/// hit the contact-shadows specialization race; if GPU testing shows otherwise,
/// it escalates to the resident white-AO gate.
///
/// **Solari stands SSAO down.** A camera carrying [`renzora_render_api::SolariLit`] gets no
/// SSAO whatever the section says: Solari traces its own ambient occlusion, so
/// screen-space AO on top only darkens every corner a second time, and costs a
/// full-resolution compute pass for it. The section keeps its value, so turning
/// Solari off (or running on a GPU that cannot trace) brings SSAO back.
///
/// **SSIL stands it down too**, for the same reason: its occlusion term dims
/// the ambient light neighbours block, so SSAO on top darkened corners twice
/// and cost 0.6 ms of GPU a frame on the Bistro. Turning SSIL off brings SSAO
/// back the same way.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn reconcile_ssao(
    mut commands: Commands,
    sources: Query<Ref<renzora_world_api::WorldEnvironment>>,
    routing: Res<renzora_scene_api::EffectRouting>,
    stood_down: Query<(), Or<(With<renzora_render_api::SolariLit>, With<renzora_render_api::SsilLit>)>>,
    gained: Query<(), Or<(Added<renzora_render_api::SolariLit>, Added<renzora_render_api::SsilLit>)>>,
    mut lost_solari: RemovedComponents<renzora_render_api::SolariLit>,
    mut lost_ssil: RemovedComponents<renzora_render_api::SsilLit>,
    mut lost_sources: RemovedComponents<renzora_world_api::WorldEnvironment>,
) {
    let routing_changed = routing.is_changed();
    let lost: Vec<Entity> = lost_solari.read().chain(lost_ssil.read()).collect();
    let source_gone = lost_sources.read().next().is_some();
    for (target, source_list) in routing.iter() {
        let Some(env) = source_list.iter().find_map(|&s| sources.get(s).ok()) else {
            // No environment for this camera any more: the scene that had one
            // was closed, or its environment deleted. Its SSAO goes too, as
            // bloom's and SSR's do. Left alone, the last scene's SSAO kept
            // running on the camera: 0.9 ms of GPU a frame in an empty scene.
            if routing_changed || source_gone {
                if let Ok(mut ec) = commands.get_entity(*target) {
                    ec.remove::<ScreenSpaceAmbientOcclusion>();
                }
            }
            continue;
        };
        let stand_down_changed = gained.contains(*target) || lost.contains(target);
        if !routing_changed && !env.is_changed() && !stand_down_changed {
            continue;
        }
        let Ok(mut ec) = commands.get_entity(*target) else {
            continue;
        };
        if env.ssao.enabled && !stood_down.contains(*target) {
            ec.insert(ScreenSpaceAmbientOcclusion {
                quality_level: quality_level(&env.ssao),
                // Negative thickness would push the occlusion test in front of
                // the surface; the inspector clamps, but scenes are hand-editable.
                constant_object_thickness: env.ssao.constant_object_thickness.max(0.0),
                // New in Bevy 0.20 (the sample distance was fixed before). Not
                // exposed yet, so it keeps Bevy's default and looks as it did.
                ..default()
            });
        } else {
            ec.remove::<ScreenSpaceAmbientOcclusion>();
        }
    }
}

#[derive(Default)]
pub struct SsaoPlugin;

impl Plugin for SsaoPlugin {
    fn build(&self, app: &mut App) {
        info!("[runtime] SsaoPlugin");
        app.register_type::<SsaoSettings>();
        app.add_systems(Update, reconcile_ssao);
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> (App, Entity) {
        let mut app = App::new();
        app.add_systems(Update, reconcile_ssao);
        let env = app.world_mut().spawn(renzora_world_api::WorldEnvironment::default()).id();
        let camera = app.world_mut().spawn_empty().id();
        app.insert_resource(renzora_scene_api::EffectRouting {
            routes: vec![(camera, vec![env])],
        });
        (app, camera)
    }

    fn has_ssao(app: &App, camera: Entity) -> bool {
        app.world().get::<ScreenSpaceAmbientOcclusion>(camera).is_some()
    }

    /// Solari traces its own occlusion: a ray-traced camera gets no SSAO, and
    /// gets it back the moment Solari stops lighting it, with the section
    /// untouched in between.
    #[test]
    fn solari_stands_ssao_down_and_hands_it_back() {
        let (mut app, camera) = app();
        app.update();
        assert!(has_ssao(&app, camera), "SSAO is on by default");

        app.world_mut().entity_mut(camera).insert(renzora_render_api::SolariLit);
        app.update();
        assert!(!has_ssao(&app, camera), "Solari should stand SSAO down");

        app.world_mut().entity_mut(camera).remove::<renzora_render_api::SolariLit>();
        app.update();
        assert!(has_ssao(&app, camera), "SSAO should come back without Solari");
    }

    /// SSIL's occlusion term does SSAO's job: a camera drawing SSIL gets no
    /// SSAO, and gets it back when SSIL stops.
    #[test]
    fn ssil_stands_ssao_down_and_hands_it_back() {
        let (mut app, camera) = app();
        app.update();
        assert!(has_ssao(&app, camera));

        app.world_mut().entity_mut(camera).insert(renzora_render_api::SsilLit);
        app.update();
        assert!(!has_ssao(&app, camera), "SSIL should stand SSAO down");

        app.world_mut().entity_mut(camera).remove::<renzora_render_api::SsilLit>();
        app.update();
        assert!(has_ssao(&app, camera), "SSAO should come back without SSIL");
    }

    /// A camera left with no environment (its scene closed, or the
    /// environment deleted) drops the SSAO that environment gave it.
    #[test]
    fn ssao_goes_with_the_environment() {
        let (mut app, camera) = app();
        app.update();
        assert!(has_ssao(&app, camera));

        let env = app.world().resource::<renzora_scene_api::EffectRouting>().routes[0].1[0];
        app.world_mut().despawn(env);
        app.update();
        assert!(!has_ssao(&app, camera), "the deleted environment's SSAO stayed on");
    }
}
