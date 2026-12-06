//! The splash dashboard's **Plugins** page: browse the marketplace's plugin
//! listings and install one before a project is ever opened.
//!
//! # Why this page is here and not in the store
//!
//! A plugin does not install into a project. It extracts into the engine's own
//! `plugins/` directory, where `prebuild` compiles it and `NativePluginLoader`
//! loads it — both at process startup (see [`crate::install::engine_plugins_dir`]).
//! So installing one from inside the editor always ends the same way: a notice
//! saying it will be there next time you start. The splash is the one place in
//! the app where "next time you start" is a sentence away rather than a session
//! away, which makes it the right place to fit the engine out, not a convenience
//! copy of the store.
//!
//! It is deliberately not the store in miniature. There are no categories, no
//! pager and no item overlay: one search, three filters over what was fetched
//! (all, installed, has an update), and the single action a listing on this
//! page can have. Anything richer belongs in the
//! Marketplace, which is a click away once a project is open.
//!
//! # Why this lives in this crate rather than in `renzora_splash`
//!
//! The catalogue client, the session and the plugin installer are all here, and
//! `renzora_splash` is a dependency of the *runtime* — a splash that reached for
//! them would put `rfd`, the import pipeline and the audio decoder in the
//! shipped game binary. So the page is registered from this side, through the
//! registry `renzora_splash` exposes for exactly this. See
//! `renzora_splash::launcher::sections`.

use std::collections::HashSet;

use bevy::prelude::*;
use bevy::ui::widget::NodeImageMode;
use crossbeam_channel::{unbounded, Receiver};

use renzora_ember::font::{icon_text, ui_font, EmberFonts};
use renzora_ember::interaction::{BLOCK, PASS_THROUGH};
use renzora_ember::reactive::tracked::{bind_display, bind_with, keyed_list};
use renzora_ember::reactive::{KeyedSnapshot, Rx};
use renzora_ember::theme::rgb;
use renzora_ember::widgets::{text_input, EmberTextInput};
use renzora_ember::UiInteraction;
use renzora_splash::{register_splash_section, SplashSection};

use crate::auth::marketplace::{AssetSummary, MarketplaceListResponse};
use crate::auth::session::AuthSession;
use crate::installed::{self, InstalledPlugin, UpdateState};
use crate::thumbs::HubThumbs;
use crate::util::{hash64, session_clone, signed_in};

/// The category slug the marketplace files plugins under. The server has
/// accepted both spellings historically — `install::is_plugin_category` is the
/// authority on reading one back — but a *query* has to pick one, and this is
/// the one the store's own sidebar sends.
const PLUGIN_CATEGORY: &str = "plugins";

/// The creator whose plugins the page shows **before you search**.
///
/// The default listing is a shelf, not a catalogue: it is what the launcher
/// offers unprompted, and offering an unprompted stranger's code — compiled
/// against the staged SDK and loaded into the editor process at startup — is a
/// different thing from answering a question the user asked. So the browse view
/// is first-party, and a search reaches the whole catalogue: typing a name is
/// asking for it by name.
///
/// Filtered client-side because the list endpoint takes no creator parameter,
/// which makes it a filter over one page of `popular` rather than a query. If
/// the first-party plugins ever fall off page one, this wants a server-side
/// `creator=` filter and not a bigger page.
const FIRST_PARTY: &str = "renzora";

// ── Palette ──────────────────────────────────────────────────────────────────
//
// The dashboard is not themed: it draws before a project (and therefore before a
// theme) is loaded, over the splash's wave backdrop. Its palette is
// `renzora_splash::style`, shared so this page cannot drift from the rest of the
// window.

use renzora_splash::style::{self as splash, border_soft, ICON_MUTED as TEXT_MUTED, ICON_TEXT as TEXT};

const GREEN: (u8, u8, u8) = (110, 231, 183);
const GOLD: (u8, u8, u8) = splash::AMBER;
const RED: (u8, u8, u8) = (255, 120, 140);
/// Ink on a light pill.
const INK: (u8, u8, u8) = (26, 11, 61);

fn card_bg() -> Color {
    splash::surface()
}

// ── State ────────────────────────────────────────────────────────────────────

/// What a listing's one button does right now.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Action {
    Install,
    Update,
    /// Installed, at the version the marketplace publishes.
    UpToDate,
    /// Installed, and the newer version needs an engine this build is behind.
    NeedsNewerEngine,
    /// Paid, and there is no session to buy or download it with.
    SignIn,
    Busy,
}

#[derive(Resource, Default)]
struct PluginStore {
    search: String,
    assets: Vec<AssetSummary>,
    loading: bool,
    error: Option<String>,
    initialized: bool,
    /// Set by the search field; consumed by [`refetch`].
    dirty: bool,
    rx: Option<Receiver<Result<MarketplaceListResponse, String>>>,
    /// Whether the request now in flight carried a search term.
    ///
    /// `search` is not a substitute: it changes on every keystroke, so reading
    /// it when the response lands would decide "browse or search?" from what the
    /// user has typed *since*, and clearing the box mid-request would filter a
    /// set of search results down to the first-party ones. Only one request is
    /// ever outstanding — starting another replaces `rx` and drops the old one —
    /// so a single flag set at fetch time describes whatever arrives.
    pending_is_search: bool,
    /// Marketplace-installed plugins beside the editor, rescanned after every
    /// install so a card's button is right without relaunching.
    installed: Vec<InstalledPlugin>,
    /// Asset ids with an install in flight.
    installing: HashSet<String>,
    jobs: Vec<Job>,
    /// The most recent install's outcome, shown as a banner under the toolbar.
    notice: Option<Result<String, String>>,
    /// Something was installed this session, so the page offers the restart that
    /// actually loads it.
    needs_restart: bool,
    /// A search to type into the field once the page is built: a
    /// `renzora://` link for a plugin lands here (see [`show_from_link`]).
    seed_search: Option<String>,
    /// Which of the fetched listings the grid shows.
    filter: Filter,
}

