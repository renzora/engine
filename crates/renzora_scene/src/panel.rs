//! Opening a scene file in a document tab, for `OpenScenePathRequested` (the
//! top bar's scene switcher, the asset browser's double-click).
//!
//! The Scenes panel that once shared this module is gone; its list moved into
//! the scene switcher (`renzora_shell::scene_switcher`).

use bevy::prelude::*;
use renzora_project_api::CurrentProject;
use renzora_camera::OrbitCameraState;
use renzora_engine::scene_io;

pub(crate) fn open_scene(world: &mut World, path: &std::path::Path) {
    let relative = world
        .get_resource::<CurrentProject>()
        .and_then(|p| p.make_relative(path));

    // If a tab already has this scene open, just activate it.
    if let Some(ref rel) = relative {
        let existing_idx = world
            .get_resource::<renzora_shell_api::DocumentTabState>()
            .and_then(|ts| {
                ts.tabs
                    .iter()
                    .position(|t| t.scene_path.as_deref() == Some(rel.as_str()))
            });
        if let Some(idx) = existing_idx {
            if let Some(mut project) = world.get_resource_mut::<CurrentProject>() {
                if project.config.editor_last_scene.as_deref() != Some(rel.as_str()) {
                    project.config.editor_last_scene = Some(rel.clone());
                    // Editor state only: `project.toml` does not hold it.
                    project.save_editor_state();
                }
            }
            let ids = world
                .get_resource_mut::<renzora_shell_api::DocumentTabState>()
                .and_then(|mut ts| ts.activate_tab(idx));
            if let Some((old_id, new_id)) = ids {
                world.insert_resource(renzora_project_api::TabSwitchRequest {
                    old_tab_id: old_id,
                    new_tab_id: new_id,
                });
            }
            return;
        }
    }

    // Otherwise: save the current tab's scene into its buffer, create a new
    // tab for this scene, and load it from disk. We perform the work inline
    // rather than firing a `TabSwitchRequest` because the target tab has no
    // buffer yet — the standard switch handler would reset to an empty scene.
    let old_tab_id = world
        .get_resource::<renzora_shell_api::DocumentTabState>()
        .and_then(|ts| ts.active_tab_id());

    if let Some(old_id) = old_tab_id {
        let scene_ron = scene_io::serialize_scene_to_string(world)
            .unwrap_or_else(|_| "(entities: {}, resources: {})".to_string());
        let (focus, distance, yaw, pitch) =
            if let Some(orbit) = world.get_resource::<OrbitCameraState>() {
                (
                    orbit.focus.to_array(),
                    orbit.distance,
                    orbit.yaw,
                    orbit.pitch,
                )
            } else {
                let def = OrbitCameraState::default();
                (def.focus.to_array(), def.distance, def.yaw, def.pitch)
            };
        let snapshot = renzora_project_api::TabSceneSnapshot {
            scene_ron,
            camera_focus: focus,
            camera_distance: distance,
            camera_yaw: yaw,
            camera_pitch: pitch,
        };
        if let Some(mut buffers) = world.get_resource_mut::<renzora_project_api::SceneTabBuffers>() {
            buffers.buffers.insert(old_id, snapshot);
        }
        // Pin assets the leaving tab's entities reference before they
        // despawn (see the `tab_asset_cache` module doc). Loaded world
        // partition cells are written back first: their edits live only in
        // the world.
        crate::world_partition::before_scene_despawn(world);
        crate::tab_asset_cache::pin_live_tab_handles(world, old_id);
    }

    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "Scene".into());
    if let Some(mut tabs) = world.get_resource_mut::<renzora_shell_api::DocumentTabState>() {
        let idx = tabs.add_tab(name, relative.clone());
        tabs.active_tab = idx;
    }

    crate::despawn_scene_entities(world);
    if let Some(mut orbit) = world.get_resource_mut::<OrbitCameraState>() {
        *orbit = OrbitCameraState::default();
    }
    scene_io::load_scene(world, path);
    crate::extract_orbit_from_scene_camera(world);

    if let (Some(rel), Some(mut project)) = (relative, world.get_resource_mut::<CurrentProject>()) {
        if project.config.editor_last_scene.as_deref() != Some(rel.as_str()) {
            project.config.editor_last_scene = Some(rel);
            project.save_editor_state();
        }
    }
}
