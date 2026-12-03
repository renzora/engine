//! Click handling and file opening: the grid tile, the tree row, the tree tabs,
//! the back button, the two search boxes, the thumbnail requests for whatever is
//! on screen, and the routing that decides whether a double-clicked file belongs
//! to an in-editor editor or to the OS default app.

use std::path::{Path, PathBuf};

use bevy::prelude::*;

use renzora_editor_framework::{
    EditorCommands, MaterialThumbnailRegistry, ModelThumbnailRegistry, SceneThumbnailRegistry,
};
use renzora_ember::widgets::EmberTextInput;
use renzora_ember::UiInteraction;

use crate::ops::track_recent;
use crate::state::{
    thumb_kind, AssetBack, AssetNameLabel, AssetSearch, AssetTile, NativeAssets, RenameSurface,
    ThumbKind, TreeNav, TreeSearch, TreeTabBtn, TreeToggle,
};
use crate::tree::descendants;
use crate::thumbnails::ThumbnailCache;

pub(crate) fn tree_toggle_click(
    q: Query<(&UiInteraction, &TreeToggle), Changed<UiInteraction>>,
    mut state: ResMut<NativeAssets>,
) {
    for (interaction, toggle) in &q {
        if *interaction == UiInteraction::Pressed {
            if state.expanded.contains(&toggle.0) {
                state.expanded.remove(&toggle.0);
            } else {
                state.expanded.insert(toggle.0.clone());
            }
        }
    }
}

/// Run condition for [`tree_nav_click`]: the three states its body acts on. A
/// press is recorded on the down edge and decided on the up edge, and every
/// release gets through, so the gate cannot strand a recorded press.
pub(crate) fn tree_nav_may_act(state: Res<NativeAssets>, mouse: Res<ButtonInput<MouseButton>>) -> bool {
    state.renaming.is_some()
        || mouse.just_pressed(MouseButton::Left)
        || mouse.just_released(MouseButton::Left)
}

