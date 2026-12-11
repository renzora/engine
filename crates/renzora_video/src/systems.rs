//! Keeping each player's decoder and frame in step with its `VideoPlayer`.
//!
//! A decoder starts when a player appears, and again when its file or its
//! looping changes (a decoder is told whether to loop when it starts). Pausing
//! or changing the speed only changes how fast the clock runs. The clock is
//! the game's `Time`, so a paused game pauses its videos too.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use renzora_project_api::CurrentProject;
use renzora_video_api::{VideoFrame, VideoPlayer};

use crate::decode::{Decoder, Frame};

/// A player's decoder, and what it was started with.
#[derive(Component)]
struct Playing {
    /// Behind a lock only because a component must be shareable between
    /// threads and a queue's receiving end is not; only these systems touch it.
    decoder: Mutex<Decoder>,
    path: String,
    looping: bool,
}

pub(crate) fn register(app: &mut App) {
    app.add_systems(
        PostUpdate,
        (drop_stopped, start_players, advance_players, (show_on_sprites, show_on_ui_images)).chain(),
    );
}

/// The frame's format: what Windows decodes to, BGRA, and sRGB as video is.
const FORMAT: TextureFormat = TextureFormat::Bgra8UnormSrgb;

/// An image of `size` holding `bgra`. Kept in the main world as well as on
/// the GPU: a frame is written into it again on the CPU each time one is due.
fn frame_image(size: UVec2, bgra: Vec<u8>) -> Image {
    Image::new(
        Extent3d { width: size.x.max(1), height: size.y.max(1), depth_or_array_layers: 1 },
        TextureDimension::D2,
        bgra,
        FORMAT,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    )
}

fn start_players(
    mut commands: Commands,
    players: Query<(Entity, &VideoPlayer, Option<&VideoFrame>, Option<&Playing>), Changed<VideoPlayer>>,
    project: Option<Res<CurrentProject>>,
    mut images: ResMut<Assets<Image>>,
) {
    for (entity, player, frame, playing) in &players {
        if playing.is_some_and(|p| p.path == player.path && p.looping == player.looping) {
            continue;
        }
        // Clear until the first frame, so a UI box shows its own background
        // while the file opens, or for good when it cannot be played.
        let image = match frame {
            Some(f) => f.image.clone(),
            None => images.add(frame_image(UVec2::ONE, vec![0, 0, 0, 0])),
        };
        let mut ec = commands.entity(entity);
        let mut fresh = VideoFrame { image, ..default() };
        if player.path.trim().is_empty() {
            ec.remove::<Playing>();
            ec.insert(fresh);
            continue;
        }
        match resolve(&player.path, project.as_deref()) {
            Ok(file) => {
                let decoder = Decoder::start(file, player.looping);
                ec.insert(Playing { decoder: Mutex::new(decoder), path: player.path.clone(), looping: player.looping });
            }
            Err(e) => {
                warn!("[video] {e}");
                fresh.error = Some(e);
                ec.remove::<Playing>();
            }
        }
        ec.insert(fresh);
    }
}

fn advance_players(
    time: Res<Time>,
    mut players: Query<(&VideoPlayer, &mut VideoFrame, &Playing)>,
    mut images: ResMut<Assets<Image>>,
) {
    for (player, mut frame, playing) in &mut players {
        let seconds = if player.playing { time.delta_secs_f64() * player.speed.max(0.0) as f64 } else { 0.0 };
        let Ok(mut decoder) = playing.decoder.lock() else { continue };
        let step = decoder.advance(seconds);
        if let Some(Frame { time, size, bgra }) = step.frame {
            // The same size is written in place, into the same GPU texture.
            // A new size (the first frame, another file) is a new image with
            // a new handle: a material binds the texture it found when it was
            // made, so an image replaced under the same handle kept drawing
            // the clear placeholder. A new handle is a change it rebuilds for.
            let in_place = frame.size == size && images.contains(frame.image.id());
            if in_place {
                if let Some(mut image) = images.get_mut(frame.image.id()) {
                    image.data = Some(bgra);
                }
            } else {
                frame.image = images.add(frame_image(size, bgra));
            }
            frame.size = size;
            frame.time = time;
        }
        if step.ended {
            frame.ended = true;
        }
        if let Some(e) = step.error {
            warn!("[video] {}: {e}", player.path);
            frame.error = Some(e);
        }
    }
}

/// A sprite on the player's entity shows the video. Checked each frame, not
/// on a change: the frame changes every frame a video plays, and a sprite
/// added to a paused one must still be pointed at it.
fn show_on_sprites(mut sprites: Query<(&VideoFrame, &mut Sprite)>) {
    for (frame, mut sprite) in &mut sprites {
        if sprite.image != frame.image {
            sprite.image = frame.image.clone();
        }
    }
}

/// A UI box on the player's entity (a markup `<video>`) shows the video, so
/// it fits, tints and rounds its corners like any picture.
fn show_on_ui_images(mut boxes: Query<(&VideoFrame, &mut ImageNode)>) {
    for (frame, mut node) in &mut boxes {
        if node.image != frame.image {
            node.image = frame.image.clone();
        }
    }
}

