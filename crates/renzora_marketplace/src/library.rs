//! Bevy-native (ember) port of the egui `HubLibraryPanel` ("My Library"):
//! purchased assets fetched in the background, filtered, with a per-row
//! thumbnail and Install button. State lives in `HubLibraryData`; background
//! results arrive over a crossbeam channel polled each frame.

use bevy::prelude::*;
// `register_shell_panel` — this crate declares its own panel metadata now that
// the shell's static table no longer lists the Marketplace entries.
use renzora_shell_api::RenzoraShellExt;
use crossbeam_channel::{unbounded, Receiver};

use crate::auth::marketplace::AssetSummary;
use crate::auth::session::AuthSession;
use renzora_ember::dock::panel_active;
use renzora_ember::font::{icon_text, ui_font, EmberFonts};
use renzora_ember::panel::RegisterPanelContent;
use renzora_ember::reactive::{KeyedSnapshot};
use renzora_ember::reactive::Rx;
use renzora_ember::reactive::tracked::{bind_display, bind_text, bind_with, keyed_list};
use renzora_ember::theme::*;
use renzora_ember::widgets::{text_input, EmberTextInput};
use renzora_ember::UiInteraction;
use renzora_project_api::SplashState;

use crate::install;
use crate::thumbs::HubThumbs;

const GREEN: (u8, u8, u8) = (52, 180, 96);
const RED: (u8, u8, u8) = (224, 80, 80);
/// Library assets shown per page.
const LIB_PER_PAGE: usize = 8;

enum LibraryResult {
    Assets(Result<Vec<AssetSummary>, String>),
    /// The result, and for a model the folder it landed in, to be imported.
    Install(Result<String, String>, Option<std::path::PathBuf>),
}

#[derive(Resource)]
pub(crate) struct HubLibraryData {
    assets: Vec<AssetSummary>,
    filter: String,
    loading: bool,
    error: Option<String>,
    status: Option<String>,
    installing_id: Option<String>,
    rx: Option<Receiver<LibraryResult>>,
    needs_refresh: bool,
    /// Current page index (0-based) into the filtered list.
    page: usize,
}

impl Default for HubLibraryData {
    fn default() -> Self {
        Self {
            assets: Vec::new(),
            filter: String::new(),
            loading: false,
            error: None,
            status: None,
            installing_id: None,
            rx: None,
            needs_refresh: true,
            page: 0,
        }
    }
}

impl HubLibraryData {
    fn filtered(&self) -> Vec<AssetSummary> {
        let f = self.filter.to_lowercase();
        self.assets
            .iter()
            .filter(|a| {
                f.is_empty() || a.name.to_lowercase().contains(&f) || a.category.to_lowercase().contains(&f)
            })
            .cloned()
            .collect()
    }

    fn total_pages(&self) -> usize {
        self.filtered().len().div_ceil(LIB_PER_PAGE).max(1)
    }

    /// `page` clamped into the valid range for the current filter.
    fn current_page(&self) -> usize {
        self.page.min(self.total_pages().saturating_sub(1))
    }
}

pub struct LibraryPanel;

impl Plugin for LibraryPanel {
    fn build(&self, app: &mut App) {
        app.init_resource::<HubLibraryData>();
        app.register_shell_panel(PANEL_ID, "Library", "books", "Marketplace");
        // `always`, not `systems`: the scope's default gate wraps the whole
        // group in `panel_active`, which would pause the poll and the sign-in
        // prefetch below whenever the tab is hidden. Each system carries its own
        // gate instead, the panel-content ones on `panel_active` explicitly.
        app.register_panel_content(PANEL_ID, true, build)
            .always(
            Update,
            (
                // The receiver is drained only here, so an empty one is a frame
                // with nothing to apply, panel open or not (an install keeps
                // going if the panel is closed).
                poll_library.run_if(|data: Res<HubLibraryData>| {
                    data.rx.as_ref().is_some_and(|rx| !rx.is_empty())
                }),
                // Fetching waits on a signed-in session, so it is idle until both
                // a refresh is wanted and there is someone to fetch for. That is
                // also what keeps the prefetch on sign-in working with the panel
                // closed.
                library_refresh.run_if(|data: Res<HubLibraryData>, session: Option<Res<AuthSession>>| {
                    data.needs_refresh && session.is_some_and(|s| s.is_signed_in())
                }),
                // Every button and the filter field live in the panel's content.
                (
                    library_refresh_click,
                    library_install_click,
                    library_filter_sync,
                    library_prev_click,
                    library_next_click,
                )
                    .run_if(panel_active(PANEL_ID)),
                // `request` is idempotent, so the listing changing is the only
                // time there is anything new to ask for.
                request_lib_thumbs.run_if(resource_changed::<HubLibraryData>),
            )
                .run_if(in_state(SplashState::Editor)),
        );
    }
}

