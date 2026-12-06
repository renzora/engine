//! The top bar's account pill and language button, and the strip along the
//! bottom of the window.
//!
//! # Signing in without depending on the account
//!
//! The session, the sign-in form and the API client all live in
//! `renzora_marketplace`, which this crate must not depend on (see
//! [`super::sections`] for why). It does not need to: the contract crate carries
//! the whole boundary already — [`renzora_platform_api::AuthBridge`] to read who is
//! signed in *and* their profile picture, already downloaded, and the two
//! request markers to ask for the modal or a sign-out.
//! The modal that answers is the *same* one the editor's title bar opens, and its
//! systems are ungated, so it renders over the dashboard as readily as over the
//! editor and a sign-in here is a sign-in there.
//!
//! The account pill hides itself when `AuthBridge` is absent. That is not
//! defensive coding — it is the honest reading of a build with no account plugin
//! in it, where a Sign In button would be a control that cannot do anything.

use bevy::prelude::*;
use bevy::window::SystemCursorIcon;

use renzora_ember::cursor_icon::HoverCursor;
use renzora_ember::font::{icon_text, EmberFonts};
use renzora_ember::interaction::{BLOCK, PASS_THROUGH};
use renzora_ember::reactive::tracked::{bind_bg, bind_display, bind_text, bind_text_color, bind_with};
use renzora_ember::reactive::Rx;
use renzora_ember::widgets::HoverTooltip;
use renzora_ember::UiInteraction;

use super::chrome::{SplashUrl, DISCORD_URL, GITHUB_URL, WEBSITE_URL, YOUTUBE_URL};
use super::style::*;
use crate::github::{format_count, GithubStats};

const DOCS_URL: &str = "https://renzora.com/docs";

#[derive(Component)]
struct SignInBtn;
#[derive(Component)]
struct SignOutBtn;

pub(crate) fn systems(app: &mut App) {
    // Every button here sits under `SplashRoot`; the editor's own
    // sign-in lives in another crate with its own systems, so nothing here has
    // work once the dashboard is gone.
    app.add_systems(
        Update,
        (sign_in_click, sign_out_click)
            .run_if(any_with_component::<super::SplashRoot>),
    );
}

// ── Account pill ─────────────────────────────────────────────────────────────

/// The account pill: a Sign In button, or the signed-in username beside the
/// avatar.
///
/// Both faces are built and one is hidden, rather than rebuilding the row when
/// the session changes: it is two small nodes, and a `bind_display` pair has no
/// teardown to get wrong halfway through a sign-in.
pub(crate) fn build_account_row(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let block = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                ..default()
            },
            PASS_THROUGH,
            Name::new("splash-account"),
        ))
        .id();
    // No account plugin in this build → no account controls. See the module doc.
    bind_display(commands, block, |w| w.get_resource::<renzora_platform_api::AuthBridge>().is_some());

    let signed_out = sign_in_button(commands, fonts);
    bind_display(commands, signed_out, |w| !signed_in(w));

    let signed_in_row = signed_in_block(commands, fonts);
    bind_display(commands, signed_in_row, signed_in);

    commands.entity(block).add_children(&[signed_out, signed_in_row]);
    block
}

fn signed_in(w: &Rx) -> bool {
    w.get_resource::<renzora_platform_api::AuthBridge>()
        .is_some_and(|b| b.signed_in_username.is_some())
}

fn username(w: &Rx) -> String {
    w.get_resource::<renzora_platform_api::AuthBridge>()
        .and_then(|b| b.signed_in_username.clone())
        .unwrap_or_default()
}

/// The account's profile picture, once the plugin that owns the session has
/// downloaded it. `None` for a signed-out user, an account with no picture, and
/// the moments before it arrives.
fn avatar(w: &Rx) -> Option<Handle<Image>> {
    w.get_resource::<renzora_platform_api::AuthBridge>()
        .and_then(|b| b.avatar.clone())
}

/// The pill both faces share: 36px of glass with a hairline border.
fn pill_shell(commands: &mut Commands, padding: UiRect) -> Entity {
    commands
        .spawn((
            Node {
                height: Val::Px(36.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(10.0),
                padding,
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(18.0)),
                ..default()
            },
            BackgroundColor(glass()),
            BorderColor::all(border_soft()),
            BLOCK,
        ))
        .id()
}

fn sign_in_button(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let btn = pill_shell(commands, UiRect::horizontal(Val::Px(16.0)));
    commands.entity(btn).insert((
        UiInteraction::default(),
        SignInBtn,
        HoverCursor(SystemCursorIcon::Pointer),
        Name::new("splash-sign-in"),
    ));
    bind_bg(commands, btn, move |w| if is_hovered(w, btn) { panel_hover() } else { glass() });
    let t = label(commands, fonts, renzora_lang_api::t("splash.sign_in"), Face::SemiBold, 13.0, text());
    commands.entity(btn).add_child(t);
    btn
}

