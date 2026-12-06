//! The bottom status bar, the theme dropup and the language button that live in
//! it. Also [`apply_chrome_style`], which repaints the top and status
//! bars from the ember `Theme.chrome` — it is here because [`ChromeBar`] is.
//!
//! Plugin-contributed status items are rendered through a reactive keyed list,
//! so a live metric updates without rebuilding the bar around it.

use bevy::prelude::*;

use renzora_ember::font::{icon_text, ui_font, EmberFonts};
use renzora_ember::reactive::Rx;
use renzora_ember::theme::{divider, rgb, text_muted, window_bg};
use renzora_ember::widgets::{menu_item, scroll_area_keyed, CollapseRow, CollapseSpacer, Collapsible, Popup};
use renzora_ember::UiInteraction;

/// The order the status bar gives things up in when it is too narrow, lowest
/// first. See [`build_status_bar`].
mod collapse {
    pub(super) const LANGUAGE_LABEL: i32 = 10;
    pub(super) const THEME_LABEL: i32 = 11;
    pub(super) const VERSION: i32 = 20;
    /// Right-hand readouts start here; a segment's own priority moves it by
    /// [`PRIORITY_STEP`] per point, and later segments go before earlier ones.
    pub(super) const RIGHT: i32 = 100;
    pub(super) const LANGUAGE: i32 = 250;
    pub(super) const THEME: i32 = 251;
    pub(super) const LEFT: i32 = 300;
    pub(super) const PRIORITY_STEP: i32 = 100;
}