const PANEL_ID: &str = "hub_library";

#[derive(Component)]
struct LibFilter;
#[derive(Component)]
struct LibRefreshBtn;
#[derive(Component)]
struct LibInstallBtn(String);
#[derive(Component)]
struct LibPrevBtn;
#[derive(Component)]
struct LibNextBtn;

// ── Build ────────────────────────────────────────────────────────────────────

fn signed_in(w: &Rx) -> bool {
    w.get_resource::<AuthSession>().map(|s| s.is_signed_in()).unwrap_or(false)
}

fn build(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let root = commands
        .spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(4.0),
            padding: UiRect::all(Val::Px(6.0)),
            ..default()
        })
        .id();

    // Signed-out empty state.
    let signed_out = centered(commands, fonts, "user", "Sign in to view your library", Some("Purchased assets will appear here"));
    bind_display(commands, signed_out, |w| !signed_in(w));

    // Signed-in column.
    let body = commands
        .spawn(Node { width: Val::Percent(100.0), flex_direction: FlexDirection::Column, row_gap: Val::Px(4.0), ..default() })
        .id();
    bind_display(commands, body, signed_in);

    // Toolbar: filter + refresh.
    let toolbar = commands
        .spawn(Node { width: Val::Percent(100.0), flex_direction: FlexDirection::Row, align_items: AlignItems::Center, column_gap: Val::Px(6.0), ..default() })
        .id();
    let filter = text_input(commands, &fonts.ui, "Filter assets...", "");
    commands.entity(filter).insert((
        LibFilter,
        Node {
            flex_grow: 1.0,
            min_width: Val::Px(0.0),
            padding: UiRect::axes(Val::Px(8.0), Val::Px(4.0)),
            align_items: AlignItems::Center,
            border: UiRect::all(Val::Px(1.0)),
            border_radius: BorderRadius::all(Val::Px(4.0)),
            ..default()
        },
    ));
    let refresh = commands
        .spawn((
            Node { width: Val::Px(26.0), height: Val::Px(24.0), align_items: AlignItems::Center, justify_content: JustifyContent::Center, border_radius: BorderRadius::all(Val::Px(4.0)), ..default() },
            BackgroundColor(rgb(hover_bg())),
            UiInteraction::default(),
            LibRefreshBtn,
            Name::new("lib-refresh"),
        ))
        .id();
    let r_icon = icon_text(commands, &fonts.phosphor, "arrow-clockwise", text_primary(), 14.0);
    commands.entity(refresh).add_child(r_icon);
    commands.entity(toolbar).add_children(&[filter, refresh]);

    // Status / error line.
    let status = commands
        .spawn((Text::new(""), ui_font(&fonts.ui, 10.5), TextColor(rgb(text_muted())))).id();
    bind_text(commands, status, |w| {
        let d = w.resource::<HubLibraryData>();
        if let Some(e) = &d.error { format!("\u{26a0} {e}") } else { d.status.clone().unwrap_or_default() }
    });
    renzora_ember::reactive::tracked::bind_text_color(commands, status, |w| {
        let d = w.resource::<HubLibraryData>();
        if d.error.is_some() { rgb(RED) } else { rgb(GREEN) }
    });
    bind_display(commands, status, |w| {
        let d = w.resource::<HubLibraryData>();
        d.error.is_some() || d.status.is_some()
    });

    // Asset list.
    let list = commands
        .spawn(Node { width: Val::Percent(100.0), flex_direction: FlexDirection::Column, row_gap: Val::Px(3.0), ..default() })
        .id();
    keyed_list(commands, list, library_snapshot);

    // Pager — Prev / "Page X / Y" / Next; hidden when there's a single page.
    let pager = commands
        .spawn(Node { width: Val::Percent(100.0), flex_direction: FlexDirection::Row, align_items: AlignItems::Center, justify_content: JustifyContent::Center, column_gap: Val::Px(10.0), margin: UiRect::top(Val::Px(4.0)), ..default() })
        .id();
    let prev = pager_btn(commands, fonts, "caret-left", LibPrevBtn);
    let indicator = commands
        .spawn((Text::new(""), ui_font(&fonts.ui, 11.0), TextColor(rgb(text_muted())))).id();
    bind_text(commands, indicator, |w| {
        let d = w.resource::<HubLibraryData>();
        format!("Page {} / {}", d.current_page() + 1, d.total_pages())
    });
    let next = pager_btn(commands, fonts, "caret-right", LibNextBtn);
    commands.entity(pager).add_children(&[prev, indicator, next]);
    bind_display(commands, pager, |w| w.resource::<HubLibraryData>().total_pages() > 1);

    commands.entity(body).add_children(&[toolbar, status, list, pager]);
    commands.entity(root).add_children(&[signed_out, body]);
    root
}

