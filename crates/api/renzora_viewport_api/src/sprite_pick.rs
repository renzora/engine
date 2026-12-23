//! Which sprite a 2D point lands on, as the viewport draws it.
//!
//! One definition for everything that picks a sprite under the cursor: the
//! editor's click selection (`renzora_gizmo`) and the viewport's drop targets
//! (`renzora_viewport`), two crates that do not link. They had a copy each,
//! and the drop's copy only knew sprites with a `custom_size`: a sprite sized
//! by its image was invisible to it, so a shader dropped on a crate landed on
//! the floor tile behind it, while clicking the same spot selected the crate.

use bevy::prelude::*;

/// A sprite's drawn size in world units: `custom_size` when set, else the
/// atlas sub-region it shows (`rect`), else its image's pixel size. `None`
/// while the image is still loading or when none is bound, since there is
/// then nothing on screen to hit.
pub fn sprite_size(sprite: &Sprite, images: &Assets<Image>) -> Option<Vec2> {
    if let Some(custom) = sprite.custom_size {
        return Some(custom);
    }
    if let Some(rect) = sprite.rect {
        return Some(rect.size());
    }
    let image = images.get(&sprite.image)?;
    Some(image.size_f32())
}

/// Whether a sprite is pixel art: its image is sampled nearest-pixel, which is
/// how a project with the Nearest 2D image filter (the default) loads every
/// sprite. Pixel art only looks right at whole-pixel scales and the same scale
/// on both axes, so the 2D selection handles scale such a sprite evenly instead
/// of stretching it.
pub fn is_pixel_art(sprite: &Sprite, images: &Assets<Image>) -> bool {
    use bevy::image::{ImageFilterMode, ImageSampler};
    images.get(&sprite.image).is_some_and(|image| {
        matches!(&image.sampler, ImageSampler::Descriptor(d) if d.mag_filter == ImageFilterMode::Nearest)
    })
}

/// The size of the picture a sprite shows, in pixels: its `rect`, else its
/// whole image. `None` while the image is loading.
pub fn native_size(sprite: &Sprite, images: &Assets<Image>) -> Option<Vec2> {
    if let Some(rect) = sprite.rect {
        return Some(rect.size());
    }
    images.get(&sprite.image).map(|i| i.size_f32())
}

/// The sprite's alpha at `local`, a point relative to the sprite's centre and
/// already rotated into its frame. `None` when the image is not loaded (the
/// caller should then trust the box alone) or the point is outside the sprite.
/// Honours `flip_x` / `flip_y` and `rect`, so the answer matches what is drawn.
pub fn sprite_alpha_at(sprite: &Sprite, images: &Assets<Image>, local: Vec2, sprite_size: Vec2) -> Option<f32> {
    let image = images.get(&sprite.image)?;
    let img_size = image.size_f32();
    if img_size.x <= 0.0 || img_size.y <= 0.0 || sprite_size.x <= 0.0 || sprite_size.y <= 0.0 {
        return None;
    }

    // Local position to UV (0..1). World Y is up, texture Y is down.
    let mut u = local.x / sprite_size.x + 0.5;
    let mut v = 0.5 - local.y / sprite_size.y;
    if sprite.flip_x {
        u = 1.0 - u;
    }
    if sprite.flip_y {
        v = 1.0 - v;
    }
    if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
        return None;
    }

    // UV to texture pixel, inside `rect` when the sprite shows only part of
    // the image.
    let (tex_x, tex_y) = if let Some(rect) = sprite.rect {
        (rect.min.x + u * rect.width(), rect.min.y + v * rect.height())
    } else {
        (u * img_size.x, v * img_size.y)
    };
    let px = (tex_x as u32).min((img_size.x as u32).saturating_sub(1));
    let py = (tex_y as u32).min((img_size.y as u32).saturating_sub(1));
    image.get_color_at(px, py).ok().map(|c| c.alpha())
}

/// `point` (2D world space) in the sprite's own rotated frame, with the
/// sprite's size, when it is inside the sprite's box. `None` outside it.
fn point_in_box(
    sprite: &Sprite,
    transform: &GlobalTransform,
    images: &Assets<Image>,
    point: Vec2,
) -> Option<(Vec2, Vec2)> {
    let size = sprite_size(sprite, images)?;
    if size.x <= 0.0 || size.y <= 0.0 {
        return None;
    }
    // 2D scenes rotate only about z, so the euler z is exact for them.
    let angle = transform.rotation().to_euler(EulerRot::XYZ).2;
    let local = Rot2::radians(-angle) * (point - transform.translation().truncate());
    let half = size * 0.5;
    (local.x.abs() <= half.x && local.y.abs() <= half.y).then_some((local, size))
}

