//! Drag-and-drop image-to-sprite — when the user drags an image asset
//! from the asset browser onto the 2D viewport, either assign it to the
//! sprite under the pointer or spawn a new Sprite at the drop point.
//!
//! Sibling of `material_drop` for 3D meshes; gated on
//! `viewport_view == Two` so dropping an image in 3D doesn't try to
//! spawn a sprite where a model would be expected.

use std::path::PathBuf;

use bevy::ecs::system::SystemState;
use bevy::prelude::*;
use bevy::sprite::Sprite;

use renzora_scene_api::{EditorCamera2d, EditorLocked, HideInHierarchy, PaintedTile, SpriteImagePath};
use renzora_project_api::CurrentProject;

use crate::ViewportState;

/// Anything that loads as an `Image` makes a sprite, SVG included: the shared
/// list, so this drop target cannot drift from the texture slots again.
pub(crate) const IMAGE_EXTENSIONS: &[&str] = renzora_project_api::IMAGE_EXTENSIONS;

/// Commit an image-to-sprite drop at the given viewport-space pointer. Shared by
/// the egui drop check and the native bevy_ui drop
/// (`drop_target::commit_viewport_drop`). `screen_pos` / `vp_rect` are in window
/// logical pixels.
/// Project a window point over the viewport through the 2D editor camera to
/// world space. Shared by the sprite and material drops.
pub(crate) fn cursor_to_world_2d(world: &mut World, screen_pos: Vec2, vp_rect: Rect) -> Option<Vec2> {
    let mut state: SystemState<(
        Query<(&Camera, &GlobalTransform), With<EditorCamera2d>>,
        Res<ViewportState>,
    )> = SystemState::new(world);
    let (camera_q, vp_state) = state.get(world).ok()?;
    let (camera, cam_gt) = camera_q.single().ok()?;
    let vp_x = screen_pos.x - vp_rect.min.x;
    let vp_y = screen_pos.y - vp_rect.min.y;
    let image_size = vp_state.current_size.as_vec2();
    if image_size.x <= 0.0 || image_size.y <= 0.0 || vp_rect.width() <= 0.0 {
        return None;
    }
    let render_pos = Vec2::new(
        vp_x * image_size.x / vp_rect.width(),
        vp_y * image_size.y / vp_rect.height(),
    );
    camera.viewport_to_world_2d(cam_gt, render_pos).ok()
}

