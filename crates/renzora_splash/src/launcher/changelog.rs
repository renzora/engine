//! The **Changelog** page: what shipped, newest first, straight from the
//! project's GitHub releases.
//!
//! Each release is a card with its date on the left (the day large, then the
//! month and the commit) and its changes on the right, one line each behind a
//! small tag saying what kind of change it was. The notes are read as the
//! `- type(scope): text` lines `RELEASE_NOTES.md` is written in, rather than
//! rendered as markdown: a nightly's notes are exactly that list, and a list of
//! tagged lines reads at a glance where a rendered document has to be read.
//!
//! The list is a keyed list rather than a one-shot build, because the fetch is
//! in flight while the page is being looked at: opening the dashboard and
//! clicking Changelog immediately is the normal case, not a race to guard
//! against. The three states it can be in (fetching, failed, empty) are rows
//! of the same list, so there is one thing to keep consistent instead of three
//! nodes fighting over `bind_display`.

use bevy::prelude::*;
use bevy::window::SystemCursorIcon;

use renzora_ember::cursor_icon::HoverCursor;
use renzora_ember::font::EmberFonts;
use renzora_ember::interaction::{BLOCK, PASS_THROUGH};
use renzora_ember::reactive::tracked::{bind_with, keyed_list};
use renzora_ember::reactive::{KeyedSnapshot, Rx};
use renzora_ember::UiInteraction;

use crate::releases::{ReleaseEntry, ReleaseFeed, RELEASES_URL};

use super::chrome::SplashUrl;
use super::style::*;

/// Change lines a card shows before it says how many more there are. A
/// nightly after a busy day can carry forty; the card is a summary, and the
/// whole release is a click away.
const MAX_ITEMS: usize = 6;

pub(crate) fn register(app: &mut App) {
    super::sections::register_splash_section(
        app,
        super::sections::SplashSection::new("changelog", "scroll", "Changelog", 80, build),
    );
}

fn build(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let page = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                // Fills its one screen, so the paged list has a height to fill.
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(26.0),
                padding: UiRect::top(Val::Px(PAGE_TOP)),
                ..default()
            },
            PASS_THROUGH,
            Name::new("splash-page-changelog"),
        ))
        .id();

    let (header, right) = page_header(
        commands,
        fonts,
        &renzora_lang_api::t("splash.caption.changelog"),
        &renzora_lang_api::t("splash.title.changelog"),
    );
    let all = pill_button(commands, fonts, None, &renzora_lang_api::t("splash.all_releases"), false);
    commands.entity(all).insert(SplashUrl(RELEASES_URL.to_string()));
    commands.entity(right).add_child(all);

    let list = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(14.0),
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();
    keyed_list(commands, list, releases_snapshot);
    // Scrolled, not paged: a release with many notes is taller than the
    // window, and a page turn can only start at a card.
    let list = scrolled(commands, list);
    commands.entity(page).add_children(&[header, list]);
    page
}

// ── Rows ─────────────────────────────────────────────────────────────────────

fn releases_snapshot(world: &Rx) -> KeyedSnapshot {
    let Some(feed) = world.get_resource::<ReleaseFeed>() else {
        return note_snapshot(&renzora_lang_api::t("splash.changelog_unavailable"));
    };
    if !feed.loaded {
        return note_snapshot(&renzora_lang_api::t("splash.fetching_releases"));
    }
    if let Some(err) = feed.error.clone() {
        return note_snapshot(&err);
    }
    if feed.entries.is_empty() {
        return note_snapshot(&renzora_lang_api::t("splash.no_releases"));
    }

    use std::hash::{Hash, Hasher};
    let entries = feed.entries.clone();
    let items: Vec<(u64, u64)> = entries
        .iter()
        .map(|e| {
            let mut k = std::collections::hash_map::DefaultHasher::new();
            e.tag.hash(&mut k);
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (&e.title, &e.body, &e.date, &e.commit).hash(&mut h);
            (k.finish(), h.finish())
        })
        .collect();
    KeyedSnapshot {
        items,
        build: Box::new(move |c, f, i| release_card(c, f, &entries[i])),
    }
}

/// A single line standing in for the whole list: loading, failed, or empty.
/// Keyed on its own text so swapping between the three replaces the row.
fn note_snapshot(text_value: &str) -> KeyedSnapshot {
    use std::hash::{Hash, Hasher};
    let msg = text_value.to_string();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    msg.hash(&mut h);
    let key = h.finish();
    KeyedSnapshot {
        items: vec![(key, key)],
        build: Box::new(move |c, f, _| label(c, f, msg.clone(), Face::Regular, 13.0, text_muted())),
    }
}

