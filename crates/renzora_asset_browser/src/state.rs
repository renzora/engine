//! The browser's shared vocabulary: the [`NativeAssets`] resource every system
//! reads, the marker components the widgets carry, the thumbnail-source enum,
//! the sort mode, the creatable asset kinds, and the favorites/recent files on
//! disk.
//!
//! Everything here is `pub(crate)` because the panel is split by *region* (grid,
//! tree, menus, drag) and all of those regions act on one piece of state.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use bevy::prelude::*;

use renzora_editor_framework::{
    MaterialThumbnailRegistry, ModelThumbnailRegistry, SceneThumbnailRegistry,
};
use renzora_ember::reactive::Rx;

use crate::grid::Entry;
use crate::thumbnails::{
    supports_material_thumbnail, supports_model_thumbnail, supports_scene_thumbnail,
    supports_thumbnail, ThumbnailCache,
};

/// Which thumbnail source a file uses.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum ThumbKind {
    Image,
    Model,
    Material,
    Scene,
}

pub(crate) fn thumb_kind(name: &str) -> Option<ThumbKind> {
    if supports_thumbnail(name) {
        Some(ThumbKind::Image)
    } else if supports_model_thumbnail(name) {
        Some(ThumbKind::Model)
    } else if supports_material_thumbnail(name) {
        Some(ThumbKind::Material)
    } else if supports_scene_thumbnail(name) {
        Some(ThumbKind::Scene)
    } else {
        None
    }
}

/// The ready thumbnail handle for `path`, from whichever registry owns `kind`.
pub(crate) fn handle_for(w: &Rx, kind: ThumbKind, path: &PathBuf) -> Option<Handle<Image>> {
    match kind {
        ThumbKind::Image => w.get_resource::<ThumbnailCache>().and_then(|c| c.handle(path)),
        ThumbKind::Model => w.get_resource::<ModelThumbnailRegistry>().and_then(|r| r.handle(path)),
        ThumbKind::Material => w.get_resource::<MaterialThumbnailRegistry>().and_then(|r| r.handle(path)),
        ThumbKind::Scene => w.get_resource::<SceneThumbnailRegistry>().and_then(|r| r.handle(path)),
    }
}

pub(crate) const TILE_W: f32 = 96.0;

/// How the current folder's entries are ordered (folders always sort first).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum SortMode {
    Name,
    Type,
    Size,
    Modified,
}

impl SortMode {
    pub(crate) const ALL: [SortMode; 4] =
        [SortMode::Name, SortMode::Type, SortMode::Size, SortMode::Modified];
    pub(crate) fn label(self) -> String {
        match self {
            SortMode::Name => renzora_lang_api::t("common.name"),
            SortMode::Type => renzora_lang_api::t("common.type"),
            SortMode::Size => renzora_lang_api::t("common.size"),
            SortMode::Modified => renzora_lang_api::t("assets.sort.modified"),
        }
    }
}

// Content-area surfaces (Unreal-style: flat, dark).

