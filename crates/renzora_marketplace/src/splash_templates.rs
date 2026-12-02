//! The splash dashboard's **Templates** page: browse starter templates and
//! create a project from one, before any project is open.
//!
//! # A starter template is a project
//!
//! Not a description of one, and not a library entry to instantiate later: the
//! download *is* the finished project. So this page has no install step and no
//! local cache. You pick a template, you pick a folder, and what lands there is
//! a project — openable, in your recents, indistinguishable from one you made
//! yourself. That is also why the folder is chosen *after* the template: the
//! template is the interesting decision, and a modal file dialog is a bad place
//! to still be making it.
//!
//! # Why it is a page and not a dropdown on Projects
//!
//! Because the options are downloaded, the choice is a browse rather than a
//! menu: it needs thumbnails, descriptions and a search box, none of which fit
//! in a file dialog. **New Project** stays on the Projects page next to the
//! button that comes here, so the fast path is still one click and never waits
//! on the network.
//!
//! # Why this lives in this crate rather than in `renzora_splash`
//!
//! The catalogue client and the session are here, and `renzora_splash` is a
//! dependency of the *runtime* — a splash that reached for them would put the
//! marketplace's whole dependency tree in the shipped game binary. So the page
//! registers from this side, through the registry `renzora_splash` exposes for
//! exactly this. `splash_plugins` is here for the same reason and this page
//! mirrors its shape deliberately.

use bevy::prelude::*;
use bevy::ui::widget::NodeImageMode;
use crossbeam_channel::{unbounded, Receiver};

use renzora_ember::font::{icon_text, ui_font, EmberFonts};
use renzora_ember::interaction::{BLOCK, PASS_THROUGH};
use renzora_ember::reactive::tracked::{bind_display, bind_text, bind_with, keyed_list};
use renzora_ember::reactive::{KeyedSnapshot, Rx};
use renzora_ember::widgets::{scroll_view, text_input, EmberTextInput};
use renzora_ember::UiInteraction;
use renzora_splash::{register_splash_section, SplashSection, TEMPLATES_SECTION_ID};

use crate::auth::marketplace::{AssetSummary, MarketplaceListResponse};
use crate::auth::session::AuthSession;
use crate::thumbs::HubThumbs;
use crate::util::{hash64, session_clone, signed_in};

/// The category slug the marketplace files starter templates under.
const TEMPLATE_CATEGORY: &str = "starters";

fn card_bg() -> Color {
    Color::srgba(16.0 / 255.0, 18.0 / 255.0, 28.0 / 255.0, 0.86)
}
fn border_soft() -> Color {
    Color::srgba(1.0, 1.0, 1.0, 0.07)
}
fn muted() -> Color {
    Color::srgb(0.60, 0.63, 0.72)
}

#[derive(Resource, Default)]
struct TemplateStore {
    search: String,
    assets: Vec<AssetSummary>,
    loading: bool,
    error: Option<String>,
    initialized: bool,
    /// Set by the search field; consumed by [`refetch`].
    dirty: bool,
    rx: Option<Receiver<Result<MarketplaceListResponse, String>>>,
    /// Ids with a download in flight, so a second click on the same card is a
    /// no-op rather than a second copy landing in the same folder.
    creating: Vec<String>,
    jobs: Vec<Job>,
    /// How far each in-flight creation has got, by asset id, copied from its
    /// job's counters by [`poll_jobs`] only when it moves, so the card's bar
    /// redraws as the download advances and not every frame.
    progress: std::collections::HashMap<String, Progress>,
    /// The most recent attempt's outcome, shown as a banner under the toolbar.
    /// Success does not linger: it is replaced by the editor opening.
    notice: Option<Result<String, String>>,
}

struct Job {
    asset_id: String,
    rx: Receiver<Result<CreatedProject, String>>,
    counters: std::sync::Arc<JobCounters>,
}

