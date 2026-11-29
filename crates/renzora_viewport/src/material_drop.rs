//! Drag-and-drop material application — when the user drags a `.material`
//! from the asset browser onto a mesh in the viewport, apply it to that mesh.
//!
//! On pointer release over the viewport, raycasts against scene meshes under
//! the pointer and inserts/updates `MaterialRef` on the nearest hit entity.

use std::path::PathBuf;

use bevy::ecs::system::SystemState;
use bevy::picking::mesh_picking::ray_cast::{MeshRayCast, MeshRayCastSettings};
use bevy::prelude::*;

use renzora_scene_api::EditorCamera;
use renzora_project_api::CurrentProject;
use renzora_material_api::MaterialTarget;
use renzora_shader::material::material_ref::MaterialRef;
use renzora_shader::material::resolver::MaterialResolved;

use crate::ViewportState;

/// A hand-written `.wgsl` or `.wesl` is a material in its own right: the
/// resolver turns one into a `CodeShaderMaterial`, so it drops onto a mesh
/// like a `.material`.
pub(crate) const MATERIAL_EXTENSIONS: &[&str] = &["material", "wgsl", "wesl"];

/// Commit a material drop — raycast for the mesh under `screen_pos` and apply the
/// `.material`. Shared by the egui drop check and the native bevy_ui drop
/// (`drop_target::commit_viewport_drop`). `screen_pos` / `vp_rect` are in window
/// logical pixels.
pub(crate) fn commit_material_drop(
    world: &mut World,
    screen_pos: Vec2,
    vp_rect: Rect,
    path: PathBuf,
) {
    // An effect shader shares the `.wesl` extension but is not a material:
    // put on a mesh it crashes wgpu. Whatever routed it here, it goes to the
    // Post Process list instead.
    if renzora_render_api::is_effect_file(&path) {
        crate::effect_drop::commit_effect_drop(world, path);
        return;
    }
    // A Sprite material lands on the sprite under the pointer, which only the
    // 2D view arms a drop for; anything else on the mesh a ray hits.
    let picked = match MaterialTarget::of_file(&path) {
        Some(MaterialTarget::Sprite) => crate::sprite_drop::cursor_to_world_2d(world, screen_pos, vp_rect)
            .and_then(|p| crate::sprite_drop::sprite_at(world, p, false)),
        _ => pick_mesh_under_pointer(world, screen_pos, vp_rect),
    };
    let Some(entity) = picked else {
        info!("[material_drop] Nothing under the pointer can wear it; ignoring drop");
        return;
    };
    apply_material_to_entity(world, entity, path);
}

/// Raycast against scene meshes to find the closest entity under the given
/// viewport-space pointer position (window logical pixels).
pub(crate) fn pick_mesh_under_pointer(
    world: &mut World,
    screen_pos: Vec2,
    viewport_rect: Rect,
) -> Option<Entity> {
    let mut state: SystemState<(
        MeshRayCast,
        Query<(&Camera, &GlobalTransform), With<EditorCamera>>,
        Res<ViewportState>,
    )> = SystemState::new(world);
    let (mut ray_cast, camera_q, vp_state) = state.get_mut(world).unwrap();

    let (camera, camera_transform) = camera_q.iter().next()?;

    let vp_x = screen_pos.x - viewport_rect.min.x;
    let vp_y = screen_pos.y - viewport_rect.min.y;
    let render_x = vp_x / viewport_rect.width() * vp_state.current_size.x as f32;
    let render_y = vp_y / viewport_rect.height() * vp_state.current_size.y as f32;

    let ray = camera
        .viewport_to_world(camera_transform, Vec2::new(render_x, render_y))
        .ok()?;

    let hits = ray_cast.cast_ray(
        ray,
        &MeshRayCastSettings {
            early_exit_test: &|_| false,
            ..MeshRayCastSettings::default()
        },
    );

    hits.iter().next().map(|(entity, _)| *entity)
}

/// Insert or update `MaterialRef` on `entity` with the given `.material` path.
/// Also removes `MaterialResolved` so the resolver re-processes the entity
/// and picks up the new material on the next frame.
fn apply_material_to_entity(world: &mut World, entity: Entity, abs_path: PathBuf) {
    if world.get_entity(entity).is_err() {
        warn!(
            "[material_drop] Target entity {:?} no longer exists",
            entity
        );
        return;
    }

    let asset_path = if let Some(project) = world.get_resource::<CurrentProject>() {
        project.make_asset_relative(&abs_path)
    } else {
        abs_path.to_string_lossy().to_string()
    };

    let before = world.get::<MaterialRef>(entity).cloned();
    world.entity_mut(entity).remove::<MaterialResolved>();
    if let Some(mut mr) = world.get_mut::<MaterialRef>(entity) {
        mr.0 = asset_path.clone();
    } else {
        world
            .entity_mut(entity)
            .insert(MaterialRef(asset_path.clone()));
    }
    // Undo and redo re-resolve too, so the mesh shows the material they put back.
    fn reresolve(w: &mut World, e: Entity) {
        if let Ok(mut em) = w.get_entity_mut(e) {
            em.remove::<MaterialResolved>();
        }
    }
    renzora_undo::record_component_change(world, entity, before, "Drop material", Some(reresolve));

    info!(
        "[material_drop] Applied '{}' to entity {:?}",
        asset_path, entity
    );
}