fn pager_btn<M: Component>(commands: &mut Commands, fonts: &EmberFonts, icon: &str, marker: M) -> Entity {
    let btn = commands
        .spawn((
            Node { width: Val::Px(26.0), height: Val::Px(24.0), align_items: AlignItems::Center, justify_content: JustifyContent::Center, border_radius: BorderRadius::all(Val::Px(4.0)), ..default() },
            BackgroundColor(rgb(hover_bg())),
            UiInteraction::default(),
            marker,
            Name::new("lib-pager-btn"),
        ))
        .id();
    let ic = icon_text(commands, &fonts.phosphor, icon, text_primary(), 13.0);
    commands.entity(btn).add_child(ic);
    btn
}

fn library_snapshot(world: &Rx) -> KeyedSnapshot {
    let d = world.resource::<HubLibraryData>();
    if d.loading {
        return note_snapshot("Loading library...");
    }
    if d.assets.is_empty() {
        return note_snapshot("No purchased assets yet. Browse the Store to find assets.");
    }
    let all = d.filtered();
    let installing = d.installing_id.clone();
    if all.is_empty() {
        return note_snapshot("No matching assets.");
    }
    // Slice to the current page.
    let page = d.current_page();
    let start = page * LIB_PER_PAGE;
    let end = (start + LIB_PER_PAGE).min(all.len());
    let assets: Vec<AssetSummary> = all[start..end].to_vec();
    use std::hash::{Hash, Hasher};
    let items: Vec<(u64, u64)> = assets
        .iter()
        .map(|a| {
            let mut k = std::collections::hash_map::DefaultHasher::new();
            a.id.hash(&mut k);
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (&a.name, &a.category, installing.as_deref() == Some(&a.id)).hash(&mut h);
            (k.finish(), h.finish())
        })
        .collect();
    KeyedSnapshot {
        items,
        build: Box::new(move |c, f, i| asset_row(c, f, &assets[i], installing.as_deref() == Some(&assets[i].id))),
    }
}