pub(crate) fn tree_nav_click(
    q: Query<(&UiInteraction, &TreeNav)>,
    names: Query<(&UiInteraction, &AssetNameLabel)>,
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    time: Res<Time>,
    windows: Query<&Window>,
    mut state: ResMut<NativeAssets>,
    mut press: Local<Option<(PathBuf, Vec2, bool)>>,
    mut last_click: Local<Option<(PathBuf, f64)>>,
) {
    // While a rename field is open, the field owns clicks — don't navigate/re-arm.
    if state.renaming.is_some() {
        *press = None;
        return;
    }
    let cursor = windows.iter().find_map(|w| w.cursor_position());
    if mouse.just_pressed(MouseButton::Left) {
        if let (Some((_, nav)), Some(c)) =
            (q.iter().find(|(i, _)| **i == UiInteraction::Pressed), cursor)
        {
            // Whether the press landed on the row's *name*, recorded now: the
            // gesture is decided on release, by which time the label's
            // `UiInteraction` has already fallen back to `Hovered`.
            let on_name = names
                .iter()
                .any(|(i, l)| *i == UiInteraction::Pressed && l.path == nav.0);
            *press = Some((nav.0.clone(), c, on_name));
        }
    }
    // Navigate on release only if it was a click (no drag) — a press that moved
    // >5px is a folder drag (handled by `asset_drag`), not a navigation.
    if mouse.just_released(MouseButton::Left) {
        if let Some((path, origin, on_name)) = press.take() {
            let moved = cursor.map(|c| c.distance(origin) > 5.0).unwrap_or(false);
            if moved {
                return;
            }
            let ctrl = keys.any_pressed([
                KeyCode::ControlLeft,
                KeyCode::ControlRight,
                KeyCode::SuperLeft,
                KeyCode::SuperRight,
            ]);
            let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
            if shift {
                // Shift-click selects the folder and everything in it, at any
                // depth: the quick way to grab a whole imported model or a
                // texture set for a move or a delete. Ctrl held as well adds to
                // the selection rather than replacing it. The folder opens so
                // what was selected is on screen.
                if !ctrl {
                    state.selection.clear();
                }
                state.selection.insert(path.clone());
                state.selection.extend(descendants(&path));
                state.selected = Some(path.clone());
                state.selection_anchor = Some(path.clone());
                state.expanded.insert(path);
            } else if ctrl {
                // Ctrl-click toggles a folder in the selection (for a batch
                // delete) instead of navigating.
                state.click_select_in(&path, true, false, &[]);
            } else {
                let now = time.elapsed_secs_f64();
                let double = last_click
                    .as_ref()
                    .is_some_and(|(p, t)| *p == path && now - t < 0.4);
                let was_sole = state.selection.len() == 1
                    && state.selected.as_deref() == Some(path.as_path());
                if double {
                    // Double-click = open: (re)navigate, cancel any armed rename.
                    *last_click = None;
                    state.rename_arm = None;
                    state.current = Some(path.clone());
                } else if was_sole && on_name {
                    // Slow second click on the already-selected folder's *name*
                    // arms a rename (fired by `rename_arm_fire` after the
                    // double-click window) — the same gesture the grid uses.
                    //
                    // The name, not the row: clicking anywhere else on an
                    // already-selected folder has to stay the fold-the-branch
                    // gesture below, or the only way to collapse a folder you
                    // just opened is the caret.
                    state.rename_arm = Some((path.clone(), now, RenameSurface::Tree));
                    *last_click = Some((path, now));
                } else {
                    // First click: navigate, select this folder, toggle expansion.
                    state.current = Some(path.clone());
                    state.selection.clear();
                    state.selection.insert(path.clone());
                    state.selected = Some(path.clone());
                    state.selection_anchor = Some(path.clone());
                    if state.expanded.contains(&path) {
                        state.expanded.remove(&path);
                    } else {
                        state.expanded.insert(path.clone());
                    }
                    *last_click = Some((path, now));
                }
            }
        }
    }
}

pub(crate) fn tree_tab_click(
    q: Query<(&UiInteraction, &TreeTabBtn), Changed<UiInteraction>>,
    mut state: ResMut<NativeAssets>,
) {
    for (interaction, btn) in &q {
        if *interaction == UiInteraction::Pressed && state.tree_tab != btn.0 {
            state.tree_tab = btn.0;
        }
    }
}

/// Mirror the narrow-mode search field into `tree_search` (same shape as
/// `search_sync` for the toolbar box, kept separate — see [`TreeSearch`]).
pub(crate) fn tree_search_sync(
    input: Query<&EmberTextInput, With<TreeSearch>>,
    mut state: ResMut<NativeAssets>,
) {
    for inp in &input {
        if state.tree_search != inp.value {
            state.tree_search = inp.value.clone();
        }
    }
}