/// The chips over the grid. Only what this page can know for certain: the
/// catalogue files every plugin under the one category, so there is nothing
/// to sort them into kinds by that would not be a guess.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
enum Filter {
    #[default]
    All,
    Installed,
    Updates,
}

impl Filter {
    const ALL: [Filter; 3] = [Filter::All, Filter::Installed, Filter::Updates];

    fn label(self) -> String {
        renzora_lang_api::t(match self {
            Filter::All => "splash.plugins.filter.all",
            Filter::Installed => "splash.plugins.filter.installed",
            Filter::Updates => "splash.plugins.filter.updates",
        })
    }

    fn shows(self, action: Action) -> bool {
        match self {
            Filter::All => true,
            Filter::Installed => {
                matches!(action, Action::UpToDate | Action::Update | Action::NeedsNewerEngine)
            }
            Filter::Updates => action == Action::Update,
        }
    }
}

struct Job {
    asset_id: String,
    rx: Receiver<Result<String, String>>,
}

impl PluginStore {
    /// What `asset`'s button should say.
    fn action_for(&self, asset: &AssetSummary, signed_in: bool) -> Action {
        if self.installing.contains(&asset.id) {
            return Action::Busy;
        }
        if let Some(existing) = self.installed.iter().find(|p| p.asset_id == asset.id) {
            // The catalogue is fetched with this engine's version, so
            // `asset.version` is already the release this editor would get
            // rather than the newest one published. That is why no floor is
            // passed: there is nothing left here to compare it against, and the
            // comparison would only be able to repeat what the marketplace
            // already did with better information.
            //
            // A listing whose releases all need a newer engine does not reach
            // this page at all, so "needs a newer editor" is not reachable from
            // here; the update check is where that gets said.
            return match installed::update_state(
                &existing.version,
                true,
                &asset.version,
                "",
                &asset.version,
                "",
                renzora_platform_api::version::ENGINE_VERSION,
            ) {
                UpdateState::UpToDate | UpdateState::Unavailable => Action::UpToDate,
                UpdateState::Available { .. } => Action::Update,
                UpdateState::NeedsNewerEngine { .. } => Action::NeedsNewerEngine,
            };
        }
        // A free plugin downloads through the public preview proxy, so it needs
        // no session. A paid one needs the authenticated endpoint, which also
        // enforces ownership — so "signed in" is the most this page can check,
        // and a listing the user has not bought fails with the server's own
        // message rather than a guess made here.
        if asset.price_credits > 0 && !signed_in {
            Action::SignIn
        } else {
            Action::Install
        }
    }
}

// ── Markers ──────────────────────────────────────────────────────────────────

#[derive(Component)]
struct PluginSearch;
#[derive(Component)]
struct PluginInstallBtn(AssetSummary);
#[derive(Component)]
struct PluginSignInBtn;
#[derive(Component)]
struct PluginFilterChip(Filter);
#[derive(Component)]
struct PluginRestartBtn;

// ── Registration ─────────────────────────────────────────────────────────────

pub(crate) fn register(app: &mut App) {
    app.init_resource::<PluginStore>();
    register_splash_section(
        app,
        SplashSection::new("plugins", "puzzle-piece", "Plugins", 40, build),
    );
    app.add_systems(
        Update,
        (
            init_fetch,
            poll_list,
            refetch,
            // Before the sync, which would otherwise copy the still-empty field
            // over the seeded search.
            (seed_search, search_sync).chain(),
            search_enter,
            request_thumbs,
            install_click,
            sign_in_click,
            filter_click,
            restart_click,
            poll_installs,
        )
            // Splash only. An install started here keeps writing on its worker
            // thread whatever the app does next — the files land either way; it
            // is only the notice that is dropped if the user opens a project
            // mid-install, and there is nowhere left to show it by then.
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
                row_gap: Val::Px(20.0),
                // The page host supplies the side margins.
                padding: UiRect::top(Val::Px(splash::PAGE_TOP)),
                ..default()
            },
            PASS_THROUGH,
            Name::new("splash-page-plugins"),
        ))
        .id();

    // The search sits beside the heading: it is how this page reaches past the
    // first-party shelf, so it belongs with the page's name, not in a toolbar.
    let (header, right) = splash::page_header(
        commands,
        fonts,
        &renzora_lang_api::t("splash.caption.plugins"),
        &renzora_lang_api::t("splash.title.plugins"),
    );
    let search = build_search(commands, fonts);
    commands.entity(right).add_child(search);

    let chips = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(8.0),
                margin: UiRect::top(Val::Px(2.0)),
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();
    let chip_list: Vec<Entity> = Filter::ALL.iter().map(|f| filter_chip(commands, fonts, *f)).collect();
    commands.entity(chips).add_children(&chip_list);

    let notice = notice_banner(commands, fonts);
    bind_display(commands, notice, |w| {
        w.get_resource::<PluginStore>().is_some_and(|s| s.notice.is_some())
    });

    let restart = restart_banner(commands, fonts);
    bind_display(commands, restart, |w| {
        w.get_resource::<PluginStore>().is_some_and(|s| s.needs_restart)
    });

    // Four cards across, as equal tracks, so the grid meets both edges of the
    // page whatever its width.
    let list = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                display: Display::Grid,
                grid_template_columns: vec![bevy::ui::RepeatedGridTrack::flex(4, 1.0)],
                align_content: AlignContent::FlexStart,
                row_gap: Val::Px(14.0),
                column_gap: Val::Px(14.0),
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();
    keyed_list(commands, list, listings_snapshot);
    let list = splash::scrolled(commands, list);

    commands
        .entity(page)
        .add_children(&[header, chips, notice, restart, list]);
    page
}

