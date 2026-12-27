//! Builds the [`EffectRouting`] table each frame based on editor state.
//!
//! Routes (the same in edit AND play):
//! - viewport cameras ← [DefaultCamera entity, all non-camera entities], plus
//!   the [`FallbackCameraLook`] entity last when the scene has no 3D camera
//! - CameraPreviewMarker ← [previewing entity, all non-camera entities]
//!
//! Play mode is NOT a special routing case: in play, `renzora_camera` drives the
//! editor viewport camera onto the game camera's pose, so that already-routed
//! camera IS the in-panel game view and inherits every effect for free. Routing
//! never re-targets the authored scene camera (which used to add/remove effect
//! components every toggle — the source of the render-lifecycle crashes).
//!
//! Note: the UI authoring viewport mode reuses the editor camera as its
//! 3D backdrop (see `renzora_ui::game_ui::canvas`), so it inherits the
//! EditorCamera route — no dedicated UI canvas preview camera exists.

use bevy::prelude::*;
use renzora_scene_api::{
    DefaultCamera, EffectRouting, FallbackCameraLook, HideInHierarchy, SceneCamera, ViewportCamera,
};

use crate::camera_preview::{CameraPreviewMarker, CameraPreviewState};

/// Query alias for entities that can act as "global" effect sources — 3D scene
/// entities that might carry a `*Settings` component (e.g. the World
/// Environment entity).
///
/// Exclusions, all of which are things that never hold effect settings but DO
/// churn every frame (which rebuilt the routing table — and re-ran every
/// effect's sync — each frame, and even fed back on itself):
/// - `Without<Node>` — `bevy_ui` entities. Editor panels spawn named UI nodes
///   constantly; notably each **console log row** is a named `Node`, so logging
///   the routing rebuild spawned a row, which bumped the source count, which
///   rebuilt the routing, which logged again…
/// - `Without<HideInHierarchy>` — non-UI editor chrome (gizmos, preview rigs).
/// - [`renzora_engine::NotDrawnContent`] — meshes and sprites, which a running
///   game spawns and despawns constantly (and Live Link mirrors here); the same
///   exclusion the game's own routing makes, so the two agree.
type GlobalSourceQuery<'w, 's> = Query<
    'w,
    's,
    Entity,
    (
        Without<Camera>,
        With<Name>,
        Without<HideInHierarchy>,
        Without<Node>,
        renzora_engine::NotDrawnContent,
    ),
>;

/// Collects the global effect-source entities, sorted by a stable key.
///
/// Sorting makes the comparison in [`update_effect_routing`] order-independent
/// (a query's iteration order shuffles when any matched entity changes
/// archetype), so the routing table only rebuilds when the source *set* changes
/// rather than every frame.
fn collect_global_sources(non_camera_entities: &GlobalSourceQuery) -> Vec<Entity> {
    let mut sources: Vec<Entity> = non_camera_entities.iter().collect();
    sources.sort_unstable_by_key(|e| e.to_bits());
    sources
}