/// Lean native state for the browser (independent of the egui panel's state).
#[derive(Resource)]
pub(crate) struct NativeAssets {
    pub(crate) current: Option<PathBuf>,
    pub(crate) selected: Option<PathBuf>,
    pub(crate) search: String,
    /// Expanded folders in the left tree.
    pub(crate) expanded: HashSet<PathBuf>,
    /// The grid tile the cursor is currently over (for right-click targeting).
    pub(crate) hovered: Option<PathBuf>,
    /// Last tile click (path, time) for double-click detection.
    pub(crate) last_click: Option<(PathBuf, f64)>,
    /// Grid tile zoom (0.5–1.5).
    pub(crate) zoom: f32,
    /// Folder-tree pane width (px).
    pub(crate) tree_width: f32,
    /// Active divider drag: `(start cursor x, start tree width)`. Persists the
    /// drag even when the cursor leaves the thin splitter (bevy_ui drops
    /// `Pressed` off-element).
    pub(crate) divider_drag: Option<(f32, f32)>,
    /// Favorited folders (persisted to `<root>/.editor/favorites`).
    pub(crate) favorites: Vec<PathBuf>,
    /// Recently opened files (persisted to `<root>/.editor/recent`).
    pub(crate) recent: Vec<PathBuf>,
    /// Whether favorites/recent have been loaded from disk this session.
    pub(crate) loaded: bool,
    /// A pending tile press `(path, is_dir, origin)` — promoted to a drag once
    /// the cursor moves >5px (for drag-to-viewport).
    pub(crate) drag_press: Option<(PathBuf, bool, Vec2)>,
    /// A plain press on a tile that's already part of a multi-selection. We must
    /// NOT collapse the selection to it on press — that would drop the other
    /// selected items before a drag can carry them. Instead the collapse is
    /// deferred to mouse-release and only applied if no drag occurred (a click).
    pub(crate) pending_single_select: Option<PathBuf>,
    /// Cached directory listing for the current folder. `read_dir` + a
    /// `metadata()` syscall per file is far too expensive to run every frame, so
    /// `refresh_listing` rescans only when the folder/search/sort changes or
    /// something marked it dirty. The grid snapshot and `visible_order` both
    /// read this — shared in an `Arc` so neither clones the `Entry` data per
    /// frame.
    pub(crate) listing: std::sync::Arc<Vec<Entry>>,
    /// Hash of the inputs the cached `listing` was built from (folder, search,
    /// sort, direction). A mismatch forces an immediate rescan.
    pub(crate) listing_sig: u64,
    /// Set to force a rescan next frame: by the panel's own edits (create,
    /// rename, delete, move) and by `mark_listing_stale` when the project
    /// watcher reports a change in the folder on screen.
    ///
    /// A `listing_timer` used to sit beside this and force a rescan every half
    /// second regardless, to catch edits made outside the editor. That is the
    /// watcher's job now, and a folder nobody is touching costs nothing.
    pub(crate) listing_dirty: bool,
    /// Bumped by `mark_listing_stale` when the watcher reports a folder added or
    /// removed anywhere in the project. Folded into `tree_token` so the tree
    /// re-walks on the change itself; the one-second time bucket alone only
    /// fired when something else happened to repaint the panel, which left the
    /// tree one change behind.
    pub(crate) tree_generation: u64,
    /// True while a tile is being dragged out (drives the cursor ghost).
    pub(crate) dragging: bool,
    /// Entry sort order + direction.
    pub(crate) sort: SortMode,
    pub(crate) sort_desc: bool,
    /// List view (rows) instead of the tile grid.
    pub(crate) list_view: bool,
    /// The panel is too narrow for a usable grid alongside the tree: collapse to
    /// a tree-only file browser (grid + splitter hidden, tree shows files). Set
    /// by `responsive_layout` from the panel's measured width.
    pub(crate) narrow: bool,
    /// The panel is wide enough for the grid but too tight for the toolbar's full
    /// action labels: Add / Import / New Folder / Sort collapse to icon-only (the
    /// label lives on in a hover tooltip) and the item count hides, so the
    /// breadcrumb keeps a readable share of the row. Also set by
    /// `responsive_layout`.
    pub(crate) compact: bool,
    /// Which list the tree pane shows, chosen with the sliding switch in the
    /// pane's header (Project | Recent | Favourites).
    pub(crate) tree_tab: TreeTab,
    /// Narrow-mode filename filter (the tree pane's own search box).
    pub(crate) tree_search: String,
    /// Multi-selection (marquee + ctrl/shift click). `selected` stays the
    /// primary/anchor (rename + context-menu target).
    pub(crate) selection: HashSet<PathBuf>,
    pub(crate) selection_anchor: Option<PathBuf>,
    /// Active marquee rubber-band, in window logical px: press origin + current.
    pub(crate) marquee_start: Option<Vec2>,
    pub(crate) marquee_current: Option<Vec2>,
    /// The active marquee started in the tree rather than the grid, so it
    /// sweeps tree rows and scrolls the tree.
    pub(crate) marquee_in_tree: bool,
    /// Selection captured when the marquee began (swept tiles add to it).
    pub(crate) pre_marquee: HashSet<PathBuf>,
    /// The current folder's entries in display order — for shift-range select.
    pub(crate) visible_order: Vec<PathBuf>,
    /// The asset being inline-renamed (its grid tile / list row shows a text
    /// field instead of the name label). `None` = no active rename.
    pub(crate) renaming: Option<PathBuf>,
    /// Which surface the active rename belongs to. Meaningless while `renaming`
    /// is `None`; see [`RenameSurface`] for why it has to exist at all.
    pub(crate) rename_surface: RenameSurface,
    /// A pending name-click rename `(path, click time, surface)`: set when the
    /// name of the already-sole-selected item is clicked, fired by
    /// `rename_arm_fire` after a short delay — unless a double-click opens the
    /// item first (which clears it).
    pub(crate) rename_arm: Option<(PathBuf, f64, RenameSurface)>,
    /// Which surface [`Self::hovered`] was found on, so a right-click menu knows
    /// where the asset it is acting on is drawn.
    pub(crate) hovered_surface: RenameSurface,
    /// How many breadcrumb levels after the project root are folded into the
    /// "…" button because the full path does not fit the toolbar. Set by
    /// [`crate::breadcrumb::fit_breadcrumb`] from measured widths; 0 shows
    /// every level.
    pub(crate) crumb_hidden: usize,
}

