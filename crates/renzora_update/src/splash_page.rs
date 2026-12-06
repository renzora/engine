//! The splash dashboard's **Updates** page.
//!
//! The same updater the editor opens from Help, drawn in the launcher's own
//! style. Only the drawing is new. The check, the download, the install path,
//! the overwrite confirmation and the sidecar handoff are all
//! [`crate::dialog`]'s: this page puts that module's markers ([`ActionBtn`],
//! [`ChannelBtn`], [`BrowseBtn`], [`VersionRow`]) on its own nodes, so the
//! dialog's click systems drive both, and there is one implementation of what
//! a press does.
//!
//! It used to host the dialog's body unchanged inside a glass card. That body
//! is drawn in the editor theme's colours and sizes, and on the launcher's sky
//! it read as a settings panel dropped onto a poster.
//!
//! # Why the splash is the right place for it
//!
//! Updating swaps the files the running editor is executing out from under it,
//! which is why the swap is handed to a sidecar and why it ends in a relaunch.
//! The splash is the one screen where that costs nothing: no project is open, no
//! scene is loaded, and there is nothing to lose to the restart.
//!
//! # Why this lives in `renzora_update` and not in `renzora_splash`
//!
//! The same reason the marketplace's Plugins page does: `renzora_splash` is
//! linked into the *runtime*, so a splash that reached for the updater would put
//! `rfd`, `zip` and the release client in the shipped game binary. The page
//! registers from this side through the registry the splash exposes. See
//! `renzora_splash::launcher::sections`.

use bevy::ecs::world::CommandQueue;
use bevy::prelude::*;

use renzora_ember::cursor_icon::HoverCursor;
use renzora_ember::font::{icon_text, EmberFonts};
use renzora_ember::interaction::{BLOCK, PASS_THROUGH};
use renzora_ember::reactive::tracked::{bind_bg, bind_display, bind_text, bind_with};
use renzora_ember::reactive::Rx;
use renzora_ember::UiInteraction;
use renzora_splash::style::{self as splash, Face};
use renzora_splash::{register_splash_section, SplashSection};

use crate::dialog::{action_for, version_list_sig, Action, ActionBtn, ActionLabel, BrowseBtn, ChannelBtn, VersionRow};
use crate::UpdateState;

/// Ink on a white pill.
const INK: Color = Color::srgb(26.0 / 255.0, 11.0 / 255.0, 61.0 / 255.0);
/// The pale cyan the design uses for "this is the new one".
const ICE: Color = Color::srgb(154.0 / 255.0, 244.0 / 255.0, 1.0);

/// The version grid; `sig` is what it was last built from, as for the
/// dialog's own list.
#[derive(Component)]
struct VersionGrid {
    sig: u64,
}

/// The Dev mode switch.
#[derive(Component)]
struct DevToggle;

pub(crate) fn register(app: &mut App) {
    register_splash_section(
        app,
        // Between Plugins (40) and Changelog (80): "what version am I on" sits
        // naturally next to "what changed in it".
        SplashSection::new("updates", "arrow-circle-up", "Updates", 60, build),
    );
    app.add_systems(
        Update,
        (rebuild_grid.run_if(any_with_component::<VersionGrid>), dev_toggle_click),
    );
}

fn ca(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color::srgba_u8(r, g, b, a)
}

fn state<'a>(w: &'a Rx) -> Option<&'a UpdateState> {
    w.get_resource::<UpdateState>()
}

fn build(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let page = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                // Fills its one screen of the launcher, so the version list
                // has a height to fill (see `renzora_splash::SectionBuilder`).
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect { top: Val::Px(splash::PAGE_TOP), bottom: Val::Px(24.0), ..default() },
                ..default()
            },
            PASS_THROUGH,
            Name::new("splash-page-updates"),
        ))
        .id();

    let head = build_heading(commands, fonts);
    let banner = build_banner(commands, fonts);
    let status = build_status(commands, fonts);

    let lower = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                // The rest of the screen; both cards run to its foot.
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Stretch,
                column_gap: Val::Px(18.0),
                margin: UiRect::top(Val::Px(18.0)),
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();
    let settings = build_settings(commands, fonts);
    let versions = build_versions(commands, fonts);
    commands.entity(lower).add_children(&[settings, versions]);

    commands.entity(page).add_children(&[head, banner, status, lower]);
    page
}

