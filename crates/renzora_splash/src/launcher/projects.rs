//! The **Projects** page: the focused project's name as the heading (with
//! when it was last saved and where it lives over it), and two rows of
//! project tiles that swell as the cursor nears them.
//!
//! It stays the default page because opening a project is still the reason the
//! window exists; the other pages are things you do *while* you are here, not
//! instead.
//!
//! The focus follows the cursor: pointing at a tile puts its name, save time
//! and folder in the heading and its picture behind the window, so you can
//! look along the rows without clicking. Pressing a tile opens it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use bevy::prelude::*;
use bevy::ui::ShadowStyle;
use bevy::window::SystemCursorIcon;

use renzora_ember::cursor_icon::HoverCursor;
use renzora_ember::font::{icon_text, EmberFonts};
use renzora_ember::interaction::{BLOCK, PASS_THROUGH};
use renzora_ember::reactive::tracked::{bind_bg, bind_display, bind_with, keyed_list};
use renzora_ember::reactive::{KeyedSnapshot, Rx};
use renzora_ember::widgets::{FileImageWanted, FileImages, HoverTooltip};
use renzora_ember::UiInteraction;

use crate::config::AppConfig;
use crate::hero::{Backdrops, Hero};
// Desktop-only: the browser opens a project through a directory handle
// (`renzora_webfs`), not a path, so this has no caller on wasm.
#[cfg(not(target_arch = "wasm32"))]
use crate::project::{create_project, open_project};

use super::style::*;

pub(crate) const SECTION_ID: &str = "projects";

/// Side of a tile.
const TILE: f32 = 132.0;
/// Space between tiles.
const GAP: f32 = 14.0;

#[derive(Component)]
struct NewProjectBtn;
#[derive(Component)]
struct OpenProjectBtn;
/// A project tile. Pointing at it focuses the project; pressing it opens it.
#[derive(Component, Clone)]
struct ProjectTile {
    path: PathBuf,
    exists: bool,
}
#[derive(Component, Clone)]
struct RecentRemove(PathBuf);
/// The tile row, measured by [`measure_row`].
#[derive(Component)]
struct TileRow;
/// The last tile of the row: **All projects** on the home row, **Show less**
/// when every project is laid out.
#[derive(Component)]
struct AllProjectsBtn;

/// The tile row's width in logical pixels, which decides how many tiles it
/// holds. 0 until the first layout.
#[derive(Resource, Default, PartialEq)]
pub(crate) struct RowWidth(f32);

/// Every project laid out in rows, rather than the home row.
#[derive(Resource, Default)]
pub(crate) struct ShowAll(bool);

/// The project whose tile is large and whose details are shown. `None`, or a
/// path no longer in the recents, means the most recent one.
#[derive(Resource, Default)]
pub(crate) struct FocusedProject(Option<PathBuf>);

/// What the page shows about a recent project beyond its path, read from disk
/// once per change to the recents list by [`refresh_recent_info`].
///
/// Resolving it means reading that project's `project.toml` and statting a
/// file, which cannot happen inside a reactive binding: the tile list rebuilds
/// whenever anything it hashes changes.
#[derive(Clone, Default, Hash)]
struct ProjectInfo {
    /// When the main scene's snapshot was written, which is when the main scene
    /// was last saved.
    saved: Option<SystemTime>,
    /// The engine version that created the project, if it recorded one.
    made_with: Option<String>,
    /// The main scene's snapshot, when one has been saved.
    thumb: Option<PathBuf>,
    /// The main scene's full-size picture, for behind the window. Absent for
    /// a project last saved before the editor wrote one.
    backdrop: Option<PathBuf>,
}

#[derive(Resource, Default)]
pub(crate) struct RecentInfo(HashMap<PathBuf, ProjectInfo>);

pub(crate) fn register(app: &mut App) {
    app.init_resource::<FocusedProject>();
    app.init_resource::<RecentInfo>();
    app.init_resource::<RowWidth>();
    app.init_resource::<ShowAll>();
    super::sections::register_splash_section(
        app,
        super::sections::SplashSection::new("projects", "folders", "Projects", 0, build),
    );
}

/// Systems this page owns. Registered by `launcher::register` alongside the
/// rest, so the whole splash still has one system-set.
pub(crate) fn systems(app: &mut App) {
    app.add_systems(
        Update,
        (
            // Everything these read is built under a `SplashRoot`, so without
            // the dashboard they have nothing to do. A gated
            // `Changed<UiInteraction>` query still sees a freshly spawned button
            // as changed, as it did before.
            (
                new_project_click,
                open_project_click,
                tile_click,
                recent_remove_click,
                all_projects_click,
                measure_row,
                arrow_keys,
                request_backdrop,
                magnify_tiles,
            )
                .run_if(any_with_component::<super::SplashRoot>),
            // Not gated on the dashboard: the recents list can change from the
            // editor (File > Open Project), and the cache should be warm when the
            // dashboard comes back. The condition is the body's own `is_changed`.
            refresh_recent_info.run_if(resource_changed::<AppConfig>),
        ),
    );
}

// ── Page ─────────────────────────────────────────────────────────────────────

