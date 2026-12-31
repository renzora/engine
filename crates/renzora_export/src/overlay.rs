//! Export overlay state + background worker. The native (bevy_ui) modal in
//! `native.rs` renders the UI and reuses everything here.

use std::sync::atomic::AtomicBool;
use std::sync::{mpsc, Arc, Mutex};

use bevy::prelude::*;
use renzora_project_api::{CurrentProject, WindowMode};
use renzora_import::optimize::MeshOptSettings;
use renzora_rpak::{
    pack_project_filtered, pack_project_with_progress, pack_selected_with_progress, RpakPacker,
    SERVER_EXTENSIONS,
};

use crate::download::{self, DownloadProgress, DownloadTask, ReleaseInfo};
use crate::templates::{Platform, TemplateManager};

/// Packaging mode for the exported build.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PackagingMode {
    /// Copy the dev runtime binary + its dylibs, write a sibling .rpak.
    SeparateFiles,
    /// Copy the dev runtime binary + its dylibs, .rpak appended to the binary.
    SingleBinary,
    /// Recompile a lean, fully static, stripped binary from source and append
    /// the .rpak to it — one self-contained file, no sibling dylibs. Needs a
    /// Rust toolchain (auto-provisioned if absent). See `build`/`toolchain`.
    LeanSingleBinary,
}

/// How the game's plugins reach the exported build.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum PluginLinkMode {
    /// Copy each plugin's library into a `plugins/` folder beside the binary,
    /// where the host finds and loads it at startup. Works with every packaging
    /// mode, and leaves the set changeable after shipping — a player or a mod
    /// can add one.
    #[default]
    ShipFiles,
    /// Compile the plugins into the binary. One file to ship and nothing to load
    /// at boot, at the cost of the folder being editable afterwards.
    ///
    /// Only possible for [`PackagingMode::LeanSingleBinary`], which is the only
    /// mode that compiles anything — the other two copy an already-built runtime,
    /// and no amount of packaging can put new code inside it.
    LinkIn,
}

/// Which view the export modal shows: the settings form, or the live build log.
/// Clicking Export switches to [`ExportView::Log`]; finishing + Back returns to
/// [`ExportView::Settings`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportView {
    #[default]
    Settings,
    Log,
}

/// Export progress state.
#[derive(Debug, Clone, PartialEq)]
pub enum ExportProgress {
    Idle,
    Working(String),
    Done(String),
    Error(String),
}

/// The error a build stops with when the user pressed Cancel. It travels as
/// an ordinary error so every worker (here, in a console, in the companion)
/// unwinds the same way, and the status card tells it apart by this text so a
/// cancel the user asked for is not shown as a red failure.
pub(crate) const CANCELLED: &str = "Export cancelled";

impl ExportProgress {
    pub fn is_cancelled(&self) -> bool {
        matches!(self, ExportProgress::Error(msg) if msg == CANCELLED)
    }
}

/// Messages sent from the background export thread.
pub(crate) enum ExportMsg {
    Progress(String),
    Done(String),
    Error(String),
}

/// Handle for a running background export.
pub(crate) struct ExportTask {
    rx: Mutex<mpsc::Receiver<ExportMsg>>,
    /// Set by the Cancel button; the worker (and the cargo child it spawned)
    /// watch this and abort the build.
    pub(crate) cancel: Arc<AtomicBool>,
}

/// Resource holding the export overlay state.
#[derive(Resource)]
pub struct ExportOverlayState {
    pub visible: bool,
    /// Settings form vs. live build-log view.
    pub view: ExportView,
    /// Accumulated build/export output lines for the terminal log (tail-capped).
    pub build_log: Vec<String>,
    /// Count of crates compiled so far (parsed from cargo's "Compiling …" lines),
    /// used to estimate the progress bar.
    pub build_compiled: u32,
    /// Whether the build reached "Finished" / Done (progress bar → full).
    pub build_finished: bool,
    /// Saved export configurations for the open project, in list order.
    ///
    /// The settings below are the *working copy* — whichever preset is selected
    /// has been applied into them, and edits land there rather than in the
    /// preset. [`ExportOverlayState::sync_active_preset`] copies them back, and
    /// is called before anything that would lose them (switching preset,
    /// closing, exporting).
    pub presets: Vec<crate::presets::ExportPreset>,
    /// Index into `presets`, or `None` when the project has none yet.
    pub active_preset: Option<usize>,
    /// Project the loaded presets belong to, so opening a different project
    /// reloads rather than showing the previous one's list.
    pub(crate) presets_loaded_for: Option<std::path::PathBuf>,
    /// Result of the last Docker probe, and the platform it was run for.
    ///
    /// Probing spawns a process, so it happens when the modal opens or the
    /// selected platform changes — never per frame.
    pub docker: Option<crate::docker::DockerStatus>,
    pub(crate) docker_probed_for: Option<Platform>,

    pub platform: Platform,
    pub packaging_mode: PackagingMode,
    pub window_mode: WindowMode,
    pub window_width: u32,
    pub window_height: u32,
    pub console_logging: bool,
    /// Bake this editor's profiling key into the game, so the companion can
    /// find and profile it on another device. Off for builds that ship.
    pub allow_profiling: bool,
    pub compression_level: i32,
    /// Pack the shipped executable (and any sibling libraries) with UPX.
    ///
    /// Off by default: it needs a `upx` on the machine, and a self-extracting
    /// binary is the one size lever with a runtime cost — a slower cold start and
    /// a standing risk of a heuristic antivirus flagging the packer stub. See
    /// [`crate::upx`].
    pub upx_compress: bool,
    /// Run a lean build's cargo in a console window of its own, so its output
    /// is cargo's own: colours and the live progress bar, which the dialog's
    /// line log cannot show. Windows only; see [`crate::build::build_lean`].
    pub build_console: bool,
    pub icon_path: Option<String>,
    pub include_server: bool,
    /// Ship the plugin SDK so players can add native plugins and Rust scripts to
    /// the exported game.
    ///
    /// Off by default. The SDK is about 1.5 GB, several times the size of the
    /// game it ships with, so it is something a developer opts into for a game
    /// meant to be modded rather than something every export carries.
    pub enable_modding: bool,
    /// Optional override for the exported binary's filename (without extension).
    /// Empty = use the project name.
    pub binary_name: String,
    pub mesh_simplify: bool,
    pub mesh_simplify_ratio: f32,
    pub mesh_quantize: bool,
    pub mesh_generate_lods: bool,
    pub mesh_lod_levels: u32,
    pub output_dir: String,
    pub progress: ExportProgress,
    /// Background export task (if running).
    pub(crate) active_task: Option<ExportTask>,
    /// Available runtime-compatible plugins (scanned once).
    pub available_plugins: Vec<renzora_native_plugin::InstalledNativePlugin>,
    /// Which plugins are selected for export (by id).
    pub selected_plugins: std::collections::HashSet<String>,
    /// The values of options plugins declared (`PluginExportOption`), keyed by
    /// `plugin_option_key`. Only what the user changed; the rest are defaults.
    pub plugin_options: std::collections::HashMap<String, bool>,
    /// Files beside the binary, or compiled into it. See [`PluginLinkMode`].
    pub plugin_link_mode: PluginLinkMode,
    /// Wrap the finished export in its platform's application bundle — an
    /// `.AppImage` on Linux, a `.app` on macOS. Ignored where there is no such
    /// format; see [`crate::bundle::supported`].
    pub bundle_app: bool,
    /// Engine capability toggles (id → on). Off ⇒ its Bevy features are stripped
    /// from the lean build. Populated with defaults after the plugin scan.
    pub capabilities: std::collections::HashMap<String, bool>,
    /// What the project scan chose for `capabilities`, kept beside the working
    /// copy so the Features tab can mark a row the user has changed and "Reset
    /// to detected" can restore the scan's answer without reading the project
    /// again.
    pub(crate) detected_capabilities: std::collections::HashMap<String, bool>,
    /// Every file in the open project, forward-slashed and project-relative.
    ///
    /// Filled by the same walk that detects the capabilities, so the Files tab
    /// costs no extra traversal.
    pub project_files: Vec<String>,
    /// Which files to pack: the archive holds these keys and nothing else.
    ///
    /// Every entry of `project_files` until the Files tab says otherwise.
    /// `None` only when no project was read, and an export then falls back to
    /// the automatic crawl: start at `project.toml`'s `main_scene` and follow
    /// every asset path. That was the default for every export until it proved
    /// unable to be complete (see `dialog::files`).
    pub included_files: Option<std::collections::HashSet<String>>,
    /// Features-tab sections the user has folded shut, by section id.
    ///
    /// Collapse is reactive (`bind_display` per row) rather than a rebuild, so
    /// folding a section doesn't respawn 60 checkboxes and lose scroll position.
    /// Absent = expanded, so a fresh state shows everything.
    pub collapsed_sections: std::collections::HashSet<String>,
    /// Whether plugins have been scanned yet.
    pub(crate) plugins_scanned: bool,
    /// Platform the current plugin list was scanned for.
    ///
    /// The available plugins are per-platform now that cross-platform templates
    /// exist: a downloaded Linux template brings its own `.so` plugins, and
    /// listing the editor's `.dll`s while exporting for Linux would offer
    /// libraries the game cannot load. Changing platform re-scans.
    pub(crate) plugins_scanned_for: Option<Platform>,
    /// The feature toggles were chosen deliberately (loaded from a preset), so
    /// the next plugin re-scan must leave them alone.
    ///
    /// A re-scan happens whenever the target platform changes, and it re-derives
    /// the feature defaults from the project. That is right for a fresh dialog
    /// and wrong straight after loading a preset, which is exactly a saved set of
    /// answers — without this, applying a preset for another platform put its
    /// features back to the scan's opinion one frame later.
    pub(crate) choices_pinned: bool,
    /// Latest GitHub release info (for runtime downloads).
    pub release_info: Option<ReleaseInfo>,
    /// Background fetch of release manifest.
    release_fetch_rx: Option<Mutex<mpsc::Receiver<Result<ReleaseInfo, String>>>>,
    /// Whether release fetch has been kicked off.
    pub(crate) release_fetch_started: bool,
    /// Last error from release manifest fetch (if any).
    pub release_fetch_error: Option<String>,
    /// Active runtime download task.
    pub(crate) download_task: Option<DownloadTask>,
    /// Last download status (per platform shown in UI).
    pub download_status: Option<(Platform, DownloadProgress)>,
}

