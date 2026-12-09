//! Parallax layers: backgrounds that scroll slower (or faster) than the world.
//!
//! Put [`Parallax2d`] on a sprite. While the game runs, the layer moves with
//! the camera by `1 - scroll_scale`: at a scale of 1 it is part of the world,
//! at 0 it is pinned to the screen (a sky), and in between it drifts behind,
//! which is what reads as depth. Auto-scroll adds a steady drift of its own
//! (clouds, a conveyor of stars), and repeat tiles the sprite endlessly along
//! an axis so a background never runs out.
//!
//! The layer is where it was placed when the camera's view starts at the world
//! origin, which is where the engine's 2D camera starts, so laying a level out
//! inside the game area in the editor shows the first screen as it will look.
//! The editor shows layers where they were placed and moves nothing; repeat
//! copies are drawn there too, so a tiled backdrop can be judged by eye.
//!
//! Repeat copies are children of the layer, rebuilt from its sprite whenever
//! the sprite or the number of copies a view needs changes. They are hidden
//! from the Hierarchy and never saved; each load builds them again.

use std::hash::{Hash, Hasher};

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use renzora_project_api::{EditorSession, PlayModeState};
use renzora_scene_api::{EditorCamera2d, HideInHierarchy};

/// A parallax background layer. See the module docs.
#[derive(Component, Reflect, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[reflect(Component, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Parallax2d {
    /// How much of the camera's movement the layer follows, per axis. 1 moves
    /// with the world, 0 stays on screen, 0.5 drifts at half speed. Above 1 is
    /// a foreground layer passing in front faster than the world.
    pub scroll_scale: Vec2,
    /// A steady drift, in world units per second, added while the game runs.
    pub auto_scroll: Vec2,
    /// Tile the sprite endlessly along X.
    pub repeat_x: bool,
    /// Tile the sprite endlessly along Y.
    pub repeat_y: bool,
    /// The step between copies, in world units. Zero on an axis uses the
    /// sprite's own size, which suits a seamless image; a bigger step leaves
    /// gaps, for scattered hills or clouds.
    pub repeat_size: Vec2,
}

impl Default for Parallax2d {
    fn default() -> Self {
        Self {
            scroll_scale: Vec2::splat(0.5),
            auto_scroll: Vec2::ZERO,
            repeat_x: false,
            repeat_y: false,
            repeat_size: Vec2::ZERO,
        }
    }
}

/// Runtime state of one layer, never saved.
#[derive(Component, Clone, Copy, Debug, Default)]
struct ParallaxState {
    /// The layer's placed position, taken the first frame the game sees it.
    origin: Option<Vec2>,
    /// Auto-scroll travelled so far.
    scrolled: Vec2,
    /// What the current copies were built from: their count and the sprite.
    built: Option<(u32, u32, u64)>,
}

/// One repeat copy: its column and row in the grid of copies.
#[derive(Component, Clone, Copy, Debug)]
struct ParallaxCopy {
    i: u32,
    j: u32,
}

/// The most copies one axis may build. A tiny sprite in a zoomed-out view
/// would otherwise ask for thousands.
const MAX_COPIES_PER_AXIS: u32 = 64;

pub(crate) fn register(app: &mut App) {
    app.register_type::<Parallax2d>().add_systems(
        PostUpdate,
        (parallax, drop_orphan_copies)
            .chain()
            .after(crate::systems::follow)
            .before(TransformSystems::Propagate),
    );
}

/// Where a layer is drawn: its placed position, moved by the share of the
/// camera's travel it does not follow, plus its auto-scroll.
pub fn layer_position(origin: Vec2, camera_top_left: Vec2, scroll_scale: Vec2, scrolled: Vec2) -> Vec2 {
    origin + camera_top_left * (Vec2::ONE - scroll_scale) + scrolled
}

/// The copies one axis needs so a sprite of size `step` centred at `at` covers
/// `view_min..view_max`: how many, and which of them sits at `at` itself.
///
/// The copies start at the one whose left (or bottom) edge is the last at or
/// before the view's edge, and run on until the view is covered.
pub fn repeat_span(at: f32, step: f32, view_min: f32, view_max: f32) -> (u32, i64) {
    let d = (at - step * 0.5) - view_min;
    let own = (d / step).ceil() as i64;
    let count = (((view_max - view_min) / step).ceil() as u32 + 1).min(MAX_COPIES_PER_AXIS);
    (count, own)
}

