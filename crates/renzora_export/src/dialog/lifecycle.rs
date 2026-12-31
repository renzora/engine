//! Opening and closing the dialog, and the three reads it defers until they are
//! actually needed: the Docker probe, the plugin scan, and the project file crawl.

use bevy::ecs::world::CommandQueue;
use bevy::prelude::*;

use renzora_ui::font::EmberFonts;
use renzora_ui::UiInteraction;

use crate::overlay::{
    ensure_release_fetch, poll_download_task, poll_export_task, poll_release_fetch,
    ExportOverlayState, ExportProgress, PackagingMode,
};
use crate::templates::Platform;

use super::{ExportRoot, FilesAction, FilesBulk, LogScroll};

/// Probe Docker once per selected platform.
///
/// Only for a cross-platform lean build, which is the only combination that
/// needs a container: a lean build recompiles the engine, and cargo can only
/// target the host. Probing spawns a process, so it is keyed on the platform and
/// runs again only when that changes — never per frame.
fn probe_docker(world: &mut World) {
    let Some(state) = world.get_resource::<ExportOverlayState>() else { return };
    let needed = state.packaging_mode == PackagingMode::LeanSingleBinary
        && Platform::current() != Some(state.platform);
    let platform = state.platform;
    if !needed {
        // Clear so re-selecting a cross platform re-probes: the user may have
        // started Docker Desktop in between, and a stale "not running" would be
        // a dead end with no way to retry.
        if state.docker.is_some() {
            if let Some(mut s) = world.get_resource_mut::<ExportOverlayState>() {
                s.docker = None;
                s.docker_probed_for = None;
            }
        }
        return;
    }
    if state.docker_probed_for == Some(platform) {
        return;
    }
    let status = crate::docker::probe();
    if let Some(mut s) = world.get_resource_mut::<ExportOverlayState>() {
        s.docker = Some(status);
        s.docker_probed_for = Some(platform);
    }
}

pub(super) fn manage_export_modal(world: &mut World) {
    let visible = world.get_resource::<ExportOverlayState>().is_some_and(|s| s.visible);
    let mut q = world.query_filtered::<Entity, With<ExportRoot>>();
    let existing: Vec<Entity> = q.iter(world).collect();
    // The modal is opening this frame: throw away the previous scan so the
    // features and plugins are re-detected from the project as it stands right
    // now. Editing a scene and re-opening the dialog should change what it
    // offers, and before this the first scan of the session was the only one — a
    // project that gained a terrain after the dialog had been opened once still
    // exported without it.
    //
    // Unconditional, saved presets included. A preset's feature map is captured
    // automatically (`sync_active_preset` runs on every close and every export),
    // so it records the last state rather than a decision, and honouring it here
    // pinned every project that had ever been exported to whatever its map
    // happened to hold. A preset is for the platform, packaging, output path and
    // window — the features are the project's own answer, re-read each time.
    //
    // Done before `scan_plugins` rather than in the spawn branch below, because
    // the checkboxes are built from `capabilities` at spawn time and a re-scan a
    // frame later would leave them showing the old answer.
    if visible && existing.is_empty() {
        if let Some(mut s) = world.get_resource_mut::<ExportOverlayState>() {
            s.plugins_scanned = false;
            s.plugins_scanned_for = None;
            s.choices_pinned = false;
        }
        // A search typed last time would open the Features tab showing a
        // filtered list with no reason visible for it.
        if let Some(mut ui) = world.get_resource_mut::<super::ExportDialogUi>() {
            ui.feature_query.clear();
            ui.feature_filter = super::FeatureFilter::All;
        }
    }
    if visible {
        // Presets belong to the open project, so this both fills an empty list
        // on first open and swaps it when the user changes project without
        // closing the editor. It no-ops once loaded for that path.
        if let Some(root) =
            world.get_resource::<renzora_project_api::CurrentProject>().map(|p| p.path.clone())
        {
            if let Some(mut state) = world.get_resource_mut::<ExportOverlayState>() {
                state.load_presets(&root);
            }
        }
        probe_docker(world);
        // Not on the frame the dialog opens. That frame reads the whole project
        // (`scan_plugins` below) and builds every tab, which on a large project
        // takes longer than the network watchdog's two seconds. The lookup runs
        // on its own thread, but it needs the frame pump to tick while it waits,
        // and a pump that has not ticked for two seconds is reported as "the
        // frame loop is not running". Starting a frame later puts the slow
        // frames behind it. The settings pane (and its file tree, one row per
        // project file) is built a frame after the modal, so that is what to
        // wait for.
        let pane_built = world
            .query::<&super::RightPane>()
            .iter(world)
            .any(|p| p.sig.is_some());
        if pane_built {
            ensure_release_fetch(world);
        }
        poll_release_fetch(world);
        poll_export_task(world);
        follow_log_tail(world);
        apply_files_bulk(world);
        poll_download_task(world);
        scan_plugins(world);
    }

    if visible && existing.is_empty() {
        let Some(fonts) = world.get_resource::<EmberFonts>().cloned() else { return };
        let has_project = world.get_resource::<renzora_project_api::CurrentProject>().is_some();
        let mut queue = CommandQueue::default();
        {
            let mut commands = Commands::new(&mut queue, world);
            super::frame::spawn_modal(&mut commands, &fonts, has_project);
        }
        queue.apply(world);
    } else if !visible && !existing.is_empty() {
        for e in existing {
            world.entity_mut(e).despawn();
        }
    }
}