impl Default for ExportOverlayState {
    fn default() -> Self {
        Self {
            visible: false,
            presets: Vec::new(),
            active_preset: None,
            presets_loaded_for: None,
            docker: None,
            docker_probed_for: None,
            view: ExportView::Settings,
            build_log: Vec::new(),
            build_compiled: 0,
            build_finished: false,
            platform: Platform::current().unwrap_or(Platform::WindowsX64),
            packaging_mode: PackagingMode::SeparateFiles,
            window_mode: WindowMode::Windowed,
            window_width: 1280,
            window_height: 720,
            console_logging: false,
            allow_profiling: false,
            compression_level: 3,
            upx_compress: false,
            build_console: true,
            icon_path: None,
            include_server: false,
            enable_modding: false,
            binary_name: String::new(),
            mesh_simplify: false,
            mesh_simplify_ratio: 0.5,
            mesh_quantize: false,
            mesh_generate_lods: false,
            mesh_lod_levels: 3,
            output_dir: String::new(),
            progress: ExportProgress::Idle,
            active_task: None,
            available_plugins: Vec::new(),
            selected_plugins: std::collections::HashSet::new(),
            plugin_options: std::collections::HashMap::new(),
            // On for macOS, off elsewhere: a bare Mach-O on macOS opens a
            // terminal, has no icon, and (unsigned) is killed at exec, so a game
            // ships as a `.app` or it does not run. On the other desktops a bundle
            // is a deliberate choice, and silently rearranging the output into a
            // directory the user did not ask for is worse than a ticked box.
            bundle_app: Platform::current().map(|p| p.is_macos()).unwrap_or(false),
            plugin_link_mode: PluginLinkMode::default(),
            capabilities: std::collections::HashMap::new(),
            detected_capabilities: std::collections::HashMap::new(),
            project_files: Vec::new(),
            included_files: None,
            collapsed_sections: std::collections::HashSet::new(),
            plugins_scanned: false,
            plugins_scanned_for: None,
            choices_pinned: false,
            release_info: None,
            release_fetch_rx: None,
            release_fetch_started: false,
            release_fetch_error: None,
            download_task: None,
            download_status: None,
        }
    }
}

impl ExportOverlayState {
    /// Load this project's presets, if they aren't loaded already.
    ///
    /// Selects the first preset and applies it, so opening the modal lands on a
    /// working configuration rather than on whatever the last session left in
    /// the fields. A project with no presets yet gets `active_preset: None`,
    /// which the UI renders as an empty state inviting one to be added.
    pub fn load_presets(&mut self, project_root: &std::path::Path) {
        if self.presets_loaded_for.as_deref() == Some(project_root) {
            return;
        }
        self.presets = crate::presets::load(project_root);
        self.presets_loaded_for = Some(project_root.to_path_buf());
        self.active_preset = if self.presets.is_empty() { None } else { Some(0) };
        if let Some(p) = self.active_preset.and_then(|i| self.presets.get(i)).cloned() {
            // Landing on preset 0 because it is first is not the user choosing
            // it, so it must not pin the feature toggles the way a deliberate
            // switch does — the project scan still gets to answer.
            p.apply_as_default(self);
        }
    }

    /// Copy the working settings back into the selected preset.
    ///
    /// Every edit in the modal writes to the flat fields rather than into the
    /// preset — the widgets were built that way and rebinding all of them
    /// through an index would be a large change for no gain — so this is what
    /// makes an edit durable. Call it before anything that would otherwise lose
    /// the edits: switching preset, closing the modal, starting an export.
    pub fn sync_active_preset(&mut self) {
        let Some(i) = self.active_preset else { return };
        let Some(name) = self.presets.get(i).map(|p| p.name.clone()) else { return };
        let updated = crate::presets::ExportPreset::capture(name, self);
        self.presets[i] = updated;
    }

    /// Persist the presets for the open project. Best-effort: a failure is
    /// logged rather than surfaced, because it must not block an export that is
    /// otherwise fine.
    pub fn save_presets(&self) {
        let Some(root) = self.presets_loaded_for.as_deref() else { return };
        if let Err(e) = crate::presets::save(root, &self.presets) {
            warn!("could not save export presets: {e}");
        }
    }

    /// Select a preset by index, keeping the outgoing one's edits.
    pub fn select_preset(&mut self, index: usize) {
        if self.active_preset == Some(index) || index >= self.presets.len() {
            return;
        }
        self.sync_active_preset();
        self.save_presets();
        self.active_preset = Some(index);
        if let Some(p) = self.presets.get(index).cloned() {
            p.apply(self);
        }
    }
}

/// Append a line to the terminal log, keeping a bounded tail so a long build
/// (thousands of cargo lines) can't grow the buffer unbounded.
fn push_log(state: &mut ExportOverlayState, line: String) {
    state.build_log.push(line);
    if state.build_log.len() > 600 {
        state.build_log.drain(0..200);
    }
}

/// Drain progress messages from the background thread into overlay state.
pub(crate) fn poll_export_task(world: &mut World) {
    let has_task = world.resource::<ExportOverlayState>().active_task.is_some();
    if !has_task {
        return;
    }

    let mut finished = false;
    let mut updates: Vec<ExportMsg> = Vec::new();

    {
        let state = world.resource::<ExportOverlayState>();
        let task = state.active_task.as_ref().unwrap();
        let rx = task.rx.lock().unwrap();
        loop {
            match rx.try_recv() {
                Ok(msg) => {
                    let is_terminal = matches!(msg, ExportMsg::Done(_) | ExportMsg::Error(_));
                    updates.push(msg);
                    if is_terminal {
                        finished = true;
                        break;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    updates.push(ExportMsg::Error(
                        "Export thread terminated unexpectedly".into(),
                    ));
                    finished = true;
                    break;
                }
            }
        }
    }

    let project_name = world
        .get_resource::<renzora_project_api::CurrentProject>()
        .map(|p| p.config.name.clone());
    let mut state = world.resource_mut::<ExportOverlayState>();
    for msg in updates {
        match msg {
            ExportMsg::Progress(label) => {
                // Track compile progress from cargo's own output for the bar.
                let trimmed = label.trim_start();
                if trimmed.starts_with("Compiling ") {
                    state.build_compiled += 1;
                }
                if trimmed.starts_with("Finished") {
                    state.build_finished = true;
                }
                push_log(&mut state, label.clone());
                state.progress = ExportProgress::Working(label);
            }
            ExportMsg::Done(msg) => {
                state.build_finished = true;
                push_log(&mut state, msg.clone());
                state.progress = ExportProgress::Done(msg);
                // The next thing anyone does with a finished export is look at
                // it, so show it rather than leaving them to find the folder.
                open_export_folder(&state.output_dir, project_name.as_deref());
            }
            ExportMsg::Error(msg) => {
                push_log(&mut state, format!("error: {msg}"));
                state.progress = ExportProgress::Error(msg);
            }
        }
    }

    if finished {
        state.active_task = None;
    }
}

/// Show a finished export's folder in the system file manager: the output
/// folder plus the project's name, which is where `export_worker` writes, or
/// the output folder itself if that is not there.
pub(crate) fn open_export_folder(output_dir: &str, project_name: Option<&str>) {
    let base = std::path::PathBuf::from(output_dir);
    let dir = project_name
        .map(|name| base.join(name))
        .filter(|d| d.is_dir())
        .unwrap_or(base);
    #[cfg(not(target_arch = "wasm32"))]
    {
        let opener = if cfg!(target_os = "windows") {
            "explorer"
        } else if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        if let Err(e) = std::process::Command::new(opener).arg(&dir).spawn() {
            warn!("[export] could not open {}: {e}", dir.display());
        }
    }
}

/// Hold the editor viewport paused while the export dialog is open: drawing a
/// scene nobody can see under the dialog takes GPU and CPU from the build.
pub(crate) fn hold_viewport_while_open(
    state: Option<Res<ExportOverlayState>>,
    hold: Option<ResMut<renzora_viewport_api::ViewportHold>>,
) {
    let Some(mut hold) = hold else { return };
    let open = state.is_some_and(|s| s.visible);
    // Compared first, so a steady state never marks the resource changed.
    if hold.reasons().contains(&"export") != open {
        hold.set("export", open);
    }
}

/// Kick off the GitHub release manifest fetch on first open.
// drop(state) ends the Mut<Resource> borrow early so `world` is free again;
// Mut isn't Drop so clippy flags it, but the lifetime-ending effect is intended.
#[allow(clippy::drop_non_drop)]
pub(crate) fn ensure_release_fetch(world: &mut World) {
    let mut state = world.resource_mut::<ExportOverlayState>();
    if state.release_fetch_started {
        return;
    }
    state.release_fetch_started = true;
    let (tx, rx) = mpsc::channel();
    state.release_fetch_rx = Some(Mutex::new(rx));
    drop(state);
    std::thread::spawn(move || {
        let _ = tx.send(download::fetch_release_info());
    });
}

/// Forget a failed lookup so [`ensure_release_fetch`] starts another on the next
/// frame. What the summary rail's Retry button does: a lookup that failed once
/// (offline for a moment, GitHub rate-limited) used to stay failed until the
/// editor restarted.
pub(crate) fn retry_release_fetch(state: &mut ExportOverlayState) {
    if state.release_fetch_rx.is_some() {
        return;
    }
    state.release_fetch_started = false;
    state.release_fetch_error = None;
}

/// Whether a release lookup is in flight right now.
pub(crate) fn release_fetch_pending(state: &ExportOverlayState) -> bool {
    state.release_fetch_rx.is_some()
}

/// Drain release manifest result if it has arrived.
pub(crate) fn poll_release_fetch(world: &mut World) {
    let mut state = world.resource_mut::<ExportOverlayState>();
    let Some(rx) = state.release_fetch_rx.as_ref() else {
        return;
    };
    let msg = rx.lock().ok().and_then(|rx| rx.try_recv().ok());
    if let Some(result) = msg {
        match result {
            Ok(info) => {
                state.release_info = Some(info);
                state.release_fetch_error = None;
            }
            Err(e) => {
                state.release_fetch_error = Some(e);
            }
        }
        state.release_fetch_rx = None;
    }
}

/// Drain progress messages from the runtime download thread.
pub(crate) fn poll_download_task(world: &mut World) {
    let has_task = world
        .resource::<ExportOverlayState>()
        .download_task
        .is_some();
    if !has_task {
        return;
    }

    let mut finished = false;
    let mut updates: Vec<DownloadProgress> = Vec::new();

    {
        let state = world.resource::<ExportOverlayState>();
        let task = state.download_task.as_ref().unwrap();
        let rx = task.rx.lock().unwrap();
        loop {
            match rx.try_recv() {
                Ok(msg) => {
                    let is_terminal =
                        matches!(msg, DownloadProgress::Done(_) | DownloadProgress::Error(_));
                    updates.push(msg);
                    if is_terminal {
                        finished = true;
                        break;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    updates.push(DownloadProgress::Error(
                        "Download thread terminated unexpectedly".into(),
                    ));
                    finished = true;
                    break;
                }
            }
        }
    }

    let platform = world
        .resource::<ExportOverlayState>()
        .download_task
        .as_ref()
        .map(|t| t.platform);

    {
        let mut state = world.resource_mut::<ExportOverlayState>();
        for msg in updates {
            if let Some(p) = platform {
                state.download_status = Some((p, msg));
            }
        }
        if finished {
            state.download_task = None;
        }
    }

    // After a download finishes, rescan templates so the newly installed
    // runtime gets picked up.
    if finished {
        world.resource_mut::<TemplateManager>().scan();
    }
}

/// Export for Android: copy the template APK and inject the rpak into its assets/ folder.
fn export_android_apk(
    template_path: &std::path::Path,
    output_dir: &std::path::Path,
    binary_name: &str,
    packer: RpakPacker,
    compression_level: i32,
) -> std::io::Result<()> {
    let rpak_bytes = packer.finish(compression_level)?;
    repack_apk(
        template_path,
        &output_dir.join(binary_name),
        |_| true,
        &[("assets/game.rpak", &rpak_bytes)],
    )
}

/// Copy the APK at `template_path` to `apk_dest`, leaving out the entries `keep`
/// turns down and adding `extra` as `(name, bytes)`. The result is unsigned.
pub(crate) fn repack_apk(
    template_path: &std::path::Path,
    apk_dest: &std::path::Path,
    keep: impl Fn(&str) -> bool,
    extra: &[(&str, &[u8])],
) -> std::io::Result<()> {
    use std::io::{Read as _, Write as _};

    // Read the template APK
    let template_data = std::fs::read(template_path)?;
    let cursor = std::io::Cursor::new(&template_data);
    let mut archive = zip::ZipArchive::new(cursor)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;

    // Create the output APK, copying the existing entries and adding the rest
    let out_file = std::fs::File::create(apk_dest)?;
    let mut writer = zip::ZipWriter::new(out_file);

    // Copy all existing entries from template
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let name = entry
            .name()
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?
            .into_owned();
        if !keep(&name) {
            continue;
        }

        // Android requires resources.arsc and native libs to be stored
        // uncompressed with 4-byte alignment (R+ / API 30+)
        let must_store = name == "resources.arsc" || name.ends_with(".so");

        let options = if must_store {
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored)
                .unix_permissions(entry.unix_mode().unwrap_or(0o644))
                .with_alignment(16384)
        } else {
            zip::write::SimpleFileOptions::default()
                .compression_method(entry.compression())
                .unix_permissions(entry.unix_mode().unwrap_or(0o644))
        };

        writer
            .start_file(name, options)
            .map_err(std::io::Error::other)?;
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf)?;
        writer.write_all(&buf)?;
    }

    // Stored: the archive is already compressed, and a library Android maps
    // straight out of the APK has to be both stored and page-aligned.
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, bytes) in extra {
        let options = if name.ends_with(".so") { stored.with_alignment(16384) } else { stored };
        writer.start_file(*name, options).map_err(std::io::Error::other)?;
        writer.write_all(bytes)?;
    }

    writer
        .finish()
        .map_err(std::io::Error::other)?;

    Ok(())
}

