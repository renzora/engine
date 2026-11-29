//! Open a scene in the view it was made in: 2D for a 2D scene, 3D otherwise.
//!
//! The 2D/3D switch is not saved, and only the "2D Scene" starter set it, so
//! every scene opened in 3D, and a tilemap level opened as a few gizmos
//! floating over an empty 3D grid until the switch was found. When a scene
//! finishes loading the view is picked from it:
//!
//! - its camera decides first: the default camera, or else any scene camera,
//!   is 2D or 3D;
//! - with no camera, 2D content (sprites, 2D nodes) and no 3D meshes means 2D;
//! - anything else stays in 3D, which is also what an empty scene gets.
//!
//! Only on load: switching by hand afterwards sticks until the next scene.

use bevy::prelude::*;

use renzora_engine::scene_io::SceneLoaded;
use renzora_project_api::PlayModeState;
use renzora_scene_api::{DefaultCamera, HideInHierarchy, Node2d, SceneCamera};
use renzora_viewport_api::{ViewportSettings, ViewportView};

pub(crate) fn register(app: &mut App) {
    app.add_observer(pick_view_on_load);
}

fn pick_view_on_load(_loaded: On<SceneLoaded>, mut commands: Commands) {
    commands.queue(|world: &mut World| {
        if world.get_resource::<PlayModeState>().is_some_and(|p| p.is_in_play_mode()) {
            return;
        }
        let Some(view) = scene_view(world) else { return };
        if let Some(mut settings) = world.get_resource_mut::<ViewportSettings>() {
            if settings.viewport_view != view {
                settings.viewport_view = view;
            }
        }
    });
}

/// The view a loaded scene belongs in, or `None` to leave it as it is (a
/// scene with nothing to go by).
fn scene_view(world: &mut World) -> Option<ViewportView> {
    let camera_view = |world: &mut World, default_only: bool| {
        let mut q = world.query_filtered::<(Has<Camera2d>, Has<Camera3d>, Has<DefaultCamera>), With<SceneCamera>>();
        q.iter(world).filter(|(_, _, d)| *d || !default_only).find_map(|(two, three, _)| match (two, three) {
            (true, _) => Some(ViewportView::Two),
            (_, true) => Some(ViewportView::Three),
            _ => None,
        })
    };
    if let Some(v) = camera_view(world, true).or_else(|| camera_view(world, false)) {
        return Some(v);
    }
    let has_2d = world
        .query_filtered::<(), (Or<(With<Sprite>, With<Node2d>)>, Without<HideInHierarchy>)>()
        .iter(world)
        .next()
        .is_some();
    let has_3d = world
        .query_filtered::<(), (With<Mesh3d>, Without<HideInHierarchy>)>()
        .iter(world)
        .next()
        .is_some();
    match (has_2d, has_3d) {
        (true, false) => Some(ViewportView::Two),
        (_, true) => Some(ViewportView::Three),
        _ => None,
    }
}