/// Which of the panel's two surfaces an inline rename is happening on.
///
/// A folder appears in the tree *and* in the grid, and each side decided whether
/// to draw a text field by comparing its own path against `renaming`. Renaming a
/// folder therefore built two rename fields, both auto-focused by
/// `focus_asset_rename`. The one spawned second won the focus, so a rename
/// started from the grid put the caret in the tree's field: you typed into the
/// tree while watching the grid's field sit there unchanged.
///
/// Recording the surface makes the rename belong to one of them. It is not
/// derivable after the fact -- both surfaces have an equally good claim to the
/// path -- so every entry point into a rename says which one it is.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub(crate) enum RenameSurface {
    /// The file grid / list view on the right.
    #[default]
    Grid,
    /// The folder tree on the left.
    Tree,
}

impl Default for NativeAssets {
    fn default() -> Self {
        Self {
            current: None,
            selected: None,
            search: String::new(),
            expanded: HashSet::new(),
            hovered: None,
            last_click: None,
            zoom: 1.0,
            tree_width: 240.0,
            divider_drag: None,
            favorites: Vec::new(),
            recent: Vec::new(),
            loaded: false,
            drag_press: None,
            pending_single_select: None,
            listing: std::sync::Arc::new(Vec::new()),
            listing_sig: 0,
            listing_dirty: false,
            tree_generation: 0,
            dragging: false,
            sort: SortMode::Name,
            sort_desc: false,
            list_view: false,
            narrow: false,
            compact: false,
            tree_tab: TreeTab::Folders,
            tree_search: String::new(),
            selection: HashSet::new(),
            selection_anchor: None,
            marquee_start: None,
            marquee_current: None,
            marquee_in_tree: false,
            pre_marquee: HashSet::new(),
            visible_order: Vec::new(),
            renaming: None,
            rename_surface: RenameSurface::Grid,
            rename_arm: None,
            hovered_surface: RenameSurface::Grid,
            crumb_hidden: 0,
        }
    }
}

impl NativeAssets {
    /// Make `path` the sole selection and put it into an inline rename on
    /// `surface`.
    ///
    /// On the resource rather than behind `&mut World` because the two callers
    /// reach it differently: a gesture handler has the world (see
    /// [`crate::rename::start_rename`]), and the toolbar's create handler has
    /// only `ResMut<NativeAssets>`. Both have to set the same five fields, and a
    /// rename that sets four of them is a field with the wrong item selected
    /// underneath it.
    pub(crate) fn begin_rename(&mut self, path: &Path, surface: RenameSurface) {
        self.selection.clear();
        self.selection.insert(path.to_path_buf());
        self.selected = Some(path.to_path_buf());
        self.selection_anchor = Some(path.to_path_buf());
        // The field is built by the keyed list for the *selected* tile, so the
        // selection is as much a part of starting a rename as `renaming` is: an
        // armed rename whose path is not the sole selection is cancelled on
        // sight by `rename_arm_fire`.
        self.rename_arm = None;
        self.renaming = Some(path.to_path_buf());
        self.rename_surface = surface;
    }