/// Export for iOS: extract template .app zip, inject game.rpak, re-zip.
///
/// The template is a zip containing `RenzoraRuntime.app/` (unsigned).
/// We inject `game.rpak` into the app bundle's root so the VFS can find it
/// via `CFBundleCopyResourceURL`.
fn export_ios_app(
    template_path: &std::path::Path,
    output_dir: &std::path::Path,
    project_name: &str,
    packer: RpakPacker,
    compression_level: i32,
) -> std::io::Result<()> {
    use std::io::{Read as _, Write as _};

    let rpak_bytes = packer.finish(compression_level)?;
    let output_zip = output_dir.join(format!("{}.ipa", project_name));

    // Read the template zip
    let template_data = std::fs::read(template_path)?;
    let cursor = std::io::Cursor::new(&template_data);
    let mut archive = zip::ZipArchive::new(cursor)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;

    let out_file = std::fs::File::create(&output_zip)?;
    let mut writer = zip::ZipWriter::new(out_file);

    // Copy all existing entries from template
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let name = entry
            .name()
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?
            .into_owned();

        let options = zip::write::SimpleFileOptions::default()
            .compression_method(entry.compression())
            .unix_permissions(entry.unix_mode().unwrap_or(0o644));

        if entry.is_dir() {
            writer
                .add_directory(&name, options)
                .map_err(std::io::Error::other)?;
        } else {
            writer
                .start_file(&name, options)
                .map_err(std::io::Error::other)?;
            let mut buf = Vec::new();
            entry.read_to_end(&mut buf)?;
            writer.write_all(&buf)?;
        }
    }

    // Add game.rpak inside the .app bundle
    // IPA structure: Payload/AppName.app/game.rpak
    // Template structure: RenzoraRuntime.app/game.rpak
    // Find the .app directory name from existing entries
    let app_prefix = archive
        .file_names()
        .filter_map(Result::ok)
        .find(|n| n.ends_with(".app/"))
        .map(|n| n.into_owned())
        .unwrap_or_else(|| "Payload/RenzoraRuntime.app/".to_string());

    let rpak_path = format!("{}game.rpak", app_prefix);
    let rpak_options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    writer
        .start_file(&rpak_path, rpak_options)
        .map_err(std::io::Error::other)?;
    writer.write_all(&rpak_bytes)?;

    writer
        .finish()
        .map_err(std::io::Error::other)?;

    Ok(())
}

/// Export for Web/WASM: extract template zip, add rpak + index.html, write output zip.
///
/// The template is a zip file containing `renzora-runtime.js` and
/// `renzora-runtime_bg.wasm` (built by `makers build-web`).
fn export_wasm_zip(
    tx: &mpsc::Sender<ExportMsg>,
    template_zip_path: &std::path::Path,
    output_dir: &std::path::Path,
    project_name: &str,
    packer: RpakPacker,
    compression_level: i32,
) -> std::io::Result<()> {
    use std::io::{Read as _, Write as _};

    let _ = tx.send(ExportMsg::Progress("Packaging WASM build...".into()));

    let rpak_bytes = packer.finish(compression_level)?;
    let zip_path = output_dir.join(format!("{}-web.zip", project_name));

    // Read the template zip
    let template_data = std::fs::read(template_zip_path)?;
    let cursor = std::io::Cursor::new(&template_data);
    let mut template_archive = zip::ZipArchive::new(cursor)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;

    let out_file = std::fs::File::create(&zip_path)?;
    let mut writer = zip::ZipWriter::new(out_file);

    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);

    // Copy all template entries (js + wasm) into the output zip
    for i in 0..template_archive.len() {
        let mut entry = template_archive
            .by_index(i)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let name = entry
            .name()
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?
            .into_owned();

        let file_options = options;

        writer
            .start_file(&name, file_options)
            .map_err(std::io::Error::other)?;
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf)?;
        writer.write_all(&buf)?;
    }

    // Add the rpak as game.rpak
    writer
        .start_file("game.rpak", stored)
        .map_err(std::io::Error::other)?;
    writer.write_all(&rpak_bytes)?;

    // The same page the lean path writes. Shared rather than duplicated: the two
    // modes differ only in where the module came from, and a page that drifted
    // between them would be a bug found by one user on one packaging mode.
    let index_html = crate::wasm::index_html(project_name);

    writer
        .start_file("index.html", options)
        .map_err(std::io::Error::other)?;
    writer.write_all(index_html.as_bytes())?;

    writer
        .finish()
        .map_err(std::io::Error::other)?;

    info!("[export] WASM zip written to {}", zip_path.display());

    Ok(())
}

/// What a lean compile produced, and the context the caller still needs.
///
/// The last two fields are carried rather than re-derived because the web's
/// post-build chain wants both — a `wasm-bindgen` to run and the lockfile that
/// pins its version — and resolving them a second time would report finding Rust
/// twice in a log the user is reading to understand one build.
struct LeanBuild {
    /// The compiled file: an executable for a desktop target, a raw `.wasm`
    /// module for the web.
    artefact: std::path::PathBuf,
    /// Plugin ids compiled INTO it, which the copy step must then leave out of
    /// `plugins/`.
    linked: Vec<String>,
    /// Plugin ids the build refused as unbuildable for this target. The copy
    /// step must leave these out too — they are not coming, and counting them as
    /// "shipped as files" makes the log contradict itself.
    dropped: Vec<String>,
    /// `None` only for a container build, which carries its own compiler.
    toolchain: Option<crate::toolchain::Toolchain>,
    /// The engine checkout that was compiled.
    engine_dir: std::path::PathBuf,
}

/// Package a **lean** web export: the module this project's own build produced,
/// rather than the one-size-fits-all template.
///
/// The difference from [`export_wasm_zip`] is where the wasm comes from, and it
/// is the whole point. The template path ships the entire engine to every game
/// because the template was compiled once, for nobody in particular; this one
/// was compiled minutes ago with the capabilities this project actually uses
/// stripped out, and with the selected plugins linked in — which on the web is
/// the *only* way a plugin can reach a game at all, since a browser has no
/// `dlopen` for the loader to scan with.
///
/// Staged through a scratch directory rather than zipped from memory because
/// `wasm-bindgen` and `wasm-opt` are both file-to-file tools: bindgen splits one
/// module into glue plus `_bg.wasm`, and `-Oz` rewrites that file in place.
#[allow(clippy::too_many_arguments)]
fn export_wasm_lean(
    tx: &mpsc::Sender<ExportMsg>,
    toolchain: &crate::toolchain::Toolchain,
    // The engine checkout, for its `Cargo.lock` — that is what pins the
    // `wasm-bindgen` CLI to the version of the crate the module was compiled
    // against, which is a mismatch that fails in the browser rather than here.
    engine_dir: &std::path::Path,
    module: &std::path::Path,
    output_dir: &std::path::Path,
    project_name: &str,
    packer: RpakPacker,
    compression_level: i32,
) -> std::io::Result<()> {
    use std::io::Write as _;

    let tx_p = tx.clone();
    let mut progress = |m: String| {
        let _ = tx_p.send(ExportMsg::Progress(m));
    };

    // Beside the output rather than in a temp dir, so a failed export leaves the
    // intermediate bundle where someone can look at it.
    let stage = output_dir.join(".wasm-stage");
    let _ = std::fs::remove_dir_all(&stage);
    std::fs::create_dir_all(&stage)?;

    crate::wasm::bindgen(toolchain, engine_dir, module, &stage, &mut progress)
        .map_err(std::io::Error::other)?;
    crate::wasm::optimize(engine_dir, &stage, &mut progress);

    progress("Packaging the web build…".into());
    let rpak_bytes = packer.finish(compression_level)?;
    let zip_path = output_dir.join(format!("{}-web.zip", project_name));
    let out_file = std::fs::File::create(&zip_path)?;
    let mut writer = zip::ZipWriter::new(out_file);

    let deflated = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    // The rpak's entries are already zstd'd individually, so deflating the
    // archive again costs time and saves nothing.
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);

    for (file, name) in crate::wasm::bundle_files(&stage)? {
        let bytes = std::fs::read(&file)?;
        writer
            .start_file(&name, deflated)
            .map_err(std::io::Error::other)?;
        writer.write_all(&bytes)?;
    }

    writer
        .start_file("game.rpak", stored)
        .map_err(std::io::Error::other)?;
    writer.write_all(&rpak_bytes)?;

    writer
        .start_file("index.html", deflated)
        .map_err(std::io::Error::other)?;
    writer.write_all(crate::wasm::index_html(project_name).as_bytes())?;

    writer.finish().map_err(std::io::Error::other)?;
    let _ = std::fs::remove_dir_all(&stage);

    info!("[export] lean WASM zip written to {}", zip_path.display());
    Ok(())
}