/// Whether `point` (2D world space) lands on the sprite: inside its box in its
/// own rotated frame, and not on a fully transparent pixel, so clicking the
/// empty corner of a round sprite reaches whatever is behind it. While the
/// image loads, the box alone decides, so a sprite is never unclickable.
pub fn sprite_hit(sprite: &Sprite, transform: &GlobalTransform, images: &Assets<Image>, point: Vec2) -> bool {
    point_in_box(sprite, transform, images, point).is_some_and(|(local, size)| {
        sprite_alpha_at(sprite, images, local, size).is_none_or(|alpha| alpha > 0.0)
    })
}

/// Whether `point` (2D world space) is inside the sprite's rotated box,
/// transparent pixels included. A click falls back to this when
/// [`sprite_hit`] finds nothing at all, so a thin outline can be selected by
/// its empty middle.
pub fn sprite_box_hit(sprite: &Sprite, transform: &GlobalTransform, images: &Assets<Image>, point: Vec2) -> bool {
    point_in_box(sprite, transform, images, point).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::RenderAssetUsages;
    use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

    /// A `w` x `h` image, opaque except for its left column.
    fn image(images: &mut Assets<Image>, w: u32, h: u32) -> Handle<Image> {
        let mut image = Image::new_fill(
            Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            TextureDimension::D2,
            &[255, 255, 255, 255],
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::all(),
        );
        for y in 0..h {
            image.set_color_at(0, y, Color::NONE).unwrap();
        }
        images.add(image)
    }

    fn at(x: f32, y: f32) -> GlobalTransform {
        GlobalTransform::from_translation(Vec3::new(x, y, 1.0))
    }

    /// The crate in the bug report: no `custom_size`, so its size comes from
    /// its 16x24 image.
    #[test]
    fn a_sprite_sized_by_its_image_is_hit() {
        let mut images = Assets::<Image>::default();
        let sprite = Sprite::from_image(image(&mut images, 16, 24));
        let gt = at(100.0, 50.0);
        assert!(sprite_hit(&sprite, &gt, &images, Vec2::new(100.0, 50.0)));
        assert!(sprite_hit(&sprite, &gt, &images, Vec2::new(105.0, 61.0)), "inside the 24-tall box");
        assert!(!sprite_hit(&sprite, &gt, &images, Vec2::new(100.0, 63.0)), "above it");
    }

    #[test]
    fn a_transparent_pixel_is_not_a_hit() {
        let mut images = Assets::<Image>::default();
        let sprite = Sprite::from_image(image(&mut images, 16, 16));
        // The left column is clear: x = -7.9 relative to the centre.
        assert!(!sprite_hit(&sprite, &at(0.0, 0.0), &images, Vec2::new(-7.9, 0.0)));
        assert!(sprite_hit(&sprite, &at(0.0, 0.0), &images, Vec2::new(-6.5, 0.0)));
    }

    /// The box counts the clear pixels `sprite_hit` lets through, turns with
    /// the sprite, and still ends at its edge.
    #[test]
    fn a_transparent_pixel_is_inside_the_box() {
        let mut images = Assets::<Image>::default();
        let sprite = Sprite::from_image(image(&mut images, 16, 24));
        let gt = at(0.0, 0.0);
        assert!(!sprite_hit(&sprite, &gt, &images, Vec2::new(-7.9, 0.0)));
        assert!(sprite_box_hit(&sprite, &gt, &images, Vec2::new(-7.9, 0.0)));
        assert!(!sprite_box_hit(&sprite, &gt, &images, Vec2::new(-8.1, 0.0)));
        // A quarter turn swaps the 16 and 24 pixel sides.
        let turned =
            GlobalTransform::from(Transform::from_rotation(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2)));
        assert!(sprite_box_hit(&sprite, &turned, &images, Vec2::new(11.0, 0.0)));
        assert!(!sprite_box_hit(&sprite, &turned, &images, Vec2::new(0.0, 11.0)));
    }

    #[test]
    fn custom_size_wins_over_the_image() {
        let mut images = Assets::<Image>::default();
        let mut sprite = Sprite::from_image(image(&mut images, 16, 16));
        sprite.custom_size = Some(Vec2::new(64.0, 64.0));
        assert!(sprite_hit(&sprite, &at(0.0, 0.0), &images, Vec2::new(30.0, 30.0)));
    }

    #[test]
    fn an_unloaded_image_is_no_target() {
        let images = Assets::<Image>::default();
        let sprite = Sprite::from_image(Handle::default());
        assert!(!sprite_hit(&sprite, &at(0.0, 0.0), &images, Vec2::ZERO));
    }
}