// ── Heading ──────────────────────────────────────────────────────────────────

/// "A new build is **ready**", "You are **up to date**", or "Looking for a
/// **new build**", following the check.
fn build_heading(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let col = commands
        .spawn((
            Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(8.0), flex_shrink: 0.0, ..default() },
            PASS_THROUGH,
        ))
        .id();
    let cap = splash::caption(commands, fonts, &renzora_lang_api::t("splash.caption.updates"));
    let h = splash::heading(commands, fonts, "", Some(""));
    bind_with(
        commands,
        h,
        |w| {
            let key = match state(w) {
                Some(s) if s.staged.is_some() => "ready",
                Some(s) if s.checking => "checking",
                Some(s) => match s.result.as_ref() {
                    Some(r) if r.update_available => "ready",
                    Some(_) => "current",
                    None => "checking",
                },
                None => "checking",
            };
            (
                renzora_lang_api::t(&format!("splash.updates.{key}")),
                renzora_lang_api::t(&format!("splash.updates.{key}_bold")),
            )
        },
        |w, e, (light, bold): &(String, String)| {
            if let Some(mut t) = w.get_mut::<Text>(e) {
                t.0 = light.clone();
            }
            let span = w.get::<Children>(e).and_then(|c| c.first().copied());
            if let Some(mut s) = span.and_then(|s| w.get_mut::<bevy::text::TextSpan>(s)) {
                s.0 = bold.clone();
            }
        },
    );
    commands.entity(col).add_children(&[cap, h]);
    col
}

// ── Banner ───────────────────────────────────────────────────────────────────

/// What you have, an arrow, what you could have, and the one button that gets
/// you there.
fn build_banner(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let banner = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(30.0),
                margin: UiRect::top(Val::Px(28.0)),
                padding: UiRect::axes(Val::Px(30.0), Val::Px(26.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(24.0)),
                ..default()
            },
            bevy::ui::BackgroundGradient(vec![bevy::ui::Gradient::Linear(bevy::ui::LinearGradient::new(
                120f32.to_radians(),
                vec![
                    bevy::ui::ColorStop::auto(splash::rgb(splash::CYAN).with_alpha(0.22)),
                    bevy::ui::ColorStop::auto(splash::rgb(splash::VIOLET).with_alpha(0.22)),
                    bevy::ui::ColorStop::auto(splash::rgb(splash::PINK).with_alpha(0.22)),
                ],
            ))]),
            BorderColor::all(splash::border_soft()),
            PASS_THROUGH,
        ))
        .id();

    let have = version_column(
        commands,
        fonts,
        &renzora_lang_api::t("splash.updates.you_have"),
        splash::text_muted(),
        |_| renzora_platform_api::version::display(),
        |w| match state(w).and_then(|s| s.layout.as_ref()) {
            Some(l) if l.is_source_checkout => renzora_lang_api::t("splash.updates.from_checkout"),
            _ => renzora_lang_api::t("splash.updates.installed"),
        },
    );
    let arrow = icon_text(commands, &fonts.phosphor, "arrow-right", (255, 255, 255), 22.0);
    commands.entity(arrow).insert(PASS_THROUGH);
    let next = version_column(
        commands,
        fonts,
        &renzora_lang_api::t("splash.updates.available"),
        ICE,
        |w| match state(w).and_then(|s| s.target()) {
            Some(e) if !e.is_current => e.tag.clone(),
            _ => renzora_lang_api::t("splash.updates.nothing_newer"),
        },
        |w| match state(w).and_then(|s| s.target()) {
            Some(e) if !e.is_current => {
                let kind = renzora_lang_api::t(if e.is_nightly {
                    "splash.updates.nightly_build"
                } else {
                    "splash.updates.release_build"
                });
                if e.size > 0 {
                    format!("{kind}, {:.0} MB", e.size as f64 / 1_000_000.0)
                } else {
                    kind
                }
            }
            _ => String::new(),
        },
    );
    let spacer = commands.spawn((Node { flex_grow: 1.0, ..default() }, PASS_THROUGH)).id();
    let action = action_pill(commands, fonts);

    commands.entity(banner).add_children(&[have, arrow, next, spacer, action]);
    banner
}

