//! The asset loading pipeline's contract: what a game asks for, and what it
//! is told back.
//!
//! By default a game loads assets on demand: a sprite's image when the sprite
//! is set up, a sound the first time it plays. That is fine until a game wants
//! a say in *when*: a loading screen that should load everything the first
//! level needs and show real progress while it does, a title sequence that
//! should warm the next scene in the background, a transition that should not
//! switch scenes until the next one's assets are in, an area that should load
//! as the player nears it and unload once they have left.
//!
//! So assets can be gathered into **load groups**. A group is a named set of
//! asset paths (files, folders, or scenes and prefabs, which stand for every
//! asset they reference) that the engine loads when told to, reports progress
//! on, and keeps resident until it is unloaded. Each group has a state machine:
//!
//! ```text
//! create ─► Idle ─start─► Loading ─(all in)─► Ready ─(scene loads)─► Activated
//!                           │  ▲                 │
//!                       pause  resume        append (more paths) ─► Loading
//!                           ▼  │
//!                          Paused        stop ─► Stopped ─start─► Loading
//! unload (any state): everything the group holds is released, the group gone
//! ```
//!
//! A game asks through [`AssetLoads`]: a Rust script or plugin calls its
//! methods directly; a Lua script calls the same operations by name
//! (`preload`, `load_start`, `load_progress`, `preload_scene` and the rest), which the engine's
//! loader turns into the same requests. The engine's loader (in
//! `renzora_engine`) does the work and writes each group's [`LoadProgress`]
//! back here, so reading progress is reading this resource.
//!
//! Nothing here loads anything. A game that never makes a group loads exactly
//! as it always has.

use std::collections::HashMap;

use bevy::prelude::*;

/// Where a load group is in its life. See the module docs for the diagram.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Reflect)]
pub enum LoadState {
    /// Made, with paths or not, and not started.
    #[default]
    Idle,
    /// Started: assets are being requested and loaded.
    Loading,
    /// Started and paused: what was already requested finishes, nothing new
    /// is requested until it is resumed.
    Paused,
    /// Stopped: what had not finished loading was let go. What had finished
    /// stays resident. Starting again loads the rest.
    Stopped,
    /// Everything in the group has loaded or failed.
    Ready,
    /// A scene load's group was ready and its scene has been switched to.
    Activated,
}

impl LoadState {
    /// The state's name, as a script reads it.
    pub fn name(self) -> &'static str {
        match self {
            LoadState::Idle => "idle",
            LoadState::Loading => "loading",
            LoadState::Paused => "paused",
            LoadState::Stopped => "stopped",
            LoadState::Ready => "ready",
            LoadState::Activated => "activated",
        }
    }
}

/// How far a load group has got.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LoadProgress {
    pub state: LoadState,
    /// Assets in the group, once folders and scenes have been expanded into
    /// the files they stand for. Grows while a scene's references are found.
    pub total: u32,
    /// Assets that have finished loading.
    pub loaded: u32,
    /// Assets that could not be loaded. They count towards being done, so a
    /// missing file never holds a loading screen forever.
    pub failed: u32,
    /// Bytes on disk of every asset whose size is known, and of the ones
    /// done. The better measure of progress when files differ a lot in size,
    /// as a music track and an icon do; zero when no sizes are known.
    pub total_bytes: u64,
    pub loaded_bytes: u64,
    /// The asset most recently started, for "Loading: ..." text.
    pub current: Option<String>,
    /// Every failure so far, as (path, why).
    pub failures: Vec<(String, String)>,
    /// Seconds spent loading (not counting time paused or stopped).
    pub elapsed: f32,
}

impl LoadProgress {
    /// 0 to 1: by bytes when sizes are known, by count otherwise. An empty
    /// group that has been started counts as complete.
    pub fn fraction(&self) -> f32 {
        if self.total_bytes > 0 {
            return (self.loaded_bytes as f64 / self.total_bytes as f64).clamp(0.0, 1.0) as f32;
        }
        if self.total == 0 {
            return if matches!(self.state, LoadState::Ready | LoadState::Activated) { 1.0 } else { 0.0 };
        }
        ((self.loaded + self.failed) as f32 / self.total as f32).clamp(0.0, 1.0)
    }

    /// Whether everything in the group has loaded or failed.
    pub fn is_ready(&self) -> bool {
        matches!(self.state, LoadState::Ready | LoadState::Activated)
    }
}

/// When a scene load switches to its scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneActivation {
    /// As soon as its group is ready.
    WhenReady,
    /// Only once [`AssetLoads::activate`] is called, so a title sequence or a
    /// transition can finish first, whether the assets were ready before it
    /// or not.
    Manual,
}