/// One filter chip: white and bold when it is the one applied, glass otherwise.
fn filter_chip(commands: &mut Commands, fonts: &EmberFonts, filter: Filter) -> Entity {
    let chip = commands
        .spawn((
            Node {
                height: Val::Px(34.0),
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                padding: UiRect::horizontal(Val::Px(16.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(17.0)),
                ..default()
            },
            BackgroundColor(splash::btn_dark()),
            BorderColor::all(splash::line()),
            UiInteraction::default(),
            BLOCK,
            PluginFilterChip(filter),
            renzora_ember::cursor_icon::HoverCursor(bevy::window::SystemCursorIcon::Pointer),
        ))
        .id();
    let text = splash::label(commands, fonts, filter.label(), splash::Face::Regular, 13.0, Color::WHITE);
    commands.entity(chip).add_child(text);
    let fonts_for_weight = fonts.clone();
    bind_with(
        commands,
        chip,
        move |w| w.get_resource::<PluginStore>().is_some_and(|s| s.filter == filter),
        move |w, e, on: &bool| {
            if let Some(mut bg) = w.get_mut::<BackgroundColor>(e) {
                bg.0 = if *on { Color::WHITE } else { splash::btn_dark() };
            }
            if let Some(mut b) = w.get_mut::<BorderColor>(e) {
                *b = BorderColor::all(if *on { Color::NONE } else { splash::line() });
            }
            let label = w.get::<Children>(e).and_then(|c| c.first().copied());
            if let Some(label) = label {
                if let Some(mut c) = w.get_mut::<TextColor>(label) {
                    c.0 = if *on { rgb(INK) } else { splash::text_soft() };
                }
                if let Some(mut f) = w.get_mut::<TextFont>(label) {
                    let face = if *on { splash::Face::Bold } else { splash::Face::Regular };
                    *f = splash::font(&fonts_for_weight, face, 13.0);
                }
            }
        },
    );
    chip
}

fn build_search(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let row = commands
        .spawn((
            Node {
                width: Val::Px(300.0),
                height: Val::Px(44.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(4.0),
                padding: UiRect { left: Val::Px(18.0), right: Val::Px(10.0), ..default() },
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(22.0)),
                ..default()
            },
            BackgroundColor(splash::surface()),
            BorderColor::all(border_soft()),
            splash::Frosted,
            BLOCK,
        ))
        .id();
    let mag =icon_text(commands, &fonts.phosphor, "magnifying-glass", TEXT_MUTED, 16.0);
    commands.entity(mag).insert(PASS_THROUGH);
    let input = text_input(commands, &fonts.ui, &renzora_lang_api::t("splash.plugins.search"), "");
    // Bare: the pill is the box, so the input draws none of its own. Its
    // padding stays `PAD_X`, which the caret and click maths measure from.
    commands.entity(input).insert((
        Node {
            flex_grow: 1.0,
            min_width: Val::Px(0.0),
            height: Val::Percent(100.0),
            align_items: AlignItems::Center,
            padding: UiRect::horizontal(Val::Px(renzora_ember::widgets::PAD_X)),
            overflow: Overflow::clip(),
            ..default()
        },
        splash::BareField,
        PluginSearch,
    ));
    commands.entity(row).add_children(&[mag, input]);
    row
}

// ── Banners ──────────────────────────────────────────────────────────────────

fn banner_row(commands: &mut Commands, tint: (u8, u8, u8)) -> Entity {
    commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(10.0),
                padding: UiRect::axes(Val::Px(16.0), Val::Px(10.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(16.0)),
                ..default()
            },
            BackgroundColor(Color::srgba_u8(tint.0, tint.1, tint.2, 26)),
            BorderColor::all(Color::srgba_u8(tint.0, tint.1, tint.2, 90)),
            BLOCK,
        ))
        .id()
}

fn notice_banner(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let row = banner_row(commands, GREEN);
    // One node for both outcomes: the tint and the glyph swap with the result,
    // which is cheaper and less to go wrong than two banners racing on
    // `bind_display`.
    bind_with(
        commands,
        row,
        |w| {
            w.get_resource::<PluginStore>()
                .and_then(|s| s.notice.as_ref().map(|n| n.is_ok()))
                .unwrap_or(true)
        },
        |w, e, ok: &bool| {
            let tint = if *ok { GREEN } else { RED };
            if let Some(mut bg) = w.get_mut::<BackgroundColor>(e) {
                bg.0 = Color::srgba_u8(tint.0, tint.1, tint.2, 26);
            }
            if let Some(mut b) = w.get_mut::<BorderColor>(e) {
                *b = BorderColor::all(Color::srgba_u8(tint.0, tint.1, tint.2, 90));
            }
        },
    );
    let icon = icon_text(commands, &fonts.phosphor, "check-circle", GREEN, 17.0);
    commands.entity(icon).insert(PASS_THROUGH);
    let msg = commands
        .spawn((
            Text::new(String::new()),
            ui_font(&fonts.ui, 11.5),
            TextColor(rgb(TEXT)),
            Node { flex_grow: 1.0, ..default() },
            PASS_THROUGH,
        ))
        .id();
    renzora_ember::reactive::tracked::bind_text(commands, msg, |w| {
        w.get_resource::<PluginStore>()
            .and_then(|s| s.notice.clone())
            .map(|n| match n {
                Ok(m) => m,
                Err(e) => e,
            })
            .unwrap_or_default()
    });
    commands.entity(row).add_children(&[icon, msg]);
    row
}

