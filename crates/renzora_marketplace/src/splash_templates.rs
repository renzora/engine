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
//! menu: it needs a card per template with room to say what it is, which does
//! not fit in a file dialog. **New Project** stays on the Projects page next to the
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
use crossbeam_channel::{unbounded, Receiver};

use renzora_ui::font::{icon_text, ui_font, EmberFonts};
use renzora_ui::interaction::{BLOCK, PASS_THROUGH};
use renzora_ui::reactive::tracked::{bind_display, bind_text, bind_with, keyed_list};
use renzora_ui::reactive::{KeyedSnapshot, Rx};
use renzora_ui::widgets::GpuImageSizes;
use renzora_ui::UiInteraction;
use renzora_splash::{register_splash_section, SplashSection, TEMPLATES_SECTION_ID};

use crate::auth::marketplace::{AssetSummary, MarketplaceListResponse};
use crate::auth::session::AuthSession;
use crate::thumbs::HubThumbs;
use crate::util::{hash64, session_clone, signed_in};

/// The category slug the marketplace files starter templates under.
const TEMPLATE_CATEGORY: &str = "starters";

// The page stands on the splash's wave backdrop, so its palette is the
// splash's own (`renzora_splash::style`), shared so it cannot drift.
use renzora_splash::style::{self as splash, text_muted as muted};

fn card_bg() -> Color {
    splash::surface()
}