pub(crate) fn tile_click(
    q: Query<(&UiInteraction, &AssetTile), Changed<UiInteraction>>,
    names: Query<(&UiInteraction, &AssetNameLabel), Changed<UiInteraction>>,
    mut state: ResMut<NativeAssets>,
    time: Res<Time>,
    keyboard: Res<ButtonInput<KeyCode>>,
    project: Option<Res<renzora_project_api::CurrentProject>>,
    cmds: Option<Res<EditorCommands>>,
) {
    // While an inline rename is active, let clicks fall through to its text field
    // (focus/caret) instead of re-selecting or navigating into the folder.
    if state.renaming.is_some() {
        return;
    }
    let now = time.elapsed_secs_f64();
    let ctrl = keyboard.pressed(KeyCode::ControlLeft) || keyboard.pressed(KeyCode::ControlRight);
    let shift = keyboard.pressed(KeyCode::ShiftLeft) || keyboard.pressed(KeyCode::ShiftRight);
    let root = project.as_ref().map(|p| p.path.clone());
    // Whether this item was *already* the sole selection before this click — the
    // gate for explorer-style click-the-name-to-rename (so the click that first
    // selects an item never renames). Captured before the loop mutates selection.
    let prev_sole = (state.selection.len() == 1).then(|| state.selected.clone()).flatten();
    // The name label pressed this frame (its tile is also Pressed, since the
    // label passes the pointer through), with the surface it is drawn on: a tree file row
    // carries an `AssetTile` too, and its rename belongs to the tree.
    let name_pressed = names
        .iter()
        .find(|(i, _)| **i == UiInteraction::Pressed)
        .map(|(_, n)| (n.path.clone(), n.surface));
    // The tile this press *single*-clicked, if any. Gating the rename arm on it
    // (rather than on `last_click`, which survives the frame) keeps a name press
    // on one surface from arming a rename for a stale click on the other.
    let mut single_click: Option<PathBuf> = None;
    for (interaction, tile) in &q {
        if *interaction != UiInteraction::Pressed {
            continue;
        }
        let double = state
            .last_click
            .as_ref()
            .is_some_and(|(p, t)| p == &tile.path && now - t < 0.4);
        if double {
            state.last_click = None;
            // A double-click opens/navigates — cancel any rename armed by its
            // first click so the field doesn't pop up after we've opened the item,
            // and drop the deferred single-select so release doesn't re-add it.
            state.rename_arm = None;
            state.pending_single_select = None;
            if tile.is_dir {
                state.current = Some(tile.path.clone());
                state.selected = None;
                state.selection.clear();
            } else {
                open_file(&cmds, &tile.path);
                track_recent(&mut state, &tile.path, root.as_deref());
            }
        } else if !ctrl
            && !shift
            && state.selection.len() > 1
            && state.selection.contains(&tile.path)
        {
            // Pressing an item that's already part of a multi-selection: keep the
            // whole selection intact so a drag can carry it (drag-to-viewport),
            // and defer the collapse-to-single to release if this turns out to be
            // a plain click rather than a drag.
            state.pending_single_select = Some(tile.path.clone());
            state.selected = Some(tile.path.clone());
            state.last_click = Some((tile.path.clone(), now));
            single_click = Some(tile.path.clone());
        } else {
            // Single click selects (ctrl toggles, shift range-selects); a second
            // click within 0.4s opens / navigates.
            state.click_select(&tile.path, ctrl, shift);
            state.pending_single_select = None;
            state.last_click = Some((tile.path.clone(), now));
            single_click = Some(tile.path.clone());
        }
    }
    // Clicking the name label of the already-sole-selected item arms a rename on
    // the surface that label is drawn on. `single_click == Some(path)` confirms
    // this press was a single click on that very tile (a double-click never sets
    // it), so double-click-to-open still wins.
    if let Some((p, surface)) = name_pressed {
        let single = single_click.as_deref() == Some(p.as_path());
        if single && prev_sole.as_deref() == Some(p.as_path()) && state.rename_arm.is_none() {
            state.rename_arm = Some((p, now, surface));
        }
    }
}

/// Open a non-folder asset. Editor-backed kinds (scripts, templates, materials,
/// particles, scenes, shaders, plain text) route to their in-editor
/// editor/layout via [`crate::open_double_clicked`]; everything else (textures,
/// audio, …) falls back to the OS default app. Deferred through `EditorCommands`
/// because the routing needs `&mut World`.
pub(crate) fn open_file(cmds: &Option<Res<EditorCommands>>, path: &Path) {
    let Some(cmds) = cmds else {
        if !opens_in_editor(path) {
            os_open(path);
        }
        return;
    };
    if is_code_kind(path) {
        let p = path.to_path_buf();
        cmds.push(move |w: &mut World| open_in_code_editor(w, p));
    } else if opens_in_editor(path) {
        let p = path.to_path_buf();
        cmds.push(move |w: &mut World| crate::open_double_clicked(w, p));
    } else {
        os_open(path);
    }
}

