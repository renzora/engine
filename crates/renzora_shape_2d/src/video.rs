//! A Shape 2D with a video player on the same entity is filled with the video.
//!
//! The frame is handed over as the shape's [`ShapeTexture`], so it lies on the
//! shape the way its texture would: repeated every `texture_size`, slid by
//! `texture_offset`. Make the texture size the shape's size for one picture
//! across it. Only the contract is read here; without the video plugin there
//! is never a frame to show.

use bevy::prelude::*;
use renzora_ui_api::shape::{Shape2d, ShapeTexture};
use renzora_video_api::VideoFrame;

/// The shape's texture is its video's, so it is taken away with the video and
/// a texture set by anything else is left alone.
#[derive(Component)]
struct VideoTexture;

pub(crate) fn register(app: &mut App) {
    app.add_systems(PostUpdate, show_videos.before(crate::ShapeBuildSet));
}

fn show_videos(
    mut commands: Commands,
    playing: Query<(Entity, &VideoFrame, Option<&ShapeTexture>), With<Shape2d>>,
    stopped: Query<Entity, (With<VideoTexture>, Without<VideoFrame>)>,
) {
    for (entity, frame, texture) in &playing {
        if texture.is_none_or(|t| t.0 != frame.image) {
            commands.entity(entity).insert((ShapeTexture(frame.image.clone()), VideoTexture));
        }
    }
    for entity in &stopped {
        commands.entity(entity).try_remove::<(ShapeTexture, VideoTexture)>();
    }
}