/// The sprite under a 2D world point, topmost Z winning: the same hit test
/// clicking uses ([`renzora_viewport_api::sprite_pick::sprite_hit`]), so a
/// drop lands on the sprite a click there would select. It once tested only
/// sprites with a `custom_size`, which skipped every sprite sized by its own
/// image and sent a shader dropped on a crate to the floor tile behind it.
///
/// `skip_tiles` leaves painted tilemap tiles out. On a painted level there is
/// a floor tile under every point, so a caller that only wants a hand-placed
/// sprite would otherwise always hit the floor.
///
/// Editor chrome (`HideInHierarchy`) is never a target. The Sprite Material
/// preview keeps a 640x640 sample sprite at the origin on a layer the viewport
/// does not draw, and every drop within 320 units of the origin hit it: the
/// drop "did nothing" because it had quietly retargeted that hidden sprite.
pub(crate) fn sprite_at(world: &mut World, point: Vec2, skip_tiles: bool) -> Option<Entity> {
    type Sprites<'w, 's> =
        Query<'w, 's, (Entity, &'static Sprite, &'static GlobalTransform, Has<PaintedTile>), Without<HideInHierarchy>>;
    type Locks<'w, 's> = (Query<'w, 's, &'static ChildOf>, Query<'w, 's, (), With<EditorLocked>>);
    let mut state: SystemState<(Sprites, Res<Assets<Image>>, Locks)> = SystemState::new(world);
    let (sprites, images, (parents, locked)) = state.get(world).ok()?;
    // Locked, or inside something locked: the same rule clicking follows, so
    // a drop passes through a locked tilemap to what is behind it.
    let is_locked = |entity: Entity| {
        std::iter::successors(Some(entity), |&e| parents.get(e).ok().map(|c| c.parent()))
            .any(|e| locked.contains(e))
    };
    let mut best: Option<(Entity, f32)> = None;
    for (entity, sprite, gt, is_tile) in &sprites {
        if (skip_tiles && is_tile) || is_locked(entity) {
            continue;
        }
        if renzora_viewport_api::sprite_pick::sprite_hit(sprite, gt, &images, point) {
            let pos = gt.translation();
            match best {
                None => best = Some((entity, pos.z)),
                Some((_, z)) if pos.z > z => best = Some((entity, pos.z)),
                _ => {}
            }
        }
    }
    best.map(|(e, _)| e)
}

pub(crate) fn commit_sprite_drop(
    world: &mut World,
    screen_pos: Vec2,
    vp_rect: Rect,
    abs_path: PathBuf,
) {
    // Asset path stored in components stays project-relative so it
    // survives moving the project to a different machine.
    let path_str = if let Some(project) = world.get_resource::<CurrentProject>() {
        project.make_asset_relative(&abs_path)
    } else {
        abs_path.to_string_lossy().to_string()
    };

    let Some(world_pos_2d) = cursor_to_world_2d(world, screen_pos, vp_rect) else {
        return;
    };
    // Tiles never take the image: dropping onto a painted floor places a new
    // sprite on it, which is what dropping a character into a level means.
    let hit_entity = sprite_at(world, world_pos_2d, true);

    if let Some(entity) = hit_entity {
        // Retarget the existing sprite's image — keeps the user's
        // chosen size/position so they can iterate quickly. Always
        // `insert` (replace) so the SpriteImagePath lifecycle observer
        // fires; in-place mutation via `Mut<>` doesn't trigger
        // observers.
        let before = world.get::<SpriteImagePath>(entity).cloned();
        if let Ok(mut em) = world.get_entity_mut(entity) {
            em.insert(SpriteImagePath(path_str));
        }
        // Undo re-inserts the old path, which the same observer rebinds.
        renzora_undo::record_component_change(world, entity, before, "Drop image", None);
    } else {
        // Spawn a fresh sprite at the drop point. Name from the file
        // stem so the hierarchy reads naturally; default size is a
        // visible square the user can resize via the corner handles.
        let name = abs_path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "Sprite".to_string());
        let world_pos = Vec3::new(world_pos_2d.x, world_pos_2d.y, 0.0);
        // `custom_size: None` → Bevy uses the source image's native
        // pixel dimensions for the sprite's world-space size. The
        // observer in `scene_io::on_sprite_image_path_inserted` also
        // sets this on path bind, so this is mostly defensive.
        world.spawn((
            Name::new(name),
            Transform::from_translation(world_pos),
            Sprite {
                color: Color::WHITE,
                custom_size: None,
                ..default()
            },
            SpriteImagePath(path_str),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::RenderAssetUsages;
    use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

    /// The scene from the report: a crate sized by its 16x24 image standing on
    /// a painted floor tile, positions as Arcane Rush has them. A material
    /// dropped on the crate went to the tile behind it, because the drop only
    /// knew sprites with a `custom_size`.
    fn crate_on_a_tile() -> (World, Entity, Entity) {
        let mut world = World::new();
        let mut images = Assets::<Image>::default();
        let crate_image = images.add(Image::new_fill(
            Extent3d { width: 16, height: 24, depth_or_array_layers: 1 },
            TextureDimension::D2,
            &[255, 255, 255, 255],
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::all(),
        ));
        world.insert_resource(images);
        let crate_sprite = world
            .spawn((
                Sprite::from_image(crate_image),
                GlobalTransform::from_translation(Vec3::new(141.39, -126.54, 1.0)),
            ))
            .id();
        let tile = world
            .spawn((
                Sprite { custom_size: Some(Vec2::splat(16.0)), ..default() },
                GlobalTransform::from_translation(Vec3::new(136.0, -120.0, 0.0)),
                PaintedTile,
            ))
            .id();
        (world, crate_sprite, tile)
    }

    #[test]
    fn a_drop_on_the_crate_lands_on_the_crate() {
        let (mut world, crate_sprite, _) = crate_on_a_tile();
        assert_eq!(sprite_at(&mut world, Vec2::new(141.0, -126.0), false), Some(crate_sprite));
        // Near the crate's top edge, where it overlaps the tile.
        assert_eq!(sprite_at(&mut world, Vec2::new(138.0, -116.0), false), Some(crate_sprite));
    }

    #[test]
    fn a_drop_on_the_tile_beside_the_crate_lands_on_the_tile() {
        let (mut world, _, tile) = crate_on_a_tile();
        // Inside the tile (128..144, -128..-112) but left of the crate
        // (133.4..149.4).
        assert_eq!(sprite_at(&mut world, Vec2::new(130.0, -120.0), false), Some(tile));
    }

    #[test]
    fn a_drop_passes_through_a_locked_parent_to_what_is_behind() {
        let (mut world, crate_sprite, tile) = crate_on_a_tile();
        let layer = world.spawn(EditorLocked).id();
        world.entity_mut(crate_sprite).insert(ChildOf(layer));
        assert_eq!(sprite_at(&mut world, Vec2::new(141.0, -126.0), false), Some(tile));
    }

    /// Image drops skip painted tiles, so dropping a character onto a floor
    /// places it instead of re-skinning the floor.
    #[test]
    fn an_image_drop_skips_the_tile() {
        let (mut world, crate_sprite, _) = crate_on_a_tile();
        assert_eq!(sprite_at(&mut world, Vec2::new(130.0, -120.0), true), None);
        assert_eq!(sprite_at(&mut world, Vec2::new(141.0, -126.0), true), Some(crate_sprite));
    }
}