fn build(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let page = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::top(Val::Px(PAGE_TOP)),
                ..default()
            },
            PASS_THROUGH,
            Name::new("splash-page-projects"),
        ))
        .id();

    let head = build_head(commands);

    // Two rows, holding as many tiles as the window is wide (see
    // [`visible_tiles`]); the rest are behind the **All projects** tile in the
    // last place, which lays every project out. Nothing is ever off the edge
    // waiting to be scrolled to.
    let tiles = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                align_items: AlignItems::FlexStart,
                align_content: AlignContent::FlexStart,
                column_gap: Val::Px(GAP),
                row_gap: Val::Px(GAP),
                padding: UiRect::top(Val::Px(30.0)),
                ..default()
            },
            TileRow,
            PASS_THROUGH,
            Name::new("splash-project-tiles"),
        ))
        .id();
    keyed_list(commands, tiles, tiles_snapshot);
    let actions = build_actions(commands, fonts);

    commands.entity(page).add_children(&[head, tiles, actions]);
    page
}

/// Show the selected project's picture on the launcher's wave backdrop
/// `waves`, filling the window behind the top bar, the page and the bottom
/// strip, under the ribbons. On the whole window rather than in the page:
/// the page is clipped to its own box, which cut the picture off in hard
/// lines. Shown only on the Projects home row.
pub(crate) fn bind_hero(commands: &mut Commands, waves: Entity) {
    commands.entity(waves).insert(Hero::default());
    bind_with(commands, waves, hero_picture, |w, e, picture: &Option<Handle<Image>>| {
        if let Some(mut hero) = w.get_mut::<Hero>(e) {
            if hero.wanted != *picture {
                hero.wanted = picture.clone();
            }
        }
    });
}

/// The full-size backdrop of the focused project once it has loaded, its
/// thumbnail until then (or for good, if it was last saved before backdrops
/// were written), and nothing off the Projects home row.
fn hero_picture(w: &Rx) -> Option<Handle<Image>> {
    if w.get_resource::<super::ActiveSection>().is_none_or(|a| a.0 != SECTION_ID)
        || w.get_resource::<ShowAll>().is_some_and(|s| s.0)
    {
        return None;
    }
    let rows = all_rows(w);
    let row = focused_row(w, &rows).map(|i| &rows[i])?;
    if !row.exists {
        return None;
    }
    if let (Some(path), Some(backdrops)) = (row.info.backdrop.as_ref(), w.get_resource::<Backdrops>()) {
        if let Some(sharp) = backdrops.get(path) {
            return Some(sharp);
        }
        // Wait for it: the thumbnail would fade in only to fade out again.
        if backdrops.pending(path) {
            return None;
        }
    }
    loaded(w, row.info.thumb.as_ref()?)
}

/// Ask for the focused project's backdrop. Every project's is fetched only
/// when it is first selected, so a long recents list does not decode a dozen
/// full-size pictures at launch.
fn request_backdrop(
    cfg: Res<AppConfig>,
    focus: Res<FocusedProject>,
    info: Res<RecentInfo>,
    mut backdrops: ResMut<Backdrops>,
) {
    if !(cfg.is_changed() || focus.is_changed() || info.is_changed()) {
        return;
    }
    let path = focus.0.as_ref().filter(|p| cfg.recent_projects.contains(p)).or(cfg.recent_projects.first());
    if let Some(backdrop) = path.and_then(|p| info.0.get(p)).and_then(|i| i.backdrop.as_ref()) {
        backdrops.request(backdrop);
    }
}

/// The selected project's name, and over it when it was last saved and where
/// it lives: the heading says what a click will open, which a greeting never
/// did. Keyed on the project, so moving the focus rebuilds it.
fn build_head(commands: &mut Commands) -> Entity {
    let title = commands
        .spawn((
            Node { width: Val::Percent(100.0), flex_direction: FlexDirection::Column, flex_shrink: 0.0, ..default() },
            PASS_THROUGH,
            Name::new("splash-project-title"),
        ))
        .id();
    keyed_list(commands, title, title_snapshot);
    title
}

/// The two ways in that are not a tile, centred under the tiles: making
/// something new is the gradient one, opening something from disk the
/// outlined one. Under the tiles rather than beside the heading, which they
/// crowded, and where the eye lands once it has looked along the rows.
fn build_actions(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let actions = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                column_gap: Val::Px(12.0),
                margin: UiRect::top(Val::Px(32.0)),
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();
    let new = accent_button(commands, fonts, Some("plus"), &renzora_lang_api::t("splash.new_project"));
    commands.entity(new).insert((NewProjectBtn, Name::new("splash-new-project")));
    let open = pill_button(commands, fonts, Some("folder-open"), &renzora_lang_api::t("splash.open_project"), false);
    commands.entity(open).insert((OpenProjectBtn, Name::new("splash-open-project")));
    commands.entity(actions).add_children(&[new, open]);
    actions
}

/// The selected project for the heading, or a line saying there are none.
fn title_snapshot(world: &Rx) -> KeyedSnapshot {
    let rows = all_rows(world);
    let Some(row) = focused_row(world, &rows).map(|i| rows[i].clone()) else {
        let none = renzora_lang_api::t("splash.no_recent");
        let key = hash_of(&none);
        return KeyedSnapshot {
            items: vec![(key, key)],
            build: Box::new(move |c, f, _| heading(c, f, &none, None)),
        };
    };
    let key = hash_of(&row.path);
    let hash = hash_of(&(&row.name, row.exists, &row.info));
    KeyedSnapshot { items: vec![(key, hash)], build: Box::new(move |c, f, _| build_title(c, f, &row)) }
}