#[derive(Resource, Default)]
struct TemplateStore {
    assets: Vec<AssetSummary>,
    loading: bool,
    error: Option<String>,
    initialized: bool,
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
struct TemplateUseBtn(AssetSummary);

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
            request_thumbs,
            use_click,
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
                // Fills its one screen of the launcher, so the paged list has
                // a height to fill (see `renzora_splash::SectionBuilder`).
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(30.0),
                // The page host supplies the side margins.
                padding: UiRect::top(Val::Px(splash::PAGE_TOP)),
                ..default()
            },
            PASS_THROUGH,
            Name::new("splash-page-templates"),
        ))
        .id();

    // No search: the shelf is a handful of templates, all of them on screen at
    // once, and a search box over two cards is a control with nothing to do.
    let (header, _) = splash::page_header(
        commands,
        fonts,
        &renzora_lang_api::t("splash.caption.templates"),
        &renzora_lang_api::t("splash.title.templates"),
    );

    let notice = notice_banner(commands, fonts);

    // Three cards across, in a list that scrolls. Two across behind ‹ › page
    // buttons made each card most of a screen tall, so a page showed two
    // pictures and cut their buttons off at the bottom.
    let list = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                display: Display::Grid,
                grid_template_columns: vec![bevy::ui::RepeatedGridTrack::flex(3, 1.0)],
                align_content: AlignContent::FlexStart,
                row_gap: Val::Px(18.0),
                column_gap: Val::Px(18.0),
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();
    keyed_list(commands, list, listings_snapshot);
    let list = splash::scrolled(commands, list);
    commands.entity(page).add_children(&[header, notice, list]);
    page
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
                padding: UiRect::axes(Val::Px(16.0), Val::Px(11.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(16.0)),
                ..default()
            },
            BackgroundColor(Color::srgba_u8(255, 120, 140, 34)),
            BorderColor::all(Color::srgba_u8(255, 120, 140, 90)),
            PASS_THROUGH,
        ))
        .id();
    let ic = icon_text(commands, &fonts.phosphor, "warning", (255, 170, 185), 14.0);
    commands.entity(ic).insert(PASS_THROUGH);
    let text = commands
        .spawn((
            Text::new(String::new()),
            ui_font(&fonts.ui, 12.0),
            TextColor(splash::text()),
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
                // A grid item's automatic minimum is its content's, so a long
                // description would otherwise widen its whole column.
                min_width: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                border: UiRect::all(Val::Px(CARD_BORDER)),
                border_radius: BorderRadius::all(Val::Px(CARD_RADIUS)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(card_bg()),
            BorderColor::all(splash::border_soft()),
            splash::Frosted,
            UiInteraction::default(),
            BLOCK,
        ))
        .id();
    // The card lights its edge under the pointer, so the picture is what says
    // "pick me" and the button can stay quiet.
    bind_with(
        commands,
        card,
        move |w: &Rx| splash::is_hovered(w, card),
        |w, e, hovered: &bool| {
            if let Some(mut border) = w.get_mut::<BorderColor>(e) {
                *border = BorderColor::all(if *hovered {
                    splash::ca(255, 255, 255, 70)
                } else {
                    splash::border_soft()
                });
            }
        },
    );

    let header = build_header(commands, fonts, asset);

    let info = commands
        .spawn((
            Node {
                flex_grow: 1.0,
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(6.0),
                padding: UiRect::new(Val::Px(20.0), Val::Px(20.0), Val::Px(16.0), Val::Px(20.0)),
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();
    let name = splash::label(commands, fonts, asset.name.clone(), splash::Face::SemiBold, 18.0, Color::WHITE);
    let desc = splash::label(
        commands,
        fonts,
        elide(first_line(&asset.description), 140),
        splash::Face::Regular,
        13.0,
        splash::text_soft(),
    );
    // Takes up the slack, so the buttons of a row of cards sit on one line
    // however long each description runs.
    let spacer = commands.spawn((Node { flex_grow: 1.0, ..default() }, PASS_THROUGH)).id();
    commands.entity(info).add_children(&[name, desc, spacer]);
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
    // Outlined rather than the theme's solid white: a grid of nine white
    // buttons outshouted the pictures they sit under, and the pictures are
    // what a template is chosen by.
    let label = if enabled { renzora_lang_api::t("splash.templates.use") } else { label.to_string() };
    let icon = enabled.then_some("folder-plus");
    let action = splash::pill_button(commands, fonts, icon, &label, false);
    if enabled {
        commands.entity(action).insert(TemplateUseBtn(asset.clone()));
    }
    let foot = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(14.0),
                margin: UiRect::top(Val::Px(12.0)),
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();
    commands.entity(foot).add_child(action);
    // Free is the norm, so it goes unsaid; only a price is worth the space.
    // The author moved up onto the picture, where the price badge used to be.
    if asset.price_credits > 0 {
        let price = splash::label(
            commands,
            fonts,
            crate::auth::billing::usd(asset.price_credits),
            splash::Face::SemiBold,
            13.0,
            splash::text(),
        );
        commands.entity(foot).add_child(price);
    }
    commands.entity(info).add_child(foot);

    commands.entity(card).add_children(&[header, info]);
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
            BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.12)),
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
            BackgroundColor(splash::accent()),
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

/// The card's header: the template's thumbnail, with its price in the upper
/// right. Until the picture arrives, or for a listing without one, a
/// three-colour sunrise picked from the template's name with a white glyph
/// stands in, so a card is never an empty box.
///
/// 16:9 rather than a fixed 150px band: the band cropped a screenshot to
/// mostly sky or mostly floor, which is why the sunrise was used alone before.
/// At the shape thumbnails are made in, the whole picture shows.
fn build_header(commands: &mut Commands, fonts: &EmberFonts, asset: &AssetSummary) -> Entity {
    type Rgb = (u8, u8, u8);
    const SUNRISES: [(Rgb, Rgb, Rgb); 4] = [
        ((255, 95, 126), (255, 138, 61), (255, 210, 122)),
        ((46, 123, 255), (94, 240, 255), (184, 255, 228)),
        ((154, 124, 255), (255, 95, 203), (255, 184, 107)),
        ((31, 166, 184), (125, 240, 168), (230, 255, 190)),
    ];
    const GLYPHS: [&str; 4] = ["mountains", "buildings", "tree-evergreen", "planet"];
    let pick = (hash64(&asset.name) as usize) % SUNRISES.len();
    let (a, b, c) = SUNRISES[pick];

    let frame = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                aspect_ratio: Some(16.0 / 9.0),
                flex_shrink: 0.0,
                overflow: Overflow::clip(),
                // Rounded itself: the card's clip is a rectangle, so without
                // this the picture squares off the card's top corners.
                border_radius: picture_corners(),
                ..default()
            },
            splash::diagonal(&[splash::rgb(a), splash::rgb(b), splash::rgb(c)]),
            PASS_THROUGH,
        ))
        .id();
    // The picture covers the sunrise once it has loaded; hidden until then so
    // an empty image node does not paint a white box.
    let picture = asset.thumbnail_url.clone().map(|url| {
        let img = commands
            .spawn((
                ImageNode { image_mode: bevy::ui::widget::NodeImageMode::Stretch, ..default() },
                Node {
                    position_type: PositionType::Absolute,
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    display: Display::None,
                    // An image is rounded by its own node's radius only.
                    border_radius: picture_corners(),
                    ..default()
                },
                PASS_THROUGH,
            ))
            .id();
        bind_with(
            commands,
            img,
            move |w| w.get_resource::<HubThumbs>().and_then(|t| t.get(&url)),
            |w, e, handle: &Option<Handle<Image>>| {
                let Some(h) = handle.clone() else { return };
                // Cropped to the frame's 16:9 from the middle, not stretched:
                // a screenshot taken at any other shape came out squashed.
                // The size comes from `GpuImageSizes`: the thumbnail cache keeps
                // its pictures on the GPU only, out of `Assets<Image>`.
                let crop = w
                    .get_resource::<GpuImageSizes>()
                    .and_then(|sizes| sizes.get(h.id()))
                    .map(|size| cover_rect(size.as_vec2(), 16.0 / 9.0));
                if let Some(mut node) = w.get_mut::<ImageNode>(e) {
                    node.image = h;
                    node.rect = crop;
                }
                if let Some(mut n) = w.get_mut::<Node>(e) {
                    n.display = Display::Flex;
                }
            },
        );
        img
    });
    let glyph = icon_text(commands, &fonts.phosphor, GLYPHS[pick], (255, 255, 255), 64.0);
    commands.entity(glyph).insert((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(24.0),
            bottom: Val::Px(14.0),
            ..default()
        },
        PASS_THROUGH,
    ));
    // Who made it, on the picture. Near-opaque with a hairline edge: a
    // see-through badge vanished into any thumbnail with its own HUD there.
    let tag = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(14.0),
                top: Val::Px(14.0),
                max_width: Val::Percent(60.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(5.0),
                padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(11.0)),
                ..default()
            },
            BackgroundColor(Color::srgba_u8(18, 8, 42, 225)),
            BorderColor::all(Color::srgba_u8(255, 255, 255, 46)),
            PASS_THROUGH,
        ))
        .id();
    let who = icon_text(commands, &fonts.phosphor, "user", (204, 194, 255), 12.0);
    commands.entity(who).insert(PASS_THROUGH);
    let name = splash::label(
        commands,
        fonts,
        splash::elide(&asset.creator_name, 24),
        splash::Face::SemiBold,
        11.5,
        Color::WHITE,
    );
    commands.entity(tag).add_children(&[who, name]);
    let mut kids = vec![glyph];
    kids.extend(picture);
    kids.push(tag);
    commands.entity(frame).add_children(&kids);
    frame
}

