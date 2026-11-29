//! A 2D game camera that follows something.
//!
//! Put [`CameraFollow2d`] on a Camera 2D and name the entity to follow. While
//! the game runs, the camera keeps that entity in view: it eases toward it at
//! the follow speed, lets it wander inside a dead zone before moving at all,
//! shifts the view by an offset (look-ahead room above a platformer's hero),
//! and stays inside the level limits when they are on, so the view never shows
//! past the level's edge.
//!
//! Every 2D game wanted this and each wrote it as a script. Arcane Rush's is the
//! model for the details that are easy to get wrong:
//!
//! - **The exact position is kept apart from the drawn one.** With pixel snap
//!   on, the camera is drawn at whole pixels so pixel art never shimmers, but
//!   the follow keeps its unrounded position. Reading back the rounded one
//!   stalled the ease near the target and then jumped a pixel at a time.
//! - **The ease is frame-rate independent** (`1 - e^(-speed * dt)`), so the
//!   camera feels the same at 30 and 144 fps.
//! - **The first frame snaps** to the target instead of sweeping in from
//!   wherever the camera was saved.
//!
//! The camera's position is the top-left of its view (the engine's 2D
//! convention), and the view is its render target's size times its zoom, so
//! the follow centres correctly at any resolution and any zoom.
//!
//! It only moves the camera while the game runs. In the editor the camera is
//! scene data, and moving it there would rewrite the saved scene.
//!
//! The crate also holds [`Parallax2d`], background layers that scroll at their
//! own rate behind that camera (see `parallax`).

mod parallax;
mod systems;

pub use parallax::{layer_position, repeat_span, Parallax2d};

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// Follow an entity with this Camera 2D. See the crate docs.
#[derive(Component, Reflect, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[reflect(Component, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CameraFollow2d {
    /// `Name` of the entity to follow. Empty follows nothing.
    pub target: String,
    /// How quickly the camera catches up, per second. Higher is snappier;
    /// 0 sticks to the target exactly.
    pub follow_speed: f32,
    /// Half-size of the box around the view's centre the target can move in
    /// without the camera moving, in world units. Zero follows every step.
    pub dead_zone: Vec2,
    /// Added to the target's position, in world units. `(0, 32)` keeps the
    /// target below the centre, with more room above it.
    pub offset: Vec2,
    /// Draw the camera at whole pixels, for pixel art.
    pub pixel_snap: bool,
    /// Keep the view inside [`Self::limit_min`] to [`Self::limit_max`].
    pub limits: bool,
    /// Bottom-left corner of the limits, in world units (y up).
    pub limit_min: Vec2,
    /// Top-right corner of the limits, in world units (y up).
    pub limit_max: Vec2,
}

impl Default for CameraFollow2d {
    fn default() -> Self {
        Self {
            target: String::new(),
            follow_speed: 8.0,
            dead_zone: Vec2::ZERO,
            offset: Vec2::ZERO,
            pixel_snap: false,
            limits: false,
            // A 1080p game area at the origin, which is where the engine's 2D
            // camera starts; the editor fits it to the real one on add.
            limit_min: Vec2::new(0.0, -1080.0),
            limit_max: Vec2::new(1920.0, 0.0),
        }
    }
}

/// Where the follow has got to, unrounded. Kept off the saved component: it is
/// state of one run, and the first frame of the next starts by snapping.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct CameraFollowState {
    /// The view centre the follow is at, before pixel snap.
    pub centre: Option<Vec2>,
    /// The entity the target name resolved to, re-resolved if it goes away
    /// or the name changes.
    pub resolved: Option<(Entity, u64)>,
}

#[derive(Default)]
pub struct Camera2dFollowPlugin;

impl Plugin for Camera2dFollowPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<CameraFollow2d>();
        app.add_systems(PostUpdate, systems::follow.before(TransformSystems::Propagate));
        // Parallax layers read where the follow put the camera this frame.
        parallax::register(app);
    }
}

pub use systems::{clamp_to_limits, step_follow};