/// A request to the loader, applied in the order made.
#[derive(Clone, Debug, PartialEq)]
pub enum LoadCommand {
    Create,
    Append(Vec<String>),
    Start,
    Pause,
    Resume,
    Stop,
    Unload,
    /// Make this group a scene load: append the scene, which stands for its
    /// assets, and switch to it per the activation.
    Scene { path: String, activation: SceneActivation },
    Activate,
}

/// The load groups: ask for loading here, and read how it is going.
///
/// Requests are queued and applied by the engine's loader at the start of the
/// next frame, so a group's state reads its new value one frame after a
/// request. A group is visible in [`Self::progress`] from the moment it is
/// made.
#[derive(Resource, Default, Debug)]
pub struct AssetLoads {
    /// Requests not yet applied, by group name. Drained by the loader.
    pub commands: Vec<(String, LoadCommand)>,
    /// Every group's progress, written by the loader.
    pub progress: HashMap<String, LoadProgress>,
}

impl AssetLoads {
    fn push(&mut self, name: &str, command: LoadCommand) {
        self.progress.entry(name.to_string()).or_default();
        self.commands.push((name.to_string(), command));
    }

    /// Make an empty group, idle until started. Making one that exists is a
    /// no-op.
    pub fn create(&mut self, name: &str) {
        self.push(name, LoadCommand::Create);
    }

    /// Add assets to a group, making it if needed. A path can be a file, a
    /// folder (`"art/sprites/"`: everything in it, recursively), or a scene or
    /// prefab (`.bsn`: it and every asset it references, prefabs included).
    /// Added to a group that is loading or ready, the new assets start loading
    /// at once.
    pub fn append<S: AsRef<str>>(&mut self, name: &str, paths: &[S]) {
        let paths = paths.iter().map(|p| p.as_ref().to_string()).collect();
        self.push(name, LoadCommand::Append(paths));
    }

    /// Start loading a group, or carry on with a stopped one.
    pub fn start(&mut self, name: &str) {
        self.push(name, LoadCommand::Start);
    }

    /// Request nothing new until resumed. Loads already under way finish.
    pub fn pause(&mut self, name: &str) {
        self.push(name, LoadCommand::Pause);
    }

    pub fn resume(&mut self, name: &str) {
        self.push(name, LoadCommand::Resume);
    }

    /// Let go of what has not finished loading. What has stays resident until
    /// [`Self::unload`]; starting again loads the rest.
    pub fn stop(&mut self, name: &str) {
        self.push(name, LoadCommand::Stop);
    }

    /// Release everything the group holds and forget it. An asset nothing
    /// else uses is then freed; one the scene still uses stays.
    pub fn unload(&mut self, name: &str) {
        self.push(name, LoadCommand::Unload);
    }

    /// Make, fill and start a group in one call.
    pub fn preload<S: AsRef<str>>(&mut self, name: &str, paths: &[S]) {
        self.create(name);
        self.append(name, paths);
        self.start(name);
    }

    /// Load a scene's assets as group `name`, then switch to the scene: when
    /// they are in, or when [`Self::activate`] is called, per `activation`.
    /// Starts at once.
    pub fn load_scene(&mut self, name: &str, path: &str, activation: SceneActivation) {
        self.create(name);
        self.push(name, LoadCommand::Scene { path: path.to_string(), activation });
        self.start(name);
    }

    /// Switch to a manual scene load's scene: now if its assets are in,
    /// otherwise the moment they are.
    pub fn activate(&mut self, name: &str) {
        self.push(name, LoadCommand::Activate);
    }

    pub fn progress(&self, name: &str) -> Option<&LoadProgress> {
        self.progress.get(name)
    }

    /// 0 to 1, or 0 for a group that does not exist.
    pub fn fraction(&self, name: &str) -> f32 {
        self.progress.get(name).map_or(0.0, LoadProgress::fraction)
    }

    pub fn is_ready(&self, name: &str) -> bool {
        self.progress.get(name).is_some_and(LoadProgress::is_ready)
    }

    /// Every group's name.
    pub fn groups(&self) -> impl Iterator<Item = &str> {
        self.progress.keys().map(String::as_str)
    }
}

/// What loading one asset came to, for a [`AssetKindHandler`].
pub enum HandlerLoad {
    Loaded,
    Failed(String),
}