/// Populates [`EffectRouting`] based on current editor/play mode state.
pub fn update_effect_routing(
    mut routing: ResMut<EffectRouting>,
    viewport_cameras: Query<(Entity, &ViewportCamera)>,
    scene_cameras: Query<(Entity, Option<&DefaultCamera>, Has<Camera2d>), With<SceneCamera>>,
    fallback_look: Query<Entity, With<FallbackCameraLook>>,
    preview_cameras: Query<Entity, With<CameraPreviewMarker>>,
    preview_state: Option<Res<CameraPreviewState>>,
    non_camera_entities: GlobalSourceQuery,
) {
    let mut routes: Vec<(Entity, Vec<Entity>)> = Vec::new();
    let global_sources = collect_global_sources(&non_camera_entities);

    // Always route to the editor viewport cameras — in BOTH edit and play. The
    // in-panel game renderer is the persistent `game_view` camera, which is NOT a
    // routing target: it shares the primary viewport's baked sky + IBL directly
    // (see `game_view`). So play mode no longer re-targets routing at the authored
    // scene camera — which used to add/remove effect components (SSR/SSAO/TAA…) on
    // it every toggle and race the renderer. The editor cameras keep their effects
    // throughout play, so the primary keeps baking the sky/IBL the game view reads.
    //
    // Each effect's sync decides what to do per target: post-process effects
    // (bloom, AO, fog, tonemapping, TAA…) insert themselves per-camera, while the
    // spawn-time-fragile atmosphere/IBL only *update* the bake camera and share
    // their result to the rest via a Skybox.
    //
    // In play mode `renzora_camera` drives the editor viewport camera to the game
    // camera's pose, so it IS the in-panel game view — already routed here, so the
    // game inherits every effect (bloom / TAA / tonemapping / SSR / AO / live
    // atmosphere) for free, identical to the editor. No separate play camera.
    let default_cam = scene_cameras
        .iter()
        .find(|(_, dc, _)| dc.is_some())
        .or_else(|| scene_cameras.iter().next())
        .map(|(e, _, is_2d)| (e, is_2d));

    let mut sources = Vec::new();
    if let Some((src, _)) = default_cam {
        sources.push(src);
    }
    sources.extend(&global_sources);
    // Exposure and the rest of the picture live on a 3D scene camera. With none
    // (or only a 2D one, which never carries them) the viewport would keep
    // Bevy's indoor exposure and a World Environment's sun would wash it out.
    // Last, so an older scene's settings on the environment still win; and never
    // beside a 3D camera, where a missing setting is the user having removed it.
    if default_cam.is_none_or(|(_, is_2d)| is_2d) {
        sources.extend(fallback_look.iter());
    }

    // Sort the target cameras: the query order shuffles when the env-probe gating
    // toggles a component on the editor camera, which would otherwise reorder
    // `routes` and trip `is_changed()` every frame.
    let mut cams: Vec<Entity> = viewport_cameras.iter().map(|(e, _)| e).collect();
    cams.sort_unstable_by_key(|e| e.to_bits());
    for cam in cams {
        routes.push((cam, sources.clone()));
    }

    // Preview camera: always route from the previewing entity + globals
    if let Ok(preview_cam) = preview_cameras.single() {
        let previewing = preview_state.as_ref().and_then(|ps| ps.previewing);

        let mut sources = Vec::new();
        if let Some(src) = previewing {
            sources.push(src);
        }
        sources.extend(&global_sources);
        routes.push((preview_cam, sources));
    }

    if routing.routes != routes {
        routing.routes = routes;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sources routed to the one viewport camera.
    fn sources(app: &mut App) -> Vec<Entity> {
        app.update();
        app.world().resource::<EffectRouting>().routes[0].1.clone()
    }

    /// The stand-in look is routed exactly while there is no 3D scene camera,
    /// and after the environment, whose own settings win.
    #[test]
    fn the_fallback_look_stands_in_for_a_missing_3d_camera() {
        let mut app = App::new();
        app.init_resource::<EffectRouting>();
        app.add_systems(Update, update_effect_routing);
        app.world_mut().spawn(ViewportCamera(0));
        let look = app.world_mut().spawn((FallbackCameraLook, HideInHierarchy)).id();
        let environment = app.world_mut().spawn(Name::new("World Environment")).id();
        assert_eq!(sources(&mut app), [environment, look]);

        let flat = app.world_mut().spawn((SceneCamera, Camera2d)).id();
        assert_eq!(sources(&mut app), [flat, environment, look]);
        app.world_mut().despawn(flat);

        let camera = app.world_mut().spawn((SceneCamera, Camera3d::default())).id();
        assert_eq!(sources(&mut app), [camera, environment]);

        app.world_mut().despawn(camera);
        assert_eq!(sources(&mut app), [environment, look]);
    }
}