/// "LAST SAVED 2 HOURS AGO  C:\…\game" over the project's name, with the chip
/// for the engine that made it (or for a missing folder) beside the name.
fn build_title(commands: &mut Commands, fonts: &EmberFonts, row: &RowData) -> Entity {
    let block = commands
        .spawn((
            Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(6.0), min_width: Val::Px(0.0), ..default() },
            PASS_THROUGH,
        ))
        .id();

    let facts = commands
        .spawn((
            Node { flex_direction: FlexDirection::Row, align_items: AlignItems::Center, column_gap: Val::Px(14.0), ..default() },
            PASS_THROUGH,
        ))
        .id();
    let mut fact_kids = Vec::new();
    if let Some(saved) = row.info.saved {
        fact_kids.push(caption(
            commands,
            fonts,
            &renzora_lang_api::t("splash.last_saved").replace("{when}", &ago(saved)),
        ));
    }
    // Not through `caption`, which capitalises: a path is case-sensitive on
    // most systems, and shouted it reads as someone else's.
    let path = label(commands, fonts, elide_path(&row.path_display, 70), Face::Mono, 12.0, text_muted());
    commands.entity(path).insert(TextLayout::no_wrap());
    fact_kids.push(path);
    commands.entity(facts).add_children(&fact_kids);

    let name_row = commands
        .spawn((
            Node { flex_direction: FlexDirection::Row, align_items: AlignItems::Center, column_gap: Val::Px(14.0), ..default() },
            PASS_THROUGH,
        ))
        .id();
    let name = heading(commands, fonts, &elide(&row.name, 32), None);
    let mut name_kids = vec![name];
    if !row.exists {
        name_kids.push(chip(
            commands,
            fonts,
            &renzora_lang_api::t("splash.project_missing"),
            error_color(),
            ca(255, 120, 140, 46),
        ));
    } else if let Some(made_with) = row.info.made_with.as_deref() {
        name_kids.push(chip(commands, fonts, made_with, text(), glass_strong()));
    }
    commands.entity(name_row).add_children(&name_kids);

    commands.entity(block).add_children(&[facts, name_row]);
    block
}

// ── Recents ──────────────────────────────────────────────────────────────────

#[derive(Clone)]
struct RowData {
    name: String,
    path: PathBuf,
    path_display: String,
    exists: bool,
    info: ProjectInfo,
}

fn all_rows(world: &Rx) -> Vec<RowData> {
    let Some(cfg) = world.get_resource::<AppConfig>() else {
        return Vec::new();
    };
    let info = world.get_resource::<RecentInfo>();
    cfg.recent_projects
        .iter()
        .map(|p| {
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| renzora_lang_api::t("splash.unknown_project"));
            let path_display = p.to_string_lossy().to_string();
            #[cfg(not(target_arch = "wasm32"))]
            let exists = p.join("project.toml").exists();
            #[cfg(target_arch = "wasm32")]
            let exists = true;
            let info = info.and_then(|i| i.0.get(p).cloned()).unwrap_or_default();
            RowData { name, path: p.clone(), path_display, exists, info }
        })
        .collect()
}

/// The project in focus: the one picked, or the most recent if the pick is
/// gone.
fn focused_row(world: &Rx, rows: &[RowData]) -> Option<usize> {
    let picked = world.get_resource::<FocusedProject>().and_then(|f| f.0.clone());
    picked
        .and_then(|p| rows.iter().position(|r| r.path == p))
        .or(if rows.is_empty() { None } else { Some(0) })
}

/// Resolve each recent project's save time and creating version, once per
/// change to the recents list. See [`RecentInfo`].
///
/// Entries the map already holds are kept: re-reading every `project.toml`
/// because one entry was removed would put file reads on the frame a user
/// pressed Remove.
fn refresh_recent_info(cfg: Res<AppConfig>, mut info: ResMut<RecentInfo>) {
    if !cfg.is_changed() {
        return;
    }
    #[cfg(not(target_arch = "wasm32"))]
    for root in &cfg.recent_projects {
        if info.0.contains_key(root) {
            continue;
        }
        info.0.insert(root.clone(), read_info(root));
    }
    // The browser never reaches this loop: a recent entry there is a folder
    // *name* the directory handle is looked up by, not a path, and the handle
    // needs the user's permission before anything under it can be read.
    info.0.retain(|root, _| cfg.recent_projects.contains(root));
}

/// What [`ProjectInfo`] holds for `root`, read from its `project.toml`.
///
/// Parsed as a loose `toml::Value` rather than a `ProjectConfig` on purpose:
/// only two keys matter here, and a strict parse would throw the answer away
/// because some *other* section of the file was written by a newer editor.
///
/// The save time is the main scene's snapshot file's, which the editor rewrites
/// on every save of that scene; the scene file itself is also touched by Play,
/// which would make "last saved" mean "last played".
#[cfg(not(target_arch = "wasm32"))]
fn read_info(root: &Path) -> ProjectInfo {
    let parsed = std::fs::read_to_string(root.join("project.toml"))
        .ok()
        .and_then(|src| src.parse::<toml::Value>().ok());
    let key = |k: &str| parsed.as_ref().and_then(|v| v.get(k)?.as_str().map(str::to_string));
    let main_scene = key("main_scene").unwrap_or_else(|| "scenes/main.bsn".to_string());
    let thumb = renzora_project_api::scene_thumbnail_path(root, &main_scene);
    let saved = std::fs::metadata(&thumb).and_then(|m| m.modified()).ok();
    let backdrop = Some(renzora_project_api::scene_backdrop_path(&thumb)).filter(|p| p.exists());
    ProjectInfo { saved, made_with: key("created_with"), thumb: saved.map(|_| thumb), backdrop }
}