pub(crate) fn run_export(world: &mut World, project_name: &str) {
    let project = world.resource::<CurrentProject>().clone();
    let export_state = world.resource::<ExportOverlayState>();
    let platform = export_state.platform;
    let packaging_mode = export_state.packaging_mode;
    let compression_level = export_state.compression_level;
    let output_dir = std::path::PathBuf::from(&export_state.output_dir);
    let window_mode = export_state.window_mode;
    let window_width = export_state.window_width;
    let window_height = export_state.window_height;
    let console_logging = export_state.console_logging;
    let allow_profiling = export_state.allow_profiling;
    let include_server = export_state.include_server;
    let bundle_app = export_state.bundle_app;
    // Sorted so the packing log reads in a stable order rather than a hash one.
    let included_files = export_state.included_files.as_ref().map(|set| {
        let mut v: Vec<String> = set.iter().cloned().collect();
        v.sort();
        v
    });
    let enable_modding = export_state.enable_modding;
    let icon_path = if export_state
        .icon_path
        .as_deref()
        .map(str::is_empty)
        .unwrap_or(true)
    {
        None
    } else {
        export_state.icon_path.clone()
    };
    let binary_name_override: Option<String> = {
        let trimmed = export_state.binary_name.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    };
    let mesh_simplify = export_state.mesh_simplify;
    let mesh_simplify_ratio = export_state.mesh_simplify_ratio;
    let mesh_quantize = export_state.mesh_quantize;
    let mesh_generate_lods = export_state.mesh_generate_lods;
    let mesh_lod_levels = export_state.mesh_lod_levels;
    // Kept whole rather than as bare paths: linking a plugin in needs its id (to
    // find the source that builds it) and its scope (so the generated list
    // declares the same one the library would have reported).
    let selected_plugins: Vec<renzora_native_plugin::InstalledNativePlugin> = export_state
        .available_plugins
        .iter()
        .filter(|p| export_state.selected_plugins.contains(&p.id))
        .cloned()
        .collect();
    // Linking in is only meaningful for the mode that compiles. Silently
    // downgrading elsewhere is right rather than an error: the packaging radio is
    // the stronger statement of intent, and the UI says so next to the toggle.
    //
    // The web is the one platform where the *other* choice is the meaningless
    // one. A browser has no `dlopen`, so a `plugins/` folder beside the bundle is
    // never read — "ship as files" there means shipping nothing, silently. So a
    // lean web export always links in, whatever the radio says.
    //
    // The same is true of every lean export, not only the web. A lean binary is
    // statically linked, and a plugin shipped as a file is a library built
    // against the engine's shared images, which the binary does not have, so the
    // loader declines it (see `renzora_native_plugin`). "Lean, plugins as files"
    // used to export a game with the plugins sitting beside it and none of them
    // running. So the choice only matters where it can: the copy-based modes
    // ship files, and lean links in.
    let link_plugins_in = packaging_mode == PackagingMode::LeanSingleBinary;
    // Bevy + runtime-subsystem features to strip from the lean build (capabilities
    // the game has off).
    let mut disabled_bevy_features =
        crate::capabilities::disabled_bevy_features(&export_state.capabilities);
    let mut disabled_runtime_features =
        crate::capabilities::disabled_runtime_features(&export_state.capabilities);
    // The companion's profiler is only reachable through the key Allow profiling
    // bakes in, so without the key it is code nothing can call. The same goes for
    // what it records: `trace` wraps every system in a span and `system_names`
    // (Bevy's `debug`) keeps the name each span is labelled with. Together they
    // measured 3.56 MB of a 43.1 MB UI-only lean binary.
    if !export_state.allow_profiling {
        disabled_runtime_features.push("remote_profiler".to_string());
        disabled_runtime_features.push("system_names".to_string());
        disabled_bevy_features.push("trace".to_string());
    }
    let lean_profile = crate::capabilities::lean_profile(&export_state.capabilities);
    let solari_on = export_state.capabilities.get("solari").copied().unwrap_or(false);
    // UPX is post-build, so unlike the profile knobs it applies to the copy-based
    // packaging modes too — but only where the packer supports the format.
    let upx_compress = export_state.upx_compress && crate::upx::supports(platform);
    let build_console = export_state.build_console;
    let project_name = project_name.to_string();

    // The game binary is the already-built renzora(.exe) for this platform.
    // Operation Merge: the editor's own binary IS the game — copy it (and the
    // shared libs sitting next to it) to the export dir. No download.
    let template = world
        .resource::<TemplateManager>()
        .get(platform)
        .map(|t| t.path.clone());
    // A LEAN export recompiles the engine from source and never opens the
    // template, so a missing one must not stop it. That distinction only started
    // to matter with the web: on desktop the template for your own platform is
    // the editor's own `dist/` dir and is therefore always there, but a checkout
    // that has never run `cargo renzora wasm` has no web template — and would
    // have been told to go build the very thing the lean path exists to replace.
    if template.is_none() && packaging_mode != PackagingMode::LeanSingleBinary {
        world.resource_mut::<ExportOverlayState>().progress = ExportProgress::Error(format!(
            "No build found for {} — build it first (`renzora build {}`).",
            platform.display_name(),
            platform.dist_dir_name()
        ));
        return;
    }
    // The shared libs (bevy_dylib, renzora.dll, std) sit next to the binary.
    // The copy filter in the worker ships those but NOT renzora_editor.dll (the
    // editor bundle) or the editor's *.exe tools — so the export is a clean game.
    // With no template it falls back to the editor's own dir, which is where a
    // lean build looks for the engine source anyway.
    let runtime_dir = template
        .as_ref()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .or_else(crate::build::editor_dir)
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    // Empty exactly when the branch above let a template-less export through,
    // i.e. only for a lean one — and every arm that reads this path belongs to a
    // packaging mode that cannot be reached from there.
    let template_path = template.unwrap_or_default();
    // DLSS Ray Reconstruction for a Solari game, when the build being exported
    // can carry it: compiled into a lean binary, and its libraries shipped
    // beside the executable in every mode. See `build::export_has_dlss`.
    let dlss_compiled = world
        .get_resource::<renzora_solari_api::DlssSupport>()
        .is_some_and(|s| s.compiled);
    let dlss = crate::build::export_has_dlss(
        platform,
        solari_on,
        packaging_mode == PackagingMode::LeanSingleBinary,
        &runtime_dir,
        dlss_compiled,
    );

    // The dedicated server reuses the game binary (run with `--server`), so
    // there's no separate server template to resolve here.

    // What each selected plugin ships beside itself, asked here because the
    // worker may be the companion, which loads no plugins. A plugin that says
    // the export cannot go ahead (its scripts do not compile) stops it: a game
    // shipped without them would run with its logic missing and no error.
    let plugin_options = world.resource::<ExportOverlayState>().plugin_options.clone();
    let (plugin_files, plugin_notes) = match stage_plugins(
        &selected_plugins,
        &project.path,
        platform,
        link_plugins_in,
        &plugin_options,
    ) {
        Ok(staged) => staged,
        Err(e) => {
            world.resource_mut::<ExportOverlayState>().progress = ExportProgress::Error(e);
            return;
        }
    };

    let (tx, rx) = mpsc::channel();
    for note in plugin_notes {
        let _ = tx.send(ExportMsg::Progress(note));
    }
    let cancel = Arc::new(AtomicBool::new(false));

    // Switch to the live log view, reset its state, and store the task.
    {
        let mut state = world.resource_mut::<ExportOverlayState>();
        state.view = ExportView::Log;
        state.build_log.clear();
        state.build_compiled = 0;
        state.build_finished = false;
        state.progress = ExportProgress::Working("Packing assets...".into());
        state.active_task = Some(ExportTask {
            rx: Mutex::new(rx),
            cancel: cancel.clone(),
        });
    }

    // In the companion when one is connected, on a thread here otherwise; see
    // `remote`.
    let job = crate::remote::ExportJob {
        project_path: project.path,
        project_config: project.config,
        project_name,
        platform,
        packaging_mode,
        compression_level,
        output_dir,
        window_mode,
        window_width,
        window_height,
        console_logging,
        allow_profiling,
        icon_path,
        binary_name_override,
        include_server,
        bundle_app,
        enable_modding,
        mesh_simplify,
        mesh_simplify_ratio,
        mesh_quantize,
        mesh_generate_lods,
        mesh_lod_levels,
        template_path,
        selected_plugins: selected_plugins.iter().map(Into::into).collect(),
        link_plugins_in,
        runtime_dir,
        disabled_bevy_features,
        disabled_runtime_features,
        lean_profile,
        upx_compress,
        build_console,
        included_files,
        dlss,
        plugin_files,
    };
    let remote = world.get_resource::<renzora_platform_api::CompanionJobs>().map(|j| j.remote());
    crate::remote::start(job, tx, cancel, remote);
}

/// Files the plugins ship, each with the id of the plugin it belongs to.
type PluginFiles = Vec<(String, renzora_project_api::PluginFile)>;

/// Run the stage function of every selected plugin that declared one, and
/// collect what they ship (by plugin id) and what they want said in the log.
pub(crate) fn stage_plugins(
    selected: &[renzora_native_plugin::InstalledNativePlugin],
    project_root: &std::path::Path,
    platform: Platform,
    linked_in: bool,
    saved_options: &std::collections::HashMap<String, bool>,
) -> Result<(PluginFiles, Vec<String>), String> {
    let exports = renzora_project_api::plugin_exports();
    let mut files = Vec::new();
    let mut notes = Vec::new();
    for plugin in selected {
        let bare = plugin.id.strip_prefix("lib").unwrap_or(&plugin.id);
        let Some(export) = exports.iter().find(|e| e.plugin == plugin.id || e.plugin == bare) else {
            continue;
        };
        let Some(stage) = export.stage else { continue };
        let options = export.option_values(saved_options);
        let target = renzora_project_api::PluginExportTarget {
            project_root,
            platform: platform.dist_dir_name(),
            linked_in,
            options: &options,
        };
        let staged = stage(&target).map_err(|e| format!("{bare}: {e}"))?;
        notes.extend(staged.notes.into_iter().map(|n| format!("{bare}: {n}")));
        files.extend(staged.files.into_iter().map(|f| (plugin.id.clone(), f)));
    }
    Ok((files, notes))
}

/// Convert the archive's baked textures to the format phones and tablets read.
/// They are baked for desktop GPUs, whose formats a phone refuses.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn textures_for_phones(packer: &mut RpakPacker, tx: &mpsc::Sender<ExportMsg>) {
    for (file, why) in packer.rewrite_files(".rmip", renzora_rmip::bake::to_astc) {
        let _ = tx.send(ExportMsg::Progress(format!("WARN: could not convert the texture {file}: {why}")));
    }
}

/// Pack the plugin files that asked for the archive, each at
/// `plugin_archive_path(id, path)`, where the plugin reads it back.
pub(crate) fn pack_plugin_files(packer: &mut RpakPacker, files: &[(String, renzora_project_api::PluginFile)], tx: &mpsc::Sender<ExportMsg>) {
    for (id, file) in files {
        let stem = id.strip_prefix("lib").unwrap_or(id).replace('-', "_");
        // The same rule as a file written beside the game: nothing that
        // climbs out of the plugin's own place.
        if renzora_project_api::plugin_file_path(std::path::Path::new(""), &file.path).is_none() {
            let _ = tx.send(ExportMsg::Progress(format!(
                "WARN: {stem} asked to pack `{}`, which is outside its own place; skipped",
                file.path
            )));
            continue;
        }
        let bytes = match &file.source {
            renzora_project_api::PluginFileSource::Copy(src) => match std::fs::read(src) {
                Ok(b) => b,
                Err(e) => {
                    let _ = tx.send(ExportMsg::Progress(format!("WARN: {stem}: could not read {}: {e}", src.display())));
                    continue;
                }
            },
            renzora_project_api::PluginFileSource::Bytes(b) => b.clone(),
        };
        packer.add_file(&renzora_project_api::plugin_archive_path(&stem, &file.path), bytes);
    }
}