/// A status segment that invokes a shell action when clicked; see
/// [`renzora_shell_api::ShellStatusSegment::action`].
#[derive(Component)]
pub(crate) struct StatusSegmentAction(&'static str);

/// Send a clicked segment's action, exactly as a top-bar button would.
///
/// Through the `Messages` resource rather than a `MessageWriter`: the message
/// type only exists once some plugin has registered a shell action, and a shell
/// without one must not fail to run this system.
pub(crate) fn status_segment_click(
    segments: Query<(&UiInteraction, &StatusSegmentAction), Changed<UiInteraction>>,
    messages: Option<ResMut<bevy::ecs::message::Messages<renzora_shell_api::ShellActionInvoked>>>,
) {
    let Some(mut messages) = messages else { return };
    for (interaction, action) in &segments {
        if *interaction == UiInteraction::Pressed {
            messages.write(renzora_shell_api::ShellActionInvoked(action.0));
        }
    }
}

/// Marks the status-bar theme picker's trigger so its open/closed state can be
/// mirrored into [`ThemeMenuOpen`] each frame.
#[derive(Component)]
pub(crate) struct ThemeDropup;

/// Whether the status-bar theme dropup is open, persisted *across* chrome
/// rebuilds. Picking a theme switches `active_theme_name`, which makes
/// `theme_bridge` despawn and respawn the whole chrome — without this the rebuilt
/// dropup would always come back closed, so the menu would vanish the instant you
/// clicked a theme inside it. Holding the open state here lets the rebuilt dropup
/// re-open, so the menu only closes on a real outside click (or toggling the
/// trigger).
#[derive(Resource, Default)]
pub(crate) struct ThemeMenuOpen(pub(crate) bool);

/// Which chrome bar an entity is, so [`apply_chrome_style`] can repaint each from
/// `Theme.chrome` (fill / height / separator edge / rounding / padding).
///
/// There's no `DocTabs` variant: the shell has no document strip (the open
/// documents are in the top bar's scene switcher). `Theme.chrome.doc_tabs`
/// still exists, since themes on disk set it and the dock's own tab strips read
/// it.
#[derive(Component, Clone, Copy)]
pub(crate) enum ChromeBar {
    Top,
    Status,
}

/// Repaint the chrome bars (top bar, status bar) from the ember `Theme.chrome`
/// whenever the theme changes — mirrors the dock's `apply_dock_style` so the
/// bars are theme-driven (and live-editable in the Theme tab) rather than baking
/// in palette colors. The status bar's separator sits on its top edge; the top
/// bar's on the bottom.
pub(crate) fn apply_chrome_style(
    theme: Res<renzora_ember::style::Theme>,
    mut q: Query<(Ref<ChromeBar>, &mut BackgroundColor, &mut BorderColor, &mut Node)>,
) {
    let repaint = theme.is_changed();
    for (kind, mut bg, mut bc, mut node) in &mut q {
        if !repaint && !kind.is_added() {
            continue;
        }
        let (s, edge_top) = match *kind {
            ChromeBar::Top => (&theme.top_bar, false),
            ChromeBar::Status => (&theme.status_bar, true),
        };
        bg.0 = s.bg.color();
        node.height = Val::Px(s.height);
        node.border = if edge_top {
            UiRect::top(Val::Px(s.border_width))
        } else {
            UiRect::bottom(Val::Px(s.border_width))
        };
        node.border_radius = BorderRadius::all(Val::Px(s.radius));
        node.padding = UiRect::axes(Val::Px(s.pad_x), Val::Px(s.pad_y));
        *bc = BorderColor::all(s.border.color());
    }
}

/// The bottom status bar: a "Ready" label + plugin-contributed items from the
/// bevy-native `ShellStatusRegistry`, rendered via a reactive keyed list (so live
/// metrics update without rebuilding the bar).
pub(crate) fn build_status_bar(
    commands: &mut Commands,
    fonts: &EmberFonts,
    themes: &[String],
    active: &str,
    theme_menu_open: bool,
) -> Entity {
    let bar = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(22.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(10.0),
                padding: UiRect::horizontal(Val::Px(10.0)),
                flex_shrink: 0.0,
                ..default()
            },
            BackgroundColor(rgb(window_bg())),
            BorderColor::all(Color::NONE),
            ChromeBar::Status,
            renzora_ember::widgets::ThemeShaderSurface {
                surface: renzora_ember::widgets::ThemeSurface::StatusBar,
            },
            // Too narrow for everything, the bar drops what matters least
            // rather than drawing its items over each other. In order: the
            // language and theme pickers lose their words, the version goes,
            // then the right-hand readouts from the outer end inward, then the
            // pickers, then the left-hand items. "Ready" and the saved badge
            // always stay.
            CollapseRow::default(),
            Name::new("status-bar"),
        ))
        .id();

    // Left items (Ready, the scene's saved state, then left-aligned status),
    // then a spacer that pushes the theme picker + right-aligned metrics to the
    // right. The spacer is the only thing that grows: a growing *content* block
    // measures the free space rather than its contents, which is what let it
    // shrink to nothing and draw "Ready" over the language picker.
    // Ready and the plugin items are two keyed lists either side of the badge,
    // since a keyed list owns all of its parent's children.
    let row = |commands: &mut Commands, name: &'static str| {
        commands
            .spawn((
                Node {
                    flex_shrink: 0.0,
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(14.0),
                    ..default()
                },
                Name::new(name),
            ))
            .id()
    };
    let left_content = row(commands, "status-left");
    let ready = row(commands, "status-ready");
    renzora_ember::reactive::tracked::keyed_list(commands, ready, status_snapshot_ready);
    let saved = crate::scene_switcher::build_saved_badge(commands, &fonts.ui);
    let left_items = row(commands, "status-left-items");
    renzora_ember::reactive::tracked::keyed_list(commands, left_items, status_snapshot_left);
    commands.entity(left_content).add_children(&[ready, saved, left_items]);
    let spacer = commands
        .spawn((
            Node { flex_grow: 1.0, min_width: Val::Px(0.0), ..default() },
            CollapseSpacer,
            renzora_ember::interaction::PASS_THROUGH,
            Name::new("status-spacer"),
        ))
        .id();

    // The language button and theme dropup: fixed elements on the right, before
    // metrics.
    let lang_picker = language_button(commands, fonts);
    let dropup = theme_dropup(commands, fonts, themes, active, theme_menu_open);

    let right_content = commands
        .spawn((
            Node {
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(14.0),
                ..default()
            },
            Name::new("status-right"),
        ))
        .id();
    renzora_ember::reactive::tracked::keyed_list(commands, right_content, status_snapshot_right);

    // Engine name + version, at the far right of the status bar.
    //
    // Somewhere it is *always* on screen, which the About modal is not — the
    // question "which build is this" comes up when reporting a bug or checking
    // whether an update landed, and both are moments where hunting through a
    // menu is friction. The status bar's right side already holds passive facts
    // (frame time, memory, GPU), so it costs no new furniture.
    //
    // `version::display()` rather than the bare constant: it says `r1-alpha7
    // (dev)` for a local build and the plain tag for a release, so a screenshot
    // of the bar answers "is this a build you shipped?" as well.
    //
    // Under the OS frame the window title says it, and that is always on screen
    // too. The web has no title bar, so it keeps this one.
    commands
        .entity(bar)
        .add_children(&[left_content, spacer, lang_picker, dropup, right_content]);
    if !renzora_shell_api::EDITOR_OS_FRAME || cfg!(target_arch = "wasm32") {
        let version = commands
            .spawn((
                Text::new(format!("Renzora {}", renzora_platform_api::version::display())),
                ui_font(&fonts.ui, 11.0),
                TextColor(rgb(text_muted())),
                bevy::text::TextLayout::no_wrap(),
                Node { flex_shrink: 0.0, ..default() },
                Collapsible::hide(collapse::VERSION),
                renzora_ember::widgets::HoverTooltip::new(renzora_platform_api::version::display()),
                Name::new("status-version"),
            ))
            .id();
        commands.entity(bar).add_child(version);
    }
    bar
}