fn hash_of(v: &impl std::hash::Hash) -> u64 {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

/// How many rows of tiles the home screen shows before the rest go behind
/// **All projects**.
const HOME_ROWS: usize = 2;

/// Which projects the home rows show at `width`, in order, and whether there
/// are more than that (so the last place is an **All projects** tile).
///
/// As many as fill [`HOME_ROWS`] rows. The focused project is always among
/// them: if it is past the cut, it takes the last place, so moving the focus
/// with the arrow keys never selects something hidden.
///
/// Width 0 is "not laid out yet", treated as roomy so the first frame does not
/// flash a short row.
fn visible_tiles(count: usize, focus: Option<usize>, width: f32) -> (Vec<usize>, bool) {
    let width = if width <= 0.0 { 1600.0 } else { width };
    // n tiles take n * TILE + (n - 1) * GAP.
    let per_row = (((width + GAP) / (TILE + GAP)).floor() as usize).max(1);
    let room = per_row * HOME_ROWS;
    if count <= room {
        return ((0..count).collect(), false);
    }
    // Less the All projects tile in the last place.
    let mut shown: Vec<usize> = (0..room - 1).collect();
    if let Some(f) = focus.filter(|f| !shown.contains(f)) {
        shown.pop();
        shown.push(f);
    }
    (shown, true)
}

/// The projects the home rows have room for (or all of them), then the tile
/// that switches between the two.
///
/// The focus is not in a tile's hash: each tile draws its own ring from it
/// (see [`build_tile`]). It still decides *which* tiles are shown when the
/// arrow keys move it past the cut.
fn tiles_snapshot(world: &Rx) -> KeyedSnapshot {
    let rows = all_rows(world);
    let focus = focused_row(world, &rows);
    let show_all = world.get_resource::<ShowAll>().is_some_and(|s| s.0);
    let width = world.get_resource::<RowWidth>().map_or(0.0, |w| w.0);
    let (shown, more) = if show_all {
        ((0..rows.len()).collect(), true)
    } else {
        visible_tiles(rows.len(), focus, width)
    };
    let total = rows.len();

    let mut items: Vec<(u64, u64)> = Vec::new();
    items.extend(shown.iter().map(|&i| {
        let r = &rows[i];
        // The snapshot is hashed so a tile built before `refresh_recent_info`
        // had found it is rebuilt with the picture once it has.
        (hash_of(&r.path), hash_of(&(&r.name, r.exists, &r.info.thumb)))
    }));
    if more {
        items.push((1, hash_of(&(show_all, total))));
    }
    KeyedSnapshot {
        items,
        build: Box::new(move |commands, fonts, i| match shown.get(i) {
            Some(&r) => build_tile(commands, fonts, &rows[r]),
            None => build_all_tile(commands, fonts, show_all, total),
        }),
    }
}

/// The row's last tile: **All projects** with how many there are, or **Show
/// less** while they are all laid out.
fn build_all_tile(commands: &mut Commands, fonts: &EmberFonts, showing_all: bool, total: usize) -> Entity {
    let tile = commands
        .spawn((
            Node {
                width: Val::Px(TILE),
                height: Val::Px(TILE),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                row_gap: Val::Px(8.0),
                // The same edge and fill as a project tile, so it reads as the
                // last place in the row rather than a flat square button
                // pasted after it.
                border: UiRect::all(Val::Px(2.0)),
                border_radius: BorderRadius::all(Val::Px(18.0)),
                ..default()
            },
            BackgroundColor(glass()),
            BorderColor::all(border_soft()),
            UiInteraction::default(),
            BLOCK,
            AllProjectsBtn,
            HoverCursor(SystemCursorIcon::Pointer),
            Name::new("splash-all-projects"),
        ))
        .id();
    bind_with(
        commands,
        tile,
        move |w| is_hovered(w, tile),
        |w, e, hovered: &bool| {
            if let Some(mut bg) = w.get_mut::<BackgroundColor>(e) {
                bg.0 = if *hovered { panel_hover() } else { glass() };
            }
            if let Some(mut border) = w.get_mut::<BorderColor>(e) {
                *border = BorderColor::all(if *hovered { ca(255, 255, 255, 242) } else { border_soft() });
            }
        },
    );
    let (icon, key) = if showing_all {
        ("arrow-u-up-left", "splash.show_less")
    } else {
        ("squares-four", "splash.all_projects")
    };
    let glyph = icon_text(commands, &fonts.phosphor, icon, ICON_TEXT, 30.0);
    commands.entity(glyph).insert(PASS_THROUGH);
    let name = label(commands, fonts, renzora_lang_api::t(key), Face::SemiBold, 12.0, text());
    let mut kids = vec![glyph, name];
    if !showing_all {
        kids.push(chip(commands, fonts, &total.to_string(), text_soft(), glass_strong()));
    }
    commands.entity(tile).add_children(&kids);
    tile
}

/// One project: a picture of its main scene when it has been saved, otherwise
/// a glyph in its own colour; its name along the bottom either way. Pressing
/// it opens the project.
///
/// The design has colour tiles only, but a picture is what you recognise your
/// own project by, so the snapshot wins wherever there is one.
///
/// Every tile is the same size. The focused one (under the cursor, or moved to
/// with the arrow keys) wears a ring, bound to the focus rather than built in:
/// the focus follows the cursor, and rebuilding two tiles on every move would
/// reset their swell and flicker their pictures.
/// The strip along a tile's bottom kept for its name, which the glyph centres
/// above.
const GLYPH_FOOT: f32 = 30.0;

fn build_tile(commands: &mut Commands, fonts: &EmberFonts, row: &RowData) -> Entity {
    let inset = 16.0;
    let (a, _) = name_colors(&row.name);
    let tile = commands
        .spawn((
            Node {
                width: Val::Px(TILE),
                height: Val::Px(TILE),
                flex_shrink: 0.0,
                border: UiRect::all(Val::Px(2.0)),
                border_radius: BorderRadius::all(Val::Px(18.0)),
                ..default()
            },
            BackgroundColor(glass()),
            BorderColor::all(border_soft()),
            UiInteraction::default(),
            BLOCK,
            HoverCursor(SystemCursorIcon::Pointer),
            ProjectTile { path: row.path.clone(), exists: row.exists },
            Name::new("splash-project-tile"),
        ))
        .id();
    let path = row.path.clone();
    bind_with(
        commands,
        tile,
        move |w| (is_focused(w, &path), is_hovered(w, tile)),
        |w, e, &(focused, hovered): &(bool, bool)| {
            if let Some(mut bg) = w.get_mut::<BackgroundColor>(e) {
                bg.0 = if hovered { panel_hover() } else { glass() };
            }
            if let Some(mut border) = w.get_mut::<BorderColor>(e) {
                *border = BorderColor::all(if focused { ca(255, 255, 255, 242) } else { border_soft() });
            }
            // A faint ring sets the focused tile off the sky. No blurred
            // glow: a clipping parent cuts a glow off into a hard rectangle.
            let ring = focused.then(|| {
                BoxShadow(vec![ShadowStyle {
                    color: ca(190, 170, 255, 70),
                    x_offset: Val::Px(0.0),
                    y_offset: Val::Px(0.0),
                    spread_radius: Val::Px(5.0),
                    blur_radius: Val::Px(0.0),
                }])
            });
            match ring {
                Some(ring) => {
                    w.entity_mut(e).insert(ring);
                }
                None => {
                    w.entity_mut(e).remove::<BoxShadow>();
                }
            }
        },
    );

    let glyph_color = if row.exists { a } else { error_color() };
    // Above ember's size ladder, which lets it through as given. Centred in
    // the space over the name, large: on a tile with no picture it is the
    // picture, and tucked in the corner it read as a stray badge.
    let icon = icon_text(commands, &fonts.phosphor, if row.exists { "cube" } else { "warning" }, ICON_TEXT, 56.0);
    commands.entity(icon).insert((TextColor(glyph_color), PASS_THROUGH));
    let glyph = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                right: Val::Px(0.0),
                top: Val::Px(0.0),
                bottom: Val::Px(GLYPH_FOOT),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();
    commands.entity(glyph).add_child(icon);

    let name = label(
        commands,
        fonts,
        elide(&row.name, 15),
        Face::SemiBold,
        12.0,
        if row.exists { text() } else { text_muted() },
    );
    commands.entity(name).insert((
        TextLayout::no_wrap(),
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(inset),
            right: Val::Px(12.0),
            bottom: Val::Px(14.0),
            ..default()
        },
    ));

    // Remove from the list: a small ✕ in the corner while the tile is under
    // the pointer. It removes the entry, not the folder; the tooltip says so,
    // because the reporter of #82 read a bare ✕ as "delete project".
    let remove = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(8.0),
                right: Val::Px(8.0),
                width: Val::Px(24.0),
                height: Val::Px(24.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                border_radius: BorderRadius::all(Val::Px(12.0)),
                display: Display::None,
                ..default()
            },
            BackgroundColor(ca(18, 8, 48, 150)),
            UiInteraction::default(),
            BLOCK,
            RecentRemove(row.path.clone()),
            HoverTooltip::new(renzora_lang_api::t("splash.remove_recent")),
            HoverCursor(SystemCursorIcon::Pointer),
        ))
        .id();
    bind_display(commands, remove, move |w| is_hovered(w, tile) || is_hovered(w, remove));
    bind_bg(commands, remove, move |w| {
        if is_hovered(w, remove) { ca(255, 120, 140, 200) } else { ca(18, 8, 48, 150) }
    });
    let x = icon_text(commands, &fonts.phosphor, "x", ICON_TEXT, 13.0);
    commands.entity(x).insert(PASS_THROUGH);
    commands.entity(remove).add_child(x);

    let mut kids = vec![glyph];
    if let Some(path) = row.info.thumb.clone().filter(|_| row.exists) {
        // Inside the border, so the picture's corners follow the tile's.
        let radius = 18.0 - 2.0;
        let (picture, scrim) = build_snapshot(commands, path.clone(), radius);
        // The glyph stands in until the picture has decoded, then steps aside.
        bind_display(commands, glyph, move |w| loaded(w, &path).is_none());
        kids.extend([picture, scrim]);
    }
    kids.extend([name, remove]);
    commands.entity(tile).add_children(&kids);
    tile
}