/// A caption, a mono tag and a note under it, the tag and note following the
/// updater's state.
fn version_column(
    commands: &mut Commands,
    fonts: &EmberFonts,
    caption: &str,
    caption_color: Color,
    tag: impl for<'w> Fn(&Rx<'w>) -> String + Send + Sync + 'static,
    note: impl for<'w> Fn(&Rx<'w>) -> String + Send + Sync + 'static,
) -> Entity {
    let col = commands
        .spawn((
            Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(4.0), ..default() },
            PASS_THROUGH,
        ))
        .id();
    let cap = splash::label(commands, fonts, caption.to_uppercase(), Face::SemiBold, 11.0, caption_color);
    commands.entity(cap).insert(bevy::text::LetterSpacing::Px(1.3));
    let t = splash::label(commands, fonts, String::new(), Face::Mono, 17.0, Color::WHITE);
    commands.entity(t).insert(TextLayout::no_wrap());
    bind_text(commands, t, tag);
    let n = splash::label(commands, fonts, String::new(), Face::Regular, 12.0, splash::text_muted());
    bind_text(commands, n, note);
    commands.entity(col).add_children(&[cap, t, n]);
    col
}

/// The updater's one button: download, confirm, or install. White when it is
/// safe, amber to arm an overwrite of a source checkout, rose once armed: a
/// destructive button that looks like every other button is how you get a
/// stray click. Hidden when there is nothing to do.
fn action_pill(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let btn = commands
        .spawn((
            Node {
                height: Val::Px(48.0),
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                padding: UiRect::horizontal(Val::Px(30.0)),
                border_radius: BorderRadius::all(Val::Px(24.0)),
                ..default()
            },
            BackgroundColor(Color::WHITE),
            UiInteraction::default(),
            BLOCK,
            ActionBtn,
            HoverCursor(bevy::window::SystemCursorIcon::Pointer),
        ))
        .id();
    let label = splash::label(commands, fonts, String::new(), Face::Bold, 14.0, INK);
    commands.entity(label).insert((ActionLabel, TextLayout::no_wrap()));
    commands.entity(btn).add_child(label);
    bind_display(commands, btn, |w| state(w).is_some_and(|s| action_for(s) != Action::None));
    bind_bg(commands, btn, |w| match state(w) {
        Some(s) => match action_for(s) {
            Action::ConfirmOverwrite => ca(255, 210, 122, 255),
            Action::Install if s.is_source_checkout() => ca(255, 120, 150, 255),
            _ => Color::WHITE,
        },
        None => Color::WHITE,
    });
    btn
}

/// Download progress, the last error, and the overwrite warning, each shown
/// only while it has something to say.
fn build_status(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let col = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(4.0),
                flex_shrink: 0.0,
                margin: UiRect { left: Val::Px(30.0), top: Val::Px(10.0), ..default() },
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();
    bind_display(commands, col, |w| {
        state(w).is_some_and(|s| {
            s.progress.is_some() || s.error.is_some() || (s.overwrite_armed && s.is_source_checkout())
        })
    });

    let progress = splash::label(commands, fonts, String::new(), Face::Mono, 12.0, splash::rgb(splash::CYAN));
    bind_text(commands, progress, |w| match state(w).and_then(|s| s.progress) {
        Some((got, total)) if total > 0 => format!(
            "{:.0}%   {:.1} of {:.1} MB",
            got as f64 / total as f64 * 100.0,
            got as f64 / 1_000_000.0,
            total as f64 / 1_000_000.0
        ),
        Some((got, _)) => format!("{:.1} MB", got as f64 / 1_000_000.0),
        None => String::new(),
    });
    bind_display(commands, progress, |w| state(w).is_some_and(|s| s.progress.is_some()));

    let error = splash::label(commands, fonts, String::new(), Face::Regular, 13.0, ca(255, 150, 170, 255));
    bind_text(commands, error, |w| state(w).and_then(|s| s.error.clone()).unwrap_or_default());
    bind_display(commands, error, |w| state(w).is_some_and(|s| s.error.is_some()));

    // Names the directory about to be replaced: "this will overwrite your
    // build output" is much easier to act on when you can see which one.
    let warning = splash::label(commands, fonts, String::new(), Face::Regular, 13.0, ca(255, 210, 122, 255));
    bind_text(commands, warning, |w| match state(w).and_then(|s| s.effective_layout()) {
        Some(l) => format!("{} {}", renzora_lang_api::t("update.overwrite_warning"), l.target.display()),
        None => String::new(),
    });
    bind_display(commands, warning, |w| state(w).is_some_and(|s| s.overwrite_armed && s.is_source_checkout()));

    commands.entity(col).add_children(&[progress, error, warning]);
    col
}