/// The theme picker dropup in the status bar: shows the active theme and opens a
/// menu (flipped up — it's at the window bottom) of available themes; picking one
/// calls `ThemeManager::load_theme`, which the theme bridge applies + rebuilds.
fn theme_dropup(
    commands: &mut Commands,
    fonts: &EmberFonts,
    themes: &[String],
    active: &str,
    open: bool,
) -> Entity {
    let panel = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                // Flip *up* (the bar is at the window bottom) and anchor to the
                // trigger's right edge so the menu opens up-and-left, on-screen.
                bottom: Val::Percent(100.0),
                right: Val::Px(0.0),
                margin: UiRect::bottom(Val::Px(4.0)),
                flex_direction: FlexDirection::Column,
                min_width: Val::Px(160.0),
                padding: UiRect::all(Val::Px(4.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(6.0)),
                // Start open when a prior chrome instance had it open (a theme
                // switch rebuilds the chrome — see `ThemeMenuOpen`).
                display: if open { Display::Flex } else { Display::None },
                ..default()
            },
            BackgroundColor(rgb(renzora_ember::theme::popup_bg())),
            BorderColor::all(rgb(divider())),
            GlobalZIndex(600),
            renzora_ember::UiCursor::default(),
            Name::new("theme-menu"),
        ))
        .id();
    let mut rows = Vec::new();
    for name in themes {
        let n = name.clone();
        let icon = if name == active { "check" } else { "palette" };
        rows.push(menu_item(commands, fonts, icon, name, move |w| {
            if let Some(mut tm) = w.get_resource_mut::<renzora_theme::ThemeManager>() {
                tm.load_theme(&n);
            }
        }));
    }
    // Cap the height + scroll so the long theme list doesn't run off-screen.
    let content = commands
        .spawn(Node { width: Val::Percent(100.0), flex_direction: FlexDirection::Column, ..default() })
        .id();
    commands.entity(content).add_children(&rows);
    // Keyed so the list keeps its scroll position when picking a theme rebuilds
    // the whole chrome (see `ThemeMenuOpen`).
    let scroll = scroll_area_keyed(commands, content, 260.0, "status-theme-menu");
    commands.entity(panel).add_child(scroll);

    let icon = icon_text(commands, &fonts.phosphor, "palette", text_muted(), 12.0);
    let theme_label = if active.is_empty() {
        renzora_lang_api::t_or("status.theme", "Theme")
    } else {
        active.to_string()
    };
    let label = commands
        .spawn((
            Text::new(theme_label),
            ui_font(&fonts.ui, 11.0),
            TextColor(rgb(text_muted())),
        ))
        .id();
    let caret = icon_text(commands, &fonts.phosphor, "caret-up", text_muted(), 9.0);
    let trigger = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(5.0),
                padding: UiRect::axes(Val::Px(6.0), Val::Px(2.0)),
                border_radius: BorderRadius::all(Val::Px(3.0)),
                position_type: PositionType::Relative,
                flex_shrink: 0.0,
                ..default()
            },
            BackgroundColor(Color::NONE),
            UiInteraction::default(),
            Popup { panel, open },
            ThemeDropup,
            Collapsible::hide(collapse::THEME).compact(label, collapse::THEME_LABEL),
            renzora_ember::cursor_icon::HoverCursor(bevy::window::SystemCursorIcon::Pointer),
            Name::new("theme-dropup"),
        ))
        .id();
    commands.entity(trigger).add_children(&[icon, label, caret, panel]);
    trigger
}

