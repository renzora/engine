//! Video playback: a [`VideoPlayer`]'s file decoded onto its [`VideoFrame`].
//!
//! Decoding is the platform's own (`platform`), on a thread per video
//! (`decode`); this crate keeps the time and writes each frame that falls due
//! into the frame's image (`systems`). What shows the video is not here: a
//! Shape 2D, a sprite or a UI box reads `VideoFrame` through the contract,
//! `renzora_video_api`.
//!
//! The picture only. A video's sound needs its own clock to be kept in step
//! with, and comes later.

mod decode;
mod platform;
mod systems;

use bevy::prelude::*;

pub use renzora_video_api::{is_video_path, VideoFrame, VideoPlayer, VIDEO_EXTENSIONS};

#[derive(Default)]
pub struct VideoPlugin;

impl Plugin for VideoPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<VideoPlayer>();
        systems::register(app);
    }
}