/// Whether double-clicking the file should open it inside the editor (vs the OS
/// default app). Mirrors the egui browser's `open_double_clicked` routing.
fn opens_in_editor(path: &Path) -> bool {
    renzora_editor_framework::doc_kind_for_path(path).is_some() || is_editable_text(path)
}

/// Code-editor-backed kinds: scripts, shaders and plain text. These open
/// straight into `CodeEditorState` (no layout switch).
///
/// A `.html` UI template is deliberately **not** one of them any more. It is
/// `DocTabKind::Ui`, which opens the canvas — the code editor is tabbed beside
/// it in the UI workspace for whoever wants the markup.
fn is_code_kind(path: &Path) -> bool {
    use renzora_editor_framework::DocTabKind;
    matches!(
        renzora_editor_framework::doc_kind_for_path(path),
        Some(DocTabKind::Script | DocTabKind::Shader)
    ) || is_editable_text(path)
}

/// Text formats the code editor opens that aren't covered by `doc_kind_for_path`.
fn is_editable_text(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase().as_str(),
        "rs" | "json" | "toml" | "yaml" | "yml" | "txt" | "md" | "css"
    )
}

/// Context-menu "Open …" label + icon for an asset, or `None` if it has no
/// in-editor opener (a folder, texture, audio clip, …).
pub(crate) fn open_action(path: &Path) -> Option<(&'static str, String)> {
    use renzora_editor_framework::DocTabKind;
    if path.is_dir() {
        return Some(("folder-open", renzora_lang_api::t("common.open")));
    }
    match renzora_editor_framework::doc_kind_for_path(path) {
        Some(DocTabKind::Material) => Some(("palette", renzora_lang_api::t("assets.open_in.material_editor"))),
        Some(DocTabKind::Particle) => Some(("sparkle", renzora_lang_api::t("assets.open_in.particle_editor"))),
        Some(DocTabKind::TerrainGraph) => Some(("mountains", renzora_lang_api::t_or("assets.open_in.terrain_graph", "Open in Terrain Graph"))),
        Some(DocTabKind::Scene) => Some(("film-slate", renzora_lang_api::t("assets.open_in.scene"))),
        Some(DocTabKind::Script) | Some(DocTabKind::Shader) => Some(("code", renzora_lang_api::t("assets.open_in.code_editor"))),
        // Without this arm a `.html` fell through to `None` and lost its
        // right-click **Open** entirely the moment it stopped being a `Script`.
        Some(DocTabKind::Ui) => Some(("browser", renzora_lang_api::t_or("assets.open_in.ui_editor", "Open in UI Editor"))),
        _ if is_editable_text(path) => Some(("code", renzora_lang_api::t("assets.open_in.code_editor"))),
        _ => None,
    }
}

/// Context-menu open: navigate into folders, route files to their editor.
pub(crate) fn open_from_menu(world: &mut World, path: &Path) {
    if path.is_dir() {
        if let Some(mut s) = world.get_resource_mut::<NativeAssets>() {
            s.current = Some(path.to_path_buf());
            s.selected = None;
        }
    } else if is_code_kind(path) {
        open_in_code_editor(world, path.to_path_buf());
    } else {
        crate::open_double_clicked(world, path.to_path_buf());
    }
}