/// The language button in the status bar: the active language's native name,
/// which opens ember's language overlay (a searchable grid of every registered
/// language). Picking one there applies and saves it, and the resulting
/// `LanguageChanged` rebuilds the chrome, this button included.
fn language_button(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let langs = renzora_lang_api::available();
    let active = renzora_lang_api::active_code();

    // The active language's native name (falls back to its code).
    let active_name = langs
        .iter()
        .find(|m| m.code == active)
        .map(|m| {
            if m.name.is_empty() {
                m.code.clone()
            } else {
                m.name.clone()
            }
        })
        .unwrap_or_else(|| {
            if active.is_empty() {
                renzora_lang_api::t("settings.row.language")
            } else {
                active.clone()
            }
        });

    let icon = icon_text(commands, &fonts.phosphor, "globe", text_muted(), 12.0);
    let label = commands
        .spawn((
            Text::new(active_name),
            ui_font(&fonts.ui, 11.0),
            TextColor(rgb(text_muted())),
        ))
        .id();
    let trigger = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(5.0),
                padding: UiRect::axes(Val::Px(6.0), Val::Px(2.0)),
                border_radius: BorderRadius::all(Val::Px(3.0)),
                flex_shrink: 0.0,
                ..default()
            },
            BackgroundColor(Color::NONE),
            UiInteraction::default(),
            renzora_ember::widgets::LanguageOverlayTrigger,
            Collapsible::hide(collapse::LANGUAGE).compact(label, collapse::LANGUAGE_LABEL),
            renzora_ember::cursor_icon::HoverCursor(bevy::window::SystemCursorIcon::Pointer),
            Name::new("language-button"),
        ))
        .id();
    commands.entity(trigger).add_children(&[icon, label]);
    trigger
}

enum StatusRow {
    Label(String, (u8, u8, u8)),
    Seg(renzora_shell_api::ShellStatusSegment),
}

/// Every status item's segments as they are now, one list per side.
///
/// Rendered once a frame by [`render_status_segments`] and written only when
/// something differs, so what the bar binds to changes when a segment does
/// and not otherwise. The bindings used to call every item's `render` (a
/// `fn(&World)`, which no binding can track) for themselves: each segment's
/// text, colour and icon rendered the whole of its side again, and as
/// untracked reads all of them ran every frame, about 30 bindings for a bar
/// whose text changes a few times a second.
#[derive(Resource, Default, PartialEq)]
pub(crate) struct StatusSegments {
    ready: Vec<renzora_shell_api::ShellStatusSegment>,
    left: Vec<renzora_shell_api::ShellStatusSegment>,
    right: Vec<renzora_shell_api::ShellStatusSegment>,
}

impl StatusSegments {
    fn side(&self, align: renzora_shell_api::ShellStatusAlign) -> &[renzora_shell_api::ShellStatusSegment] {
        use renzora_shell_api::ShellStatusAlign as A;
        match align {
            A::Ready => &self.ready,
            A::Left => &self.left,
            A::Right => &self.right,
        }
    }
}