/// Write what the plugins' stage functions listed into each plugin's folder in
/// the game, `plugins/<id>/`. Returns how many files were written.
fn write_plugin_files(
    output_dir: &std::path::Path,
    files: &[(String, renzora_project_api::PluginFile)],
    tx: &mpsc::Sender<ExportMsg>,
) -> usize {
    let mut written = 0;
    for (id, file) in files {
        // The same folder name the library copy above uses, so the plugin
        // finds these beside itself.
        let stem = id.strip_prefix("lib").unwrap_or(id).replace('-', "_");
        let plugin_dir = output_dir.join("plugins").join(&stem);
        let Some(dest) = renzora_project_api::plugin_file_path(&plugin_dir, &file.path) else {
            let _ = tx.send(ExportMsg::Progress(format!(
                "WARN: {stem} asked to ship `{}`, which is outside its own folder; skipped",
                file.path
            )));
            continue;
        };
        if let Some(parent) = dest.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let result = match &file.source {
            renzora_project_api::PluginFileSource::Copy(src) => std::fs::copy(src, &dest).map(|_| ()),
            renzora_project_api::PluginFileSource::Bytes(bytes) => std::fs::write(&dest, bytes),
        };
        match result {
            Ok(()) => written += 1,
            Err(e) => {
                let _ = tx.send(ExportMsg::Progress(format!("WARN: {stem}: could not write {}: {e}", file.path)));
            }
        }
    }
    written
}

/// Build or refresh the `.rvg` beside every model in the project. A model that
/// fails keeps rendering as ordinary geometry in the game, so a failure is
/// logged and the export carries on.
pub(crate) fn ensure_virtual_geometry(root: &std::path::Path, tx: &mpsc::Sender<ExportMsg>) {
    use renzora_rvg::bake::{ensure_current, find_models, Ensured};
    let models = find_models(root, renzora_project_api::project_files::is_ignored);
    for model in models {
        let name = model
            .strip_prefix(root)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| model.display().to_string());
        let _ = tx.send(ExportMsg::Progress(format!("Checking virtual geometry: {name}")));
        match ensure_current(&model) {
            Ok(Ensured::Built { bytes, seconds, .. }) => info!(
                "[export] built virtual geometry for {name} ({:.1} MB, {seconds:.1}s)",
                bytes as f64 / 1e6
            ),
            Ok(_) => {}
            Err(e) => warn!("[export] {name} ships without virtual geometry: {e}"),
        }
    }
}

/// The `.rvg` paths beside the models in `keys` that do not exist yet.
fn missing_geometry(root: &std::path::Path, keys: &[String]) -> Vec<String> {
    keys.iter()
        .filter_map(|key| key.strip_suffix(".glb").or_else(|| key.strip_suffix(".gltf")))
        .map(|stem| format!("{stem}.rvg"))
        .filter(|rvg| !root.join(rvg).exists())
        .collect()
}