// ── Settings card ────────────────────────────────────────────────────────────

/// A glass card laid out by `node`.
fn card(commands: &mut Commands, node: Node) -> Entity {
    commands
        .spawn((
            node,
            BackgroundColor(splash::surface()),
            BorderColor::all(splash::border_soft()),
            splash::Frosted,
            PASS_THROUGH,
        ))
        .id()
}

/// Channel, Dev mode and the install folder.
fn build_settings(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let card = card(
        commands,
        Node {
            width: Val::Px(340.0),
            flex_shrink: 0.0,
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(20.0),
            padding: UiRect::all(Val::Px(24.0)),
            border: UiRect::all(Val::Px(1.0)),
            border_radius: BorderRadius::all(Val::Px(22.0)),
            ..default()
        },
    );

    // Channel: a segmented control over the same `ChannelBtn` the dialog uses.
    let channel = commands
        .spawn((Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(12.0), ..default() }, PASS_THROUGH))
        .id();
    let title = splash::caption(commands, fonts, &renzora_lang_api::t("splash.updates.channel"));
    let seg = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                padding: UiRect::all(Val::Px(4.0)),
                border_radius: BorderRadius::all(Val::Px(20.0)),
                ..default()
            },
            BackgroundColor(ca(0, 0, 0, 64)),
            PASS_THROUGH,
        ))
        .id();
    let mut segs = Vec::new();
    for (pref, key) in [
        ("auto", "update.channel.auto"),
        ("stable", "update.channel.stable"),
        ("nightly", "update.channel.nightly"),
    ] {
        let s = segment(commands, fonts, pref, &renzora_lang_api::t(key));
        // Nightlies are dev-mode-only, so the segment that picks them goes away
        // with the switch below. Hidden rather than disabled, as in the dialog.
        if pref == "nightly" {
            bind_display(commands, s, |w| state(w).is_some_and(|s| s.dev_mode));
        }
        segs.push(s);
    }
    commands.entity(seg).add_children(&segs);
    commands.entity(channel).add_children(&[title, seg]);

    let dev = dev_row(commands, fonts);
    let path = install_row(commands, fonts);

    // Hairlines between the three, so the card reads as three settings and
    // not as one stack of controls.
    let rule_a = rule(commands);
    let rule_b = rule(commands);
    commands.entity(card).add_children(&[channel, rule_a, dev, rule_b, path]);
    card
}

/// A full-width hairline inside a card.
fn rule(commands: &mut Commands) -> Entity {
    commands
        .spawn((
            Node { width: Val::Percent(100.0), height: Val::Px(1.0), flex_shrink: 0.0, ..default() },
            BackgroundColor(splash::border_soft()),
            PASS_THROUGH,
        ))
        .id()
}

fn segment(commands: &mut Commands, fonts: &EmberFonts, pref: &'static str, label: &str) -> Entity {
    let seg = commands
        .spawn((
            Node {
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                justify_content: JustifyContent::Center,
                padding: UiRect::vertical(Val::Px(7.0)),
                border_radius: BorderRadius::all(Val::Px(16.0)),
                ..default()
            },
            BackgroundColor(Color::NONE),
            UiInteraction::default(),
            BLOCK,
            ChannelBtn(pref),
            HoverCursor(bevy::window::SystemCursorIcon::Pointer),
        ))
        .id();
    let text = splash::label(commands, fonts, label.to_string(), Face::Regular, 13.0, splash::text_soft());
    commands.entity(seg).add_child(text);
    let fonts = fonts.clone();
    bind_with(
        commands,
        seg,
        move |w| state(w).is_some_and(|s| s.channel_pref == pref),
        move |w, e, on: &bool| {
            if let Some(mut bg) = w.get_mut::<BackgroundColor>(e) {
                bg.0 = if *on { Color::WHITE } else { Color::NONE };
            }
            let text = w.get::<Children>(e).and_then(|c| c.first().copied());
            if let Some(text) = text {
                if let Some(mut c) = w.get_mut::<TextColor>(text) {
                    c.0 = if *on { INK } else { splash::text_soft() };
                }
                if let Some(mut f) = w.get_mut::<TextFont>(text) {
                    *f = splash::font(&fonts, if *on { Face::Bold } else { Face::Regular }, 13.0);
                }
            }
        },
    );
    seg
}