/// Written by the download thread, read by [`poll_jobs`].
#[derive(Default)]
struct JobCounters {
    bytes: std::sync::atomic::AtomicU64,
    /// From the catalogue's file sizes; 0 while unknown.
    total: std::sync::atomic::AtomicU64,
    /// The download is done and the project is being written to disk.
    writing: std::sync::atomic::AtomicBool,
}

/// One creation's progress, as the card shows it.
#[derive(Clone, Copy, Default, PartialEq)]
struct Progress {
    bytes: u64,
    total: u64,
    writing: bool,
}

impl Progress {
    /// 0..1 when the size is known.
    fn fraction(&self) -> Option<f32> {
        if self.writing {
            return Some(1.0);
        }
        (self.total > 0).then(|| (self.bytes as f64 / self.total as f64).min(1.0) as f32)
    }

    fn label(&self) -> String {
        const MB: f64 = 1024.0 * 1024.0;
        if self.writing {
            "Creating the project…".to_string()
        } else if self.total > 0 {
            format!(
                "Downloading  {:.1} of {:.1} MB",
                self.bytes as f64 / MB,
                self.total as f64 / MB
            )
        } else if self.bytes > 0 {
            format!("Downloading  {:.1} MB", self.bytes as f64 / MB)
        } else {
            "Starting download…".to_string()
        }
    }
}

/// A project this page just wrote to disk, on its way to being opened.
struct CreatedProject {
    path: std::path::PathBuf,
    name: String,
}

// ── Markers ──────────────────────────────────────────────────────────────────

#[derive(Component)]
struct TemplateSearch;
#[derive(Component)]
struct TemplateUseBtn(AssetSummary);
#[derive(Component)]
struct TemplateRefreshBtn;

// ── Registration ─────────────────────────────────────────────────────────────

pub(crate) fn register(app: &mut App) {
    app.init_resource::<TemplateStore>();
    register_splash_section(
        app,
        // Ordered just after Projects: it is the other half of "start something",
        // and a page you reach from a button on Projects should be next to it.
        SplashSection::new(TEMPLATES_SECTION_ID, "blueprint", "Templates", 5, build),
    );
    app.add_systems(
        Update,
        (
            init_fetch,
            poll_list,
            refetch,
            search_sync,
            request_thumbs,
            use_click,
            refresh_click,
            poll_jobs,
        )
            .run_if(in_state(renzora_project_api::SplashState::Splash)),
    );
}

// ── Page ─────────────────────────────────────────────────────────────────────

fn build(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let page = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(14.0),
                padding: UiRect::all(Val::Px(22.0)),
                ..default()
            },
            PASS_THROUGH,
            Name::new("splash-page-templates"),
        ))
        .id();

    let title = commands
        .spawn((
            Text::new("Templates".to_string()),
            ui_font(&fonts.ui, 21.0),
            TextColor(Color::srgb(0.90, 0.92, 0.96)),
            PASS_THROUGH,
        ))
        .id();
    let sub = commands
        .spawn((
            Text::new(
                "Start a project from a finished one. Pick a template, then choose a folder \
                 to put it in."
                    .to_string(),
            ),
            ui_font(&fonts.ui, 12.0),
            TextColor(muted()),
            PASS_THROUGH,
        ))
        .id();

    let toolbar = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(10.0),
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();
    let search = build_search(commands, fonts);
    let refresh = small_button(commands, fonts, "arrows-clockwise", "Refresh");
    commands.entity(refresh).insert(TemplateRefreshBtn);
    commands.entity(toolbar).add_children(&[search, refresh]);

    let notice = notice_banner(commands, fonts);

    let list = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(10.0),
                padding: UiRect::right(Val::Px(6.0)),
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();
    keyed_list(commands, list, listings_snapshot);
    let scroll = scroll_view(commands, list);

    commands
        .entity(page)
        .add_children(&[title, sub, toolbar, notice, scroll]);
    page
}