fn asset_row(commands: &mut Commands, fonts: &EmberFonts, a: &AssetSummary, installing: bool) -> Entity {
    let row = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(58.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(10.0),
                padding: UiRect::all(Val::Px(8.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(4.0)),
                ..default()
            },
            BackgroundColor(rgb(section_bg())),
            BorderColor::all(rgb(border())),
            Name::new("lib-asset"),
        ))
        .id();

    // Thumbnail (44px) — package placeholder under an ImageNode that fills once
    // the thumbnail downloads.
    let thumb = commands
        .spawn((
            // 6px ≈ the same ~12% of the side the store tile's icon uses, so a
            // library row and a store tile round their artwork alike.
            Node { width: Val::Px(44.0), height: Val::Px(44.0), align_items: AlignItems::Center, justify_content: JustifyContent::Center, border_radius: BorderRadius::all(Val::Px(6.0)), overflow: Overflow::clip(), flex_shrink: 0.0, ..default() },
            BackgroundColor(rgb(hover_bg())),
        ))
        .id();
    let ph = icon_text(commands, &fonts.phosphor, "package", text_muted(), 16.0);
    commands.entity(thumb).add_child(ph);
    if let Some(url) = a.thumbnail_url.clone() {
        let img = commands
            .spawn((
                ImageNode::default(),
                Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), display: Display::None, ..default() },
            ))
            .id();
        bind_with(
            commands,
            img,
            move |w| w.get_resource::<HubThumbs>().and_then(|t| t.get(&url)),
            |w, e, handle: &Option<Handle<Image>>| {
                if let Some(h) = handle {
                    if let Some(mut n) = w.get_mut::<ImageNode>(e) {
                        if n.image != *h {
                            n.image = h.clone();
                        }
                    }
                    if let Some(mut node) = w.get_mut::<Node>(e) {
                        node.display = Display::Flex;
                    }
                }
            },
        );
        commands.entity(thumb).add_child(img);
    }

    // Name + category pill + install path.
    let info = commands
        .spawn(Node { flex_grow: 1.0, min_width: Val::Px(0.0), flex_direction: FlexDirection::Column, row_gap: Val::Px(3.0), ..default() })
        .id();
    let name = commands
        .spawn((Text::new(a.name.clone()), ui_font(&fonts.ui, 12.0), TextColor(rgb(text_primary())), bevy::text::TextLayout::no_wrap(), Node { overflow: Overflow::clip(), ..default() }))
        .id();
    let meta = commands
        .spawn(Node { flex_direction: FlexDirection::Row, align_items: AlignItems::Center, column_gap: Val::Px(6.0), ..default() })
        .id();
    let pill = commands
        .spawn((Node { padding: UiRect::axes(Val::Px(4.0), Val::Px(1.0)), border_radius: BorderRadius::all(Val::Px(2.0)), ..default() }, BackgroundColor(rgb(card_bg())))).id();
    let pill_t = commands.spawn((Text::new(a.category.clone()), ui_font(&fonts.ui, 9.0), TextColor(rgb(value_text())))).id();
    commands.entity(pill).add_child(pill_t);
    let dir = commands.spawn((Text::new(format!("{}/", install::install_dir_for_category(&a.category))), ui_font(&fonts.ui, 9.0), TextColor(rgb(placeholder())))).id();
    commands.entity(meta).add_children(&[pill, dir]);
    commands.entity(info).add_children(&[name, meta]);

    // Install button.
    let install_btn = commands
        .spawn((
            Node { width: Val::Px(72.0), height: Val::Px(24.0), flex_shrink: 0.0, align_items: AlignItems::Center, justify_content: JustifyContent::Center, column_gap: Val::Px(4.0), border_radius: BorderRadius::all(Val::Px(3.0)), ..default() },
            BackgroundColor(if installing { rgb(text_muted()) } else { rgb(GREEN) }),
            UiInteraction::default(),
            LibInstallBtn(a.id.clone()),
            Name::new("lib-install"),
        ))
        .id();
    let bi = icon_text(commands, &fonts.phosphor, if installing { "spinner" } else { "download-simple" }, (255, 255, 255), 11.0);
    let bt = commands.spawn((Text::new(if installing { "..." } else { "Install" }), ui_font(&fonts.ui, 10.0), TextColor(rgb((255, 255, 255))))).id();
    commands.entity(install_btn).add_children(&[bi, bt]);

    commands.entity(row).add_children(&[thumb, info, install_btn]);
    row
}