/// The Developer Mode switch: the same flag as Settings > Editor > Developer
/// Mode, written through [`renzora_project_api::DevMode`], which the settings
/// panel mirrors and the updater re-checks on. Repeated here because this is
/// the one screen where its effect shows: it is what makes Nightly appear.
fn dev_row(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let row = commands
        .spawn((
            Node { flex_direction: FlexDirection::Row, align_items: AlignItems::Center, column_gap: Val::Px(12.0), ..default() },
            PASS_THROUGH,
        ))
        .id();

    let track = commands
        .spawn((
            Node {
                width: Val::Px(38.0),
                height: Val::Px(22.0),
                flex_shrink: 0.0,
                border_radius: BorderRadius::all(Val::Px(11.0)),
                ..default()
            },
            BackgroundColor(splash::glass_strong()),
            UiInteraction::default(),
            BLOCK,
            DevToggle,
            HoverCursor(bevy::window::SystemCursorIcon::Pointer),
        ))
        .id();
    // The lit track is a child that comes and goes rather than a gradient
    // swapped on the track, so turning it off cannot leave a stale gradient
    // painted over the plain colour. Rounded itself: a parent's clip is its
    // rectangle, not its rounded outline, so a square child drew a square
    // switch the moment it lit.
    let lit = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                border_radius: BorderRadius::all(Val::Px(11.0)),
                ..default()
            },
            bevy::ui::BackgroundGradient(vec![bevy::ui::Gradient::Linear(bevy::ui::LinearGradient::new(
                std::f32::consts::FRAC_PI_2,
                vec![
                    bevy::ui::ColorStop::auto(splash::rgb(splash::CYAN)),
                    bevy::ui::ColorStop::auto(splash::rgb(splash::VIOLET)),
                ],
            ))]),
            PASS_THROUGH,
        ))
        .id();
    let knob = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(3.0),
                left: Val::Px(3.0),
                width: Val::Px(16.0),
                height: Val::Px(16.0),
                border_radius: BorderRadius::all(Val::Px(8.0)),
                ..default()
            },
            BackgroundColor(Color::WHITE),
            PASS_THROUGH,
        ))
        .id();
    commands.entity(track).add_children(&[lit, knob]);
    let on = |w: &Rx| w.get_resource::<renzora_project_api::DevMode>().is_some_and(|d| d.0);
    bind_display(commands, lit, on);
    bind_with(commands, knob, on, |w, e, on: &bool| {
        if let Some(mut n) = w.get_mut::<Node>(e) {
            n.left = Val::Px(if *on { 19.0 } else { 3.0 });
        }
    });

    let text = commands
        .spawn((Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(2.0), ..default() }, PASS_THROUGH))
        .id();
    let name = splash::label(commands, fonts, renzora_lang_api::t("settings.row.dev_mode"), Face::SemiBold, 13.0, Color::WHITE);
    let hint = splash::label(
        commands,
        fonts,
        renzora_lang_api::t("update.dev_mode_hint"),
        Face::Regular,
        11.0,
        splash::text_muted(),
    );
    commands.entity(text).add_children(&[name, hint]);

    commands.entity(row).add_children(&[track, text]);
    row
}

fn dev_toggle_click(
    q: Query<&UiInteraction, (With<DevToggle>, Changed<UiInteraction>)>,
    dev: Option<ResMut<renzora_project_api::DevMode>>,
) {
    if !q.iter().any(|i| *i == UiInteraction::Pressed) {
        return;
    }
    // No explicit save: `sync_dev_mode` mirrors `DevMode` onto the editor
    // settings, which persist themselves. One write, saved in one place.
    if let Some(mut dev) = dev {
        dev.0 = !dev.0;
    }
}