/// Background export worker: runs on a separate thread.
#[allow(clippy::too_many_arguments)]
pub(crate) fn export_worker(
    tx: mpsc::Sender<ExportMsg>,
    project: CurrentProject,
    project_name: String,
    platform: Platform,
    packaging_mode: PackagingMode,
    compression_level: i32,
    output_dir: std::path::PathBuf,
    window_mode: WindowMode,
    window_width: u32,
    window_height: u32,
    console_logging: bool,
    allow_profiling: bool,
    icon_path: Option<String>,
    binary_name_override: Option<String>,
    include_server: bool,
    // Wrap the finished tree in its platform's application bundle. Applied
    // last, because doing so MOVES everything else into it.
    bundle_app: bool,
    // Ship the plugin SDK so the game can compile plugins a player adds.
    enable_modding: bool,
    mesh_simplify: bool,
    mesh_simplify_ratio: f32,
    mesh_quantize: bool,
    mesh_generate_lods: bool,
    mesh_lod_levels: u32,
    template_path: std::path::PathBuf,
    selected_plugins: Vec<renzora_native_plugin::InstalledNativePlugin>,
    link_plugins_in: bool,
    runtime_dir: std::path::PathBuf,
    disabled_bevy_features: Vec<String>,
    disabled_runtime_features: Vec<String>,
    lean_profile: crate::build::LeanProfile,
    upx_compress: bool,
    build_console: bool,
    // The Files tab's answer, when it has one. `None` = let the crawl decide.
    mut included_files: Option<Vec<String>>,
    // Ship DLSS: compiled into a lean binary, libraries beside the executable.
    dlss: bool,
    // What the selected plugins ship beside themselves; see `stage_plugins`.
    plugin_files: Vec<(String, renzora_project_api::PluginFile)>,
    cancel: Arc<AtomicBool>,
) {
    // Bring every model's virtual geometry up to date first, so the pack below
    // ships it. The editor keeps these current in the background, so this is
    // normally a hash check per model; it matters when an export starts before
    // that has caught up, which would otherwise ship a game that quietly draws
    // its models the slow way.
    if project.config.rendering.virtual_geometry
        && !disabled_runtime_features.iter().any(|f| f == "virtual_geometry")
    {
        // The file list was read when the dialog opened, so geometry built just
        // now is not on it and would stay behind. A file that was already there
        // and is not listed was unticked, and stays out.
        let missing = included_files.as_deref().map(|keys| missing_geometry(&project.path, keys));
        ensure_virtual_geometry(&project.path, &tx);
        if let (Some(keys), Some(missing)) = (included_files.as_mut(), missing) {
            keys.extend(missing.into_iter().filter(|key| project.path.join(key).is_file()));
        }
    }

    // Pack assets
    let _ = tx.send(ExportMsg::Progress("Scanning project assets...".into()));
    let tx_pack = tx.clone();
    let packed = match &included_files {
        // The archive holds exactly what the Files tab showed: no crawl, no
        // surprises in either direction.
        Some(keys) => pack_selected_with_progress(&project.path, keys, |key| {
            let _ = tx_pack.send(ExportMsg::Progress(format!("Packing {}", key)));
        }),
        None => pack_project_with_progress(&project.path, None, |key| {
            let _ = tx_pack.send(ExportMsg::Progress(format!("Packing {}", key)));
        }),
    };
    let mut packer = match packed {
        Ok(p) => p,
        Err(e) => {
            let _ = tx.send(ExportMsg::Error(format!("Failed to pack assets: {}", e)));
            return;
        }
    };
    info!(
        "[export] Packed {} files ({})",
        packer.len(),
        if included_files.is_some() { "chosen in the Files tab" } else { "referenced" }
    );

    // Strip editor-only components from scene files
    packer.strip_for_runtime();

    // The plugin files that asked to travel inside the archive (a single-file
    // game stays one file); the rest are written beside the game further down.
    let (archived, plugin_files): (PluginFiles, PluginFiles) =
        plugin_files.into_iter().partition(|(_, f)| f.in_archive);
    if !archived.is_empty() {
        let _ = tx.send(ExportMsg::Progress(format!("Packing {} plugin file(s)...", archived.len())));
        pack_plugin_files(&mut packer, &archived, &tx);
    }

    #[cfg(not(target_arch = "wasm32"))]
    if platform.is_phone() {
        let _ = tx.send(ExportMsg::Progress("Converting textures...".into()));
        textures_for_phones(&mut packer, &tx);
    }

    // Mesh optimization
    let mesh_settings = MeshOptSettings {
        vertex_cache: true,
        overdraw: true,
        vertex_fetch: true,
        simplify: mesh_simplify,
        simplify_ratio: mesh_simplify_ratio,
        quantize: mesh_quantize,
        generate_lods: false,
        lod_levels: mesh_lod_levels,
    };
    if mesh_settings.any_enabled() {
        let settings = mesh_settings.clone();
        let tx2 = tx.clone();
        packer.optimize_meshes_with_progress(
            |bytes| renzora_import::optimize_glb(bytes, &settings),
            |current, total, name| {
                let _ = tx2.send(ExportMsg::Progress(format!(
                    "Optimizing meshes ({}/{}) {}",
                    current, total, name
                )));
            },
        );
    }

    // LOD generation
    if mesh_generate_lods {
        let tx2 = tx.clone();
        packer.generate_mesh_lods_with_progress(
            mesh_lod_levels,
            |bytes, ratio| {
                let lod_settings = MeshOptSettings {
                    vertex_cache: true,
                    overdraw: true,
                    vertex_fetch: true,
                    simplify: true,
                    simplify_ratio: ratio,
                    ..Default::default()
                };
                renzora_import::optimize_glb(bytes, &lod_settings)
            },
            |current, total, name| {
                let _ = tx2.send(ExportMsg::Progress(format!(
                    "Generating LODs ({}/{}) {}",
                    current, total, name
                )));
            },
        );
    }

    // Build the runtime ProjectConfig from the editor's project.toml plus
    // the export-overlay overrides, then replace project.toml inside the
    // rpak so the runtime sees the chosen window mode / size / console flag.
    let mut export_config = project.config.clone();
    export_config.window.width = window_width;
    export_config.window.height = window_height;
    export_config.window.mode = window_mode;
    export_config.window.resizable = matches!(window_mode, WindowMode::Windowed);
    export_config.console_logging = console_logging;
    // The key the companion presents; without it the game never opens a port.
    export_config.profiling_key = allow_profiling.then(renzora_diagnostics_api::profiling::machine_key);
    // Editor-only fields shouldn't ship in exported builds. Both of these are
    // `skip_serializing` now, so a fresh `project.toml` never carries them —
    // this clears them from the in-memory copy anyway, because an export can be
    // built from a config parsed out of a file written before that changed.
    export_config.editor_last_scene = None;
    export_config.editor_open_tabs = Vec::new();

    // If the user picked an icon, re-encode it into the rpak under
    // `assets/icon.png` and point project.toml at it. The runtime resolves icons
    // through Vfs.
    //
    // RE-ENCODED, not copied: the archive entry is named `.png` and the runtime
    // decodes it with an `image` that has only the codecs bevy_image turns on —
    // no `ico` among them. Storing the author's bytes verbatim therefore worked
    // for a PNG and silently produced `Failed to decode icon` for anything else,
    // with the warning landing in the game's log where nobody exporting would
    // see it. Converting here means the picker can accept any format the editor
    // reads without the runtime having to grow a codec for it.
    if let Some(ref icon_src) = icon_path {
        match crate::icon::load_square(std::path::Path::new(icon_src))
            .and_then(|base| crate::icon::to_png(&base))
        {
            Ok(bytes) => {
                let archive_path = "assets/icon.png".to_string();
                packer.add_file(&archive_path, bytes);
                export_config.icon = Some(archive_path);
            }
            Err(e) => {
                warn!("[export] Failed to read icon {}: {}", icon_src, e);
                let _ = tx.send(ExportMsg::Progress(format!("WARN: icon skipped — {e}")));
            }
        }
    }

    match toml::to_string_pretty(&export_config) {
        Ok(s) => packer.add_file("project.toml", s.into_bytes()),
        Err(e) => {
            let _ = tx.send(ExportMsg::Error(format!(
                "Failed to serialize project config: {}",
                e
            )));
            return;
        }
    }

    let file_count = packer.len();

    let _ = tx.send(ExportMsg::Progress("Writing output...".into()));

    // Create output directory: output_dir/project_name/
    let output_dir = output_dir.join(&project_name);
    if let Err(e) = std::fs::create_dir_all(&output_dir) {
        let _ = tx.send(ExportMsg::Error(format!(
            "Failed to create output dir: {}",
            e
        )));
        return;
    }

    // Stem the binary's filename uses (e.g. "MyGame" produces MyGame.exe / MyGame.apk).
    // Override falls back to the project name when blank.
    let binary_stem = binary_name_override
        .as_deref()
        .unwrap_or(project_name.as_str());
    let binary_name = platform.binary_name(binary_stem);
    let is_android = matches!(
        platform,
        Platform::AndroidArm64 | Platform::AndroidX86_64 | Platform::FireTVArm64
    );
    let is_ios = matches!(platform, Platform::IOSArm64 | Platform::TvOSArm64);
    let is_wasm = matches!(platform, Platform::WebWasm32);
    let is_lean = matches!(packaging_mode, PackagingMode::LeanSingleBinary);

    // Ids the lean build compiled INTO the binary, so the copy step below leaves
    // them out. Filled by the lean arm; empty everywhere else, including when
    // linking was asked for but a plugin's source could not be found — those
    // fall back to shipping as files, which is why this is the build's answer
    // rather than the user's request.
    let mut linked_ids: Vec<String> = Vec::new();
    // Ids the build refused as unbuildable for the target — reported once,
    // then excluded from the copy step so they are not counted a second time
    // under a different (and wrong) reason.
    let mut dropped_ids: Vec<String> = Vec::new();

    // Resolve the packer once, up front: a missing UPX is a skipped step with a
    // note, never a failed export. The user asked for a smaller game, not for the
    // export to stop.
    let upx_tool = if upx_compress {
        let found = crate::upx::locate();
        if found.is_none() {
            let _ = tx.send(ExportMsg::Progress(crate::upx::missing_hint()));
        }
        found
    } else {
        None
    };

    // Pack the executable BEFORE anything is appended to it, working on a copy in
    // the output dir so neither the dev runtime nor cargo's build output is ever
    // modified in place. Returns the original path when compression is off or
    // fails, so every caller can use the result unconditionally.
    let compress_exe = |src: &std::path::Path,
                        tx: &mpsc::Sender<ExportMsg>|
     -> std::path::PathBuf {
        let Some(upx) = upx_tool.as_ref() else {
            return src.to_path_buf();
        };
        let tmp = output_dir.join(format!("{binary_name}.upx-tmp"));
        let _ = tx.send(ExportMsg::Progress("Compressing binary with UPX…".into()));
        match crate::upx::compress_to_temp(upx, src, &tmp) {
            Ok((packed, before, after)) => {
                let _ = tx.send(ExportMsg::Progress(crate::upx::savings_line(
                    &binary_name,
                    before,
                    after,
                )));
                packed
            }
            Err(e) => {
                let _ = tx.send(ExportMsg::Progress(format!(
                    "UPX could not compress the binary ({e}) — shipping it uncompressed"
                )));
                src.to_path_buf()
            }
        }
    };

    // Compile the lean artefact — a `.exe`/ELF/Mach-O for a desktop target, a raw
    // `.wasm` module for the web. Shared by the two packaging arms that need one
    // because everything up to the compile is identical; only what happens to the
    // output differs (append the rpak, versus run the bindgen chain).
    //
    // Returns the ids it linked IN, rather than writing `linked_ids` through a
    // captured `&mut`: the copy step below reads that list, and a closure holding
    // the borrow would still be alive at that point. It hands back the toolchain
    // and the engine source too, because the web's post-build chain needs both
    // and resolving them twice would ask the user's log about Rust twice.
    let compile_lean = || -> Result<LeanBuild, String> {
        let tx_b = tx.clone();
        let mut progress = |m: String| {
            let _ = tx_b.send(ExportMsg::Progress(m));
        };
        // Everything here keys off where the EDITOR lives, not off `runtime_dir`
        // — that is the target platform's template dir, and for a cross-platform
        // export it is the download store with no engine source above it. A lean
        // build ignores the template entirely; it recompiles from source.
        let editor_dir = crate::build::editor_dir().unwrap_or_else(|| runtime_dir.clone());
        // A local Rust toolchain is needed for anything compiled on this machine
        // — the host's own platform, and the web. Another OS compiles in that
        // platform's container, which carries the pinned toolchain itself, so
        // provisioning one here would download a rustup the build never invokes,
        // on a machine whose owner installed Docker precisely to avoid it.
        let toolchain = if crate::docker::needs_container(platform) {
            None
        } else {
            Some(crate::toolchain::ensure_rust(&editor_dir, &mut progress)?)
        };
        // A lean build recompiles the ENGINE (the project is just assets → rpak),
        // so compile the engine source checkout the editor was built from, found
        // by walking up from the editor's own dir.
        let engine_dir = crate::build::resolve_engine_source().ok_or_else(|| {
            "No engine source to compile. A lean build recompiles the engine, so it \
             needs either a source checkout the editor runs from, or the engine \
             source downloaded for this version (Packaging → Download engine source)."
                .to_string()
        })?;
        // Linking a plugin in means COMPILING it, so it needs the source that
        // produced the library the UI listed. A plugin with no source here (a
        // marketplace download, say) is reported and shipped as a file instead —
        // refusing the whole export over one would be a poor trade.
        let mut linked = Vec::new();
        let mut dropped = Vec::new();
        // A linked plugin can bring back a capability the project scan stripped.
        let mut disabled_bevy_features = disabled_bevy_features.clone();
        let mut disabled_runtime_features = disabled_runtime_features.clone();
        let statics = if link_plugins_in {
            let wanted: Vec<(String, bool)> = selected_plugins
                .iter()
                .map(|p| {
                    (p.id.clone(), p.scope == renzora_platform_api::NativePluginScope::Editor)
                })
                .collect();
            // Not `engine_dir`: a plugin's source lives beside the editor now,
            // and the checkout has none. Passing the wrong root produced a
            // no_source line per plugin and a "lean" build that shipped every
            // one of them as a loose file.
            let mut plugins_roots = crate::build::plugin_source_roots(Some(&project.path));
            if plugins_roots.is_empty() {
                plugins_roots.push(engine_dir.join("plugins"));
            }
            let plan = crate::build::resolve_static_plugins(
                &plugins_roots,
                &wanted,
                crate::docker::rust_triple(platform),
            );
            if !plan.no_source.is_empty() {
                progress(format!(
                    "No source found for {} — shipping as file(s) beside the binary",
                    plan.no_source.join(", ")
                ));
            }
            // A different sentence for a different reason, and worth the words:
            // the one above is "we could not compile it, so it ships another
            // way", this one is "it is not coming". Saying only that a plugin was
            // skipped would send someone looking for a missing file.
            if !plan.unsupported.is_empty() {
                progress(format!(
                    "Left out {}: not buildable for {} (it depends on something the \
                     platform does not have)",
                    plan.unsupported.join(", "),
                    platform.display_name(),
                ));
            }
            if !plan.editor_only.is_empty() {
                progress(format!(
                    "Left out {}: editor-only plugin(s), which never ship in a game",
                    plan.editor_only.join(", "),
                ));
            }
            // Before anything compiles: a plugin with editor code outside its
            // `src/editor.rs` cannot be built without the editor, and finding
            // that out from rustc takes minutes and names the wrong culprit.
            for p in &plan.linked {
                let Some(dir) = plugins_roots.iter().map(|r| r.join(&p.dir)).find(|d| d.is_dir()) else {
                    continue;
                };
                if let Some(hit) = crate::build::editor_code_outside_editor_module(&dir, &engine_dir) {
                    return Err(format!(
                        "{} can't be compiled into a lean export: {hit}. Its editor code has \
                         to live in src/editor.rs or src/editor/, which `renzora::plugin!` \
                         leaves out of a game build. Untick it, or ship with Binary + .rpak.",
                        p.id
                    ));
                }
                // The project scan never reads a plugin, so a plugin that
                // draws gizmos had them stripped and failed to compile. Its
                // built library says which Bevy crates it uses.
                let Some(built) = selected_plugins
                    .iter()
                    .find(|s| s.lib.file_stem().is_some_and(|stem| stem.to_string_lossy() == p.library_stem))
                else {
                    continue;
                };
                for (capability, krate) in crate::capabilities::capabilities_used_by_library(&built.lib) {
                    if crate::capabilities::keep_capability(
                        capability,
                        &mut disabled_bevy_features,
                        &mut disabled_runtime_features,
                    ) {
                        progress(format!("Keeping {capability} for {}: it uses {krate}", p.id));
                    }
                }
            }
            // Keyed on the library stem, which is what the selection below
            // compares against — `id` is the crate name, and on Unix the two
            // differ by `lib`.
            linked = plan.linked.iter().map(|p| p.library_stem.clone()).collect();
            dropped = plan.unsupported.clone();
            dropped.extend(plan.editor_only.iter().cloned());
            plan.linked
        } else {
            Vec::new()
        };
        progress(format!(
            "Compiling lean binary in {} (this can take several minutes)…",
            engine_dir.display()
        ));
        let bin = crate::build::build_lean(
            &engine_dir,
            &project.path,
            platform,
            toolchain.as_ref(),
            &mut progress,
            &disabled_bevy_features,
            &disabled_runtime_features,
            lean_profile,
            &statics,
            &crate::build::LeanBranding {
                icon: icon_path.as_ref().map(std::path::PathBuf::from),
                product_name: Some(project_name.clone()),
            },
            dlss,
            build_console,
            &cancel,
        )?;
        Ok(LeanBuild {
            artefact: bin,
            linked,
            dropped,
            toolchain,
            engine_dir,
        })
    };

    let result = if is_ios {
        export_ios_app(
            &template_path,
            &output_dir,
            binary_stem,
            packer,
            compression_level,
        )
    } else if is_wasm && is_lean {
        // The web's lean lane. It shares the compile with desktop and nothing
        // else: there is no binary to append an rpak to, so the module, its glue,
        // the page and `game.rpak` are zipped as four files.
        match compile_lean() {
            Ok(built) => {
                linked_ids = built.linked;
                dropped_ids = built.dropped;
                // `toolchain` is always `Some` here: the web never builds in a
                // container, so `compile_lean` always resolved one.
                match built.toolchain {
                    Some(tc) => export_wasm_lean(
                        &tx,
                        &tc,
                        &built.engine_dir,
                        &built.artefact,
                        &output_dir,
                        binary_stem,
                        packer,
                        compression_level,
                    ),
                    None => Err(std::io::Error::other(
                        "Internal error: the web build produced a module with no toolchain \
                         to run wasm-bindgen with.",
                    )),
                }
            }
            Err(e) => Err(std::io::Error::other(e)),
        }
    } else if is_wasm {
        export_wasm_zip(
            &tx,
            &template_path,
            &output_dir,
            binary_stem,
            packer,
            compression_level,
        )
    } else if is_android {
        export_android_apk(
            &template_path,
            &output_dir,
            &binary_name,
            packer,
            compression_level,
        )
        .and_then(|_| {
            let apk_path = output_dir.join(&binary_name);
            crate::apk_signer::sign_apk(&apk_path)
        })
    } else {
        // Ship the project's compiled Rust scripts beside the game. Only for the
        // copy-based modes and only for this machine's own platform: these are
        // host-shaped libraries, and the template they sit beside carries the
        // shared images they were compiled against. A lean export takes the other
        // route entirely and compiles them into the binary.
        if matches!(packaging_mode, PackagingMode::SeparateFiles | PackagingMode::SingleBinary)
            && Platform::current() == Some(platform)
        {
            let tx_s = tx.clone();
            let mut sp = |m: String| {
                let _ = tx_s.send(ExportMsg::Progress(m));
            };
            let lib_ext = match platform {
                Platform::WindowsX64 | Platform::WindowsArm64 => "dll",
                Platform::MacOSX64 | Platform::MacOSArm64 => "dylib",
                _ => "so",
            };
            // Best-effort: a game that ships without its scripts is still a
            // playable game, and failing the whole export over one is a worse
            // trade than saying so.
            if let Err(e) =
                crate::build::stage_prebuilt_scripts(&project.path, &output_dir, lib_ext, &mut sp)
            {
                let _ = tx.send(ExportMsg::Progress(format!("WARN: {e}")));
            }
            // Same trade for plugins: a `Runtime`-scope one belongs in the game,
            // and the library the editor built is the thing that ships. Read
            // from the user's build cache for the project's own plugins, and
            // from the editor's `plugins/` for the rest.
            if let Some(editor_dir) = crate::build::editor_dir() {
                let native_selection: std::collections::HashSet<String> =
                    selected_plugins.iter().map(|p| p.id.clone()).collect();
                if let Err(e) = crate::build::stage_runtime_native_plugins(
                    &editor_dir,
                    &project.path,
                    &output_dir,
                    lib_ext,
                    Some(&native_selection),
                    &mut sp,
                ) {
                    let _ = tx.send(ExportMsg::Progress(format!("WARN: {e}")));
                }
                // The SDK, when the game is meant to be moddable. That is what
                // turns "loads the plugins we shipped" into "compiles the ones a
                // player writes", and it is the only piece a player needs that
                // the game cannot do without.
                if enable_modding {
                    if let Err(e) =
                        crate::build::stage_modding_sdk(&editor_dir, &output_dir, &mut sp)
                    {
                        let _ = tx.send(ExportMsg::Progress(format!("WARN: {e}")));
                    }
                }
            }
        }

        // On Unix an executable that is not marked executable is not an
        // executable. `SingleBinary` WRITES its output (runtime + appended
        // rpak) rather than copying it, so it lands at the process umask —
        // 0644 — and the only thing the user sees on double-clicking their
        // game is "Permission denied", with nothing to connect it to an export.
        // `SeparateFiles` inherits the mode through `fs::copy` and is marked
        // anyway, so the two modes cannot drift apart again.
        #[cfg(unix)]
        fn mark_executable(path: &std::path::Path) {
            use std::os::unix::fs::PermissionsExt;
            if let Err(e) = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)) {
                warn!("[export] could not mark {} executable: {e}", path.display());
            }
        }
        #[cfg(not(unix))]
        fn mark_executable(_path: &std::path::Path) {}

        // Write the executable plus its rpak: on the executable's tail, or as a
        // sibling `<binary>.rpak` that the runtime's adjacent lookup finds.
        fn ship(
            packer: RpakPacker,
            src: &std::path::Path,
            binary_dest: &std::path::Path,
            rpak_beside: Option<&std::path::Path>,
            compression_level: i32,
        ) -> std::io::Result<()> {
            match rpak_beside {
                Some(rpak) => packer
                    .write_to_file(rpak, compression_level)
                    .and_then(|_| std::fs::copy(src, binary_dest).map(|_| ())),
                None => packer.append_to_binary(src, binary_dest, compression_level),
            }
            .inspect(|_| mark_executable(binary_dest))
        }

        let binary_dest = output_dir.join(&binary_name);
        let rpak_beside = output_dir.join(format!("{}.rpak", binary_stem));
        // Inside a macOS `.app` the rpak never goes on the executable's tail.
        // `codesign` refuses a Mach-O with data appended ("main executable failed
        // strict validation"), so a bundle built that way could never be sealed
        // and would ship carrying the template's editor-bound signature, which the
        // kernel kills. The bundle is already the single unit these modes promise,
        // so the rpak goes beside the executable inside it. See `sign_macos`.
        let embed = !(platform.is_macos() && bundle_app);
        if !embed && packaging_mode != PackagingMode::SeparateFiles {
            let _ = tx.send(ExportMsg::Progress(
                "Inside a .app the game data sits beside the executable rather than in it, so the bundle can be code-signed".into(),
            ));
        }
        let tail_or_beside = |embed: bool| (!embed).then_some(rpak_beside.as_path());

        match packaging_mode {
            PackagingMode::SeparateFiles => {
                let src = compress_exe(&template_path, &tx);
                ship(packer, &src, &binary_dest, Some(&rpak_beside), compression_level)
            }
            PackagingMode::SingleBinary => {
                let src = compress_exe(&template_path, &tx);
                ship(packer, &src, &binary_dest, tail_or_beside(embed), compression_level)
            }
            PackagingMode::LeanSingleBinary => {
                // Recompile a lean static binary from the engine source, then
                // attach the rpak. No dev runtime/dylibs are copied.
                match compile_lean() {
                    Ok(built) => {
                        linked_ids = built.linked;
                        dropped_ids = built.dropped;
                        let src = compress_exe(&built.artefact, &tx);
                        ship(packer, &src, &binary_dest, tail_or_beside(embed), compression_level)
                    }
                    Err(e) => Err(std::io::Error::other(e)),
                }
            }
        }
    };

    // The compressed copy has been consumed by the copy/append above (or was
    // never made). Removing it here rather than in `compress_exe` keeps it alive
    // for exactly as long as it is read, and covers the failure paths too — a
    // leftover 50 MB temp beside a failed export would be baffling.
    if upx_tool.is_some() {
        let _ = std::fs::remove_file(output_dir.join(format!("{binary_name}.upx-tmp")));
    }

    // (The lean binary is statically linked, so it ships none of the dev
    // runtime's sibling dylibs. It DOES still ship plugins — see below.
    // `is_lean` is resolved with the other platform flags, above.)
    match result {
        Ok(()) => {
            if !is_wasm && !is_lean {
                // Copy shared libraries from runtime build (bevy_dylib + std + SDK)
                let _ = tx.send(ExportMsg::Progress("Copying shared libraries...".into()));
                for entry in std::fs::read_dir(&runtime_dir)
                    .into_iter()
                    .flatten()
                    .flatten()
                {
                    let name = entry.file_name();
                    let name_str = name.to_string_lossy();
                    if let Some(ext) = entry.path().extension() {
                        let ext = ext.to_string_lossy();
                        if ext == "dll" || ext == "so" || ext == "dylib" {
                            // ── The shared images, plus the Rust std the binary
                            // imports. Not plugins (they live in `plugins/`) and
                            // not the executables.
                            //
                            // Matched on `_dylib` rather than by name, and that
                            // is a repair as much as a simplification. The list
                            // used to read `renzora.` / `librenzora.`, from when
                            // the contract dylib was `renzora.dll`. It is
                            // `renzora_dylib.dll` now, and `renzora_ember_dylib`
                            // joined it — so the test matched NEITHER, and every
                            // copy-based export since the rename shipped a game
                            // that could not start:
                            //
                            //   The code execution cannot proceed because
                            //   renzora_ember_dylib.dll was not found.
                            //
                            // The pattern covers every one today and any shared
                            // image added later, so the next rename cannot
                            // silently drop one the same way. `bevy_dylib` also
                            // carries a `-<hash>` suffix, which is why this is a
                            // substring test and not an equality one.
                            //
                            // `openxr_loader` rides along for the same reason
                            // `package-release.sh` copies it into every runtime
                            // template by name: the binary imports it, so a game
                            // without it fails to start exactly as it does
                            // without a `_dylib` — the next error in the same
                            // dialog, found the same way.
                            let shared = name_str.contains("_dylib")
                                || name_str.starts_with("std-")
                                || name_str.starts_with("libstd-")
                                || name_str.starts_with("openxr_loader");
                            if shared {
                                // Surfaced, not swallowed: a shared image that
                                // fails to copy ships a game that cannot start
                                // (`Library not loaded: @rpath/...`), and a silent
                                // `let _ =` here is how that reaches a user with no
                                // trace of the cause.
                                if let Err(e) =
                                    std::fs::copy(entry.path(), output_dir.join(&name))
                                {
                                    let _ = tx.send(ExportMsg::Progress(format!(
                                        "WARN: could not copy shared library {name_str}: {e}"
                                    )));
                                }
                            }
                        }
                    }
                }
            }

            // NVIDIA's DLSS libraries, for a Solari game exported from a
            // DLSS-capable build. Lean included: the binary has DLSS compiled
            // in, but the models live in these libraries, which NVIDIA's
            // runtime loads from beside the executable and which cannot be
            // folded into it. Without them the game still runs, on the
            // built-in denoiser, so a copy that fails is a warning, not an
            // error.
            // Resolved here, in the worker, which may be the companion process.
            let dlss_libs = dlss.then(|| crate::build::dlss_source_dir(platform, &runtime_dir)).flatten();
            if let Some(libs) = dlss_libs.as_ref() {
                let _ = tx.send(ExportMsg::Progress("Copying NVIDIA DLSS libraries...".into()));
                for file in crate::build::dlss_files(platform) {
                    // Beside a local build the licence is already called
                    // DLSS_LICENSE.txt; the editor's install keeps NVIDIA's
                    // own name for it one level up.
                    let from = if libs.join(file).is_file() {
                        libs.join(file)
                    } else if *file == "DLSS_LICENSE.txt" {
                        match renzora_platform_api::dlss_runtime::install_root() {
                            Some(root) => root.join("LICENSE.txt"),
                            None => continue,
                        }
                    } else {
                        libs.join(file)
                    };
                    if let Err(e) = std::fs::copy(&from, output_dir.join(file)) {
                        let _ = tx.send(ExportMsg::Progress(format!(
                            "Could not copy {file}: {e}. The game will use the built-in denoiser."
                        )));
                    }
                }
            }

            // Plugins ship with EVERY packaging mode, lean included.
            //
            // A lean export links the ones it can into the binary, and the rest
            // still have to reach the game somehow. Skipping this step entirely
            // was tried and shipped a lean game with zero plugins, silently: no
            // effects and no error, because the host simply found an empty
            // `plugins/` directory.
            //
            // Anything the lean build compiled in is skipped here. Copying it as
            // well would not merely waste space: the host would initialise the
            // plugin twice, and every first-claim registration it makes — a
            // script backend's file extensions, a panel id — would log a
            // duplicate-registration error on the losing copy.
            // Also drops the ones the build refused as unbuildable for this
            // target. Without that they fall through to the "shipped as files"
            // path and are counted as if the packaging mode were the reason —
            // which produced a second, contradictory line in the log claiming a
            // lean export needed to be a lean export.
            let to_copy: Vec<(&str, &std::path::Path)> = selected_plugins
                .iter()
                .filter(|p| !linked_ids.contains(&p.id))
                .filter(|p| {
                    let bare = p.id.strip_prefix("lib").unwrap_or(&p.id);
                    !dropped_ids.iter().any(|d| d == &p.id || d == bare)
                })
                .map(|p| (p.id.as_str(), p.lib.as_path()))
                .collect();
            if !is_wasm && !to_copy.is_empty() {
                let _ = tx.send(ExportMsg::Progress("Copying plugins...".into()));
                let plugins_out = output_dir.join("plugins");
                let _ = std::fs::create_dir_all(&plugins_out);

                // `plugins/<id>/build/<id>.<ext>`, NOT a loose file beside the
                // exe. Both plugin kinds live in that layout now — the loader
                // scans directories and derives a plugin's identity from the
                // directory name, so a flat file is not a plugin it can see.
                //
                // Staged flat, an export ships its plugins and loads none of
                // them: no error, no warning, just a game missing every effect
                // the picker said it had. Which is exactly what shipped before
                // this line was fixed.
                //
                // Matches `build::stage_runtime_native_plugins`, which already
                // wrote this shape for the native half.
                for (id, plugin_path) in &to_copy {
                    let stem = id.strip_prefix("lib").unwrap_or(id).replace('-', "_");
                    let ext = plugin_path
                        .extension()
                        .map(|e| e.to_string_lossy().into_owned())
                        .unwrap_or_else(|| std::env::consts::DLL_EXTENSION.to_string());
                    let dir = plugins_out.join(&stem).join("build");
                    if let Err(e) = std::fs::create_dir_all(&dir) {
                        warn!("[export] Failed to create {}: {}", dir.display(), e);
                        continue;
                    }
                    let dest = dir.join(format!("{stem}.{ext}"));
                    if let Err(e) = std::fs::copy(plugin_path, &dest) {
                        warn!("[export] Failed to copy plugin {stem}: {e}");
                    }
                }
                info!("[export] Copied {} plugins to output", to_copy.len());
            } else if is_wasm && !to_copy.is_empty() {
                // Never silently. A browser cannot load a plugin from a file, so
                // these can only travel inside the module — which is what a lean
                // web export does. Saying so is the difference between "my
                // effects are missing" and a known limitation.
                let _ = tx.send(ExportMsg::Progress(format!(
                    "{} plugin(s) left out: the web can only carry plugins compiled \
                     into the module, which needs the Lean recompile packaging mode.",
                    to_copy.len()
                )));
            }
            if !linked_ids.is_empty() {
                info!(
                    "[export] Linked {} plugins into the binary",
                    linked_ids.len()
                );
            }

            // What the plugins asked to ship beside themselves, into their own
            // folders. After the library copy, so a copied plugin's folder and
            // its files are one; a plugin linked into a lean binary gets the
            // folder here, holding only these. Not for the web, which reads no
            // files beside the game.
            if !plugin_files.is_empty() {
                if is_wasm {
                    let _ = tx.send(ExportMsg::Progress(format!(
                        "{} plugin file(s) left out: a web game cannot read files beside itself.",
                        plugin_files.len()
                    )));
                } else {
                    let _ = tx.send(ExportMsg::Progress("Copying plugin files...".into()));
                    let n = write_plugin_files(&output_dir, &plugin_files, &tx);
                    info!("[export] Wrote {n} plugin file(s)");
                }
            }

            // Pack the shipped libraries too. For a copy-based export this is
            // where nearly all the size is — `bevy_dylib` alone dwarfs the game
            // binary — so compressing only the .exe would look like the toggle
            // did almost nothing. These are packed in place, which is safe in a
            // way the executable is not: nothing is appended to a library, so
            // there is no payload for UPX to lose.
            //
            // A library that will not pack is logged and shipped as-is: UPX
            // declines some inputs (an already-packed file, an unusual section
            // layout), and one such file is no reason to fail an export that has
            // otherwise succeeded.
            if let Some(upx) = upx_tool.as_ref() {
                let mut libs: Vec<std::path::PathBuf> = Vec::new();
                for entry in std::fs::read_dir(&output_dir)
                    .into_iter()
                    .flatten()
                    .flatten()
                {
                    let path = entry.path();
                    let is_lib = path
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| matches!(e, "dll" | "so" | "dylib"));
                    if is_lib {
                        libs.push(path);
                    }
                }
                for entry in std::fs::read_dir(output_dir.join("plugins"))
                    .into_iter()
                    .flatten()
                    .flatten()
                {
                    libs.push(entry.path());
                }
                if !libs.is_empty() {
                    let _ = tx.send(ExportMsg::Progress(format!(
                        "Compressing {} shipped librar{} with UPX…",
                        libs.len(),
                        if libs.len() == 1 { "y" } else { "ies" }
                    )));
                }
                for lib in libs {
                    let label = lib
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    match crate::upx::compress_in_place(upx, &lib) {
                        Ok((before, after)) => {
                            let _ = tx.send(ExportMsg::Progress(crate::upx::savings_line(
                                &label, before, after,
                            )));
                        }
                        Err(e) => {
                            let _ = tx.send(ExportMsg::Progress(format!(
                                "Skipped {label}: {e}"
                            )));
                        }
                    }
                }
            }

            // Last, after everything else has been written into `output_dir` —
            // the binary, its libraries, `plugins/`, the `.rpak`, and any UPX
            // pass over them. Wrapping MOVES that tree inside the bundle, so
            // anything that ran afterwards would be writing beside the bundle
            // rather than into it.
            //
            // The one deliberate exception is the server below, which is a
            // separate deliverable: a headless binary a player never launches
            // belongs beside the bundle, not inside it.
            let mut bundled_app: Option<std::path::PathBuf> = None;
            if bundle_app {
                let tx_progress = tx.clone();
                match crate::bundle::wrap(
                    platform,
                    &crate::bundle::BundleSpec {
                        output_dir: &output_dir,
                        binary_name: &binary_name,
                        app_name: binary_stem,
                        identifier: &format!("org.renzora.{}", crate::bundle::slug(binary_stem)),
                        // The same icon the export already uses for the
                        // executable, so a bundled game and an unbundled one
                        // wear the same face.
                        icon_png: icon_path.as_ref().map(std::path::Path::new),
                    },
                    &mut |line| {
                        let _ = tx_progress.send(ExportMsg::Progress(line));
                    },
                ) {
                    Ok(Some(path)) => {
                        let _ = tx.send(ExportMsg::Progress(format!(
                            "Bundled as {}",
                            path.file_name().unwrap_or_default().to_string_lossy()
                        )));
                        bundled_app = Some(path);
                    }
                    // A platform with no bundle format. The dialog hides the
                    // toggle there, so this is only reachable from a preset made
                    // for another platform — worth neither a message nor a
                    // failure.
                    Ok(None) => {}
                    // Not fatal. The export itself succeeded and the tree beside
                    // the bundle is exactly what an unbundled export produces,
                    // so the game still ships — it just ships as a folder.
                    Err(e) => {
                        let _ = tx.send(ExportMsg::Progress(format!(
                            "Could not bundle the export ({e}); shipped as a folder instead"
                        )));
                    }
                }
            }

            // Server export: `server.rpak` plus a launcher that runs the game
            // binary with `--server`. It reuses the game binary, so the launcher
            // must find it where the wrap left it: inside the `.app` on macOS.
            let server_note = if include_server {
                let game_exe = match bundled_app.as_deref() {
                    Some(app) if platform.is_macos() => format!(
                        "{}/Contents/MacOS/{}",
                        app.file_name().unwrap_or_default().to_string_lossy(),
                        binary_name
                    ),
                    _ => binary_name.to_string(),
                };
                match export_server_standalone(
                    &tx,
                    &project,
                    &game_exe,
                    platform,
                    compression_level,
                    &output_dir,
                ) {
                    Ok(server_files) => format!(" + server ({server_files} files)"),
                    Err(e) => format!(" (server failed: {e})"),
                }
            } else {
                String::new()
            };

            // Code-sign LAST, once every file the game ships is in place, since a
            // seal covers only what exists when it is made. A copy-mode export
            // carries the template's editor-bound signature, which the kernel
            // kills outside the editor's bundle, so this is what lets it launch.
            // Ad-hoc by default; a Developer ID and a notary key, when set in the
            // environment, upgrade it to a notarized bundle. A failure is reported
            // and the export still completes, so the developer can see what was
            // produced. See `sign_macos` for the layout and its limits.
            if platform.is_macos() {
                let cfg = crate::sign_macos::resolve_from_env();
                let tx_s = tx.clone();
                let mut sp = |m: String| {
                    let _ = tx_s.send(ExportMsg::Progress(m));
                };
                if let Err(e) =
                    crate::sign_macos::seal(&output_dir, bundled_app.as_deref(), &cfg, &mut sp)
                {
                    let _ = tx.send(ExportMsg::Progress(format!(
                        "WARN: could not code-sign the macOS export ({e})"
                    )));
                }
            }

            let _ = tx.send(ExportMsg::Done(format!(
                "Exported {} files{} to {}",
                file_count,
                server_note,
                output_dir.display()
            )));
        }
        Err(e) => {
            let e = e.to_string();
            let msg = if e == CANCELLED { e } else { format!("Export failed: {}", e) };
            let _ = tx.send(ExportMsg::Error(msg));
        }
    }
}