/// Is `path` the project in focus (the one the heading names)?
///
/// The same answer as [`focused_row`], read without [`all_rows`]: every tile
/// asks on every move of the focus, and `all_rows` checks each project's
/// folder on disk.
fn is_focused(w: &Rx, path: &Path) -> bool {
    let Some(recent) = w.get_resource::<AppConfig>().map(|c| &c.recent_projects) else { return false };
    let picked = w.get_resource::<FocusedProject>().and_then(|f| f.0.as_ref()).filter(|p| recent.contains(p));
    picked.or(recent.first()).is_some_and(|p| p == path)
}

fn loaded(w: &Rx, path: &Path) -> Option<Handle<Image>> {
    w.get_resource::<FileImages>().and_then(|c| c.get(path))
}

/// The main scene's snapshot filling the tile, and a shade along its foot so
/// the name stays readable over whatever the scene happens to show there.
///
/// Both stay hidden until the decode lands, so a tile never flashes a white
/// rectangle: until then it is the colour tile it would be without one. The
/// snapshot on disk is a centre-cropped square, and so is the tile, so it is
/// stretched over the tile without distorting.
fn build_snapshot(commands: &mut Commands, path: PathBuf, radius: f32) -> (Entity, Entity) {
    let fill = Node {
        position_type: PositionType::Absolute,
        left: Val::Px(0.0),
        top: Val::Px(0.0),
        width: Val::Percent(100.0),
        height: Val::Percent(100.0),
        border_radius: BorderRadius::all(Val::Px(radius)),
        display: Display::None,
        ..default()
    };
    let picture = commands
        .spawn((
            ImageNode::default().with_mode(bevy::ui::widget::NodeImageMode::Stretch),
            fill.clone(),
            FileImageWanted(path.clone()),
            PASS_THROUGH,
        ))
        .id();
    let scrim = commands
        .spawn((
            fill,
            bevy::ui::BackgroundGradient(vec![bevy::ui::Gradient::Linear(bevy::ui::LinearGradient::new(
                std::f32::consts::PI,
                vec![
                    bevy::ui::ColorStop::percent(Color::NONE, 45.0),
                    bevy::ui::ColorStop::percent(ca(12, 6, 32, 210), 100.0),
                ],
            ))]),
            PASS_THROUGH,
        ))
        .id();
    let image_path = path.clone();
    bind_with(
        commands,
        picture,
        move |w| loaded(w, &image_path),
        |w, e, handle: &Option<Handle<Image>>| {
            let Some(h) = handle else { return };
            if let Some(mut n) = w.get_mut::<ImageNode>(e) {
                if n.image != *h {
                    n.image = h.clone();
                }
            }
            if let Some(mut n) = w.get_mut::<Node>(e) {
                n.display = Display::Flex;
            }
        },
    );
    bind_display(commands, scrim, move |w| loaded(w, &path).is_some());
    (picture, scrim)
}