/// Where the update lands, and a Browse button over the dialog's own picker.
fn install_row(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let col = commands
        .spawn((Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(12.0), ..default() }, PASS_THROUGH))
        .id();
    let title = splash::caption(commands, fonts, &renzora_lang_api::t("update.install_path"));
    let row = commands
        .spawn((
            Node { flex_direction: FlexDirection::Row, align_items: AlignItems::Center, column_gap: Val::Px(8.0), ..default() },
            PASS_THROUGH,
        ))
        .id();
    // Its own clipping box: an install path is long, and letting it wrap would
    // grow the card and push Browse off its edge.
    let field = commands
        .spawn((
            Node {
                flex_grow: 1.0,
                min_width: Val::Px(0.0),
                padding: UiRect::axes(Val::Px(12.0), Val::Px(9.0)),
                border_radius: BorderRadius::all(Val::Px(12.0)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(ca(0, 0, 0, 64)),
            PASS_THROUGH,
        ))
        .id();
    let path = splash::label(commands, fonts, String::new(), Face::Mono, 11.0, splash::text_soft());
    commands.entity(path).insert(TextLayout::no_wrap());
    bind_text(commands, path, |w| match state(w) {
        Some(s) if !s.install_path.trim().is_empty() => s.install_path.clone(),
        Some(s) => s.default_install_path(),
        None => String::new(),
    });
    commands.entity(field).add_child(path);

    let browse = commands
        .spawn((
            Node {
                height: Val::Px(34.0),
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                padding: UiRect::horizontal(Val::Px(14.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(17.0)),
                ..default()
            },
            BackgroundColor(Color::NONE),
            BorderColor::all(splash::line()),
            UiInteraction::default(),
            BLOCK,
            BrowseBtn,
            HoverCursor(bevy::window::SystemCursorIcon::Pointer),
        ))
        .id();
    let label = splash::label(commands, fonts, renzora_lang_api::t("update.btn.browse"), Face::Regular, 12.0, Color::WHITE);
    commands.entity(browse).add_child(label);

    commands.entity(row).add_children(&[field, browse]);
    commands.entity(col).add_children(&[title, row]);
    col
}

// ── Version grid ─────────────────────────────────────────────────────────────

/// Every version the channel offers, two to a row, newest first, scrolling
/// inside its card: there can be dozens of builds. Picking an older one is
/// allowed on purpose: rolling back is a download like any other, and the
/// header says so, since a list of tags alone does not.
fn build_versions(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let card = card(
        commands,
        Node {
            flex_grow: 1.0,
            min_width: Val::Px(0.0),
            min_height: Val::Px(0.0),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(16.0),
            padding: UiRect { left: Val::Px(24.0), right: Val::Px(12.0), top: Val::Px(24.0), bottom: Val::Px(8.0) },
            border: UiRect::all(Val::Px(1.0)),
            border_radius: BorderRadius::all(Val::Px(22.0)),
            ..default()
        },
    );

    let head = commands
        .spawn((
            Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(6.0), flex_shrink: 0.0, ..default() },
            PASS_THROUGH,
        ))
        .id();
    let title_row = commands
        .spawn((
            Node { flex_direction: FlexDirection::Row, align_items: AlignItems::Center, column_gap: Val::Px(10.0), ..default() },
            PASS_THROUGH,
        ))
        .id();
    let title = splash::label(commands, fonts, renzora_lang_api::t("splash.updates.builds"), Face::SemiBold, 16.0, Color::WHITE);
    let count = splash::chip(commands, fonts, "", splash::text_soft(), splash::glass_strong());
    bind_display(commands, count, |w| state(w).and_then(|s| s.result.as_ref()).is_some_and(|r| !r.releases.is_empty()));
    bind_with(
        commands,
        count,
        |w| state(w).and_then(|s| s.result.as_ref()).map_or(0, |r| r.releases.len()),
        |w, e, n: &usize| {
            let text = w.get::<Children>(e).and_then(|c| c.first().copied());
            if let Some(mut t) = text.and_then(|t| w.get_mut::<Text>(t)) {
                let want = n.to_string();
                if t.0 != want {
                    t.0 = want;
                }
            }
        },
    );
    commands.entity(title_row).add_children(&[title, count]);
    let hint = splash::label(
        commands,
        fonts,
        renzora_lang_api::t("splash.updates.builds_hint"),
        Face::Regular,
        12.0,
        splash::text_muted(),
    );
    commands.entity(head).add_children(&[title_row, hint]);

    let grid = commands
        .spawn((
            // One build per row. Two columns left each half too narrow for a
            // nightly's tag and its note, which then drew over each other.
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(4.0),
                ..default()
            },
            VersionGrid { sig: 0 },
            PASS_THROUGH,
        ))
        .id();
    let scrolled = splash::scrolled(commands, grid);
    commands.entity(card).add_children(&[head, scrolled]);
    card
}