/// Stop decoding, and drop the frame, when the player has gone.
///
/// A system rather than a removal observer: a UI rebuild takes a `<video>`'s
/// player off and puts the same one back in one go, and an observer would
/// have stopped the video and started it again from the beginning.
/// Keyed on the frame as well as the decoder: a player whose file was
/// missing has a frame (holding the error) and no decoder.
fn drop_stopped(
    mut commands: Commands,
    gone: Query<Entity, (Or<(With<Playing>, With<VideoFrame>)>, Without<VideoPlayer>)>,
) {
    for entity in &gone {
        commands.entity(entity).try_remove::<(Playing, VideoFrame)>();
    }
}

/// The file a player's `path` names. In the editor or a game run from a
/// project folder it is on disk. An exported game keeps its files in an
/// archive, which the platform's decoder cannot open, so the video is copied
/// out to a temporary file once.
fn resolve(path: &str, project: Option<&CurrentProject>) -> Result<PathBuf, String> {
    let direct = Path::new(path);
    if direct.is_absolute() && direct.is_file() {
        return Ok(direct.to_path_buf());
    }
    if let Some(file) = project.map(|p| p.resolve_path(path)).filter(|f| f.is_file()) {
        return Ok(file);
    }
    let key = path.replace('\\', "/");
    if let Some(bytes) = renzora_project_api::game_archive::game_archive_read(&key) {
        return extracted(&key, &bytes).map_err(|e| format!("cannot unpack {path}: {e}"));
    }
    if direct.is_file() {
        return Ok(direct.to_path_buf());
    }
    Err(format!("{path} was not found"))
}

/// `bytes` as a file in the temporary folder, named from `key` so the same
/// video is unpacked once however many players show it.
fn extracted(key: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut hash);
    let ext = Path::new(key).extension().and_then(|e| e.to_str()).unwrap_or("mp4");
    let dir = std::env::temp_dir().join("renzora_video");
    std::fs::create_dir_all(&dir)?;
    let file = dir.join(format!("{:016x}.{ext}", hash.finish()));
    if std::fs::metadata(&file).map(|m| m.len()).ok() != Some(bytes.len() as u64) {
        std::fs::write(&file, bytes)?;
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_player_with_a_missing_file_says_so_and_keeps_its_image() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Image>()
            .add_plugins(crate::VideoPlugin);
        let e = app.world_mut().spawn(VideoPlayer::new("videos/not_there.mp4")).id();
        app.update();
        let frame = app.world().get::<VideoFrame>(e).expect("the player is given a frame");
        assert!(frame.error.as_deref().is_some_and(|m| m.contains("not found")), "{:?}", frame.error);
        assert!(app.world().resource::<Assets<Image>>().get(frame.image.id()).is_some());
        // Removing the player takes its frame away.
        app.world_mut().entity_mut(e).remove::<VideoPlayer>();
        app.update();
        assert!(app.world().get::<VideoFrame>(e).is_none());
    }

    #[test]
    fn a_new_size_is_a_new_handle_and_the_same_size_is_written_in_place() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Image>()
            .add_plugins(crate::VideoPlugin);
        let (send, queue) = std::sync::mpsc::sync_channel(8);
        let frame = |time: f64, size: u32, value: u8| {
            crate::decode::Decoded::Frame(Frame {
                time,
                size: UVec2::splat(size),
                bgra: vec![value; (size * size * 4) as usize],
            })
        };
        let playing = Playing { decoder: Mutex::new(Decoder::from_queue(queue)), path: "a.mp4".into(), looping: true };
        let placeholder = app.world_mut().resource_mut::<Assets<Image>>().add(frame_image(UVec2::ONE, vec![0; 4]));
        let e = app
            .world_mut()
            .spawn((VideoPlayer::new("a.mp4"), VideoFrame { image: placeholder.clone(), ..default() }, playing))
            .id();
        send.send(frame(0.0, 2, 10)).unwrap();
        app.update();
        let first = app.world().get::<VideoFrame>(e).unwrap().image.clone();
        assert_ne!(first, placeholder, "a material bound to the placeholder must see a new handle");
        // Paused, so the next frame is due as soon as it is there.
        app.world_mut().get_mut::<VideoPlayer>(e).unwrap().playing = false;
        send.send(frame(0.0, 2, 20)).unwrap();
        app.update();
        let second = app.world().get::<VideoFrame>(e).unwrap().image.clone();
        assert_eq!(first, second, "the same size keeps its handle");
        let data = app.world().resource::<Assets<Image>>().get(second.id()).unwrap().data.clone().unwrap();
        assert_eq!(data[0], 20, "written in place");
    }

    #[test]
    fn an_archived_video_is_unpacked_once() {
        let a = extracted("videos/test_unpack.mp4", b"abc").unwrap();
        let b = extracted("videos/test_unpack.mp4", b"abc").unwrap();
        assert_eq!(a, b);
        assert_eq!(std::fs::read(&a).unwrap(), b"abc");
        let _ = std::fs::remove_file(a);
    }
}