/// How long ago `then` was, in the largest unit that fits.
fn ago(then: SystemTime) -> String {
    let secs = SystemTime::now().duration_since(then).map(|d| d.as_secs()).unwrap_or(0);
    let (key, n) = match secs {
        0..60 => return renzora_lang_api::t("splash.ago.now"),
        60..3_600 => ("splash.ago.minutes", secs / 60),
        3_600..86_400 => ("splash.ago.hours", secs / 3_600),
        _ => ("splash.ago.days", secs / 86_400),
    };
    renzora_lang_api::t(key).replace("{n}", &n.to_string())
}

// ── Magnify ──────────────────────────────────────────────────────────────────

/// How far a tile grows with the cursor right on it. Small enough that two
/// grown tiles in neighbouring rows still clear the gap between them
/// (2 x 0.1 x 132 / 2 is about 13 of the 14 pixels).
const SWELL: f32 = 0.10;
/// How far the cursor's pull reaches, in logical pixels: about two tiles.
const REACH: f32 = 260.0;
/// How quickly a tile follows the cursor, per second.
const SWELL_EASE: f32 = 14.0;

/// How much bigger a tile `distance` logical pixels from the cursor is drawn:
/// all of [`SWELL`] under it, fading smoothly to nothing at [`REACH`]. A bell
/// rather than a straight ramp, so the tiles beside the one under the cursor
/// lift a little too and the row moves as one.
fn swell(distance: f32) -> f32 {
    let x = (distance / REACH).clamp(0.0, 1.0);
    let bell = 1.0 - x * x;
    SWELL * bell * bell
}