/// Rebuild the grid only when what it shows changed, on the dialog's own
/// signature, so a row is not respawned every frame.
fn rebuild_grid(world: &mut World) {
    let Some(sig) = world.get_resource::<UpdateState>().map(version_list_sig) else {
        return;
    };
    let mut q = world.query::<(Entity, &VersionGrid)>();
    let Some((grid, current)) = q.iter(world).next().map(|(e, g)| (e, g.sig)) else {
        return;
    };
    if current == sig {
        return;
    }
    let Some(fonts) = world.get_resource::<EmberFonts>().cloned() else {
        return;
    };
    let rows: Vec<(String, bool, bool)> = world
        .get_resource::<UpdateState>()
        .and_then(|s| {
            let selected = s.target().map(|e| e.tag.clone());
            s.result.as_ref().map(|r| {
                r.releases
                    .iter()
                    .map(|e| (e.tag.clone(), e.is_current, selected.as_deref() == Some(e.tag.as_str())))
                    .collect()
            })
        })
        .unwrap_or_default();
    let old: Vec<Entity> = world.get::<Children>(grid).map(|c| c.iter().collect()).unwrap_or_default();

    let mut queue = CommandQueue::default();
    {
        let mut commands = Commands::new(&mut queue, world);
        for e in old {
            commands.entity(e).try_despawn();
        }
        let kids: Vec<Entity> = rows
            .iter()
            .enumerate()
            .map(|(i, (tag, is_current, selected))| version_row(&mut commands, &fonts, tag, i == 0, *is_current, *selected))
            .collect();
        commands.entity(grid).replace_children(&kids);
        commands.entity(grid).insert(VersionGrid { sig });
    }
    queue.apply(world);
}

fn version_row(
    commands: &mut Commands,
    fonts: &EmberFonts,
    tag: &str,
    latest: bool,
    is_current: bool,
    selected: bool,
) -> Entity {
    let row = commands
        .spawn((
            Node {
                height: Val::Px(40.0),
                flex_shrink: 0.0,
                min_width: Val::Px(0.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(10.0),
                padding: UiRect::horizontal(Val::Px(14.0)),
                border_radius: BorderRadius::all(Val::Px(12.0)),
                ..default()
            },
            BackgroundColor(if selected { splash::glass_strong() } else { Color::NONE }),
            UiInteraction::default(),
            BLOCK,
            VersionRow(tag.to_string()),
            HoverCursor(bevy::window::SystemCursorIcon::Pointer),
            renzora_ember::widgets::HoverTint::solid(
                if selected { splash::glass_strong() } else { Color::NONE },
                splash::glass(),
                splash::panel_hover(),
            ),
        ))
        .id();
    let dot = commands
        .spawn((
            Node {
                width: Val::Px(6.0),
                height: Val::Px(6.0),
                flex_shrink: 0.0,
                border_radius: BorderRadius::all(Val::Px(3.0)),
                ..default()
            },
            BackgroundColor(if selected { splash::rgb(splash::CYAN) } else { ca(204, 194, 255, 110) }),
            PASS_THROUGH,
        ))
        .id();
    let text_color = if selected { Color::WHITE } else { splash::text_soft() };
    let label = splash::label(commands, fonts, tag.to_string(), Face::Mono, 13.0, text_color);
    commands.entity(label).insert(TextLayout::no_wrap());
    // The tag rides in its own clipping box: a text node measures its whole
    // line however narrow its `Node` is, so clipping the text itself still
    // let a long tag draw over the note beside it.
    let tag_box = commands
        .spawn((
            Node { flex_grow: 1.0, min_width: Val::Px(0.0), overflow: Overflow::clip(), ..default() },
            PASS_THROUGH,
        ))
        .id();
    commands.entity(tag_box).add_child(label);
    let mut kids = vec![dot, tag_box];
    // "Running" outranks "Latest": on the newest build already, what matters
    // is that there is nothing to do.
    let note = if is_current {
        Some((renzora_lang_api::t("splash.updates.running"), splash::text_faint()))
    } else if latest {
        Some((renzora_lang_api::t("splash.updates.latest"), ICE))
    } else {
        None
    };
    if let Some((text, color)) = note {
        let n = splash::label(commands, fonts, text, Face::Regular, 12.0, color);
        commands.entity(n).insert((TextLayout::no_wrap(), Node { flex_shrink: 0.0, ..default() }));
        kids.push(n);
    }
    commands.entity(row).add_children(&kids);
    row
}
