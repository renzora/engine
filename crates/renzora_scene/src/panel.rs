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

    // Otherwise: keep the live scene for its own tab, create a new tab for
    // this scene, and load it from disk. The work is done here rather than
    // through a `TabSwitchRequest` so the tab and its scene arrive together.
    //
    // Kept under the live scene's tab, not the active one: with a material or
    // script tab in front, the active tab is not the one the scene belongs to.
    let live = world.get_resource::<crate::LiveSceneTab>().and_then(|l| l.0);
    let active = world
        .get_resource::<renzora_shell_api::DocumentTabState>()
        .and_then(|ts| ts.active_tab_id());
    if let Some(old_id) = live.or(active) {
        if crate::tab_kind(world, old_id) == Some(renzora_shell_api::DocTabKind::Scene) {
            crate::save_live_scene(world, old_id);
        }
    }

    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "Scene".into());
    if let Some(mut tabs) = world.get_resource_mut::<renzora_shell_api::DocumentTabState>() {
        let idx = tabs.add_tab(name, relative.clone());
        tabs.active_tab = idx;
        let live = tabs.active_tab_id();
        world.insert_resource(crate::LiveSceneTab(live));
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
