//! The selected project's picture behind the whole launcher window.
//!
//! Drawn by the wave backdrop (`waves.wesl`), between its sky and its ribbons:
//! a node of its own over the waves either hid the ribbons (opaque) or went
//! milky (translucent). [`Hero`] sits on the launcher's wave node and feeds
//! the waves the picture and how far it has faded in, through [`WaveInputs`].
//!
//! The picture is the scene's full-size backdrop (see
//! `renzora_project_api::scene_backdrop_path`), loaded by [`Backdrops`]; a
//! project saved before backdrops existed shows its 256 px thumbnail until it
//! is saved again.
//!
//! Set [`Hero::wanted`]; the picture cross-fades whenever that changes, fading
//! the old one out before the new one comes in, so moving the selection never
//! cuts between two scenes.

use bevy::prelude::*;

use crate::waves::WaveInputs;

/// Fades per second, out and in.
const FADE_OUT: f32 = 5.0;
const FADE_IN: f32 = 2.5;

/// A backdrop picture. `wanted` is what it should show; `None` fades it out.
#[derive(Component, Default)]
pub(crate) struct Hero {
    pub wanted: Option<Handle<Image>>,
    showing: Option<Handle<Image>>,
    shown: f32,
}

pub(crate) fn register(app: &mut App) {
    app.init_resource::<Backdrops>();
    app.add_systems(Update, (poll_backdrops, drive).chain().run_if(any_with_component::<Hero>));
}

struct Decoded {
    path: std::path::PathBuf,
    rgba: Vec<u8>,
    width: u32,
    height: u32,
}

/// Full-size backdrop pictures, read and decoded off the main thread, kept for
/// the session. Separate from ember's `FileImages`, which shrinks everything to
/// tile size: stretched over a window that would be a blur.
#[derive(Resource)]
pub(crate) struct Backdrops {
    handles: std::collections::HashMap<std::path::PathBuf, Handle<Image>>,
    asked: std::collections::HashSet<std::path::PathBuf>,
    failed: std::collections::HashSet<std::path::PathBuf>,
    tx: crossbeam_channel::Sender<Result<Decoded, std::path::PathBuf>>,
    rx: crossbeam_channel::Receiver<Result<Decoded, std::path::PathBuf>>,
}

impl Default for Backdrops {
    fn default() -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        Self { handles: Default::default(), asked: Default::default(), failed: Default::default(), tx, rx }
    }
}

impl Backdrops {
    pub(crate) fn get(&self, path: &std::path::Path) -> Option<Handle<Image>> {
        self.handles.get(path).cloned()
    }

    /// Still on its way: the caller should wait rather than show a stand-in,
    /// which would only fade out again a moment later.
    pub(crate) fn pending(&self, path: &std::path::Path) -> bool {
        !self.handles.contains_key(path) && !self.failed.contains(path)
    }

    /// Start loading `path` unless it has been asked for already. A missing or
    /// broken file is asked for once; the caller falls back to the thumbnail.
    pub(crate) fn request(&mut self, path: &std::path::Path) {
        if !self.asked.insert(path.to_path_buf()) {
            return;
        }
        start_decode(path.to_path_buf(), self.tx.clone());
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn start_decode(path: std::path::PathBuf, tx: crossbeam_channel::Sender<Result<Decoded, std::path::PathBuf>>) {
    std::thread::spawn(move || {
        let decoded = std::fs::read(&path).ok().and_then(|bytes| image::load_from_memory(&bytes).ok());
        let _ = tx.send(match decoded {
            Some(img) => {
                let rgba = img.to_rgba8();
                let (width, height) = rgba.dimensions();
                Ok(Decoded { path, rgba: rgba.into_raw(), width, height })
            }
            None => Err(path),
        });
    });
}

/// The browser has no files to read; the thumbnail stands in.
#[cfg(target_arch = "wasm32")]
fn start_decode(path: std::path::PathBuf, tx: crossbeam_channel::Sender<Result<Decoded, std::path::PathBuf>>) {
    let _ = tx.send(Err(path));
}

fn poll_backdrops(mut backdrops: ResMut<Backdrops>, mut images: ResMut<Assets<Image>>) {
    while let Ok(decoded) = backdrops.rx.try_recv() {
        let d = match decoded {
            Ok(d) => d,
            Err(path) => {
                backdrops.failed.insert(path);
                continue;
            }
        };
        let image = Image::new(
            bevy::render::render_resource::Extent3d { width: d.width, height: d.height, depth_or_array_layers: 1 },
            bevy::render::render_resource::TextureDimension::D2,
            d.rgba,
            bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
            bevy::asset::RenderAssetUsages::RENDER_WORLD,
        );
        let handle = images.add(image);
        backdrops.handles.insert(d.path, handle);
    }
}

/// Step the cross-fade and hand the waves their picture. The waves write their
/// material every frame for the clock anyway, so this adds no upload.
fn drive(time: Res<Time>, mut heroes: Query<(&mut Hero, &mut WaveInputs)>) {
    let dt = time.delta_secs().min(0.1);
    for (mut hero, mut inputs) in &mut heroes {
        if hero.wanted != hero.showing {
            // Out first, then swap while nothing is visible.
            hero.shown = (hero.shown - dt * FADE_OUT).max(0.0);
            if hero.shown <= 0.0 || hero.showing.is_none() {
                hero.showing = hero.wanted.clone();
                hero.shown = 0.0;
            }
        } else if hero.showing.is_some() && hero.shown < 1.0 {
            hero.shown = (hero.shown + dt * FADE_IN).min(1.0);
        }
        let picture = hero.showing.clone().unwrap_or_default();
        let shown = Vec4::new(hero.shown, 0.0, 0.0, 0.0);
        if inputs.hero != shown {
            inputs.hero = shown;
        }
        if inputs.picture != picture {
            inputs.picture = picture;
        }
    }
}