    /// The surface the active rename must actually be *drawn* on.
    ///
    /// The narrow layout hides the grid outright (`bind_display` on the content
    /// node), but the grid's keyed list keeps building tiles behind that hidden
    /// node — so a `Grid` rename there spawned a focused text field nobody could
    /// see, and the tree, which is the only visible surface, drew none. Every
    /// caller that starts a rename tries to pick the right surface, and the ones
    /// that forgot are exactly the bug; clamping it here means a hidden grid can
    /// never win, whichever entry point asked for it.
    pub(crate) fn active_rename_surface(&self) -> RenameSurface {
        if self.narrow {
            RenameSurface::Tree
        } else {
            self.rename_surface
        }
    }

    /// Apply a single-tile click with modifiers: ctrl toggles, shift selects the
    /// range from the anchor (using the grid's `visible_order`), plain replaces.
    pub(crate) fn click_select(&mut self, path: &Path, ctrl: bool, shift: bool) {
        let order = self.visible_order.clone();
        self.click_select_in(path, ctrl, shift, &order);
    }

    /// Same as [`NativeAssets::click_select`] but with an explicit visible order
    /// for shift-range — lets the folder tree multi-select using the tree's
    /// flattened order while the grid uses its listing order. `selected` tracks
    /// the primary item for rename / context-menu targeting.
    pub(crate) fn click_select_in(
        &mut self,
        path: &Path,
        ctrl: bool,
        shift: bool,
        order: &[PathBuf],
    ) {
        let p = path.to_path_buf();
        if ctrl {
            if self.selection.contains(&p) {
                self.selection.remove(&p);
                self.selected = self.selection.iter().next().cloned();
            } else {
                self.selection.insert(p.clone());
                self.selected = Some(p.clone());
                self.selection_anchor = Some(p);
            }
        } else if shift && self.selection_anchor.is_some() {
            let anchor = self.selection_anchor.clone().unwrap();
            let ai = order.iter().position(|q| *q == anchor);
            let ci = order.iter().position(|q| *q == p);
            if let (Some(a), Some(c)) = (ai, ci) {
                let (s, e) = if a <= c { (a, c) } else { (c, a) };
                self.selection.clear();
                for q in &order[s..=e] {
                    self.selection.insert(q.clone());
                }
                self.selected = Some(p);
            } else {
                // Anchor/target not in view — fall back to a plain select.
                self.selection.clear();
                self.selection.insert(p.clone());
                self.selected = Some(p.clone());
                self.selection_anchor = Some(p);
            }
        } else {
            self.selection.clear();
            self.selection.insert(p.clone());
            self.selected = Some(p.clone());
            self.selection_anchor = Some(p);
        }
    }

    /// True if `path` is part of the current (multi-)selection.
    pub(crate) fn is_selected(&self, path: &Path) -> bool {
        self.selection.contains(path) || self.selected.as_deref() == Some(path)
    }
}

/// Whether an entry called `name` is one the browser hides.
///
/// Dotfiles, and the project manifest. `project.toml` is not an asset: it is the
/// file the *editor* writes as you work — the project name, the main scene, the
/// window config — and every one of those fields has a UI of its own. Sitting in
/// the grid it read as content, and the one thing you could usefully do with it
/// there was corrupt it by hand.
///
/// By name rather than by comparing against the open project's root, which is
/// the exact answer and needs the root threaded through five scan sites. Inside
/// a project that name means one thing; a nested one would be a second project
/// this browser has no way to open anyway.
///
/// One definition because there are five scans — the grid's native and web
/// listings, the tree's two, and the tree's search walk — and a file hidden by
/// four of them is a file that reappears when you search for it.
pub(crate) fn is_hidden_name(name: &str) -> bool {
    // `terrain_clusters` holds the virtual geometry the editor builds for
    // terrain chunks (`renzora_terrain::clusters`): one `.rvg` per chunk,
    // rebuilt as the ground changes, nothing to place or open by hand.
    name.starts_with('.') || name == "project.toml" || name == "terrain_clusters"
}