/// Loads a kind of asset that Bevy's asset server does not own.
///
/// Most assets load through the asset server, which the loader drives itself.
/// Some are owned by an engine crate instead (audio is decoded into the audio
/// backend's cache), so that crate registers a handler and the loader calls it
/// for the extensions it claims. One call per frame at most, since a handler
/// may load synchronously.
pub trait AssetKindHandler: Send + Sync + 'static {
    /// Whether this handler loads files with extension `ext` (lowercase, no dot).
    fn handles(&self, ext: &str) -> bool;
    /// Load `path` now and keep it resident until [`Self::unload`].
    fn load(&self, world: &mut World, path: &str) -> HandlerLoad;
    /// Release what [`Self::load`] kept for `path`.
    fn unload(&self, world: &mut World, path: &str);
}

/// The registered [`AssetKindHandler`]s.
#[derive(Resource, Default)]
pub struct AssetKindHandlers(pub Vec<Box<dyn AssetKindHandler>>);

impl AssetKindHandlers {
    pub fn register(&mut self, handler: impl AssetKindHandler) {
        self.0.push(Box::new(handler));
    }

    pub fn for_extension(&self, ext: &str) -> Option<usize> {
        self.0.iter().position(|h| h.handles(ext))
    }
}

/// Dynamic loading by distance: a load group that loads itself when a
/// [`LoadZoneTarget`] (the player, usually) comes within `radius` of this
/// entity, and unloads once every target is past `unload_radius`.
///
/// The gap between the two radii is what stops a player standing on the edge
/// from loading and unloading the group every other frame. Paths are what a
/// group takes (files, folders, scenes), separated by commas, so a zone at a
/// doorway can name the next room's scene and have its assets in by the time
/// the player walks through. With no target in the world the active camera is
/// used. Games only: the editor loads what it shows.
#[derive(Component, Clone, Debug, PartialEq, Reflect)]
#[reflect(Component, Default)]
pub struct LoadZone {
    /// The group's name. Defaults to one made from the entity, so two zones
    /// never share a group by accident; give the same name to share one.
    #[reflect(default)]
    pub group: String,
    #[reflect(default)]
    pub paths: String,
    #[reflect(default)]
    pub radius: f32,
    /// At least `radius`; a smaller value is treated as `radius * 1.25`.
    #[reflect(default)]
    pub unload_radius: f32,
}

impl Default for LoadZone {
    fn default() -> Self {
        Self { group: String::new(), paths: String::new(), radius: 512.0, unload_radius: 768.0 }
    }
}

impl LoadZone {
    pub fn path_list(&self) -> Vec<String> {
        self.paths.split([',', ';', '\n']).map(str::trim).filter(|p| !p.is_empty()).map(str::to_string).collect()
    }

    pub fn effective_unload_radius(&self) -> f32 {
        if self.unload_radius >= self.radius {
            self.unload_radius
        } else {
            self.radius * 1.25
        }
    }
}

/// What a [`LoadZone`] measures its distance to.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Reflect)]
#[reflect(Component, Default)]
pub struct LoadZoneTarget;

/// Load-group progress as a script language reads it: a reflected copy kept
/// on every scripted entity, since a declared script function that returns a
/// value reads a field on the calling entity (see `SettingsReadState`).
/// Keyed by group name. Runtime only, never saved.
#[derive(Component, Clone, Debug, Default, PartialEq, Reflect)]
#[reflect(Component, Default)]
pub struct LoadReadState {
    pub fraction: HashMap<String, f32>,
    pub ready: HashMap<String, bool>,
    pub state: HashMap<String, String>,
    pub loaded: HashMap<String, i32>,
    pub total: HashMap<String, i32>,
    pub failed: HashMap<String, i32>,
}

impl LoadReadState {
    pub fn from_loads(loads: &AssetLoads) -> Self {
        let mut s = Self::default();
        for (name, p) in &loads.progress {
            s.fraction.insert(name.clone(), p.fraction());
            s.ready.insert(name.clone(), p.is_ready());
            s.state.insert(name.clone(), p.state.name().to_string());
            s.loaded.insert(name.clone(), p.loaded as i32);
            s.total.insert(name.clone(), p.total as i32);
            s.failed.insert(name.clone(), p.failed as i32);
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fraction_prefers_bytes_and_counts_failures_as_done() {
        let mut p = LoadProgress { state: LoadState::Loading, total: 4, loaded: 1, failed: 1, ..default() };
        assert_eq!(p.fraction(), 0.5);
        p.total_bytes = 1000;
        p.loaded_bytes = 250;
        assert_eq!(p.fraction(), 0.25);
    }

    #[test]
    fn a_group_is_visible_as_soon_as_it_is_asked_for() {
        let mut loads = AssetLoads::default();
        loads.preload("level", &["a.png"]);
        assert_eq!(loads.progress("level").map(|p| p.state), Some(LoadState::Idle));
        assert_eq!(loads.commands.len(), 3);
    }
}