/// The sprite's drawn size in world units, before the layer's scale.
fn sprite_size(sprite: &Sprite, images: &Assets<Image>) -> Option<Vec2> {
    if let Some(size) = sprite.custom_size {
        return Some(size);
    }
    if let Some(rect) = sprite.rect {
        return Some(rect.size());
    }
    images.get(&sprite.image).map(|i| i.size_f32())
}

fn sprite_key(sprite: &Sprite) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    sprite.image.id().hash(&mut h);
    format!("{:?}{:?}{:?}{}{}", sprite.rect, sprite.custom_size, sprite.color, sprite.flip_x, sprite.flip_y).hash(&mut h);
    h.finish()
}

type CameraQuery<'w, 's> = Query<
    'w,
    's,
    (&'static Camera, &'static Transform, &'static GlobalTransform, Has<ChildOf>, Has<EditorCamera2d>),
    // Isolated cameras draw something other than the scene (game UI drawn as
    // 2D has a `Camera2d` ordered above the game's), so the highest order
    // among them is not the view the background should follow.
    (With<Camera2d>, Without<renzora_scene_api::IsolatedCamera>),
>;

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn parallax(
    time: Res<Time>,
    session: Option<Res<EditorSession>>,
    play: Option<Res<PlayModeState>>,
    images: Res<Assets<Image>>,
    cameras: CameraQuery,
    mut layers: Query<
        (Entity, &Parallax2d, Option<&mut ParallaxState>, &mut Transform, Option<&Sprite>, Option<&Children>),
        Without<Camera2d>,
    >,
    mut copies: Query<(&ParallaxCopy, &mut Transform, &mut Visibility), (Without<Parallax2d>, Without<Camera2d>)>,
    mut commands: Commands,
) {
    let editing = session.is_some_and(|s| s.is_editor()) && !play.is_some_and(|p| p.is_in_play_mode());
    // The view: the editor's own 2D camera while editing, else the game's
    // active 2D camera with the highest order.
    let view = cameras
        .iter()
        .filter(|(camera, .., editor)| *editor == editing && camera.is_active)
        .max_by_key(|(camera, ..)| camera.order)
        .and_then(|(camera, transform, global, parented, _)| {
            // A root camera's Transform holds this frame's follow already; its
            // GlobalTransform is a frame old until propagation runs.
            let gt = if parented { *global } else { GlobalTransform::from(*transform) };
            let size = camera.logical_viewport_size()?;
            let tl = camera.viewport_to_world_2d(&gt, Vec2::ZERO).ok()?;
            let br = camera.viewport_to_world_2d(&gt, size).ok()?;
            Some((tl, tl.min(br), tl.max(br)))
        });
    let Some((top_left, view_min, view_max)) = view else { return };
    let dt = time.delta_secs();

    for (entity, layer, state, mut transform, sprite, children) in &mut layers {
        let mut state = state.map(|s| *s).unwrap_or_default();
        let at = if editing {
            transform.translation.truncate()
        } else {
            let origin = *state.origin.get_or_insert(transform.translation.truncate());
            state.scrolled += layer.auto_scroll * dt;
            let at = layer_position(origin, top_left, layer.scroll_scale, state.scrolled);
            if transform.translation.truncate() != at {
                transform.translation.x = at.x;
                transform.translation.y = at.y;
            }
            at
        };

        // Repeat copies, sized from the sprite and the layer's scale.
        let scale = transform.scale.truncate().abs().max(Vec2::splat(1e-4));
        let step = sprite.and_then(|s| sprite_size(s, &images)).map(|s| {
            let s = s * scale;
            Vec2::new(
                if layer.repeat_size.x > 0.0 { layer.repeat_size.x } else { s.x },
                if layer.repeat_size.y > 0.0 { layer.repeat_size.y } else { s.y },
            )
        });
        let repeating = (layer.repeat_x || layer.repeat_y) && step.is_some_and(|s| s.x > 0.5 && s.y > 0.5);
        let (Some(sprite), Some(step), true) = (sprite, step, repeating) else {
            if state.built.take().is_some() {
                for child in children.into_iter().flatten() {
                    if copies.contains(*child) {
                        commands.entity(*child).try_despawn();
                    }
                }
            }
            commands.entity(entity).try_insert(state);
            continue;
        };
        let (nx, ox) = if layer.repeat_x { repeat_span(at.x, step.x, view_min.x, view_max.x) } else { (1, 0) };
        let (ny, oy) = if layer.repeat_y { repeat_span(at.y, step.y, view_min.y, view_max.y) } else { (1, 0) };
        let key = (nx, ny, sprite_key(sprite));
        if state.built != Some(key) {
            for child in children.into_iter().flatten() {
                if copies.contains(*child) {
                    commands.entity(*child).try_despawn();
                }
            }
            for j in 0..ny {
                for i in 0..nx {
                    commands.spawn((
                        Name::new("Parallax Copy"),
                        HideInHierarchy,
                        sprite.clone(),
                        Transform::default(),
                        Visibility::Inherited,
                        ParallaxCopy { i, j },
                        ChildOf(entity),
                    ));
                }
            }
            state.built = Some(key);
        }
        for child in children.into_iter().flatten() {
            let Ok((copy, mut local, mut vis)) = copies.get_mut(*child) else { continue };
            let di = copy.i as i64 - ox;
            let dj = copy.j as i64 - oy;
            // Children sit in the layer's scaled space.
            let offset = Vec2::new(di as f32 * step.x, dj as f32 * step.y) / scale;
            if local.translation.truncate() != offset {
                local.translation.x = offset.x;
                local.translation.y = offset.y;
            }
            // The copy on top of the layer's own sprite would draw it twice.
            let want = if di == 0 && dj == 0 { Visibility::Hidden } else { Visibility::Inherited };
            if *vis != want {
                *vis = want;
            }
        }
        commands.entity(entity).try_insert(state);
    }
}

/// A copy whose layer lost its `Parallax2d` goes with it.
fn drop_orphan_copies(
    copies: Query<(Entity, &ChildOf), With<ParallaxCopy>>,
    layers: Query<(), With<Parallax2d>>,
    mut commands: Commands,
) {
    for (copy, parent) in &copies {
        if !layers.contains(parent.parent()) {
            commands.entity(copy).try_despawn();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scale_of_one_moves_with_the_world() {
        let p = layer_position(Vec2::new(10.0, 5.0), Vec2::new(300.0, -40.0), Vec2::ONE, Vec2::ZERO);
        assert_eq!(p, Vec2::new(10.0, 5.0));
    }

    #[test]
    fn a_scale_of_zero_stays_on_screen() {
        let cam = Vec2::new(300.0, -40.0);
        let p = layer_position(Vec2::new(10.0, 5.0), cam, Vec2::ZERO, Vec2::ZERO);
        assert_eq!(p - cam, Vec2::new(10.0, 5.0), "same place relative to the view");
    }

    #[test]
    fn half_scale_drifts_at_half_speed() {
        let p = layer_position(Vec2::ZERO, Vec2::new(200.0, 0.0), Vec2::splat(0.5), Vec2::ZERO);
        assert_eq!(p.x, 100.0);
    }

    #[test]
    fn at_the_origin_the_layer_is_where_it_was_placed() {
        let p = layer_position(Vec2::new(64.0, -32.0), Vec2::ZERO, Vec2::splat(0.3), Vec2::ZERO);
        assert_eq!(p, Vec2::new(64.0, -32.0));
    }

    /// The copies have to cover the whole view wherever the layer has drifted
    /// to, including far off screen after a long auto-scroll.
    #[test]
    fn repeat_copies_cover_the_view() {
        for at in [-5000.0, -37.0, 0.0, 50.0, 123.4, 9999.0] {
            let (step, lo, hi) = (100.0, 0.0, 320.0);
            let (count, own) = repeat_span(at, step, lo, hi);
            // Copy i is centred at at + (i - own) * step.
            let first_left = at + (0 - own) as f32 * step - step * 0.5;
            let last_right = at + (count as i64 - 1 - own) as f32 * step + step * 0.5;
            assert!(first_left <= lo, "at {at}: first copy starts at {first_left}");
            assert!(first_left > lo - step, "at {at}: no copy wasted off the left");
            assert!(last_right >= hi, "at {at}: last copy ends at {last_right}");
        }
    }

    #[test]
    fn copies_are_capped() {
        let (count, _) = repeat_span(0.0, 1.0, 0.0, 100_000.0);
        assert_eq!(count, MAX_COPIES_PER_AXIS);
    }
}
