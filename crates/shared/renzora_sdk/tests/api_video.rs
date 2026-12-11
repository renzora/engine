//! Every path and example on docs/r1-alpha8/api/video.md, compiled. A failure here means the page needs the same change.
#![allow(unused_imports, dead_code, unused_variables)]
use renzora_sdk as renzora;

use renzora::video::{is_video_path, VideoFrame, VideoPlayer, VIDEO_EXTENSIONS};

mod examples {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;
    use renzora::video::{VideoFrame, VideoPlayer};

    /// A looping video on a sprite.
    fn spawn_screen(mut commands: Commands) {
        commands.spawn((
            VideoPlayer::new("videos/loop.mp4"),
            Sprite { custom_size: Some(Vec2::new(320.0, 180.0)), ..default() },
        ));
    }

    /// Play an intro once, then leave it.
    fn intro(mut commands: Commands, intro: Query<(Entity, &VideoFrame)>) {
        for (entity, frame) in &intro {
            if frame.ended || frame.error.is_some() {
                commands.entity(entity).despawn();
            }
        }
    }

    /// A TV whose screen slot plays a show, its sound quiet on the Sfx bus.
    fn spawn_tv(mut commands: Commands, tv: Single<Entity, With<Name>>) {
        commands.entity(*tv).insert(VideoPlayer {
            screen: "Screen".into(),
            bus: "Sfx".into(),
            volume: 0.4,
            ..VideoPlayer::new("videos/show.mp4")
        });
    }

    /// Pause every video, at half speed when it resumes.
    fn pause_all(mut players: Query<&mut VideoPlayer>) {
        for mut player in &mut players {
            player.playing = false;
            player.speed = 0.5;
        }
    }
}

#[test]
fn the_documented_names_behave_as_described() {
    let p = VideoPlayer::new("videos/intro.mp4");
    assert!(p.playing && p.looping && p.speed == 1.0);
    let f = VideoFrame::default();
    assert!(!f.ready() && f.aspect().is_none());
    assert!(VIDEO_EXTENSIONS.contains(&"mp4") && is_video_path("a.webm"));
}