/// Whether a project file is something a game could load, and so belongs in the
/// Files tab at all.
///
/// Everything listed ships by default, so what never belongs in an archive must
/// not be listed: Rust source (compiled into the game, and nobody means to hand
/// it to players), and the programs and archives an earlier export left in a
/// folder inside the project, each of which would otherwise nest a whole game
/// inside the next one.
fn is_game_content(key: &str) -> bool {
    const NEVER: &[&str] = &["rs", "rpak", "exe", "dll", "so", "dylib", "pdb", "apk", "ipa"];
    let name = key.rsplit('/').next().unwrap_or(key);
    let ext = name.rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase());
    !name.starts_with('.') && !ext.is_some_and(|ext| NEVER.contains(&ext.as_str()))
}

/// Run the Files tab's bulk buttons.
///
/// "Only detected" reads the whole project (every scene, every script, every
/// referenced file), the same cost the export's own crawl pays, which is why it
/// happens on the click and not when the dialog opens.
fn apply_files_bulk(world: &mut World) {
    let mut action = None;
    {
        let mut q = world.query::<(&UiInteraction, &FilesBulk)>();
        for (interaction, bulk) in q.iter(world) {
            if *interaction == UiInteraction::Pressed {
                action = Some(bulk.0);
            }
        }
    }
    let Some(action) = action else { return };
    let chosen = match action {
        FilesAction::All => world
            .get_resource::<ExportOverlayState>()
            .map(|s| s.project_files.iter().cloned().collect())
            .unwrap_or_default(),
        FilesAction::None => Default::default(),
        FilesAction::Detected => {
            let Some(root) = world
                .get_resource::<renzora_project_api::CurrentProject>()
                .map(|p| p.path.clone())
            else {
                return;
            };
            match renzora_rpak::referenced_keys(&root) {
                Ok(keys) => keys.into_iter().collect(),
                // The old selection stays: an empty one would export a game
                // with nothing in it.
                Err(e) => {
                    warn!("[export] could not work out which files the project uses: {e}");
                    return;
                }
            }
        }
    };
    if let Some(mut s) = world.get_resource_mut::<ExportOverlayState>() {
        s.included_files = Some(chosen);
    }
}