/// An `.rvg` kept beside a `.glb` (or `.gltf`) of the same name: the virtual
/// geometry of a model imported before models were stored as `.rvg`. The GLB is
/// the model you place, so the browser shows that alone, as it would one model.
/// A model stored as `.rvg` has no GLB beside it and shows as itself.
/// `sibling_exists` answers whether a file of that name is in the same folder.
pub(crate) fn is_sidecar(name: &str, sibling_exists: impl Fn(&str) -> bool) -> bool {
    let Some(stem) = name.strip_suffix(".rvg").or_else(|| name.strip_suffix(".RVG")) else {
        return false;
    };
    sibling_exists(&format!("{stem}.glb")) || sibling_exists(&format!("{stem}.gltf"))
}

#[cfg(test)]
mod sidecar_tests {
    use super::is_sidecar;

    #[test]
    fn only_an_rvg_beside_its_glb_is_hidden() {
        let folder = ["Bistro.glb", "Bistro.rvg", "Statue.rvg", "Scene.gltf", "Scene.rvg"];
        let exists = |name: &str| folder.contains(&name);
        assert!(is_sidecar("Bistro.rvg", exists), "the sidecar of a GLB");
        assert!(is_sidecar("Scene.rvg", exists), "the sidecar of a glTF");
        assert!(!is_sidecar("Statue.rvg", exists), "a model stored as .rvg");
        assert!(!is_sidecar("Bistro.glb", exists), "the model itself");
    }
}

pub(crate) fn file_name_of(p: &Path) -> String {
    p.file_name().and_then(|n| n.to_str()).unwrap_or("?").to_string()
}

/// Order-independent hash of a set/list of paths — XOR-folded so a `HashSet`'s
/// iteration order doesn't change the result frame to frame — mixed with count.
pub(crate) fn hash_path_set<'a>(paths: impl IntoIterator<Item = &'a PathBuf>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut acc: u64 = 0;
    let mut count: u64 = 0;
    for p in paths {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        p.hash(&mut h);
        acc ^= h.finish();
        count += 1;
    }
    acc.wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(count)
}

// ── Favorites / recent persistence (<root>/.editor/{favorites,recent}) ─────────