/// Render every status item into [`StatusSegments`], writing it only when
/// the result differs. Reads the world with `&World` and writes through a
/// command rather than being exclusive, so on the usual frame, where nothing
/// changed, it queues nothing and holds up no other system.
pub(crate) fn render_status_segments(world: &World, mut commands: Commands) {
    use renzora_shell_api::ShellStatusAlign as A;
    let Some(reg) = world.get_resource::<renzora_shell_api::ShellStatusRegistry>() else {
        return;
    };
    let side = |align: A| {
        let mut items: Vec<&renzora_shell_api::ShellStatusItem> =
            reg.items.iter().filter(|i| i.align == align).collect();
        items.sort_by_key(|i| i.order);
        items.into_iter().flat_map(|it| (it.render)(world)).collect::<Vec<_>>()
    };
    let now = StatusSegments { ready: side(A::Ready), left: side(A::Left), right: side(A::Right) };
    if world.get_resource::<StatusSegments>() != Some(&now) {
        commands.insert_resource(now);
    }
}

/// Status segments for one alignment, as keyed rows.
fn status_rows(world: &Rx, align: renzora_shell_api::ShellStatusAlign) -> Vec<StatusRow> {
    world
        .get_resource::<StatusSegments>()
        .map(|s| s.side(align).iter().cloned().map(StatusRow::Seg).collect())
        .unwrap_or_default()
}

/// Segment `index` on one side, as it is now.
fn segment(world: &Rx, align: renzora_shell_api::ShellStatusAlign, index: usize) -> Option<renzora_shell_api::ShellStatusSegment> {
    match status_rows(world, align).into_iter().nth(index) {
        Some(StatusRow::Seg(s)) => Some(s),
        _ => None,
    }
}

/// The current text of segment `index` on one side: what a segment's text node
/// is bound to, so a live metric updates in place.
fn segment_text(world: &Rx, align: renzora_shell_api::ShellStatusAlign, index: usize) -> String {
    segment(world, align, index).map(|s| s.text).unwrap_or_default()
}

/// The glyph for a segment's icon name.
fn icon_glyph_text(icon: &str) -> String {
    renzora_ember::font::icon_glyph(icon)
        .unwrap_or_else(|| icon.chars().next().unwrap_or(' '))
        .to_string()
}

/// The current icon glyph of segment `index`: what its icon node is bound to.
/// The MCP item swaps `plugs` for `plugs-connected` on every client
/// connection, which with the icon hashed rebuilt the segment on every call.
fn segment_icon(world: &Rx, align: renzora_shell_api::ShellStatusAlign, index: usize) -> String {
    segment(world, align, index).map(|s| icon_glyph_text(&s.icon)).unwrap_or_default()
}

/// The current colour of segment `index`, made legible on the bar: what its
/// icon and text are bound to.
fn segment_color(world: &Rx, align: renzora_shell_api::ShellStatusAlign, index: usize) -> Color {
    let color = segment(world, align, index).map_or((0, 0, 0), |s| (s.color[0], s.color[1], s.color[2]));
    rgb(legible(color, window_bg()))
}

/// Build a keyed snapshot from a row list. `align` is the side the rows come
/// from, for segments; the Ready label passes `None`.
///
/// A segment's text, colour and icon glyph are NOT part of its row hash (only
/// whether it has an icon is, since that decides its nodes). An FPS or memory
/// readout changes several times a second, and its colour whenever it crosses
/// a threshold (the MCP item's, on every call); with them hashed each change
/// despawned and respawned the whole segment: new nodes, a new font, the bar's
/// children changed. Any spawn makes Bevy walk every UI node, so each was a
/// full re-layout of every panel. The text and colour are bound instead
/// ([`segment_text`], [`segment_color`]), so a change re-measures or recolours
/// one node and nothing else.
fn rows_snapshot(
    rows: Vec<StatusRow>,
    align: Option<renzora_shell_api::ShellStatusAlign>,
) -> renzora_ember::reactive::KeyedSnapshot {
    use std::hash::{Hash, Hasher};
    let items: Vec<(u64, u64)> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let mut k = std::collections::hash_map::DefaultHasher::new();
            i.hash(&mut k);
            let mut h = std::collections::hash_map::DefaultHasher::new();
            match r {
                StatusRow::Label(t, c) => (0u8, t, c).hash(&mut h),
                // The bar's *fraction* is quantized to whole percent before it
                // reaches the hash. It changes continuously, and every change
                // rebuilds the row — a raw f32 would despawn and respawn the
                // segment on most frames of a long job. `Busy` is not hashed at
                // all beyond its kind: it animates in place (see
                // `progress_indeterminate`), so it never needs a rebuild.
                StatusRow::Seg(s) => {
                    let bar = match s.bar {
                        None => (0u8, 0u8),
                        Some(renzora_shell_api::ShellStatusBar::Busy) => (1u8, 0u8),
                        Some(renzora_shell_api::ShellStatusBar::Fraction(f)) => {
                            (2u8, (f.clamp(0.0, 1.0) * 100.0) as u8)
                        }
                    };
                    // The priority is baked into the row's collapse rule at
                    // build time, so a change to it has to rebuild the row.
                    (1u8, s.icon.is_empty(), bar, s.action, s.priority).hash(&mut h)
                }
            }
            (k.finish(), h.finish())
        })
        .collect();
    renzora_ember::reactive::KeyedSnapshot {
        items,
        build: Box::new(move |c, f, i| status_row(c, f, &rows[i], align.map(|a| (a, i)))),
    }
}