/// Put the end of the build log on screen the moment the build stops.
///
/// The log view already follows the tail while output streams in, and already
/// releases that follow if the reader scrolls up — which is right during a
/// build, and wrong the instant it ends. What matters then is the last line: an
/// export that failed says why on it, and cargo will have pushed that a long way
/// below the fold. A reader who had scrolled up to watch the packing list went
/// looking for an error they could not see.
///
/// Fires once per finish, on the transition into `Done`/`Error`, so it never
/// fights someone scrolling back through a finished log.
fn follow_log_tail(world: &mut World) {
    let finished = matches!(
        world.get_resource::<ExportOverlayState>().map(|s| &s.progress),
        Some(ExportProgress::Done(_)) | Some(ExportProgress::Error(_))
    );
    {
        let mut state = world.get_resource_or_insert_with(LogTailState::default);
        if finished == state.finished {
            return;
        }
        state.finished = finished;
    }
    if !finished {
        return;
    }
    let mut q = world.query_filtered::<&mut renzora_ui::widgets::EmberScroll, With<LogScroll>>();
    for mut scroll in q.iter_mut(world) {
        scroll.stick_to_bottom();
    }
}

/// Whether [`follow_log_tail`] has already handled the current finish.
#[derive(Resource, Default)]
struct LogTailState {
    finished: bool,
}

/// The installed plugins a game of `project` may take, sorted by id.
///
/// From the EDITOR's `plugins/`, not the platform template's. A plugin links the
/// real Bevy and is compiled against this editor's shared images; the library
/// that ships is the one the editor built, which is also why only a host,
/// copy-based export can take them.
///
/// Editor-scope ones are left out entirely rather than shown and refused. They
/// can never ship, so offering a switch for one would be a control whose only
/// setting is off.
pub(crate) fn runtime_plugins(
    project: Option<&renzora_project_api::CurrentProject>,
    lib_ext: &str,
) -> Vec<renzora_native_plugin::InstalledNativePlugin> {
    let Some(editor_dir) = crate::build::editor_dir() else {
        return Vec::new();
    };
    // Switched off in the project, so not on offer: the export would leave it
    // out whatever was ticked.
    let off = |id: &str| {
        project.is_some_and(|p| {
            p.config.disabled_plugins.iter().any(|d| d == id)
                && renzora_platform_api::project_plugins_dir(&p.path).join(id).is_dir()
        })
    };
    // Every plugin root: on macOS the user's installs are outside the bundle,
    // and a picker that could not see them would offer no way to ship them.
    let mut plugins: Vec<_> =
        renzora_native_plugin::installed_for(&editor_dir, project.map(|p| p.path.as_path()), lib_ext)
            .plugins
            .into_iter()
            .filter(|p| p.scope == renzora_platform_api::NativePluginScope::Runtime && !off(&p.id))
            .collect();
    plugins.sort_by(|a, b| a.id.cmp(&b.id));
    plugins
}

/// What a project file says when it uses the plugin `id`.
///
/// A plugin id is the library's stem (`renzora_matrix`); a scene names
/// components by their defining crate (`renzora_matrix::MatrixSettings`). The
/// scan reads scripts, markup and authored assets as well as scenes, so a plugin
/// only a script reaches for is found too.
pub(crate) fn plugin_needle(id: &str) -> String {
    format!("{}::", id.strip_prefix("lib").unwrap_or(id))
}

/// The ids among `plugins` that the scanned project uses; all of them when there
/// is no scan to go by. The scan must have been given every [`plugin_needle`].
pub(crate) fn needed_plugins(
    plugins: &[renzora_native_plugin::InstalledNativePlugin],
    scan: Option<&crate::capabilities::ProjectScan>,
) -> std::collections::HashSet<String> {
    // A language plugin is needed by its script files, which no scene names by
    // the plugin's crate: a scene refers to `scripts/player.cs` by path.
    let exports = renzora_project_api::plugin_exports();
    let runs_scripts_here = |id: &str| {
        let bare = id.strip_prefix("lib").unwrap_or(id);
        exports.iter().any(|e| {
            (e.plugin == id || e.plugin == bare)
                && scan.is_some_and(|scan| e.script_extensions.iter().any(|x| scan.has_extension(x)))
        })
    };
    plugins
        .iter()
        .map(|p| &p.id)
        .filter(|id| scan.is_none_or(|scan| scan.saw(&plugin_needle(id))) || runs_scripts_here(id))
        .cloned()
        .collect()
}