fn restart_banner(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let row = banner_row(commands, GOLD);
    let icon = icon_text(commands, &fonts.phosphor, "arrow-clockwise", GOLD, 17.0);
    commands.entity(icon).insert(PASS_THROUGH);
    let msg = commands
        .spawn((
            Text::new(
                "A plugin is staged. It is compiled and loaded on the next start.".to_string(),
            ),
            ui_font(&fonts.ui, 11.5),
            TextColor(rgb(TEXT)),
            Node { flex_grow: 1.0, ..default() },
            PASS_THROUGH,
        ))
        .id();
    let btn = pill(commands, fonts, "Restart now", GOLD, INK);
    commands.entity(btn).insert(PluginRestartBtn);
    commands.entity(row).add_children(&[icon, msg, btn]);
    row
}

// ── Listings ─────────────────────────────────────────────────────────────────

fn listings_snapshot(world: &Rx) -> KeyedSnapshot {
    let Some(store) = world.get_resource::<PluginStore>() else {
        return note_snapshot("The marketplace is unavailable in this build.");
    };
    if store.loading && store.assets.is_empty() {
        return note_snapshot("Loading plugins…");
    }
    if let Some(err) = store.error.clone() {
        return note_snapshot(&err);
    }
    if store.assets.is_empty() {
        return note_snapshot(if store.pending_is_search {
            "No plugins match that search."
        } else {
            "No official plugins published yet. Search to browse the whole catalogue."
        });
    }

    let signed = signed_in(world);
    let filter = store.filter;
    let rows: Vec<(AssetSummary, Action)> = store
        .assets
        .iter()
        .map(|a| (a.clone(), store.action_for(a, signed)))
        .filter(|(_, action)| filter.shows(*action))
        .collect();
    if rows.is_empty() {
        return note_snapshot("Nothing here matches that filter.");
    }
    let items: Vec<(u64, u64)> = rows
        .iter()
        .map(|(a, action)| {
            // The action is part of the content hash, not just the key: a card
            // whose button went from Install to Installed has to be rebuilt, and
            // nothing about the listing itself changed to say so.
            (hash64(&a.id), hash64(&(&a.name, &a.version, a.price_credits, *action)))
        })
        .collect();
    KeyedSnapshot {
        items,
        build: Box::new(move |c, f, i| listing_card(c, f, &rows[i].0, rows[i].1)),
    }
}