fn centered(commands: &mut Commands, fonts: &EmberFonts, icon: &str, title: &str, sub: Option<&str>) -> Entity {
    let col = commands
        .spawn(Node { width: Val::Percent(100.0), flex_direction: FlexDirection::Column, align_items: AlignItems::Center, padding: UiRect::top(Val::Px(50.0)), row_gap: Val::Px(8.0), ..default() })
        .id();
    let ic = icon_text(commands, &fonts.phosphor, icon, text_muted(), 34.0);
    let t = commands.spawn((Text::new(title.to_string()), ui_font(&fonts.ui, 13.0), TextColor(rgb(text_muted())))).id();
    let mut kids = vec![ic, t];
    if let Some(s) = sub {
        kids.push(commands.spawn((Text::new(s.to_string()), ui_font(&fonts.ui, 11.0), TextColor(rgb(placeholder())))).id());
    }
    commands.entity(col).add_children(&kids);
    col
}

fn note_snapshot(text: &'static str) -> KeyedSnapshot {
    KeyedSnapshot {
        items: vec![(u64::MAX, 0)],
        build: Box::new(move |c, f, _| {
            c.spawn((
                Text::new(text),
                ui_font(&f.ui, 11.0),
                TextColor(rgb(text_muted())),
                Node { margin: UiRect::all(Val::Px(12.0)), ..default() },
            ))
            .id()
        }),
    }
}

// ── Systems ──────────────────────────────────────────────────────────────────

fn library_filter_sync(input: Query<&EmberTextInput, With<LibFilter>>, mut data: ResMut<HubLibraryData>) {
    for inp in &input {
        if data.filter != inp.value {
            data.filter = inp.value.clone();
            data.page = 0; // a new filter resets to the first page
        }
    }
}

fn library_prev_click(q: Query<&UiInteraction, (With<LibPrevBtn>, Changed<UiInteraction>)>, mut data: ResMut<HubLibraryData>) {
    if q.iter().any(|i| *i == UiInteraction::Pressed) {
        data.page = data.current_page().saturating_sub(1);
    }
}

fn library_next_click(q: Query<&UiInteraction, (With<LibNextBtn>, Changed<UiInteraction>)>, mut data: ResMut<HubLibraryData>) {
    if q.iter().any(|i| *i == UiInteraction::Pressed) {
        let max = data.total_pages().saturating_sub(1);
        data.page = (data.current_page() + 1).min(max);
    }
}

fn poll_library(mut data: ResMut<HubLibraryData>, imports: Option<ResMut<renzora_project_api::ImportInPlaceQueue>>) {
    let mut imports = imports;
    let Some(rx) = data.rx.as_ref() else { return };
    let mut got = Vec::new();
    while let Ok(res) = rx.try_recv() {
        got.push(res);
    }
    for res in got {
        match res {
            LibraryResult::Assets(Ok(assets)) => {
                data.assets = assets;
                data.loading = false;
            }
            LibraryResult::Assets(Err(e)) => {
                data.error = Some(e);
                data.loading = false;
            }
            LibraryResult::Install(Ok(msg), model) => {
                // A model goes through the import pipeline, as one installed
                // from the store does; see `install_overlay::poll_install_result`.
                if let (Some(root), Some(queue)) = (model, imports.as_mut()) {
                    queue.0.push(root);
                }
                data.status = Some(msg);
                data.installing_id = None;
            }
            LibraryResult::Install(Err(e), _) => {
                data.error = Some(e);
                data.installing_id = None;
            }
        }
    }
}

fn library_refresh(mut data: ResMut<HubLibraryData>, session: Option<Res<AuthSession>>) {
    if !data.needs_refresh {
        return;
    }
    let Some(session) = session else { return };
    if !session.is_signed_in() {
        return;
    }
    data.needs_refresh = false;
    fetch_my_assets(&mut data, &session);
}