/// The card's corner radius and its one-pixel border.
const CARD_RADIUS: f32 = 24.0;
const CARD_BORDER: f32 = 1.0;

/// Rounded at the top to sit exactly inside the card's corners, square at the
/// bottom where the picture meets the text.
fn picture_corners() -> BorderRadius {
    BorderRadius::top(Val::Px(CARD_RADIUS - CARD_BORDER))
}

fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or("").trim()
}

/// Shorten a description at a word, never inside one: "your own tail. Ev…"
/// reads as a typo. Falls back to a hard cut only when there is no space to
/// break at (one very long word).
fn elide(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max.saturating_sub(1)).collect();
    let at_word = match cut.rfind(char::is_whitespace) {
        Some(i) if i > 0 => &cut[..i],
        _ => cut.as_str(),
    };
    let trimmed = at_word.trim_end_matches(|c: char| c.is_whitespace() || ",;:-".contains(c));
    format!("{trimmed}…")
}

/// The source rectangle that fills a frame of `aspect` (width / height) from
/// the middle of an image of `size`, the way CSS `object-fit: cover` does.
fn cover_rect(size: Vec2, aspect: f32) -> Rect {
    if size.x <= 0.0 || size.y <= 0.0 {
        return Rect::from_corners(Vec2::ZERO, size);
    }
    let crop = if size.x / size.y > aspect {
        Vec2::new(size.y * aspect, size.y)
    } else {
        Vec2::new(size.x, size.x / aspect)
    };
    let min = (size - crop) * 0.5;
    Rect::from_corners(min, min + crop)
}

// ── Fetching ─────────────────────────────────────────────────────────────────

fn init_fetch(mut store: ResMut<TemplateStore>) {
    if store.initialized {
        return;
    }
    store.initialized = true;
    fetch(&mut store);
}

#[cfg(not(target_arch = "wasm32"))]
fn fetch(store: &mut TemplateStore) {
    let (tx, rx) = unbounded();
    store.rx = Some(rx);
    store.loading = true;
    store.error = None;
    std::thread::spawn(move || {
        let result = crate::auth::marketplace::list_assets(
            None,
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

/// Ask the shared thumbnail cache for every listed template's picture. The
/// cache allocates only on a URL's first request, so asking each frame is cheap.
fn request_thumbs(store: Res<TemplateStore>, thumbs: Option<ResMut<HubThumbs>>) {
    let Some(mut thumbs) = thumbs else { return };
    for a in &store.assets {
        if let Some(url) = &a.thumbnail_url {
            thumbs.request(url);
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_description_is_cut_at_a_word() {
        let s = "the glowing orbs, grow longer, and avoid the walls and your own tail. Every orb";
        let out = elide(s, 72);
        assert_eq!(out, "the glowing orbs, grow longer, and avoid the walls and your own tail.…");
        assert_eq!(elide("short", 72), "short");
    }

    #[test]
    fn a_wide_picture_is_cropped_at_its_sides_and_a_tall_one_top_and_bottom() {
        let wide = cover_rect(Vec2::new(2000.0, 900.0), 16.0 / 9.0);
        assert!((wide.height() - 900.0).abs() < 0.01);
        assert!((wide.width() - 1600.0).abs() < 0.01);
        assert!((wide.min.x - 200.0).abs() < 0.01);

        let tall = cover_rect(Vec2::new(1600.0, 1200.0), 16.0 / 9.0);
        assert!((tall.width() - 1600.0).abs() < 0.01);
        assert!((tall.height() - 900.0).abs() < 0.01);
        assert!((tall.min.y - 150.0).abs() < 0.01);
    }
}