fn signed_in_block(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let row = pill_shell(commands, UiRect::new(Val::Px(14.0), Val::Px(5.0), Val::Px(0.0), Val::Px(0.0)));
    commands.entity(row).insert(UiInteraction::default());

    let name = label(commands, fonts, String::new(), Face::Regular, 13.0, text());
    bind_text(commands, name, |w| elide(&username(w), 16));

    // Sign out, shown while the pill is under the pointer. Kept out of sight the
    // rest of the time: it is the least-used thing in the bar, and a door icon
    // beside your own name reads as a warning.
    let out = commands
        .spawn((
            Node {
                width: Val::Px(24.0),
                height: Val::Px(24.0),
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                border_radius: BorderRadius::all(Val::Px(12.0)),
                display: Display::None,
                ..default()
            },
            BackgroundColor(Color::NONE),
            UiInteraction::default(),
            BLOCK,
            SignOutBtn,
            HoverTooltip::new(renzora_lang_api::t("splash.sign_out")),
            HoverCursor(SystemCursorIcon::Pointer),
        ))
        .id();
    bind_display(commands, out, move |w| is_hovered(w, row) || is_hovered(w, out));
    bind_bg(commands, out, move |w| {
        if is_hovered(w, out) { ca(255, 120, 140, 60) } else { Color::NONE }
    });
    let out_icon = icon_text(commands, &fonts.phosphor, "sign-out", ICON_MUTED, 13.0);
    commands.entity(out_icon).insert(PASS_THROUGH);
    bind_text_color(commands, out_icon, move |w| {
        if is_hovered(w, out) { error_color() } else { text_muted() }
    });
    commands.entity(out).add_child(out_icon);

    // The account's picture, over a monogram of the username's first letter.
    // Both are built and the picture hides itself, because the row is built once
    // and follows the session reactively, and because the monogram is the right
    // answer for an account with no picture set, which is a lasting state and
    // not a loading one.
    //
    // This crate still reaches for nothing: the avatar cache and the API client
    // live with the account plugin, and what arrives here is a handle already
    // loaded, on the same [`renzora_platform_api::AuthBridge`] the username comes from.
    const BADGE: f32 = 26.0;
    let badge = commands
        .spawn((
            Node {
                width: Val::Px(BADGE),
                height: Val::Px(BADGE),
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                overflow: Overflow::clip(),
                border_radius: BorderRadius::all(Val::Px(BADGE / 2.0)),
                ..default()
            },
            diagonal(&[rgb(PINK), rgb(AMBER)]),
            PASS_THROUGH,
        ))
        .id();
    let initial = label(commands, fonts, String::new(), Face::Bold, 12.0, c(18, 8, 48));
    bind_text(commands, initial, |w| {
        username(w).chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default()
    });
    let photo = commands
        .spawn((
            ImageNode::default(),
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                display: Display::None,
                border_radius: BorderRadius::all(Val::Px(BADGE / 2.0)),
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();
    bind_with(commands, photo, avatar, |w, e, handle: &Option<Handle<Image>>| {
        if let Some(mut node) = w.get_mut::<Node>(e) {
            let want = if handle.is_some() { Display::Flex } else { Display::None };
            if node.display != want {
                node.display = want;
            }
        }
        if let Some(h) = handle {
            if let Some(mut img) = w.get_mut::<ImageNode>(e) {
                if img.image != *h {
                    img.image = h.clone();
                }
            }
        }
    });
    commands.entity(badge).add_children(&[initial, photo]);

    commands.entity(row).add_children(&[name, out, badge]);
    row
}

fn sign_in_click(
    q: Query<&UiInteraction, (With<SignInBtn>, Changed<UiInteraction>)>,
    mut commands: Commands,
) {
    if q.iter().any(|i| *i == UiInteraction::Pressed) {
        commands.insert_resource(renzora_platform_api::AuthToggleWindowRequest);
    }
}

fn sign_out_click(
    q: Query<&UiInteraction, (With<SignOutBtn>, Changed<UiInteraction>)>,
    mut commands: Commands,
) {
    if q.iter().any(|i| *i == UiInteraction::Pressed) {
        commands.insert_resource(renzora_platform_api::AuthSignOutRequest);
    }
}

// ── Language button ──────────────────────────────────────────────────────────

/// A globe that opens the launcher's language picker ([`super::language`]).
/// Picking one there applies and saves it, so the choice is already in effect
/// when the editor opens.
///
/// The globe and the language's name, in a pill that lights under the pointer.
pub(crate) fn build_language_picker(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let langs = renzora_lang_api::available();
    let active = renzora_lang_api::active_code();
    let active_name = langs
        .iter()
        .find(|m| m.code == active)
        .map(|m| if m.name.is_empty() { m.code.clone() } else { m.name.clone() })
        .unwrap_or_else(|| renzora_lang_api::t("splash.language"));

    let trigger = commands
        .spawn((
            Node {
                height: Val::Px(32.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(7.0),
                padding: UiRect::horizontal(Val::Px(12.0)),
                border_radius: BorderRadius::all(Val::Px(16.0)),
                ..default()
            },
            BackgroundColor(Color::NONE),
            UiInteraction::default(),
            BLOCK,
            super::language::LanguageTrigger,
            HoverCursor(SystemCursorIcon::Pointer),
            Name::new("splash-language-picker"),
        ))
        .id();
    bind_bg(commands, trigger, move |w| {
        if is_hovered(w, trigger) { panel_hover() } else { Color::NONE }
    });
    let icon = icon_text(commands, &fonts.phosphor, "globe", ICON_MUTED, 16.0);
    commands.entity(icon).insert(PASS_THROUGH);
    let name = label(commands, fonts, active_name, Face::Regular, 13.0, text_muted());
    commands.entity(name).insert((bevy::text::TextLayout::no_wrap(), PASS_THROUGH));
    bind_text_color(commands, name, move |w| if is_hovered(w, trigger) { text() } else { text_muted() });
    commands.entity(trigger).add_children(&[icon, name]);
    trigger
}

// ── Bottom strip ─────────────────────────────────────────────────────────────

/// Strip type: one size for the whole line, so the frame rate and the links
/// read as one row however far apart they sit.
const STRIP_TEXT: f32 = 12.0;

/// The strip along the bottom: the frame rate on the left, the project's
/// public links on the right. A new build is announced by the dot on the
/// Updates link in the top bar.
pub(crate) fn build_status_bar(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let bar = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(STATUSBAR_H),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(20.0),
                padding: UiRect::horizontal(Val::Px(BAR_PAD)),
                ..default()
            },
            BackgroundColor(ca(8, 4, 24, 89)),
            BLOCK,
            Name::new("splash-status-bar"),
        ))
        .id();

    // Frame rate and nothing else on this side. The ABI hash that used to be
    // here is in `releases.json`, where the one person who asks for it looks.
    let fps = build_fps(commands, fonts);
    let spacer = commands.spawn((Node { flex_grow: 1.0, ..default() }, PASS_THROUGH)).id();

    let mut kids = vec![fps, spacer];
    for (key, url) in [
        (Some("splash.website"), WEBSITE_URL),
        (Some("splash.docs"), DOCS_URL),
        (None, YOUTUBE_URL),
        (None, DISCORD_URL),
    ] {
        let text = match (key, url) {
            (Some(k), _) => renzora_lang_api::t(k),
            (None, YOUTUBE_URL) => "YouTube".to_string(),
            (None, _) => "Discord".to_string(),
        };
        let link = link_in(commands, fonts, None, &text, STRIP_TEXT, text_muted(), white());
        commands.entity(link).insert(SplashUrl(url.to_string()));
        kids.push(link);
    }
    kids.push(build_star(commands, fonts));

    commands.entity(bar).add_children(&kids);
    bar
}