fn release_card(commands: &mut Commands, fonts: &EmberFonts, entry: &ReleaseEntry) -> Entity {
    // The whole card opens the release on GitHub: the notes here are the top of
    // the list, and the page there is all of it.
    let card = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(22.0),
                padding: UiRect::axes(Val::Px(24.0), Val::Px(20.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(CARD_RADIUS)),
                ..default()
            },
            BackgroundColor(surface()),
            BorderColor::all(border_soft()),
            Frosted,
            UiInteraction::default(),
            BLOCK,
            SplashUrl(entry.url.clone()),
            HoverCursor(SystemCursorIcon::Pointer),
            Name::new("splash-release-card"),
        ))
        .id();
    bind_with(
        commands,
        card,
        move |w| is_hovered(w, card),
        |w, e, hov: &bool| {
            if let Some(mut b) = w.get_mut::<BorderColor>(e) {
                *b = BorderColor::all(if *hov { line() } else { border_soft() });
            }
        },
    );

    // ── Left: the date ──
    let when = commands
        .spawn((
            Node { width: Val::Px(170.0), flex_shrink: 0.0, flex_direction: FlexDirection::Column, ..default() },
            PASS_THROUGH,
        ))
        .id();
    let (day, month) = split_date(&entry.date);
    let day = label(commands, fonts, day, Face::Light, 26.0, text());
    let month = label(commands, fonts, month, Face::Regular, 12.0, text_muted());
    let mut when_kids = vec![day, month];
    if !entry.commit.is_empty() {
        let hash = label(commands, fonts, entry.commit.clone(), Face::Mono, 11.0, text_faint());
        commands.entity(hash).insert(Node { margin: UiRect::top(Val::Px(10.0)), ..default() });
        when_kids.push(hash);
    }
    commands.entity(when).add_children(&when_kids);

    // ── Right: the tag and the changes ──
    let what = commands
        .spawn((
            Node {
                // Everything right of the date, from the card's width rather
                // than from the notes' measured size (see `note_row`).
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                min_width: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(9.0),
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();
    let head = commands
        .spawn((
            Node { flex_direction: FlexDirection::Row, align_items: AlignItems::Center, column_gap: Val::Px(10.0), ..default() },
            PASS_THROUGH,
        ))
        .id();
    let tag = label(commands, fonts, entry.tag.clone(), Face::Mono, 14.0, text());
    let mut head_kids = vec![tag];
    let gold = rgb((255, 210, 122));
    if entry.tag.contains("nightly") {
        head_kids.push(chip(commands, fonts, "Nightly", gold, ca(255, 210, 122, 51)));
    } else if entry.prerelease {
        head_kids.push(chip(commands, fonts, &renzora_lang_api::t("splash.prerelease"), gold, ca(255, 210, 122, 51)));
    }
    if is_this_build(&entry.tag) {
        head_kids.push(chip(
            commands,
            fonts,
            &renzora_lang_api::t("splash.this_build"),
            rgb(CYAN),
            ca(94, 240, 255, 51),
        ));
    }
    commands.entity(head).add_children(&head_kids);

    let mut what_kids = vec![head];
    let items = notes(&entry.body);
    if items.is_empty() {
        // An untitled release with no notes is a tag someone pushed and nothing
        // else. Say that, rather than leaving a card that looks like it failed.
        what_kids.push(label(
            commands,
            fonts,
            renzora_lang_api::t("splash.no_release_notes"),
            Face::Regular,
            13.0,
            text_muted(),
        ));
    }
    for (kind, line) in items.iter().take(MAX_ITEMS) {
        what_kids.push(note_row(commands, fonts, kind.as_deref(), line));
    }
    if items.len() > MAX_ITEMS {
        what_kids.push(label(
            commands,
            fonts,
            format!("+{} more", items.len() - MAX_ITEMS),
            Face::Regular,
            12.0,
            text_faint(),
        ));
    }
    commands.entity(what).add_children(&what_kids);

    commands.entity(card).add_children(&[when, what]);
    card
}

/// One change: its kind as a small coloured tag, then the line.
fn note_row(commands: &mut Commands, fonts: &EmberFonts, kind: Option<&str>, line: &str) -> Entity {
    let row = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::FlexStart,
                column_gap: Val::Px(10.0),
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();
    let (fg, bg) = match kind {
        Some("fix") => ((255, 210, 122), (255, 210, 122)),
        Some("feat") => ((125, 240, 168), (125, 240, 168)),
        Some("perf") => ((154, 244, 255), (94, 240, 255)),
        Some("security") => ((255, 150, 165), (255, 120, 140)),
        _ => ((201, 184, 255), (154, 124, 255)),
    };
    let tag = commands
        .spawn((
            Node {
                width: Val::Px(40.0),
                flex_shrink: 0.0,
                justify_content: JustifyContent::Center,
                padding: UiRect::vertical(Val::Px(2.0)),
                margin: UiRect::top(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(8.0)),
                ..default()
            },
            BackgroundColor(ca(bg.0, bg.1, bg.2, 51)),
            PASS_THROUGH,
        ))
        .id();
    let short = match kind {
        Some(k) if k.chars().count() > 5 => k.chars().take(4).collect(),
        Some(k) => k.to_string(),
        None => "note".to_string(),
    };
    let tag_text = label(commands, fonts, short, Face::SemiBold, 11.0, rgb(fg));
    commands.entity(tag).add_child(tag_text);
    let text_node = label(commands, fonts, line.to_string(), Face::Regular, 13.0, text_soft());
    // The rest of the row, whatever the text measures: sized from its content,
    // the line was laid out at its narrowest and wrapped a word to a line.
    commands.entity(text_node).insert(Node {
        flex_grow: 1.0,
        flex_shrink: 1.0,
        flex_basis: Val::Px(0.0),
        min_width: Val::Px(0.0),
        ..default()
    });
    commands.entity(row).add_children(&[tag, text_node]);
    row
}

/// `2026-12-05` as `("05", "December 2026")`. Anything that does not parse is
/// shown as it came, so a release with an odd date still shows one.
///
/// By hand rather than with a date crate: this is the launcher's only date,
/// and it arrives already split into its parts.
fn split_date(date: &str) -> (String, String) {
    const MONTHS: [&str; 12] = [
        "January", "February", "March", "April", "May", "June", "July", "August", "September", "October",
        "November", "December",
    ];
    let mut parts = date.splitn(3, '-');
    let (Some(year), Some(month), Some(day)) = (parts.next(), parts.next(), parts.next()) else {
        return (date.to_string(), String::new());
    };
    let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    let month_name = month.parse::<usize>().ok().and_then(|m| m.checked_sub(1)).and_then(|m| MONTHS.get(m));
    match month_name {
        Some(name) if digits(year, 4) && digits(month, 2) && digits(day, 2) && day != "00" && day <= "31" => {
            (day.to_string(), format!("{name} {year}"))
        }
        _ => (date.to_string(), String::new()),
    }
}

/// The change lines of a release body: every bullet, with its conventional
/// `type(scope):` prefix lifted off as the line's kind.
///
/// Headings, prose and blank lines are skipped. The scope is dropped: the tag
/// already says what kind of change it was, and the line itself says where.
pub(crate) fn notes(body: &str) -> Vec<(Option<String>, String)> {
    body.lines()
        .filter_map(|line| {
            let line = line.trim();
            let item = line.strip_prefix("- ").or_else(|| line.strip_prefix("* "))?.trim();
            if item.is_empty() {
                return None;
            }
            Some(split_kind(item))
        })
        .collect()
}

fn split_kind(item: &str) -> (Option<String>, String) {
    let Some((head, rest)) = item.split_once(": ") else {
        return (None, capitalise(item));
    };
    let kind = head.split('(').next().unwrap_or(head).trim_end_matches('!');
    let is_kind = !kind.is_empty()
        && kind.len() <= 10
        && kind.chars().all(|c| c.is_ascii_lowercase());
    if is_kind {
        (Some(kind.to_string()), capitalise(rest.trim()))
    } else {
        (None, capitalise(item))
    }
}

fn capitalise(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Is `tag` the release this binary was published as?
///
/// A dev build has no tag of its own, so it matches on the version it is *for*,
/// which is what someone reading the changelog from a checkout wants marked.
fn is_this_build(tag: &str) -> bool {
    match renzora_platform_api::version::release_tag() {
        Some(t) => t == tag,
        None => tag == renzora_platform_api::version::ENGINE_VERSION,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_lift_the_kind_off_each_bullet() {
        let body = "## 2026-12-05 14:32\n\
                    - fix(editor): the viewport works again\n\
                    - feat: a plugin can add an export capability\n\
                    Some prose that is not a change.\n\
                    * perf(physics): static bodies are skipped\n\
                    - A line with no kind\n";
        assert_eq!(
            notes(body),
            vec![
                (Some("fix".into()), "The viewport works again".into()),
                (Some("feat".into()), "A plugin can add an export capability".into()),
                (Some("perf".into()), "Static bodies are skipped".into()),
                (None, "A line with no kind".into()),
            ]
        );
    }

    #[test]
    fn a_colon_in_prose_is_not_a_kind() {
        assert_eq!(split_kind("Note: Windows only").0, None);
    }

    #[test]
    fn dates_split_into_day_and_month() {
        assert_eq!(split_date("2026-12-05"), ("05".into(), "December 2026".into()));
        assert_eq!(split_date("soon"), ("soon".into(), String::new()));
        assert_eq!(split_date("2026-13-05"), ("2026-13-05".into(), String::new()));
        assert_eq!(split_date("2026-01-5"), ("2026-01-5".into(), String::new()));
    }
}