/// Grow the tiles as the cursor comes near and shrink them as it goes,
/// nearest the most, like a dock.
///
/// Through `UiTransform`, which draws the tile bigger without moving its
/// neighbours: growing it in the layout would push every tile after it along
/// the row and set the whole row jittering under the cursor.
#[allow(clippy::type_complexity)]
fn magnify_tiles(
    time: Res<Time>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    mut tiles: Query<
        (&ComputedNode, &UiGlobalTransform, Option<&mut UiTransform>, Option<&mut ZIndex>, Entity),
        Or<(With<ProjectTile>, With<AllProjectsBtn>)>,
    >,
    mut commands: Commands,
) {
    let cursor = windows.iter().next().and_then(|w| w.physical_cursor_position());
    let k = 1.0 - (-time.delta_secs() * SWELL_EASE).exp();
    for (node, xf, transform, z, e) in &mut tiles {
        let target = match cursor {
            Some(c) => 1.0 + swell(c.distance(xf.translation) * node.inverse_scale_factor()),
            None => 1.0,
        };
        let Some(mut transform) = transform else {
            commands.entity(e).try_insert((UiTransform::IDENTITY, ZIndex(0)));
            continue;
        };
        let now = transform.scale.x;
        let next = if (target - now).abs() < 0.001 { target } else { now + (target - now) * k };
        if transform.scale.x != next {
            transform.scale = Vec2::splat(next);
        }
        // The nearer tile on top where two grown ones meet.
        let layer = ZIndex(((next - 1.0) * 1000.0) as i32);
        if let Some(mut z) = z {
            if *z != layer {
                *z = layer;
            }
        }
    }
}

// ── Interaction ──────────────────────────────────────────────────────────────

fn new_project_click(
    q: Query<&UiInteraction, (With<NewProjectBtn>, Changed<UiInteraction>)>,
    mut commands: Commands,
) {
    if q.iter().any(|i| *i == UiInteraction::Pressed) {
        commands.queue(do_new_project);
    }
}

fn open_project_click(
    q: Query<&UiInteraction, (With<OpenProjectBtn>, Changed<UiInteraction>)>,
    mut commands: Commands,
) {
    if q.iter().any(|i| *i == UiInteraction::Pressed) {
        commands.queue(do_open_project);
    }
}

/// Pointing at a tile focuses it, so the heading and the backdrop follow the
/// cursor along the rows; pressing it opens the project. A missing project
/// only focuses (its heading says it is missing; its ✕ takes it off the list).
fn tile_click(
    q: Query<(&UiInteraction, &ProjectTile), Changed<UiInteraction>>,
    mut focus: ResMut<FocusedProject>,
    mut commands: Commands,
) {
    for (interaction, tile) in &q {
        match interaction {
            UiInteraction::Hovered | UiInteraction::Pressed if focus.0.as_ref() != Some(&tile.path) => {
                focus.0 = Some(tile.path.clone());
            }
            _ => {}
        }
        if *interaction == UiInteraction::Pressed && tile.exists {
            let path = tile.path.clone();
            commands.queue(move |world: &mut World| do_open_recent(world, &path));
        }
    }
}

fn all_projects_click(
    q: Query<&UiInteraction, (With<AllProjectsBtn>, Changed<UiInteraction>)>,
    mut show_all: ResMut<ShowAll>,
) {
    if q.iter().any(|i| *i == UiInteraction::Pressed) {
        show_all.0 = !show_all.0;
    }
}

/// Record the tile row's width when it changes, which re-decides how many
/// tiles it holds. Logical pixels, the units the tile sizes are in.
fn measure_row(rows: Query<&ComputedNode, (With<TileRow>, Changed<ComputedNode>)>, mut width: ResMut<RowWidth>) {
    for node in &rows {
        // The row has no side padding, so its width is its content width.
        let w = node.size().x * node.inverse_scale_factor();
        // A pixel either way is layout settling, not the window changing.
        if (w - width.0).abs() >= 1.0 {
            width.0 = w;
        }
    }
}

/// Left and Right move the selection along the row, Enter opens it: the row
/// works from the keyboard as a console's home screen does from a pad.
///
/// Only on the Projects page, and not while a text field has the keys.
fn arrow_keys(
    keys: Res<ButtonInput<KeyCode>>,
    active: Option<Res<super::ActiveSection>>,
    inputs: Query<&renzora_ember::widgets::EmberTextInput>,
    cfg: Res<AppConfig>,
    mut focus: ResMut<FocusedProject>,
    mut commands: Commands,
) {
    let left = keys.just_pressed(KeyCode::ArrowLeft);
    let right = keys.just_pressed(KeyCode::ArrowRight);
    let enter = keys.just_pressed(KeyCode::Enter) || keys.just_pressed(KeyCode::NumpadEnter);
    if !(left || right || enter) {
        return;
    }
    if active.is_none_or(|a| a.0 != SECTION_ID) || inputs.iter().any(|i| i.focused) {
        return;
    }
    let recents = &cfg.recent_projects;
    if recents.is_empty() {
        return;
    }
    let current = focus
        .0
        .as_ref()
        .and_then(|p| recents.iter().position(|r| r == p))
        .unwrap_or(0);
    if enter {
        let path = recents[current].clone();
        // A moved or deleted project stays selected, as a press on its tile
        // leaves it. The browser keeps names, not paths, so it cannot check.
        #[cfg(not(target_arch = "wasm32"))]
        if !path.join("project.toml").exists() {
            return;
        }
        commands.queue(move |world: &mut World| do_open_recent(world, &path));
        return;
    }
    // By position in the whole list, not the row: the row always makes room
    // for the selected project (see [`visible_tiles`]), so stepping past its
    // end walks on into the projects behind the All projects tile.
    let next = if right { (current + 1).min(recents.len() - 1) } else { current.saturating_sub(1) };
    if next != current {
        focus.0 = Some(recents[next].clone());
    }
}