/// The frame rate: a quick render-health baseline. The splash is GPU-light, so
/// this answers "is the window itself smooth?", to compare against the editor's
/// much heavier frame. Green while smooth, amber, then red.
fn build_fps(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let fps = label(commands, fonts, String::new(), Face::Mono, STRIP_TEXT, rgb((125, 240, 168)));
    commands.entity(fps).insert(Name::new("splash-fps"));
    bind_text(commands, fps, |w| {
        let fps = w.get_resource::<super::SplashFps>().map(|f| f.0).unwrap_or(0.0);
        format!("{fps:.0} fps")
    });
    bind_text_color(commands, fps, |w| {
        let fps = w.get_resource::<super::SplashFps>().map(|f| f.0).unwrap_or(0.0);
        if fps >= 58.0 {
            rgb((125, 240, 168))
        } else if fps >= 30.0 {
            rgb((255, 210, 122))
        } else {
            error_color()
        }
    });
    fps
}

/// "☆ Star on GitHub (420)", in amber, the count in the mono face. Just the
/// words until the count has arrived, never empty brackets.
fn build_star(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let gold = rgb((255, 210, 122));
    let link = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(6.0),
                flex_shrink: 0.0,
                ..default()
            },
            UiInteraction::default(),
            BLOCK,
            SplashUrl(GITHUB_URL.to_string()),
            HoverCursor(SystemCursorIcon::Pointer),
        ))
        .id();
    let star = icon_text(commands, &fonts.phosphor, "star", (255, 210, 122), 13.0);
    commands.entity(star).insert(PASS_THROUGH);
    let words = label(
        commands,
        fonts,
        format!("{} ", renzora_lang_api::t("splash.star_on_github")),
        Face::Regular,
        STRIP_TEXT,
        gold,
    );
    let hover = c(255, 232, 186);
    bind_text_color(commands, words, move |w| if is_hovered(w, link) { hover } else { gold });
    let count = commands
        .spawn((bevy::text::TextSpan::new(String::new()), font(fonts, Face::Mono, STRIP_TEXT), TextColor(gold)))
        .id();
    commands.entity(words).add_child(count);
    bind_with(
        commands,
        count,
        |w| w.get_resource::<GithubStats>().and_then(|s| s.stars),
        |w, e, stars: &Option<u64>| {
            if let Some(mut s) = w.get_mut::<bevy::text::TextSpan>(e) {
                let want = stars.map(|n| format!("({})", format_count(n))).unwrap_or_default();
                if s.0 != want {
                    s.0 = want;
                }
            }
        },
    );
    commands.entity(link).add_children(&[star, words]);
    link
}