/// Write the dedicated-server data bundle and launcher alongside the game
/// export. The server reuses the **game binary** (run with `--server`) — no
/// separate server executable is produced. Output:
///   - `server.rpak` — project assets stripped for server use (no visuals).
///   - `server.bat` / `server.sh` — runs the game binary in server mode,
///     pointed at `server.rpak` via `--rpak`.
fn export_server_standalone(
    tx: &mpsc::Sender<ExportMsg>,
    project: &CurrentProject,
    // The game executable's path relative to `output_dir`: its bare file name,
    // or a path into the bundle when the export was wrapped.
    game_exe: &str,
    platform: Platform,
    compression_level: i32,
    output_dir: &std::path::Path,
) -> Result<usize, String> {
    let _ = tx.send(ExportMsg::Progress("Packing server assets...".into()));

    let mut server_packer = pack_project_filtered(&project.path, SERVER_EXTENSIONS)
        .map_err(|e| format!("Failed to pack server assets: {}", e))?;

    server_packer.strip_for_server();

    let server_file_count = server_packer.len();

    let _ = tx.send(ExportMsg::Progress("Writing server bundle...".into()));

    // Always a standalone `server.rpak`; the launcher points the game binary at
    // it with `--rpak`, so the client's packaging mode doesn't matter here.
    let rpak_path = output_dir.join("server.rpak");
    server_packer
        .write_to_file(&rpak_path, compression_level)
        .map_err(|e| format!("Failed to write server.rpak: {}", e))?;

    write_server_launcher(output_dir, game_exe, platform)
        .map_err(|e| format!("Failed to write server launcher: {}", e))?;

    Ok(server_file_count)
}

/// Write a `server.bat` (Windows) / `server.sh` (Linux/macOS) launcher that runs
/// the game binary in dedicated-server mode against `server.rpak`.
fn write_server_launcher(
    output_dir: &std::path::Path,
    game_binary: &str,
    platform: Platform,
) -> std::io::Result<()> {
    match platform {
        Platform::WindowsX64 => {
            let path = output_dir.join("server.bat");
            std::fs::write(
                path,
                format!(
                    "@echo off\r\n\"%~dp0{}\" --server --rpak \"%~dp0server.rpak\" %*\r\n",
                    game_binary
                ),
            )?;
        }
        Platform::LinuxX64 | Platform::MacOSX64 | Platform::MacOSArm64 => {
            let path = output_dir.join("server.sh");
            std::fs::write(
                &path,
                format!(
                    "#!/bin/sh\ndir=\"$(dirname \"$0\")\"\nexec \"$dir/{}\" --server --rpak \"$dir/server.rpak\" \"$@\"\n",
                    game_binary
                ),
            )?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;
            }
        }
        _ => {}
    }
    Ok(())
}
