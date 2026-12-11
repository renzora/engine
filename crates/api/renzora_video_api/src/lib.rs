//! Video playback, as everything but the decoder sees it.
//!
//! Put a [`VideoPlayer`] on an entity and the engine's video plugin decodes
//! the file with the platform's own decoders, which use the GPU's video
//! hardware where there is any, and keeps a [`VideoFrame`] on the same entity
//! whose image is the current frame. Whatever shows the video reads that
//! image: a Shape 2D or a sprite on the same entity shows it on its own, a
//! game UI `<video>` is filled with it, and a 3D mesh (the entity's own, or
//! the [`VideoPlayer::screen`] slot of a model) wears it as its material.
//!
//! The image is written in place each time a new frame is due, so a material
//! or a UI box holding its handle keeps showing the video without being told
//! about each frame. The handle changes only when the picture's size does
//! (the first frame, or another file): a GPU texture cannot change size, and
//! a material made against the old one would keep drawing it. Whatever shows
//! the video follows `VideoFrame::image`.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// Plays a video file onto [`VideoFrame`], and its sound onto a mixer bus.
/// Saved with the scene.
///
/// The path is relative to the project, like a texture's.
#[derive(Component, Reflect, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[reflect(Component, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoPlayer {
    /// The file, relative to the project (`"videos/intro.mp4"`).
    pub path: String,
    /// Whether time moves. Paused, the frame shown stays.
    pub playing: bool,
    /// Start again at the end. Off, the last frame stays and
    /// [`VideoFrame::ended`] is set.
    pub looping: bool,
    /// How fast it plays: 1 is normal, 0.5 half speed.
    pub speed: f32,
    /// On a 3D model: the material slot the video plays on, by name (a TV's
    /// `"Screen"`), searched for among this entity and everything under it,
    /// so the rest of the model keeps its materials. Empty plays on this
    /// entity's own mesh, which is what a plane wants.
    pub screen: String,
    /// On a 3D mesh: lit by the scene like a poster. Off, the screen glows
    /// with the video's own colours whatever the lighting, like a TV.
    pub lit: bool,
    /// The mixer bus the video's sound plays on, by key (`"Master"`,
    /// `"Music"`, a bus of your own). Empty plays it nowhere.
    pub bus: String,
    /// How loud its sound is: 1 as recorded.
    pub volume: f32,
    /// Silence its sound without touching the bus.
    pub muted: bool,
    /// The tallest picture decoded, in rows: a taller video is scaled down
    /// while it is decoded, keeping its shape. 0 keeps the file's own size.
    /// Every frame goes to the GPU whole, so a 4K video (33 MB a frame) costs
    /// four times what the same video at 1080 rows does, which a screen a few
    /// hundred pixels across cannot show anyway.
    pub max_height: u32,
}

impl Default for VideoPlayer {
    fn default() -> Self {
        Self {
            path: String::new(),
            playing: true,
            looping: true,
            speed: 1.0,
            screen: String::new(),
            lit: false,
            bus: "Master".into(),
            volume: 1.0,
            muted: false,
            max_height: 1080,
        }
    }
}

impl VideoPlayer {
    /// A player for `path`, playing and looping.
    pub fn new(path: impl Into<String>) -> Self {
        Self { path: path.into(), ..default() }
    }
}

/// The picture a [`VideoPlayer`] is showing, kept on the same entity by the
/// video plugin. Not saved: a loaded scene gets a fresh one.
#[derive(Component, Clone, Debug, Default)]
pub struct VideoFrame {
    /// The current frame, sRGB, its size the video's. Clear until the first
    /// frame. A new handle whenever the size changes; the same one otherwise.
    pub image: Handle<Image>,
    /// The video's size in pixels; zero until the first frame is decoded.
    pub size: UVec2,
    /// Seconds into the video of the frame shown, counting on across loops.
    pub time: f64,
    /// A video that does not loop has played to its end.
    pub ended: bool,
    /// Why the video cannot be played, when it cannot: a missing file, a
    /// format the platform has no decoder for, or a platform without video.
    pub error: Option<String>,
}

impl VideoFrame {
    /// Whether a frame has been decoded yet.
    pub fn ready(&self) -> bool {
        self.size != UVec2::ZERO
    }

    /// Width over height, once the first frame is in.
    pub fn aspect(&self) -> Option<f32> {
        self.ready().then(|| self.size.x as f32 / self.size.y as f32)
    }
}

/// File extensions a video can be played from. Which of them actually play
/// is up to the platform's decoders; MP4 (H.264) is the one every platform has.
pub const VIDEO_EXTENSIONS: &[&str] = &["mp4", "m4v", "mov", "webm", "mkv", "avi", "wmv"];

/// Whether `path` names a video file, by its extension.
pub fn is_video_path(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| VIDEO_EXTENSIONS.iter().any(|v| v.eq_ignore_ascii_case(e)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_player_starts_playing_and_looping_at_normal_speed() {
        let p = VideoPlayer::new("videos/intro.mp4");
        assert!(p.playing && p.looping && p.speed == 1.0);
        // A scene saved with only the path loads the same way.
        let loaded: VideoPlayer = serde_json::from_str(r#"{"path":"a.mp4"}"#).unwrap();
        assert!(loaded.playing && loaded.looping);
        // A scene saved before videos had sound plays it on Master, audibly.
        assert!(loaded.bus == "Master" && loaded.volume == 1.0 && !loaded.muted);
        assert_eq!(loaded.max_height, 1080);
    }

    #[test]
    fn video_files_are_known_by_extension() {
        assert!(is_video_path("videos/Intro.MP4") && is_video_path("a/b.webm"));
        assert!(!is_video_path("textures/a.png") && !is_video_path("noext"));
    }

    #[test]
    fn a_frame_has_an_aspect_once_decoded() {
        let mut f = VideoFrame::default();
        assert!(!f.ready() && f.aspect().is_none());
        f.size = UVec2::new(1920, 1080);
        assert!((f.aspect().unwrap() - 16.0 / 9.0).abs() < 1e-6);
    }
}