fn library_refresh_click(q: Query<&UiInteraction, (With<LibRefreshBtn>, Changed<UiInteraction>)>, mut data: ResMut<HubLibraryData>) {
    if q.iter().any(|i| *i == UiInteraction::Pressed) {
        data.needs_refresh = true;
    }
}

fn request_lib_thumbs(data: Res<HubLibraryData>, mut thumbs: ResMut<HubThumbs>) {
    for a in &data.assets {
        if let Some(url) = &a.thumbnail_url {
            thumbs.request(url);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn fetch_my_assets(data: &mut HubLibraryData, session: &AuthSession) {
    let session = clone_session(session);
    let (tx, rx) = unbounded();
    data.rx = Some(rx);
    data.loading = true;
    std::thread::spawn(move || {
        let result = crate::auth::marketplace::get_my_assets(&session).map(|r| r.assets);
        let _ = tx.send(LibraryResult::Assets(result));
    });
}

#[cfg(target_arch = "wasm32")]
fn fetch_my_assets(_data: &mut HubLibraryData, _session: &AuthSession) {}

fn library_install_click(
    q: Query<(&UiInteraction, &LibInstallBtn), Changed<UiInteraction>>,
    mut data: ResMut<HubLibraryData>,
    session: Option<Res<AuthSession>>,
    project: Option<Res<renzora_project_api::CurrentProject>>,
    companion: Option<Res<renzora_platform_api::CompanionJobs>>,
) {
    let (Some(session), Some(project)) = (session, project) else { return };
    if data.installing_id.is_some() {
        return;
    }
    for (interaction, btn) in &q {
        if *interaction != UiInteraction::Pressed {
            continue;
        }
        let Some(asset) = data.assets.iter().find(|a| a.id == btn.0).cloned() else { continue };
        install_asset(&mut data, &session, &asset, project.path.clone(), companion.as_ref().map(|c| c.remote()));
        break;
    }
}

/// Install `asset` into its category's folder of the project, with the store's
/// own install (`install_overlay::run_install`): in the companion when one is
/// connected, on a thread here otherwise.
///
/// This used to be a copy of its own that fetched only an asset's first file,
/// so a model of several files arrived as a mesh without its textures, and a
/// plugin was written into the project where nothing loads it.
#[cfg(not(target_arch = "wasm32"))]
fn install_asset(
    data: &mut HubLibraryData,
    session: &AuthSession,
    asset: &AssetSummary,
    project_path: std::path::PathBuf,
    remote: Option<renzora_platform_api::CompanionRemote>,
) {
    let session = clone_session(session);
    let asset = asset.clone();
    data.installing_id = Some(asset.id.clone());
    let (tx, rx) = unbounded();
    data.rx = Some(rx);
    let dest = project_path.join(install::install_dir_for_category(&asset.category));
    let is_model = install::install_dir_for_category(&asset.category) == "models";
    std::thread::spawn(move || {
        let shared = crate::install_overlay::InstallShared::default();
        let signed_in = Some(&session).filter(|s| s.is_signed_in());
        let token = signed_in.and_then(|s| s.access_token.clone());
        let result = remote
            .and_then(|remote| crate::install_remote::run(&remote, token, &asset, &dest, &shared))
            .unwrap_or_else(|| crate::install_overlay::run_install(signed_in, &asset, &dest, &shared));
        let model = if is_model && result.is_ok() { shared.installed.lock().ok().and_then(|p| p.clone()) } else { None };
        let _ = tx.send(LibraryResult::Install(result, model));
    });
}

#[cfg(target_arch = "wasm32")]
fn install_asset(
    _d: &mut HubLibraryData,
    _s: &AuthSession,
    _a: &AssetSummary,
    _p: std::path::PathBuf,
    _r: Option<renzora_platform_api::CompanionRemote>,
) {
}

fn clone_session(s: &AuthSession) -> AuthSession {
    AuthSession {
        user: s.user.clone(),
        access_token: s.access_token.clone(),
        refresh_token: s.refresh_token.clone(),
    }
}