pub(crate) fn load_list(root: &Path, file: &str) -> Vec<PathBuf> {
    let path = root.join(".editor").join(file);
    std::fs::read_to_string(&path)
        .ok()
        .map(|c| {
            c.lines()
                .filter(|l| !l.trim().is_empty())
                .map(|l| root.join(l.trim()))
                .filter(|p| p.exists())
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn save_list(root: &Path, file: &str, list: &[PathBuf]) {
    let dir = root.join(".editor");
    let _ = std::fs::create_dir_all(&dir);
    let content: String = list
        .iter()
        .filter_map(|p| p.strip_prefix(root).ok().map(|r| r.to_string_lossy().replace('\\', "/")))
        .collect::<Vec<_>>()
        .join("\n");
    let _ = std::fs::write(dir.join(file), content);
}

/// Load favorites + recent from disk once the project is known.
pub(crate) fn load_persisted(
    mut state: ResMut<NativeAssets>,
    project: Option<Res<renzora_project_api::CurrentProject>>,
) {
    if state.loaded {
        return;
    }
    let Some(root) = project.map(|p| p.path.clone()) else {
        return;
    };
    state.favorites = load_list(&root, "favorites");
    state.recent = load_list(&root, "recent");
    // The project root is a tree row like any other, so it collapses through
    // the same `expanded` set. Seeded open here rather than special-cased in
    // the snapshot: "expanded unless present" would make an empty set mean
    // "open" and a set the user had emptied mean "closed", which is the same
    // state twice.
    state.expanded.insert(root.clone());
    state.loaded = true;
}

#[derive(Component)]
pub(crate) struct AssetRoot;
#[derive(Component)]
pub(crate) struct DragGhost;
/// A button that opens the Import overlay (the create-asset list).
#[derive(Component)]
pub(crate) struct AddMenuBtn;
/// Marks an [`AddMenuBtn`] whose overlay also leads with the import tiles
/// (Files, Folder, Marketplace). Both Import buttons carry it, the toolbar's and
/// the tree-only layout's: there is one button for getting assets into the
/// project, whether they are brought in or made new.
#[derive(Component)]
pub(crate) struct TreeAddBtn;
#[derive(Component)]
pub(crate) struct Splitter;

#[derive(Component)]
pub(crate) struct AssetTile {
    pub(crate) path: PathBuf,
    pub(crate) is_dir: bool,
}
/// Marks the inline rename text field in a grid tile / list row, carrying the
/// asset path it renames. The keyed-list rebuild spawns it when `renaming` is set.
#[derive(Component)]
pub(crate) struct AssetRenameInput(pub(crate) PathBuf);
/// The clickable name label of a tile/row. Clicking it while its asset is already
/// the sole selection arms an inline rename (OS-explorer "slow second click").
/// Passes the pointer through (`PASS_THROUGH`) so the click still reaches the tile beneath it
/// (selection / double-click-open keep working).
///
/// The label is deliberately sized to the *text* rather than stretched across
/// the row: clicking the empty space beside a name is a plain click on the row
/// (select, or fold the folder open), and only the name itself renames.
///
/// It carries its own [`RenameSurface`] because the same widget is built on
/// both — the grid's tiles and rows, and the tree's file rows in the narrow
/// layout — and the arm has to name the surface the field will be drawn on.
#[derive(Component)]
pub(crate) struct AssetNameLabel {
    pub(crate) path: PathBuf,
    pub(crate) surface: RenameSurface,
}
#[derive(Component)]
pub(crate) struct AssetBack;
#[derive(Component)]
pub(crate) struct AssetSearch;

/// Which list the tree pane shows. One at a time, so each list gets the full
/// pane height and a long Favourites or Recent list scrolls on its own instead
/// of pushing the project tree down (the stacked sections this replaced).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum TreeTab {
    Folders,
    Recent,
    Favorites,
}

impl TreeTab {
    pub(crate) const ALL: [TreeTab; 3] = [TreeTab::Folders, TreeTab::Recent, TreeTab::Favorites];

    /// Position in the header switch, left to right.
    pub(crate) fn index(self) -> usize {
        match self {
            TreeTab::Folders => 0,
            TreeTab::Recent => 1,
            TreeTab::Favorites => 2,
        }
    }

    /// The header label for the list on show.
    pub(crate) fn label(self) -> String {
        match self {
            TreeTab::Folders => renzora_lang_api::t_or("assets.list.project", "Project"),
            TreeTab::Recent => renzora_lang_api::t_or("assets.list.recent", "Recent"),
            TreeTab::Favorites => renzora_lang_api::t_or("assets.list.favourites", "Favourites"),
        }
    }

    pub(crate) fn icon(self) -> &'static str {
        match self {
            TreeTab::Folders => "folder",
            TreeTab::Recent => "clock-counter-clockwise",
            TreeTab::Favorites => "star",
        }
    }
}

/// One segment of the header's list switch.
#[derive(Component)]
pub(crate) struct TreeTabBtn(pub(crate) TreeTab);

/// The accent knob behind the selected segment of the list switch; eased
/// sideways by [`crate::list_switch::slide_list_knob`].
#[derive(Component)]
pub(crate) struct ListSwitchKnob;
/// The narrow-mode search field. Separate marker (and state field) from the
/// toolbar's [`AssetSearch`]: both inputs coexist as entities, and a shared
/// field would make the hidden one fight the visible one every frame.
#[derive(Component)]
pub(crate) struct TreeSearch;

#[derive(Component)]
pub(crate) struct TreeToggle(pub(crate) PathBuf);
#[derive(Component)]
pub(crate) struct TreeNav(pub(crate) PathBuf);
#[derive(Component)]
pub(crate) struct NewAssetBtn(pub(crate) NewAsset);
#[derive(Component)]
pub(crate) struct CrumbNav(pub(crate) PathBuf);
/// The breadcrumb's container in the toolbar: its measured width against its
/// children's is what [`crate::breadcrumb::fit_breadcrumb`] folds levels by.
#[derive(Component)]
pub(crate) struct CrumbBar;
/// The flexible gap after the breadcrumb: its width is the free room a folded
/// level needs before it can come back.
#[derive(Component)]
pub(crate) struct CrumbSpacer;
/// One visible breadcrumb level (chip plus its chevron), for measuring.
#[derive(Component)]
pub(crate) struct CrumbSeg(pub(crate) PathBuf);
/// A breadcrumb chevron (or the current folder's caret): opens a menu of that
/// folder's subfolders.
#[derive(Component)]
pub(crate) struct CrumbMenuBtn(pub(crate) PathBuf);
/// The "…" breadcrumb button, carrying the levels it stands for, root side
/// first.
#[derive(Component)]
pub(crate) struct CrumbEllipsisBtn(pub(crate) Vec<PathBuf>);
#[derive(Component)]
pub(crate) struct ShortcutClick {
    pub(crate) path: PathBuf,
    pub(crate) is_dir: bool,
}

#[derive(Component)]
pub(crate) struct SortMenuBtn;
/// One of the toolbar's two view keys; `list` is the view it selects.
#[derive(Component)]
pub(crate) struct ViewToggleBtn {
    pub(crate) list: bool,
}
#[derive(Component)]
pub(crate) struct AssetGrid;
/// The grid viewport — a marquee starts on an empty press here.
#[derive(Component)]
pub(crate) struct GridArea;
/// The tree's scroll viewport: a marquee also starts on an empty press here.
#[derive(Component)]
pub(crate) struct TreeArea;
/// A tree row's hit zone (folder or file), as a tree marquee sweeps it. Kept
/// apart from `AssetTile` because a folder row carries `TreeNav` instead, and
/// so a sweep in the tree never picks up grid tiles under a long drag.
#[derive(Component)]
pub(crate) struct TreeHit(pub(crate) PathBuf);
/// The rubber-band selection rectangle overlay (top-level, unclipped).
#[derive(Component)]
pub(crate) struct MarqueeRect;

/// What the New-Folder / Add menu creates.
#[derive(Clone, Copy)]
pub(crate) enum NewAsset {
    Folder,
    Material,
    Rust,
    Template,
    Bsn,
}

impl NewAsset {
    /// The creatable file types offered by the Add button + right-click menu,
    /// in display order. `Folder` is excluded — it has its own toolbar button.
    /// No `Lua`: the Lua plugin registers its own entry through
    /// `register_create_menu_item`, so the row is present exactly when an
    /// interpreter is. The engine used to offer it unconditionally and write a
    /// `.lua` nothing could run.
    ///
    /// No particle effect either, for the same reason: `renzora_particles_editor`
    /// registers its "Particle Effect" (`.vfx`) entry itself. The built-in row
    /// that was here wrote a Hanabi `.particle`, a format that is now only read.
    pub(crate) const MENU: [NewAsset; 4] = [
        NewAsset::Material,
        // Next to Lua: the two are the same choice (`renzora_rust_script`
        // claims `.rs` the way the Lua plugin claims `.lua`), and picking
        // between them is the first thing anyone scripting has to do.
        NewAsset::Rust,
        NewAsset::Template,
        NewAsset::Bsn,
    ];

    pub(crate) fn filename(self) -> &'static str {
        match self {
            NewAsset::Folder => "New Folder",
            NewAsset::Material => "NewMaterial.material",
            NewAsset::Rust => "new_script.rs",
            NewAsset::Template => "NewTemplate.html",
            NewAsset::Bsn => "NewScene.bsn",
        }
    }
    /// `boilerplate` comes from `EditorSettings::new_file_boilerplate`; the
    /// starters themselves are owned by the crates that consume the formats, so
    /// a file made here is byte-identical to one made from the hierarchy's
    /// Attach menu.
    pub(crate) fn content(self, boilerplate: bool) -> String {
        match self {
            NewAsset::Folder => String::new(),
            NewAsset::Material => "{}".to_string(),
            NewAsset::Rust => renzora_scripting::starter_rust(boilerplate),
            NewAsset::Template => renzora_ember::markup::starter_template(boilerplate),
            // An empty scene = just the interim-BSN header the parser expects.
            NewAsset::Bsn => "// renzora interim bsn v1\n".to_string(),
        }
    }
    /// Menu label.
    pub(crate) fn label(self) -> String {
        match self {
            NewAsset::Folder => renzora_lang_api::t("assets.new.folder"),
            NewAsset::Material => renzora_lang_api::t("assets.new.material"),
            NewAsset::Rust => renzora_lang_api::t_or("assets.new.rust", "Rust Script"),
            NewAsset::Template => renzora_lang_api::t("assets.new.template"),
            NewAsset::Bsn => renzora_lang_api::t("assets.new.bsn"),
        }
    }
    /// Small uppercase type subtitle shown under the title on the menu card
    /// (Unreal's "STATIC MESH" / "BASIC SHAPE" second line).
    pub(crate) fn subtitle(self) -> String {
        match self {
            NewAsset::Folder => renzora_lang_api::t("assets.new.folder"),
            NewAsset::Material => renzora_lang_api::t("assets.new.material_sub"),
            NewAsset::Rust => renzora_lang_api::t_or("assets.new.rust_sub", "Rust Script"),
            NewAsset::Template => renzora_lang_api::t("assets.new.template_sub"),
            NewAsset::Bsn => renzora_lang_api::t("assets.new.scene_sub"),
        }
    }
    /// Phosphor icon — mirrors each type's editor opener in `open_action`.
    pub(crate) fn icon(self) -> &'static str {
        match self {
            NewAsset::Folder => "folder-plus",
            NewAsset::Material => "palette",
            NewAsset::Rust | NewAsset::Template => "code",
            NewAsset::Bsn => "film-slate",
        }
    }
    /// Accent color — matches the tile's type accent in
    /// [`crate::ops::asset_type_info`] so the menu, the tile strip and
    /// the subtitle all read as one color language.
    pub(crate) fn color(self) -> (u8, u8, u8) {
        match self {
            NewAsset::Folder => (235, 200, 120),
            NewAsset::Material => (0, 200, 130),
            // Matches `file_kind::type_info`'s `.rs` accent, so the menu card and
            // the tile the file lands as are the same colour.
            NewAsset::Rust => (230, 140, 90),
            NewAsset::Template => (230, 120, 90),
            NewAsset::Bsn => (115, 191, 242),
        }
    }
    pub(crate) fn is_folder(self) -> bool {
        matches!(self, NewAsset::Folder)
    }
}

/// A free path in `folder` for `filename`, suffixing " 2", " 3"… on collision.
pub(crate) fn unique_path(folder: &Path, filename: &str, is_folder: bool) -> PathBuf {
    let candidate = folder.join(filename);
    if !candidate.exists() {
        return candidate;
    }
    let (stem, ext) = if is_folder {
        (filename.to_string(), String::new())
    } else {
        let p = Path::new(filename);
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or(filename).to_string();
        let ext = p.extension().and_then(|e| e.to_str()).map(|e| format!(".{e}")).unwrap_or_default();
        (stem, ext)
    };
    for n in 2..1000 {
        let cand = folder.join(format!("{stem} {n}{ext}"));
        if !cand.exists() {
            return cand;
        }
    }
    candidate
}
