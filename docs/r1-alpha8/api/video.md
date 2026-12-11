# Video API

Plays a video file onto an image. Put a `VideoPlayer` on an entity. The engine decodes the file with the platform's own video decoders, which use the GPU's video hardware where there is any, and keeps a `VideoFrame` on the same entity whose image is the current frame.

**Crate:** `renzora_video_api` · **Plugins and scripts:** `renzora::video`

```rust
use renzora::video::{VideoFrame, VideoPlayer};
```

What shows the video:

- **A sprite** on the same entity shows it, at the video's size unless the sprite has a custom size.
- **A Shape 2D** on the same entity is filled with it, as its texture: set the shape's Texture Size to the shape's size for one picture across it.
- **A 3D mesh** on the same entity wears it as its material: a plane makes a billboard. On a model, set `screen` to the material slot to play on (a TV's `"Screen"`) and only that part plays; the case and stand keep theirs. The slot is matched by its `.material` file's name (the importer names each after its glTF material) or the mesh's own name. It glows with the video's own colours by default, whatever the scene's lights do; `lit` shades it like a poster. Like anything that glows it still goes through the camera's tonemapping and auto exposure, so in bright sunlight it looks as dim as a real screen would. When the player goes, the mesh gets its own material back. The video covers the mesh's UVs once, whatever range they span, so a plane of any size shows it once across (a 16:9 plane undistorted), and a model's screen that uses one corner of a texture atlas shows the whole video.
- **A UI `<video>`** in markup is a box that plays its `src`. See [Game UI](/docs/r1-alpha8/gameplay/game-ui).
- **Anything else** (a material, your own UI) takes `VideoFrame::image`. Each new frame is written into the same image, but the handle changes when the picture's size does (at the first frame, and when another file starts), so follow it rather than taking it once.

## Supported platforms and formats

| Platform | Decoder | Notes |
|---|---|---|
| Windows | Media Foundation | MP4 (H.264) always; HEVC, VP9 and AV1 where Windows has their extensions installed |
| macOS, iOS, Android, Linux, web | not yet | `VideoFrame::error` says so, and nothing is shown |

In an exported game a video in the game's archive is copied to a temporary file the first time it plays, because the system decoder reads from a file.

## Types

| Name | Kind | What it is |
|---|---|---|
| `renzora::video::VideoPlayer` | component, saved | `path` (relative to the project), `playing`, `looping`, `speed`, `screen` (a 3D model's material slot; empty for the entity's own mesh), `lit` (shaded by the scene on a 3D mesh), `bus` (the mixer bus its sound plays on, by key; empty for none), `volume`, `muted`, `max_height` (the tallest picture decoded, in rows: a taller video is scaled down while it decodes, keeping its shape; 0 keeps the file's own size). Defaults: playing, looping, speed 1, unlit, sound on `"Master"` at volume 1, at most 1080 rows. In the editor, add **Video Player** from the inspector's Add button; its Status line says what is playing or why nothing is |
| `renzora::video::VideoFrame` | component, not saved | Added by the engine: `image` (the current frame, sRGB, clear until the first frame), `size` (pixels, zero until the first frame), `time` (seconds into the video, counting on across loops), `ended` (a video that does not loop has finished), `error` (why it cannot play) |
| `VideoPlayer::new(path)` | fn | A player for `path`, playing and looping |
| `VideoFrame::ready()` | fn | Whether the first frame has been decoded |
| `VideoFrame::aspect()` | fn | Width over height, once ready |
| `renzora::video::VIDEO_EXTENSIONS` | const | The file extensions treated as video |
| `renzora::video::is_video_path(path)` | fn | Whether a path has one of them |

How the fields behave:

- Frames go to the GPU in the decoder's own compact format (NV12, 1.5 bytes a pixel) and are turned into colour there, so a frame costs well under half what a full-colour copy would. The `VideoFrame` image is an ordinary colour image all the same, and anything that reads it sees no difference. A decoder that cannot give NV12 sends full colour instead.
- Every frame is still sent to the GPU whole, so a 4K video costs four times what the same video at 1080 rows does. `max_height` keeps that down by default; raise it, or set 0, only for a screen that fills most of the view.
- Changing `path`, `looping` or `max_height` starts the file again from the beginning. Changing `playing` or `speed` does not.
- Time is the game's clock, so pausing the game pauses its videos. A frame that is due late is skipped, not slowed down for.
- Removing the `VideoPlayer` stops decoding and removes the `VideoFrame`.

## Sound

A video's sound plays on its player's `bus`, so the mixer's volume, mute, solo and effects for that bus apply to it, and a settings menu's Music or Sfx slider can control it. Several videos on one bus are mixed together.

- The sound follows the picture's clock: pausing, a paused game, a hitch and a loop keep it in step. At another `speed` it plays faster or slower and higher or lower, like tape.
- It is heard about 50 ms after its picture, the cushion that keeps a late frame from cutting it out.
- It is not positional: a TV across the room sounds the same as one in front of you.
- A file with no sound, or with sound Windows cannot decode, plays silent. So does a build without the audio backend.
- Surround sound is folded down to stereo.

## Examples

```rust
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
```