fn recent_remove_click(
    q: Query<(&UiInteraction, &RecentRemove), Changed<UiInteraction>>,
    mut commands: Commands,
) {
    for (interaction, rm) in &q {
        if *interaction == UiInteraction::Pressed {
            let path = rm.0.clone();
            commands.queue(move |world: &mut World| {
                if let Some(mut cfg) = world.get_resource_mut::<AppConfig>() {
                    cfg.recent_projects.retain(|p| p != &path);
                    let _ = cfg.save();
                }
            });
        }
    }
}

// ── Project actions ──────────────────────────────────────────────────────────

fn do_open_recent(world: &mut World, path: &std::path::Path) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let toml = path.join("project.toml");
        match open_project(&toml) {
            Ok(p) => super::enter_project(world, p),
            Err(e) => error!("Failed to open project: {e}"),
        }
    }
    // Web: a recent entry is the folder's NAME, because the browser discloses
    // no path, so reopening goes through the directory handle stored in
    // IndexedDB when the project was first picked, and asks the user to
    // re-grant permission. Declining, or a folder that has since moved, fails
    // and leaves them to pick it again.
    #[cfg(target_arch = "wasm32")]
    {
        let _ = world;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| path.to_string_lossy().to_string());
        renzora_webfs::reopen_project(name);
    }
}

fn do_open_project(world: &mut World) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        if let Some(file) = rfd::FileDialog::new()
            .set_title(renzora_lang_api::t("splash.open_project"))
            .add_filter(renzora_lang_api::t("splash.project_file"), &["toml"])
            .pick_file()
        {
            match open_project(&file) {
                Ok(p) => super::enter_project(world, p),
                Err(e) => error!("Failed to open project: {e}"),
            }
        }
    }
    // Web: the browser's directory picker reaches the same real folder the
    // desktop editor would open: `showDirectoryPicker` returns a handle with
    // read/write on whatever the user chooses, so one project works on both.
    //
    // The pick only starts here; `collect_web_project_pick` finishes it once
    // the browser resolves. `false` = the folder must already be a project.
    #[cfg(target_arch = "wasm32")]
    {
        let _ = world;
        renzora_webfs::pick_directory(false);
    }
}

/// New Project = pick (or create) a folder in the OS dialog; that folder becomes
/// the project root, named after the folder.
fn do_new_project(world: &mut World) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        if let Some(folder) = rfd::FileDialog::new()
            .set_title(renzora_lang_api::t("splash.new_project_pick_folder"))
            .pick_folder()
        {
            let name = folder
                .file_name()
                .and_then(|n| n.to_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| renzora_lang_api::t("splash.new_project"));
            match create_project(&folder, &name) {
                Ok(p) => super::enter_project(world, p),
                Err(e) => error!("Failed to create project: {e}"),
            }
        }
    }
    // Web: the same picker, but `true`: the chosen folder is allowed to have
    // no project.toml, and `collect_web_project_pick` writes the skeleton into
    // it. Picking a folder that IS already a project opens it rather than
    // overwriting, which is the only safe reading of "New Project" landing on
    // someone's existing work.
    #[cfg(target_arch = "wasm32")]
    {
        let _ = world;
        renzora_webfs::pick_directory(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tile_swells_most_under_the_cursor_and_not_at_all_out_of_reach() {
        assert_eq!(swell(0.0), SWELL);
        assert!(swell(REACH * 0.5) > 0.0 && swell(REACH * 0.5) < SWELL);
        assert_eq!(swell(REACH), 0.0);
        assert_eq!(swell(REACH * 3.0), 0.0);
    }

    /// The width `n` tiles exactly fill.
    fn row(n: usize) -> f32 {
        n as f32 * TILE + (n - 1) as f32 * GAP
    }

    #[test]
    fn a_list_that_fits_two_rows_shows_every_project() {
        // Four to a row: eight fit.
        assert_eq!(visible_tiles(8, Some(0), row(4)), ((0..8).collect(), false));
        // A pixel short of four drops to three a row.
        assert_eq!(visible_tiles(8, Some(0), row(4) - 1.0).1, true);
    }

    #[test]
    fn a_long_list_fills_two_rows_and_ends_in_the_all_tile() {
        let (shown, more) = visible_tiles(12, Some(0), row(5));
        assert!(more);
        // Ten places, less one for the All tile.
        assert_eq!(shown, (0..9).collect::<Vec<_>>());
    }

    #[test]
    fn a_selection_past_the_cut_takes_the_last_place() {
        let (shown, more) = visible_tiles(12, Some(10), row(5));
        assert!(more);
        assert_eq!(shown.last(), Some(&10));
        assert_eq!(shown.len(), 9);
    }

    #[test]
    fn before_layout_the_row_is_not_cut_short() {
        let (shown, _) = visible_tiles(6, Some(0), 0.0);
        assert_eq!(shown.len(), 6);
    }
}