/// Open a script/shader/template/text file in the code editor — as a **document
/// tab**, like every other kind the browser opens.
///
/// It used to insert `OpenCodeEditorFile` and stop there, which is why a
/// double-clicked script was the one asset that opened without appearing in the
/// tab strip: nothing had told `DocumentTabState` about it. `open_asset_tab`
/// does that, focuses an already-open tab instead of opening a second one, and
/// inserts the `OpenCodeEditorFile` request itself for script/shader kinds — so
/// the file still lands in `CodeEditorState` exactly as before.
///
/// Text formats the kind table doesn't know (`.rs`, `.toml`, `.md`, `.css`) open
/// as `Script` tabs: the code editor is what holds them, and `Script` is the kind
/// that routes there.
fn open_in_code_editor(world: &mut World, path: PathBuf) {
    use renzora_editor_framework::DocTabKind;
    let kind = renzora_editor_framework::doc_kind_for_path(&path).unwrap_or(DocTabKind::Script);
    renzora_editor_framework::open_asset_tab(world, &path, kind);

    // Nothing here for the bevy_ui shell's dock: revealing the code-editor panel
    // there is `sync_workspace_to_active_doc`'s job now, because it runs *after*
    // the workspace switch the new tab triggers. Adding the panel from here put
    // it into the layout we were about to leave.
}

/// Open a file with its OS default application.
fn os_open(path: &Path) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", ""])
            .arg(path)
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(path).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(path).spawn();
    }
}

pub(crate) fn back_click(
    q: Query<&UiInteraction, (With<AssetBack>, Changed<UiInteraction>)>,
    mut state: ResMut<NativeAssets>,
    project: Option<Res<renzora_project_api::CurrentProject>>,
) {
    if !q.iter().any(|i| *i == UiInteraction::Pressed) {
        return;
    }
    let Some(root) = project.map(|p| p.path.clone()) else {
        return;
    };
    let cur = state.current.clone().unwrap_or_else(|| root.clone());
    if cur == root {
        return;
    }
    if let Some(parent) = cur.parent() {
        // Don't navigate above the project root.
        if parent.starts_with(&root) || parent == root {
            state.current = Some(parent.to_path_buf());
            state.selected = None;
        }
    }
}

/// Kick off thumbnail loads for visible tiles (each registry de-dupes).
#[allow(clippy::too_many_arguments)]
pub(crate) fn request_thumbnails(
    tiles: Query<&AssetTile>,
    mut cache: ResMut<ThumbnailCache>,
    mut model: Option<ResMut<ModelThumbnailRegistry>>,
    mut material: Option<ResMut<MaterialThumbnailRegistry>>,
    mut scene: Option<ResMut<SceneThumbnailRegistry>>,
    folders: Res<crate::thumbnails::FolderPreviews>,
    asset_server: Res<AssetServer>,
    project: Option<Res<renzora_project_api::CurrentProject>>,
    mut jobs: Option<ResMut<renzora_platform_api::CompanionJobs>>,
) {
    let project = project.as_deref();
    for tile in &tiles {
        if tile.is_dir {
            // A folder's tile draws a mosaic of images found inside it — those
            // are ordinary image thumbnails and load through the same cache.
            if let Some(images) = folders.images(&tile.path) {
                for image in images.iter() {
                    cache.request(image.clone(), &asset_server, project, jobs.as_deref_mut());
                }
            }
            continue;
        }
        let Some(name) = tile.path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        match thumb_kind(name) {
            Some(ThumbKind::Image) => {
                cache.request(tile.path.clone(), &asset_server, project, jobs.as_deref_mut());
            }
            Some(ThumbKind::Model) => {
                if let Some(model) = model.as_mut() {
                    model.request(tile.path.clone());
                }
            }
            Some(ThumbKind::Material) => {
                if let Some(material) = material.as_mut() {
                    material.request(tile.path.clone());
                }
            }
            Some(ThumbKind::Scene) => {
                if let Some(scene) = scene.as_mut() {
                    scene.request(tile.path.clone(), &asset_server, project);
                }
            }
            None => {}
        }
    }
}

pub(crate) fn search_sync(
    input: Query<&EmberTextInput, With<AssetSearch>>,
    mut state: ResMut<NativeAssets>,
) {
    for inp in &input {
        if state.search != inp.value {
            state.search = inp.value.clone();
        }
    }
}