fn note_snapshot(message: &str) -> KeyedSnapshot {
    let msg = message.to_string();
    let key = hash64(&msg);
    KeyedSnapshot {
        items: vec![(key, key)],
        build: Box::new(move |c, f, _| {
            c.spawn((
                Text::new(msg.clone()),
                splash::font(f, splash::Face::Regular, 13.0),
                TextColor(rgb(TEXT_MUTED)),
                Node {
                    margin: UiRect::top(Val::Px(6.0)),
                    // Across the whole grid, not squeezed into its first column.
                    grid_column: bevy::ui::GridPlacement::span(4),
                    ..default()
                },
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
    action: Action,
) -> Entity {
    let card = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                // A grid item's automatic minimum is its content's, so a long
                // name would otherwise widen its whole column.
                min_width: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(14.0),
                padding: UiRect::all(Val::Px(18.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(20.0)),
                ..default()
            },
            BackgroundColor(card_bg()),
            BorderColor::all(border_soft()),
            splash::Frosted,
            UiInteraction::default(),
            BLOCK,
            Name::new("splash-plugin-card"),
        ))
        .id();
    // The edge lights under the pointer, so the card under the cursor is the
    // one the eye is on.
    renzora_ember::reactive::tracked::bind_with(
        commands,
        card,
        move |w| splash::is_hovered(w, card),
        |w, e, hovered: &bool| {
            if let Some(mut b) = w.get_mut::<BorderColor>(e) {
                *b = BorderColor::all(if *hovered { splash::line() } else { border_soft() });
            }
        },
    );

    // Icon, then the name over who made it.
    let head = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(14.0),
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();
    let thumb = build_thumb(commands, fonts, asset);
    let titles = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(3.0),
                flex_grow: 1.0,
                min_width: Val::Px(0.0),
                overflow: Overflow::clip(),
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();
    let name = splash::label(commands, fonts, elide(&asset.name, 24), splash::Face::SemiBold, 15.0, Color::WHITE);
    commands.entity(name).insert(TextLayout::no_wrap());
    let by = if asset.creator_name.is_empty() {
        format!("v{}", asset.version)
    } else {
        format!("{}  ·  v{}", elide(&asset.creator_name, 18), asset.version)
    };
    let by = splash::label(commands, fonts, by, splash::Face::Regular, 12.0, splash::text_muted());
    commands.entity(by).insert(TextLayout::no_wrap());
    commands.entity(titles).add_children(&[name, by]);
    commands.entity(head).add_children(&[thumb, titles]);

    // Three lines at a fixed line height, clipped on a line boundary: with the
    // font's own line height the clip fell partway through the third line and
    // showed the tops of its letters. Growing, so every card in a row puts its
    // footer on the same line.
    let desc_box = commands
        .spawn((
            Node {
                height: Val::Px(DESC_LINE * 3.0),
                flex_grow: 1.0,
                flex_shrink: 0.0,
                overflow: Overflow::clip(),
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();
    let desc = splash::label(
        commands,
        fonts,
        elide(first_line(&asset.description), 110),
        splash::Face::Regular,
        13.0,
        splash::text_soft(),
    );
    commands.entity(desc).insert(bevy::text::LineHeight::Px(DESC_LINE));
    commands.entity(desc_box).add_child(desc);

    // The footer: the price and downloads on the left, the one action on the
    // right. Paid listings say so here: the price is part of what the listing
    // is, and the button is about what happens when you press it.
    let footer = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(10.0),
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();
    let price = if asset.price_credits > 0 {
        splash::chip(
            commands,
            fonts,
            &crate::auth::billing::usd(asset.price_credits),
            rgb(GOLD),
            splash::ca(255, 184, 107, 34),
        )
    } else {
        splash::chip(commands, fonts, &renzora_lang_api::t("splash.free"), rgb(GREEN), splash::ca(110, 231, 183, 30))
    };
    let downloads = splash::label(
        commands,
        fonts,
        renzora_lang_api::t("splash.plugins.downloads").replace("{n}", &asset.downloads.to_string()),
        splash::Face::Regular,
        11.0,
        splash::text_faint(),
    );
    commands.entity(downloads).insert((TextLayout::no_wrap(), Node { flex_grow: 1.0, min_width: Val::Px(0.0), overflow: Overflow::clip(), ..default() }));
    let button = action_button(commands, fonts, asset, action);
    commands.entity(footer).add_children(&[price, downloads, button]);

    commands.entity(card).add_children(&[head, desc_box, footer]);
    card
}

/// The line height of a card's description, which its clip is a multiple of.
const DESC_LINE: f32 = 19.0;

/// The card's one action, compact, at the right of its footer. The ribbon
/// gradient to install or update, an outline to sign in, and for an installed
/// listing a green tick with no box at all: there is nothing to press, so it
/// should not look like a button. It used to be a full-width white bar on every
/// card, which made a page of plugins a page of white bars.
fn action_button(
    commands: &mut Commands,
    fonts: &EmberFonts,
    asset: &AssetSummary,
    action: Action,
) -> Entity {
    let label = match action {
        Action::Install => "Install",
        Action::Update => "Update",
        Action::UpToDate => "Installed",
        Action::NeedsNewerEngine => "Needs newer engine",
        Action::SignIn => "Sign in",
        Action::Busy => "Installing…",
    };
    let icon = match action {
        Action::Install => Some("download-simple"),
        Action::Update => Some("arrow-circle-up"),
        Action::UpToDate => Some("check-circle"),
        Action::SignIn => Some("user-circle"),
        _ => None,
    };
    let pressable = matches!(action, Action::Install | Action::Update | Action::SignIn);
    let boxed = pressable;
    let btn = commands
        .spawn((
            Node {
                height: Val::Px(34.0),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                column_gap: Val::Px(6.0),
                padding: UiRect::horizontal(Val::Px(if boxed { 16.0 } else { 2.0 })),
                border: UiRect::all(Val::Px(if action == Action::SignIn { 1.0 } else { 0.0 })),
                border_radius: BorderRadius::all(Val::Px(17.0)),
                ..default()
            },
            BackgroundColor(Color::NONE),
            BorderColor::all(splash::line()),
            UiInteraction::default(),
            BLOCK,
        ))
        .id();
    let fg = match action {
        Action::Install | Action::Update => {
            let stops = |lift: f32| {
                let lighten = |c: Color| c.mix(&Color::WHITE, lift);
                bevy::ui::BackgroundGradient(vec![bevy::ui::Gradient::Linear(bevy::ui::LinearGradient::new(
                    std::f32::consts::FRAC_PI_2,
                    vec![
                        bevy::ui::ColorStop::auto(lighten(rgb(splash::CYAN))),
                        bevy::ui::ColorStop::auto(lighten(rgb(splash::VIOLET))),
                    ],
                ))])
            };
            commands.entity(btn).insert(stops(0.0));
            renzora_ember::reactive::tracked::bind_with(
                commands,
                btn,
                move |w| splash::is_hovered(w, btn),
                move |w, e, hov: &bool| {
                    if let Some(mut g) = w.get_mut::<bevy::ui::BackgroundGradient>(e) {
                        *g = stops(if *hov { 0.18 } else { 0.0 });
                    }
                },
            );
            rgb(INK)
        }
        Action::SignIn => {
            commands.entity(btn).insert(BackgroundColor(splash::btn_dark()));
            Color::WHITE
        }
        Action::UpToDate => rgb(GREEN),
        _ => splash::text_muted(),
    };
    if pressable {
        commands
            .entity(btn)
            .insert(renzora_ember::cursor_icon::HoverCursor(bevy::window::SystemCursorIcon::Pointer));
    }
    let face = if pressable { splash::Face::Bold } else { splash::Face::Regular };
    if let Some(icon) = icon {
        let ic = icon_text(commands, &fonts.phosphor, icon, (255, 255, 255), 14.0);
        commands.entity(ic).insert((TextColor(fg), PASS_THROUGH));
        commands.entity(btn).add_child(ic);
    }
    let text = splash::label(commands, fonts, label, face, 12.0, fg);
    commands.entity(text).insert((TextLayout::no_wrap(), PASS_THROUGH));
    commands.entity(btn).add_child(text);
    match action {
        Action::Install | Action::Update => {
            commands.entity(btn).insert(PluginInstallBtn(asset.clone()));
        }
        Action::SignIn => {
            commands.entity(btn).insert(PluginSignInBtn);
        }
        // Installed, unavailable or busy: nothing to press. No marker, so the
        // press falls on the floor rather than starting a second install.
        Action::UpToDate | Action::NeedsNewerEngine | Action::Busy => {}
    }
    btn
}

fn build_thumb(commands: &mut Commands, fonts: &EmberFonts, asset: &AssetSummary) -> Entity {
    // A listing without a picture still gets a tile of its own: two ribbon
    // colours picked from its name, the same way the Projects page colours a
    // project, so neighbouring cards do not all look alike.
    let (a, b) = splash::name_colors(&asset.name);
    let frame = commands
        .spawn((
            Node {
                width: Val::Px(52.0),
                height: Val::Px(52.0),
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                overflow: Overflow::clip(),
                border_radius: BorderRadius::all(Val::Px(15.0)),
                ..default()
            },
            splash::diagonal(&[a, b]),
            PASS_THROUGH,
        ))
        .id();

    match asset.thumbnail_url.clone() {
        Some(url) => {
            let img = commands
                .spawn((
                    ImageNode { image_mode: NodeImageMode::Stretch, ..default() },
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Percent(100.0),
                        display: Display::None,
                        border_radius: BorderRadius::all(Val::Px(15.0)),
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
                    if let Some(mut node) = w.get_mut::<ImageNode>(e) {
                        node.image = h;
                    }
                    if let Some(mut n) = w.get_mut::<Node>(e) {
                        n.display = Display::Flex;
                    }
                },
            );
            commands.entity(frame).add_child(img);
        }
        None => {
            let glyph = icon_text(commands, &fonts.phosphor, "puzzle-piece", (255, 255, 255), 24.0);
            commands.entity(glyph).insert(PASS_THROUGH);
            commands.entity(frame).add_child(glyph);
        }
    }
    frame
}

/// [`crate::util::pill_button`] with the two things every clickable node on the
/// splash needs and the store's panels do not: an explicit `BLOCK`
/// (see the launcher's module doc: a `PASS_THROUGH` node hands the press to every
/// ancestor under the cursor as well) and a pointer cursor.
fn pill(
    commands: &mut Commands,
    fonts: &EmberFonts,
    label: &str,
    bg: (u8, u8, u8),
    fg: (u8, u8, u8),
) -> Entity {
    let btn = crate::util::pill_button(commands, fonts, label, bg, fg);
    commands.entity(btn).insert((
        // Rounder and roomier than the store's, to match the splash's pills.
        Node {
            padding: UiRect::axes(Val::Px(16.0), Val::Px(8.0)),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            border_radius: BorderRadius::all(Val::Px(16.0)),
            flex_shrink: 0.0,
            ..default()
        },
        BLOCK,
        renzora_ember::cursor_icon::HoverCursor(bevy::window::SystemCursorIcon::Pointer),
    ));
    btn
}


/// The first line of a description — catalogue descriptions are markdown, and a
/// card has room for the summary a seller opens with, not the document.
fn first_line(s: &str) -> &str {
    s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("")
}

/// Counts `char`s rather than bytes: a listing's name and description are
/// user-entered and routinely carry accents, CJK or emoji, and slicing a
/// `String` by byte index in the middle of one of those panics.
fn elide(s: &str, max: usize) -> String {
    if s.chars().count() > max {
        let head: String = s.chars().take(max.saturating_sub(1)).collect();
        format!("{head}…")
    } else {
        s.to_string()
    }
}

// ── Fetching ─────────────────────────────────────────────────────────────────

fn init_fetch(mut store: ResMut<PluginStore>) {
    if store.initialized {
        return;
    }
    store.initialized = true;
    store.installed = scan_installed();
    fetch(&mut store);
}

fn refetch(mut store: ResMut<PluginStore>) {
    if store.dirty {
        store.dirty = false;
        fetch(&mut store);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn fetch(store: &mut PluginStore) {
    let query = (!store.search.trim().is_empty()).then(|| store.search.trim().to_string());
    let (tx, rx) = unbounded();
    store.pending_is_search = query.is_some();
    store.rx = Some(rx);
    store.loading = true;
    store.error = None;
    std::thread::spawn(move || {
        let result = crate::auth::marketplace::list_assets(
            query.as_deref(),
            Some(PLUGIN_CATEGORY),
            Some("popular"),
            1,
            None,
            None,
        );
        let _ = tx.send(result);
    });
}

#[cfg(target_arch = "wasm32")]
fn fetch(_store: &mut PluginStore) {}

fn poll_list(mut store: ResMut<PluginStore>) {
    let mut got = Vec::new();
    if let Some(rx) = store.rx.as_ref() {
        while let Ok(r) = rx.try_recv() {
            got.push(r);
        }
    }
    for r in got {
        store.loading = false;
        match r {
            Ok(resp) => {
                // The browse shelf is first-party; a search reaches the whole
                // catalogue. See `FIRST_PARTY`.
                //
                // Filtered on the way in rather than at draw time, so nothing
                // else — the thumbnail requests especially — ever sees a listing
                // this page will not show.
                store.assets = if store.pending_is_search {
                    resp.assets
                } else {
                    resp.assets
                        .into_iter()
                        .filter(|a| a.creator_name.eq_ignore_ascii_case(FIRST_PARTY))
                        .collect()
                };
                store.error = None;
            }
            Err(e) => store.error = Some(e),
        }
    }
}

fn request_thumbs(store: Res<PluginStore>, mut thumbs: ResMut<HubThumbs>) {
    for a in &store.assets {
        if let Some(url) = &a.thumbnail_url {
            thumbs.request(url);
        }
    }
}

/// Show a plugin a `renzora://` link asked for: switch to this page and search
/// for it by name. This page has no item overlay to open (see the module doc),
/// so the listing's own card, with its Install button, is the destination.
///
/// `Err` is a link whose listing could not be fetched, shown in the page's
/// notice banner.
pub(crate) fn show_from_link(world: &mut World, result: Result<String, String>) {
    if let Some(mut active) = world.get_resource_mut::<renzora_splash::ActiveSection>() {
        active.0 = "plugins".to_string();
    }
    let Some(mut store) = world.get_resource_mut::<PluginStore>() else {
        return;
    };
    match result {
        Ok(name) => {
            store.search = name.clone();
            store.seed_search = Some(name);
            // `init_fetch` searches for it if the page has not been opened
            // yet; `refetch` does when it has.
            store.dirty = store.initialized;
        }
        Err(e) => store.notice = Some(Err(e)),
    }
}

fn seed_search(
    mut inputs: Query<&mut EmberTextInput, With<PluginSearch>>,
    mut store: ResMut<PluginStore>,
) {
    if store.seed_search.is_none() {
        return;
    }
    // The field exists only once the page has been built, which may be a
    // frame after the switch to it.
    let Some(mut input) = inputs.iter_mut().next() else {
        return;
    };
    let Some(text) = store.seed_search.take() else {
        return;
    };
    input.caret_index = text.chars().count();
    input.value = text;
}

fn search_sync(
    inputs: Query<&EmberTextInput, With<PluginSearch>>,
    mut store: ResMut<PluginStore>,
) {
    for inp in &inputs {
        if store.search != inp.value {
            store.search = inp.value.clone();
        }
    }
}

/// Enter in the search field runs the search. `text_input` deliberately leaves
/// Enter to whoever owns the field, and this is that owner.
fn search_enter(
    keys: Res<ButtonInput<KeyCode>>,
    inputs: Query<&EmberTextInput, With<PluginSearch>>,
    mut store: ResMut<PluginStore>,
) {
    if !keys.just_pressed(KeyCode::Enter) && !keys.just_pressed(KeyCode::NumpadEnter) {
        return;
    }
    if !inputs.iter().any(|i| i.focused) {
        return;
    }
    store.dirty = true;
}

fn filter_click(
    q: Query<(&UiInteraction, &PluginFilterChip), Changed<UiInteraction>>,
    mut store: ResMut<PluginStore>,
) {
    for (interaction, chip) in &q {
        if *interaction == UiInteraction::Pressed && store.filter != chip.0 {
            store.filter = chip.0;
        }
    }
}

fn sign_in_click(
    q: Query<&UiInteraction, (With<PluginSignInBtn>, Changed<UiInteraction>)>,
    mut commands: Commands,
) {
    if q.iter().any(|i| *i == UiInteraction::Pressed) {
        // The same modal the editor's title bar opens; its systems are ungated,
        // so it renders over the dashboard and the session it establishes is the
        // one the editor will already be holding.
        commands.insert_resource(renzora_platform_api::AuthToggleWindowRequest);
    }
}

fn restart_click(q: Query<&UiInteraction, (With<PluginRestartBtn>, Changed<UiInteraction>)>) {
    if q.iter().any(|i| *i == UiInteraction::Pressed) {
        renzora_shell_api::restart_process();
    }
}

// ── Installing ───────────────────────────────────────────────────────────────

fn install_click(
    q: Query<(&UiInteraction, &PluginInstallBtn), Changed<UiInteraction>>,
    session: Res<AuthSession>,
    mut store: ResMut<PluginStore>,
    companion: Option<Res<renzora_platform_api::CompanionJobs>>,
) {
    for (interaction, btn) in &q {
        if *interaction != UiInteraction::Pressed {
            continue;
        }
        let asset = btn.0.clone();
        if store.installing.contains(&asset.id) {
            continue;
        }
        let session = session.is_signed_in().then(|| session_clone(&session));
        store.installing.insert(asset.id.clone());
        store.notice = None;
        let (tx, rx) = unbounded();
        store.jobs.push(Job { asset_id: asset.id.clone(), rx });
        spawn_install(session, asset, tx, companion.as_ref().map(|c| c.remote()));
    }
}

/// In the companion when one is connected: the store's install job, which
/// installs a plugin exactly as this does (a plugin always goes to the
/// engine's `plugins/`, so the job's destination is not used). Here otherwise.
#[cfg(not(target_arch = "wasm32"))]
fn spawn_install(
    session: Option<AuthSession>,
    asset: AssetSummary,
    tx: crossbeam_channel::Sender<Result<String, String>>,
    remote: Option<renzora_platform_api::CompanionRemote>,
) {
    std::thread::Builder::new()
        .name("renzora-splash-plugin-install".to_string())
        .spawn(move || {
            if let Some(remote) = remote {
                let token = session.as_ref().filter(|s| s.is_signed_in()).and_then(|s| s.access_token.clone());
                let shared = crate::install_overlay::InstallShared::default();
                if let Some(result) = crate::install_remote::run(&remote, token, &asset, std::path::Path::new(""), &shared) {
                    let _ = tx.send(result);
                    return;
                }
            }
            let _ = tx.send(run_install(session.as_ref(), &asset));
        })
        .ok();
}

#[cfg(target_arch = "wasm32")]
fn spawn_install(
    _session: Option<AuthSession>,
    _asset: AssetSummary,
    tx: crossbeam_channel::Sender<Result<String, String>>,
    _remote: Option<renzora_platform_api::CompanionRemote>,
) {
    let _ = tx.send(Err("Installing isn't supported in the browser yet".into()));
}

/// Fetch the plugin's source archive and extract it into the engine's `plugins/`
/// directory.
///
/// The same two-door download as the store's installer: the authenticated
/// endpoint when there is a session (which is also what enforces ownership), and
/// the public preview proxy for a free listing when there is not. The write half
/// is [`crate::install::install_plugin_source`] — the one implementation, so a
/// plugin installed from the splash lands exactly where one installed from the
/// store does, with the same sidecar and the same clash handling.
#[cfg(not(target_arch = "wasm32"))]
fn run_install(session: Option<&AuthSession>, asset: &AssetSummary) -> Result<String, String> {
    use crate::auth::marketplace as mk;
    use crate::install;

    let mut ignore = |_: u64| {};
    let bytes = if let Some(s) = session.filter(|s| s.is_signed_in()) {
        let dl = mk::download_asset(s, &asset.id)?;
        // A plugin is one source archive. Unlike a model it never arrives as
        // several files, so there is no zip-of-everything case to handle here.
        mk::download_file_progress(&dl.download_url, &mut ignore)?
    } else if asset.price_credits == 0 {
        // The counted endpoint: a signed-out install of a free plugin is the most
        // common install there is, and it used to be recorded nowhere.
        mk::download_install_file(&asset.id, &mut ignore)?
    } else {
        return Err("Sign in to install this plugin".into());
    };

    let done = install::install_plugin_source(&asset.id, &bytes)?;
    // The sidecar ties the installed source back to its listing, and it is also
    // what marks this directory as marketplace-owned: `xtask`'s `prune_orphans`
    // deletes any staged plugin directory without one, since that is how it
    // recognises a leftover copy of a repo plugin. Failing the install is better
    // than leaving a plugin the next `cargo renzora` would silently delete.
    let meta = install::PluginSidecar {
        asset_id: asset.id.clone(),
        name: asset.name.clone(),
        slug: asset.slug.clone(),
        version: asset.version.clone(),
        category: asset.category.clone(),
        crate_name: done.dir_name.clone(),
        ..Default::default()
    };
    if let Err(e) = install::write_plugin_sidecar(&done.path, &meta) {
        let _ = std::fs::remove_dir_all(&done.path);
        return Err(format!("Could not finish installing '{}': {e}", done.dir_name));
    }
    // Ready now, so opening a project afterwards does not stop in the setup
    // window to compile it: the prebuilt for this engine build where there is
    // one, a build from source otherwise.
    let token = session.filter(|s| s.is_signed_in()).and_then(|s| s.access_token.as_deref());
    install::finish_plugin_install(token, &asset.id, &done.path, false, &mut ignore)
        .map_err(|e| format!("Installed \"{}\", but {e}", asset.name))?;

    let verb = if done.updated { "Updated" } else { "Installed" };
    // A rename is not a footnote: the plugin builds and loads under the new
    // name, so anything the user does with it later uses that name.
    let renamed = match &done.renamed_from {
        Some(wanted) => format!(
            " Another plugin already uses '{wanted}', so this one installed as '{}'.",
            done.dir_name
        ),
        None => String::new(),
    };
    Ok(format!(
        "{verb} \"{}\" as plugin '{}'.{renamed}",
        asset.name, done.dir_name
    ))
}

fn poll_installs(mut store: ResMut<PluginStore>) {
    let mut finished: Vec<(String, Result<String, String>)> = Vec::new();
    store.jobs.retain(|job| match job.rx.try_recv() {
        Ok(outcome) => {
            finished.push((job.asset_id.clone(), outcome));
            false
        }
        Err(_) => true,
    });
    if finished.is_empty() {
        return;
    }
    for (asset_id, outcome) in finished {
        store.installing.remove(&asset_id);
        if let Ok(msg) = &outcome {
            renzora_log_api::console_info("Marketplace", msg.clone());
            store.needs_restart = true;
            // Rescan rather than patch the list: `install_plugin_source` decides
            // the directory name (and may rename around a clash), so what is on
            // disk is the only thing that knows what actually happened.
            store.installed = scan_installed();
        } else if let Err(e) = &outcome {
            renzora_log_api::console_error("Marketplace", e.clone());
        }
        store.notice = Some(outcome);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn scan_installed() -> Vec<InstalledPlugin> {
    installed::scan()
}

#[cfg(target_arch = "wasm32")]
fn scan_installed() -> Vec<InstalledPlugin> {
    Vec::new()
}