/// The Ready label at the head of the left side. A plugin can swap the
/// "Ready" text via [`renzora_shell_api::ShellReadyStatus`] (e.g. the auto-save countdown).
/// Busy work (items aligned [`ShellStatusAlign::Ready`]) replaces it outright
/// while there is any.
///
/// [`ShellStatusAlign::Ready`]: renzora_shell_api::ShellStatusAlign::Ready
fn status_snapshot_ready(world: &Rx) -> renzora_ember::reactive::KeyedSnapshot {
    let busy = status_rows(world, renzora_shell_api::ShellStatusAlign::Ready);
    if !busy.is_empty() {
        return rows_snapshot(busy, Some(renzora_shell_api::ShellStatusAlign::Ready));
    }
    let (label, color) = world
        .get_resource::<renzora_shell_api::ShellReadyStatus>()
        .and_then(|r| r.label.clone().map(|t| (t, r.color)))
        .map(|(t, c)| (t, c.map(|c| (c[0], c[1], c[2])).unwrap_or_else(text_muted)))
        .unwrap_or_else(|| (renzora_lang_api::t_or("status.ready", "Ready"), text_muted()));
    rows_snapshot(vec![StatusRow::Label(label, color)], None)
}

/// Left side after Ready and the saved badge: the left-aligned plugin items.
fn status_snapshot_left(world: &Rx) -> renzora_ember::reactive::KeyedSnapshot {
    rows_snapshot(status_rows(world, renzora_shell_api::ShellStatusAlign::Left), Some(renzora_shell_api::ShellStatusAlign::Left))
}

/// Right side: the right-aligned metrics.
fn status_snapshot_right(world: &Rx) -> renzora_ember::reactive::KeyedSnapshot {
    rows_snapshot(status_rows(world, renzora_shell_api::ShellStatusAlign::Right), Some(renzora_shell_api::ShellStatusAlign::Right))
}

/// WCAG contrast a status segment's text must reach against the bar.
const MIN_CONTRAST: f32 = 4.5;