fn scan_plugins(world: &mut World) {
    // Re-scan when the target platform changes: the plugin set is whatever that
    // platform's template brought with it, not whatever the editor happens to
    // have loaded. `plugins_scanned` alone would pin the first platform's list.
    let platform = world.resource::<ExportOverlayState>().platform;
    {
        let s = world.resource::<ExportOverlayState>();
        if s.plugins_scanned && s.plugins_scanned_for == Some(platform) {
            return;
        }
    }
    let lib_ext = match platform {
        Platform::WindowsX64 | Platform::WindowsArm64 => "dll",
        Platform::MacOSX64 | Platform::MacOSArm64 => "dylib",
        _ => "so",
    };
    let plugins = runtime_plugins(world.get_resource::<renzora_project_api::CurrentProject>(), lib_ext);

    // Read the project once, and let it choose both halves of the dialog: which
    // plugins to pre-tick, and which engine features to leave on.
    //
    // With no project, or a project holding no scenes, `scan` is `None` and both
    // halves fall back to selecting everything / plain defaults.
    let project_root = world
        .get_resource::<renzora_project_api::CurrentProject>()
        .map(|p| p.path.clone());
    let extra: Vec<String> = plugins.iter().map(|p| plugin_needle(&p.id)).collect();
    // The walk itself, kept whole for the Files tab: its file list is a
    // directory listing, and is right whether or not a scene could be read. A
    // project whose only scene is past `MAX_SCANNED_FILE` (a terrain stored
    // inline makes a scene hundreds of megabytes) has `saw_scene` false, and
    // filtering the walk away showed it an empty tree: "2 of 0 files".
    let walk = project_root
        .as_deref()
        .map(|root| crate::capabilities::scan_project(root, &extra));
    let project_files: Vec<String> = walk
        .as_ref()
        .map(|w| w.files.iter().filter(|key| is_game_content(key)).cloned().collect())
        .unwrap_or_default();
    let has_project = walk.is_some();
    // Detection still needs evidence: with no scene read, `None` keeps both
    // halves on their safe fallbacks (everything ticked, plain defaults).
    let scan = walk.filter(|s| s.saw_scene);

    let mut s = world.resource_mut::<ExportOverlayState>();
    // Both halves are skipped when a preset is driving the dialog: a preset is a
    // saved answer to exactly these two questions, and re-deriving them here
    // would throw it away one frame after the user loaded it.
    // The project's file list, for the Files tab. Cleared with the rest when the
    // scan finds no project, so a stale list cannot outlive the project it came
    // from.
    // Every file ships until the user says otherwise. The crawl used to choose,
    // and whatever it could not find was missing from the game with nothing said
    // until a player reached it; a file too many only costs space. Kept across a
    // reopen only while a preset pins the choices AND the list is the same one:
    // ticks made for another project would name none of this one's files.
    if !s.choices_pinned || s.included_files.is_none() || s.project_files != project_files {
        s.included_files = has_project.then(|| project_files.iter().cloned().collect());
    }
    s.project_files = project_files;
    // Kept even when a preset pins the working copy: it is the reference the
    // Features tab marks changes against, and that is still the project's own
    // answer whoever chose the current values.
    s.detected_capabilities = crate::capabilities::defaults_from_scan(scan.as_ref());
    if !s.choices_pinned {
        // Replaced, not merged. This runs again on every fresh open, so merging
        // would make the selection a high-water mark — a plugin detected once
        // would stay ticked after the scene that used it was deleted.
        s.selected_plugins = needed_plugins(&plugins, scan.as_ref());
        s.capabilities = s.detected_capabilities.clone();
    }
    s.available_plugins = plugins;
    s.plugins_scanned = true;
    s.plugins_scanned_for = Some(platform);
}

#[cfg(test)]
mod tests {
    use super::is_game_content;

    /// Everything listed ships by default, so source code and an earlier
    /// export's output must never reach the list.
    #[test]
    fn source_and_old_exports_are_not_game_content() {
        for key in ["scripts/hud.rs", "build/Game/game.rpak", "build/Game/Game.EXE", "scenes/.gitignore"] {
            assert!(!is_game_content(key), "{key}");
        }
        for key in ["project.toml", "scripts/door.lua", "audio/a.wav", "models/hero.rvg", "LICENSE"] {
            assert!(is_game_content(key), "{key}");
        }
    }
}