fn build_search(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let row = commands
        .spawn((
            Node {
                flex_grow: 1.0,
                max_width: Val::Px(340.0),
                height: Val::Px(34.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(8.0),
                padding: UiRect::horizontal(Val::Px(11.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(8.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(10.0 / 255.0, 12.0 / 255.0, 20.0 / 255.0, 0.88)),
            BorderColor::all(border_soft()),
            BLOCK,
        ))
        .id();
    let mag = icon_text(
        commands,
        &fonts.phosphor,
        "magnifying-glass",
        (150, 158, 178),
        14.0,
    );
    commands.entity(mag).insert(PASS_THROUGH);
    let field = text_input(commands, &fonts.ui, "Search templates…", "");
    commands.entity(field).insert((
        TemplateSearch,
        Node {
            flex_grow: 1.0,
            height: Val::Percent(100.0),
            align_items: AlignItems::Center,
            ..default()
        },
        BackgroundColor(Color::NONE),
        BorderColor::all(Color::NONE),
    ));
    commands.entity(row).add_children(&[mag, field]);
    row
}

fn small_button(
    commands: &mut Commands,
    fonts: &EmberFonts,
    icon: &str,
    label: &str,
) -> Entity {
    let btn = commands
        .spawn((
            Node {
                height: Val::Px(34.0),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(7.0),
                padding: UiRect::horizontal(Val::Px(13.0)),
                border_radius: BorderRadius::all(Val::Px(8.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.06)),
            UiInteraction::default(),
            BLOCK,
        ))
        .id();
    let ic = icon_text(commands, &fonts.phosphor, icon, (224, 228, 240), 13.0);
    commands.entity(ic).insert(PASS_THROUGH);
    let t = commands
        .spawn((
            Text::new(label.to_string()),
            ui_font(&fonts.ui, 12.0),
            TextColor(Color::srgb(0.87, 0.89, 0.94)),
            PASS_THROUGH,
        ))
        .id();
    commands.entity(btn).add_children(&[ic, t]);
    btn
}

/// The outcome of the last attempt. Only failures dwell here in practice: a
/// success is immediately followed by the editor opening over the top.
fn notice_banner(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let row = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(9.0),
                padding: UiRect::all(Val::Px(11.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(8.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.55, 0.20, 0.20, 0.20)),
            BorderColor::all(Color::srgba(1.0, 0.45, 0.45, 0.30)),
            PASS_THROUGH,
        ))
        .id();
    let ic = icon_text(commands, &fonts.phosphor, "warning", (255, 170, 170), 14.0);
    commands.entity(ic).insert(PASS_THROUGH);
    let text = commands
        .spawn((
            Text::new(String::new()),
            ui_font(&fonts.ui, 11.5),
            TextColor(Color::srgb(1.0, 0.82, 0.82)),
            PASS_THROUGH,
        ))
        .id();
    bind_text(commands, text, |w: &Rx| {
        w.get_resource::<TemplateStore>()
            .and_then(|s| s.notice.as_ref())
            .map(|n| match n {
                Ok(m) | Err(m) => m.clone(),
            })
            .unwrap_or_default()
    });
    commands.entity(row).add_children(&[ic, text]);
    bind_display(commands, row, |w: &Rx| {
        w.get_resource::<TemplateStore>()
            .is_some_and(|s| s.notice.is_some())
    });
    row
}

// ── Listings ─────────────────────────────────────────────────────────────────

fn listings_snapshot(world: &Rx) -> KeyedSnapshot {
    let Some(store) = world.get_resource::<TemplateStore>() else {
        return note_snapshot("");
    };
    if store.loading && store.assets.is_empty() {
        return note_snapshot("Loading templates…");
    }
    if let Some(err) = &store.error {
        return note_snapshot(&format!("Couldn't reach the marketplace: {err}"));
    }
    if store.assets.is_empty() {
        return note_snapshot(
            "No templates published yet. When there are, they'll show up here.",
        );
    }

    let signed = signed_in(world);
    let assets = store.assets.clone();
    let busy: Vec<String> = store.creating.clone();
    let items: Vec<(u64, u64)> = assets
        .iter()
        .map(|a| {
            let key = hash64(&("t", &a.id));
            let content = hash64(&(
                &a.name,
                &a.description,
                a.price_credits,
                busy.contains(&a.id),
                signed,
            ));
            (key, content)
        })
        .collect();
    KeyedSnapshot {
        items,
        build: Box::new(move |commands, fonts, i| {
            let a = &assets[i];
            listing_card(commands, fonts, a, busy.contains(&a.id), signed)
        }),
    }
}

fn note_snapshot(message: &str) -> KeyedSnapshot {
    let message = message.to_string();
    KeyedSnapshot {
        items: if message.is_empty() {
            Vec::new()
        } else {
            vec![(hash64(&("note", &message)), 0)]
        },
        build: Box::new(move |commands, fonts, _| {
            commands
                .spawn((
                    Text::new(message.clone()),
                    ui_font(&fonts.ui, 12.0),
                    TextColor(muted()),
                    PASS_THROUGH,
                ))
                .id()
        }),
    }
}

fn listing_card(
    commands: &mut Commands,
    fonts: &EmberFonts,
    asset: &AssetSummary,
    busy: bool,
    signed: bool,
) -> Entity {
    let card = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(14.0),
                padding: UiRect::all(Val::Px(12.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(10.0)),
                ..default()
            },
            BackgroundColor(card_bg()),
            BorderColor::all(border_soft()),
            BLOCK,
        ))
        .id();

    let thumb = build_thumb(commands, fonts, asset);

    let info = commands
        .spawn((
            Node {
                flex_grow: 1.0,
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(4.0),
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();
    let name = commands
        .spawn((
            Text::new(asset.name.clone()),
            ui_font(&fonts.ui, 13.5),
            TextColor(Color::srgb(0.90, 0.92, 0.96)),
            PASS_THROUGH,
        ))
        .id();
    let desc = commands
        .spawn((
            Text::new(elide(first_line(&asset.description), 220)),
            ui_font(&fonts.ui, 11.0),
            TextColor(muted()),
            PASS_THROUGH,
        ))
        .id();
    let by = commands
        .spawn((
            Text::new(format!(
                "{}  ·  {}",
                asset.creator_name,
                if asset.price_credits == 0 {
                    "Free".to_string()
                } else {
                    crate::auth::billing::usd(asset.price_credits)
                }
            )),
            ui_font(&fonts.ui, 10.0),
            TextColor(Color::srgb(0.45, 0.48, 0.56)),
            PASS_THROUGH,
        ))
        .id();
    commands.entity(info).add_children(&[name, desc, by]);
    if busy {
        let progress = progress_row(commands, fonts, &asset.id);
        commands.entity(info).add_child(progress);
    }

    // One action, and it says what actually happens: you are not installing an
    // asset, you are getting a project.
    let (label, enabled) = if busy {
        ("Creating…", false)
    } else if asset.price_credits > 0 && !signed {
        ("Sign in", false)
    } else {
        ("Use this template", true)
    };
    let action = small_button(commands, fonts, "folder-plus", label);
    if enabled {
        commands
            .entity(action)
            .insert(TemplateUseBtn(asset.clone()));
    }

    commands.entity(card).add_children(&[thumb, info, action]);
    card
}

/// The bar and its label under a card whose template is being created. Bound
/// to [`TemplateStore::progress`], so it moves without the card being rebuilt.
fn progress_row(commands: &mut Commands, fonts: &EmberFonts, asset_id: &str) -> Entity {
    let row = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                max_width: Val::Px(420.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(4.0),
                margin: UiRect::top(Val::Px(4.0)),
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();
    let track = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(5.0),
                border_radius: BorderRadius::all(Val::Px(3.0)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.08)),
            PASS_THROUGH,
        ))
        .id();
    let fill = commands
        .spawn((
            Node {
                width: Val::Percent(0.0),
                height: Val::Percent(100.0),
                border_radius: BorderRadius::all(Val::Px(3.0)),
                ..default()
            },
            BackgroundColor(Color::srgb(0.36, 0.55, 0.95)),
            PASS_THROUGH,
        ))
        .id();
    let label = commands
        .spawn((
            Text::new(Progress::default().label()),
            ui_font(&fonts.ui, 10.5),
            TextColor(muted()),
            PASS_THROUGH,
        ))
        .id();
    commands.entity(track).add_child(fill);
    commands.entity(row).add_children(&[track, label]);

    let id = asset_id.to_string();
    let current = move |w: &Rx| {
        w.get_resource::<TemplateStore>()
            .and_then(|s| s.progress.get(&id).copied())
            .unwrap_or_default()
    };
    let for_fill = current.clone();
    // Percent in hundredths, so the binding compares integers and only fires
    // when the bar would visibly move. Unknown size shows a quarter of a bar
    // rather than an empty one, so the row still reads as working.
    bind_with(
        commands,
        fill,
        move |w: &Rx| (for_fill(w).fraction().unwrap_or(0.25) * 10_000.0) as u32,
        |world, fill, hundredths: &u32| {
            if let Some(mut node) = world.get_mut::<Node>(fill) {
                node.width = Val::Percent(*hundredths as f32 / 100.0);
            }
        },
    );
    bind_text(commands, label, move |w: &Rx| current(w).label());
    row
}

fn build_thumb(commands: &mut Commands, fonts: &EmberFonts, asset: &AssetSummary) -> Entity {
    let frame = commands
        .spawn((
            Node {
                width: Val::Px(96.0),
                height: Val::Px(64.0),
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                border_radius: BorderRadius::all(Val::Px(7.0)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.04)),
            PASS_THROUGH,
        ))
        .id();
    match &asset.thumbnail_url {
        Some(url) => {
            let url = url.clone();
            let img = commands
                .spawn((
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Percent(100.0),
                        ..default()
                    },
                    ImageNode::default().with_mode(NodeImageMode::Stretch),
                    PASS_THROUGH,
                ))
                .id();
            bind_with(
                commands,
                img,
                move |w| w.get_resource::<HubThumbs>().and_then(|t| t.get(&url)),
                |w, e, handle: &Option<Handle<Image>>| {
                    let Some(h) = handle.clone() else { return };
                    if let Some(mut node) = w.get_mut::<ImageNode>(e) {
                        node.image = h;
                    }
                },
            );
            commands.entity(frame).add_child(img);
        }
        None => {
            let ic = icon_text(commands, &fonts.phosphor, "blueprint", (110, 150, 255), 24.0);
            commands.entity(ic).insert(PASS_THROUGH);
            commands.entity(frame).add_child(ic);
        }
    }
    frame
}

fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or("").trim()
}

fn elide(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", cut.trim_end())
}

// ── Fetching ─────────────────────────────────────────────────────────────────

fn init_fetch(mut store: ResMut<TemplateStore>) {
    if store.initialized {
        return;
    }
    store.initialized = true;
    fetch(&mut store);
}

fn refetch(mut store: ResMut<TemplateStore>) {
    if store.dirty {
        store.dirty = false;
        fetch(&mut store);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn fetch(store: &mut TemplateStore) {
    let query = (!store.search.trim().is_empty()).then(|| store.search.trim().to_string());
    let (tx, rx) = unbounded();
    store.rx = Some(rx);
    store.loading = true;
    store.error = None;
    std::thread::spawn(move || {
        let result = crate::auth::marketplace::list_assets(
            query.as_deref(),
            Some(TEMPLATE_CATEGORY),
            Some("popular"),
            1,
            None,
            None,
        );
        let _ = tx.send(result);
    });
}

#[cfg(target_arch = "wasm32")]
fn fetch(_store: &mut TemplateStore) {}

fn poll_list(mut store: ResMut<TemplateStore>) {
    let mut got = Vec::new();
    if let Some(rx) = store.rx.as_ref() {
        while let Ok(r) = rx.try_recv() {
            got.push(r);
        }
    }
    for r in got {
        store.loading = false;
        match r {
            // Deliberately unfiltered, unlike the Plugins page. That page shows
            // only first-party listings unprompted because a plugin is code
            // compiled into the editor process; a template is data you look at
            // before you commit to it, and the risk is not comparable.
            Ok(resp) => {
                store.assets = resp.assets;
                store.error = None;
            }
            Err(e) => store.error = Some(e),
        }
    }
}

fn request_thumbs(store: Res<TemplateStore>, mut thumbs: ResMut<HubThumbs>) {
    for a in &store.assets {
        if let Some(url) = &a.thumbnail_url {
            thumbs.request(url);
        }
    }
}

fn search_sync(
    inputs: Query<&EmberTextInput, With<TemplateSearch>>,
    mut store: ResMut<TemplateStore>,
) {
    for input in &inputs {
        if input.value != store.search {
            store.search = input.value.clone();
            store.dirty = true;
        }
    }
}

fn refresh_click(
    q: Query<&UiInteraction, (With<TemplateRefreshBtn>, Changed<UiInteraction>)>,
    mut store: ResMut<TemplateStore>,
) {
    if q.iter().any(|i| *i == UiInteraction::Pressed) {
        store.dirty = true;
    }
}

// ── Creating ─────────────────────────────────────────────────────────────────

fn use_click(
    q: Query<(&UiInteraction, &TemplateUseBtn), Changed<UiInteraction>>,
    session: Res<AuthSession>,
    mut store: ResMut<TemplateStore>,
) {
    for (interaction, btn) in &q {
        if *interaction != UiInteraction::Pressed {
            continue;
        }
        let asset = btn.0.clone();
        if store.creating.contains(&asset.id) {
            continue;
        }

        // The folder dialog runs here, on the main thread, before anything is
        // downloaded: asking where to put it only after the bytes arrive would
        // mean a cancel had already cost the download.
        let Some(folder) = pick_folder(&asset.name) else {
            continue;
        };

        let session = session.is_signed_in().then(|| session_clone(&session));
        store.creating.push(asset.id.clone());
        store.notice = None;
        let (tx, rx) = unbounded();
        let counters = std::sync::Arc::new(JobCounters::default());
        store.progress.insert(asset.id.clone(), Progress::default());
        store.jobs.push(Job { asset_id: asset.id.clone(), rx, counters: counters.clone() });
        spawn_create(session, asset, folder, tx, counters);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn pick_folder(template_name: &str) -> Option<std::path::PathBuf> {
    rfd::FileDialog::new()
        .set_title(format!("New project from \"{template_name}\" — choose a folder"))
        .pick_folder()
}

#[cfg(target_arch = "wasm32")]
fn pick_folder(_template_name: &str) -> Option<std::path::PathBuf> {
    None
}

#[cfg(not(target_arch = "wasm32"))]
fn spawn_create(
    session: Option<AuthSession>,
    asset: AssetSummary,
    folder: std::path::PathBuf,
    tx: crossbeam_channel::Sender<Result<CreatedProject, String>>,
    counters: std::sync::Arc<JobCounters>,
) {
    std::thread::Builder::new()
        .name("renzora-splash-template".to_string())
        .spawn(move || {
            let _ = tx.send(run_create(session.as_ref(), &asset, &folder, &counters));
        })
        .ok();
}

#[cfg(target_arch = "wasm32")]
fn spawn_create(
    _session: Option<AuthSession>,
    _asset: AssetSummary,
    _folder: std::path::PathBuf,
    tx: crossbeam_channel::Sender<Result<CreatedProject, String>>,
    _counters: std::sync::Arc<JobCounters>,
) {
    let _ = tx.send(Err("Creating from a template isn't supported in the browser yet".into()));
}

/// Download the template and write it into `folder` as a project, reporting
/// progress through `counters`.
///
/// The same download the store's installer uses: `/download` resolves the file
/// list (and counts the install), for a free listing with no token at all, and
/// the files then arrive as one zip when there are several of them.
#[cfg(not(target_arch = "wasm32"))]
fn run_create(
    session: Option<&AuthSession>,
    asset: &AssetSummary,
    folder: &std::path::Path,
    counters: &JobCounters,
) -> Result<CreatedProject, String> {
    use crate::auth::marketplace as mk;
    use std::sync::atomic::Ordering;

    let token = session.filter(|s| s.is_signed_in()).and_then(|s| s.access_token.as_deref());
    if token.is_none() && asset.price_credits > 0 {
        return Err("Sign in to use this template".into());
    }
    let mut on_bytes = |n: u64| counters.bytes.store(n, Ordering::Relaxed);
    let bytes = match mk::download_asset_with(token, &asset.id) {
        Ok(dl) => {
            // The catalogue's sizes are the bar's end. A zip of them comes out
            // a little smaller after compression; the bar clamps at full.
            let total: u64 = dl.files.iter().map(|f| f.file_size.max(0) as u64).sum();
            counters.total.store(total, Ordering::Relaxed);
            // A template uploaded as a zip the server unpacked is many files,
            // and `download_url` is only the first of them: the README, which
            // then failed as "Invalid zip archive". All of them come as one
            // zip, with the folders they were uploaded in.
            if dl.files.len() > 1 {
                let url = mk::download_zip_url(&asset.id);
                mk::download_file_progress_maybe_auth(token, &url, &mut on_bytes)?
            } else {
                mk::download_file_progress(&dl.download_url, &mut on_bytes)?
            }
        }
        // A free template on a server that would not resolve it: the counted
        // install endpoint still delivers the bytes, without a size.
        Err(_) if token.is_none() => mk::download_install_file(&asset.id, &mut on_bytes)?,
        Err(e) => return Err(e),
    };

    counters.writing.store(true, Ordering::Relaxed);
    let path = crate::install::install_starter_project(folder, &bytes)?;
    Ok(CreatedProject { path, name: asset.name.clone() })
}

/// Open the project as soon as one finishes writing.
///
/// Straight into it rather than back to the Projects list: the user asked for a
/// project and now has one, and a success notice they have to act on again is a
/// step that exists only because the code was easier to write that way.
fn poll_jobs(world: &mut World) {
    use std::sync::atomic::Ordering;
    let mut done: Vec<(String, Result<CreatedProject, String>)> = Vec::new();
    let mut moved: Vec<(String, Progress)> = Vec::new();
    {
        let Some(store) = world.get_resource::<TemplateStore>() else {
            return;
        };
        for job in &store.jobs {
            if let Ok(result) = job.rx.try_recv() {
                done.push((job.asset_id.clone(), result));
            }
            let now = Progress {
                bytes: job.counters.bytes.load(Ordering::Relaxed),
                total: job.counters.total.load(Ordering::Relaxed),
                writing: job.counters.writing.load(Ordering::Relaxed),
            };
            if store.progress.get(&job.asset_id) != Some(&now) {
                moved.push((job.asset_id.clone(), now));
            }
        }
    }
    // Written only when it moved: taking the store mutably marks it changed,
    // and every binding reading it would re-run each frame for nothing.
    if !moved.is_empty() {
        if let Some(mut store) = world.get_resource_mut::<TemplateStore>() {
            for (id, progress) in moved {
                store.progress.insert(id, progress);
            }
        }
    }
    if done.is_empty() {
        return;
    }

    let mut opened = None;
    if let Some(mut store) = world.get_resource_mut::<TemplateStore>() {
        for (id, result) in done {
            store.jobs.retain(|j| j.asset_id != id);
            store.creating.retain(|c| c != &id);
            store.progress.remove(&id);
            match result {
                Ok(created) => {
                    store.notice = None;
                    opened = Some(created);
                }
                Err(e) => store.notice = Some(Err(e)),
            }
        }
    }

    let Some(created) = opened else { return };
    match renzora_splash::open_project(&created.path.join("project.toml")) {
        Ok(project) => renzora_splash::enter_created_project(world, project),
        Err(e) => {
            if let Some(mut store) = world.get_resource_mut::<TemplateStore>() {
                store.notice = Some(Err(format!(
                    "Created '{}' but couldn't open it: {e}",
                    created.name
                )));
            }
        }
    }
}