/// `color`, pushed toward black (on a light bar) or white (on a dark one) just
/// far enough to read against `bg`.
///
/// A plugin hands its segment a fixed RGB, and nearly every plugin picked it
/// against the dark theme: a pale green FPS counter or a light grey memory
/// readout is unreadable on the light theme's white bar. Plugins cannot see the
/// palette, so the host is the one place this can be fixed for all of them at
/// once. Mixing toward black or white keeps the hue, so a green that means "ok"
/// stays green; a color that already reads is returned untouched.
fn legible(color: (u8, u8, u8), bg: (u8, u8, u8)) -> (u8, u8, u8) {
    fn lum((r, g, b): (u8, u8, u8)) -> f32 {
        let ch = |c: u8| {
            let c = c as f32 / 255.0;
            if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * ch(r) + 0.7152 * ch(g) + 0.0722 * ch(b)
    }
    fn contrast(a: (u8, u8, u8), b: (u8, u8, u8)) -> f32 {
        let (la, lb) = (lum(a), lum(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }
    if contrast(color, bg) >= MIN_CONTRAST {
        return color;
    }
    let target = if lum(bg) > 0.5 { 0.0 } else { 255.0 };
    let mix = |c: u8, t: f32| (c as f32 + (target - c as f32) * t).round() as u8;
    let mut out = color;
    for step in 1..=10 {
        let t = step as f32 / 10.0;
        out = (mix(color.0, t), mix(color.1, t), mix(color.2, t));
        if contrast(out, bg) >= MIN_CONTRAST {
            break;
        }
    }
    out
}

/// One row of the bar. `source` is where a segment's text lives (its side and
/// index), so the text node can be bound to it rather than rebuilt with it.
fn status_row(
    commands: &mut Commands,
    fonts: &EmberFonts,
    row: &StatusRow,
    source: Option<(renzora_shell_api::ShellStatusAlign, usize)>,
) -> Entity {
    match row {
        StatusRow::Label(text, color) => commands
            .spawn((
                Text::new(text.clone()),
                ui_font(&fonts.ui, 11.0),
                TextColor(rgb(*color)),
            ))
            .id(),
        StatusRow::Seg(s) => {
            let r = commands
                .spawn(Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(4.0),
                    ..default()
                })
                .id();
            // Busy work in place of "Ready" never goes: it is the bar's answer
            // to "is the editor doing something".
            let base = match source.map(|(a, _)| a) {
                Some(renzora_shell_api::ShellStatusAlign::Right) => Some(collapse::RIGHT),
                Some(renzora_shell_api::ShellStatusAlign::Left) => Some(collapse::LEFT),
                _ => None,
            };
            if let (Some(base), Some((_, index))) = (base, source) {
                let at = base + s.priority.saturating_mul(collapse::PRIORITY_STEP) - index as i32;
                commands.entity(r).insert(Collapsible::hide(at));
            }
            if let Some(action) = s.action {
                commands.entity(r).insert((
                    UiInteraction::default(),
                    StatusSegmentAction(action),
                    renzora_ember::cursor_icon::HoverCursor(bevy::window::SystemCursorIcon::Pointer),
                ));
            }
            let mut kids = Vec::new();
            let color = legible((s.color[0], s.color[1], s.color[2]), window_bg());
            if !s.icon.is_empty() {
                let icon = commands
                    .spawn((
                        Text::new(icon_glyph_text(&s.icon)),
                        TextFont {
                            font: bevy::text::FontSource::Handle(fonts.phosphor.clone()),
                            font_size: bevy::text::FontSize::Px(12.0),
                            ..default()
                        },
                        TextColor(rgb(color)),
                    ))
                    .id();
                if let Some((align, index)) = source {
                    renzora_ember::reactive::tracked::bind_text(commands, icon, move |w| {
                        segment_icon(w, align, index)
                    });
                    renzora_ember::reactive::tracked::bind_text_color(commands, icon, move |w| {
                        segment_color(w, align, index)
                    });
                }
                kids.push(icon);
            }
            let text = commands
                .spawn((
                    Text::new(s.text.clone()),
                    ui_font(&fonts.ui, 11.0),
                    TextColor(rgb(color)),
                ))
                .id();
            if let Some((align, index)) = source {
                renzora_ember::reactive::tracked::bind_text(commands, text, move |w| {
                    segment_text(w, align, index)
                });
                renzora_ember::reactive::tracked::bind_text_color(commands, text, move |w| {
                    segment_color(w, align, index)
                });
            }
            kids.push(text);
            // Sized for a 22px-tall bar: wide enough to read as progress,
            // narrow enough that a background job doesn't push the rest of the
            // status bar around.
            match s.bar {
                None => {}
                Some(renzora_shell_api::ShellStatusBar::Busy) => kids.push(
                    renzora_ember::widgets::progress_indeterminate(commands, 70.0, 4.0),
                ),
                Some(renzora_shell_api::ShellStatusBar::Fraction(f)) => {
                    kids.push(renzora_ember::widgets::progress_sized(commands, f, 70.0, 4.0))
                }
            }
            commands.entity(r).add_children(&kids);
            r
        }
    }
}
