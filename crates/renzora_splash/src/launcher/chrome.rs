//! Window chrome: the title bar the borderless window drags by, the
//! minimize/maximize/close buttons, the eight resize zones around the edge, and
//! the click handler shared by every external link on the dashboard.
//!
//! The drag handle used to be the splash root — the whole background — because
//! the launcher had no chrome of its own to grab. The dashboard does, so
//! dragging is now the title bar's job alone; a press on a page's empty
//! background no longer picks the window up mid-scroll.

use bevy::math::CompassOctant;
use bevy::prelude::*;
use bevy::window::SystemCursorIcon;

use renzora_ember::cursor_icon::HoverCursor;
#[cfg(all(not(target_arch = "wasm32"), not(target_os = "macos")))]
use renzora_ember::font::icon_text;
use renzora_ember::font::EmberFonts;
use renzora_ember::interaction::{BLOCK, PASS_THROUGH};
use renzora_ember::reactive::tracked::bind_bg;
use renzora_ember::UiInteraction;
// Only the trailing maximize button swaps its glyph between square and restore;
// the macOS zoom dot keeps one appearance whatever the window state.
#[cfg(all(not(target_arch = "wasm32"), not(target_os = "macos")))]
use renzora_ember::reactive::tracked::bind_text;
use renzora_shell_api::window_chrome::{WindowAction, WindowActionQueue};

use super::style::*;

pub(crate) const WEBSITE_URL: &str = "https://renzora.com";
pub(crate) const YOUTUBE_URL: &str = "https://youtube.com/@renzoragame";
pub(crate) const DISCORD_URL: &str = "https://discord.gg/9UHUGUyDJv";
pub(crate) const GITHUB_URL: &str = "https://github.com/renzora/engine";

// The ABI hash and its link to the release commit that froze it used to live in
// the status strip. Both are gone: the canonical record is `releases.json` at
// the repo root, the About dialog still reports the build, and the strip was
// spending its whole left side on a hex string that reads as an error code to
// everyone who is not writing a prebuilt plugin.

#[derive(Component)]
pub(crate) struct SplashDragHandle;

#[derive(Component, Clone, Copy)]
pub(crate) enum WinBtn {
    Min,
    Max,
    Close,
}

#[derive(Component)]
pub(crate) struct SplashWinBtn(pub WinBtn);

#[derive(Component)]
pub(crate) struct SplashResizeZone(pub CompassOctant);

/// Anything that opens `url` in the system browser when pressed.
#[derive(Component, Clone)]
pub(crate) struct SplashUrl(pub String);

// ── Title bar ────────────────────────────────────────────────────────────────

/// The bar across the top: the section links on the left; the language, the
/// account and the window controls on the right;
/// and the whole bar a drag handle wherever nothing else takes the press.
///
/// Built under the OS frame too, because the tabs live here now. There the
/// window controls are left off (the system bar has its own) and
/// [`drag_handle`] already ignores the press.
pub(crate) fn build_title_bar(
    commands: &mut Commands,
    fonts: &EmberFonts,
    tabs: &[super::sections::RailEntry],
) -> Entity {
    let bar = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(TITLEBAR_H),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(32.0),
                padding: UiRect::horizontal(Val::Px(BAR_PAD)),
                ..default()
            },
            // Blocks so the press starts a window drag here rather than falling
            // through to whatever is behind the bar.
            BLOCK,
            UiInteraction::default(),
            SplashDragHandle,
            Name::new("splash-title-bar"),
        ))
        .id();

    // No mark or name: the links lead the bar. The window's own title names
    // the product, and the version is on the window title too.
    let tabs = super::sections::build_tabs(commands, fonts, tabs);

    let spacer = commands.spawn((Node { flex_grow: 1.0, ..default() }, PASS_THROUGH)).id();

    let right = commands
        .spawn((
            Node {
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(10.0),
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();
    let language = super::account::build_language_picker(commands, fonts);
    let account = super::account::build_account_row(commands, fonts);
    commands.entity(right).add_children(&[language, account]);

    // macOS leads with the window buttons; every other platform trails with
    // them. The editor's top bar makes the same choice: see
    // `renzora_shell::top_bar::build_traffic_lights`, which is the same three
    // dots for the same reason, drawn there because the two bars share no code.
    #[cfg(all(target_os = "macos", not(target_arch = "wasm32")))]
    {
        if renzora_shell_api::EDITOR_OS_FRAME {
            commands.entity(bar).add_children(&[tabs, spacer, right]);
        } else {
            let lights = build_traffic_lights(commands);
            commands.entity(bar).add_children(&[lights, tabs, spacer, right]);
        }
    }
    #[cfg(not(all(target_os = "macos", not(target_arch = "wasm32"))))]
    {
        commands.entity(bar).add_children(&[tabs, spacer, right]);
        if !renzora_shell_api::EDITOR_OS_FRAME {
            let controls = build_window_controls(commands, fonts);
            // Pulled toward the edge: the buttons' own width is their padding.
            commands.entity(controls).insert(Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(2.0),
                margin: UiRect::right(Val::Px(-12.0)),
                ..default()
            });
            commands.entity(bar).add_child(controls);
        }
    }
    bar
}

/// The splash's traffic lights. See `renzora_shell::top_bar` for why they are
/// drawn rather than asked of `NSWindow`.
///
/// A near-twin of the editor's, and deliberately not shared: the two title bars
/// have no common crate, different button components (`SplashWinBtn` against
/// `WindowBtn`) and different hover conventions, and a shared widget would have
/// to be parameterised over all of it to save thirty lines.
#[cfg(all(target_os = "macos", not(target_arch = "wasm32")))]
fn build_traffic_lights(commands: &mut Commands) -> Entity {
    const CLOSE: (u8, u8, u8) = (255, 95, 87);
    const MINIMIZE: (u8, u8, u8) = (254, 188, 46);
    const ZOOM: (u8, u8, u8) = (40, 200, 64);
    const DOT: f32 = 12.0;

    let group = commands
        .spawn((
            Node {
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(8.0),
                padding: UiRect::axes(Val::Px(12.0), Val::Px(0.0)),
                ..default()
            },
            PASS_THROUGH,
            Name::new("splash-traffic-lights"),
        ))
        .id();

    let mut dots = Vec::new();
    for (kind, color) in [
        (WinBtn::Close, CLOSE),
        (WinBtn::Min, MINIMIZE),
        (WinBtn::Max, ZOOM),
    ] {
        let btn = commands
            .spawn((
                Node {
                    width: Val::Px(DOT),
                    height: Val::Px(DOT),
                    border_radius: BorderRadius::all(Val::Px(DOT / 2.0)),
                    ..default()
                },
                BackgroundColor(c(color.0, color.1, color.2)),
                UiInteraction::default(),
                BLOCK,
                SplashWinBtn(kind),
                HoverCursor(SystemCursorIcon::Pointer),
                Name::new("splash-traffic-light"),
            ))
            .id();
        // Brightened on hover rather than glyph-revealed: the splash bar is
        // short and these sit against a dark header where a lift in luminance
        // reads more clearly than an 8px glyph would.
        bind_bg(commands, btn, move |w| {
            if is_hovered(w, btn) {
                ca(color.0, color.1, color.2, 255)
            } else {
                c(color.0, color.1, color.2)
            }
        });
        dots.push(btn);
    }
    commands.entity(group).add_children(&dots);
    group
}

// Trailing glyph buttons: every platform except native macOS, which uses the
// leading dots instead. Still built on wasm, where it yields an empty row.
#[cfg(not(all(target_os = "macos", not(target_arch = "wasm32"))))]
fn build_window_controls(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let row = commands
        .spawn((
            Node {
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                ..default()
            },
            PASS_THROUGH,
            Name::new("splash-window-controls"),
        ))
        .id();
    // Same as the editor shell's title bar: a browser tab has no OS window to
    // minimize, maximize or close, so the controls are left off rather than
    // rendered as three buttons that do nothing.
    #[cfg(not(target_arch = "wasm32"))]
    {
        let min = win_button(commands, fonts, WinBtn::Min, "minus", false);
        let max = win_button(commands, fonts, WinBtn::Max, "square", false);
        let close = win_button(commands, fonts, WinBtn::Close, "x", true);
        commands.entity(row).add_children(&[min, max, close]);
    }
    #[cfg(target_arch = "wasm32")]
    let _ = fonts;
    row
}

#[cfg(all(not(target_arch = "wasm32"), not(target_os = "macos")))]
fn win_button(
    commands: &mut Commands,
    fonts: &EmberFonts,
    kind: WinBtn,
    icon: &str,
    is_close: bool,
) -> Entity {
    let btn = commands
        .spawn((
            Node {
                width: Val::Px(36.0),
                height: Val::Px(32.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                border_radius: BorderRadius::all(Val::Px(8.0)),
                ..default()
            },
            BackgroundColor(Color::NONE),
            UiInteraction::default(),
            BLOCK,
            SplashWinBtn(kind),
            HoverCursor(SystemCursorIcon::Pointer),
            Name::new("splash-win-btn"),
        ))
        .id();
    bind_bg(commands, btn, move |w| {
        if is_hovered(w, btn) {
            if is_close {
                c(232, 17, 35)
            } else {
                panel_hover()
            }
        } else {
            Color::NONE
        }
    });
    let glyph = icon_text(commands, &fonts.phosphor, icon, ICON_MUTED, 13.0);
    commands.entity(glyph).insert(PASS_THROUGH);
    if matches!(kind, WinBtn::Max) {
        let square = renzora_ember::font::icon_glyph("square").unwrap_or('\u{E4C6}');
        let restore = renzora_ember::font::icon_glyph("arrows-in-simple").unwrap_or('\u{E4C6}');
        bind_text(commands, glyph, move |w| {
            let maxed = w
                .get_resource::<WindowActionQueue>()
                .map(|q| q.maximized)
                .unwrap_or(false);
            (if maxed { restore } else { square }).to_string()
        });
    }
    commands.entity(btn).add_child(glyph);
    btn
}

// ── Resize zones ─────────────────────────────────────────────────────────────

pub(crate) fn build_resize_zones(commands: &mut Commands, root: Entity) {
    let t = Val::Px(8.0);
    let cz = Val::Px(16.0);
    let edges: [(CompassOctant, Edge); 8] = [
        (CompassOctant::North, Edge::horiz_top(t)),
        (CompassOctant::South, Edge::horiz_bottom(t)),
        (CompassOctant::West, Edge::vert_left(t)),
        (CompassOctant::East, Edge::vert_right(t)),
        (CompassOctant::NorthWest, Edge::corner(true, true, cz)),
        (CompassOctant::NorthEast, Edge::corner(false, true, cz)),
        (CompassOctant::SouthWest, Edge::corner(true, false, cz)),
        (CompassOctant::SouthEast, Edge::corner(false, false, cz)),
    ];
    for (octant, e) in edges {
        let cursor = resize_cursor(octant);
        let zone = commands
            .spawn((
                e.into_node(),
                BackgroundColor(Color::NONE),
                GlobalZIndex(560),
                UiInteraction::default(),
                // Or a drag from an edge starts an OS *move* as well as a resize.
                BLOCK,
                SplashResizeZone(octant),
                HoverCursor(cursor),
                Name::new("splash-resize"),
            ))
            .id();
        commands.entity(root).add_child(zone);
    }
}

struct Edge {
    left: Val,
    right: Val,
    top: Val,
    bottom: Val,
    width: Val,
    height: Val,
}
impl Edge {
    fn horiz_top(t: Val) -> Self {
        Self { left: Val::Px(16.0), right: Val::Px(16.0), top: Val::Px(0.0), bottom: Val::Auto, width: Val::Auto, height: t }
    }
    fn horiz_bottom(t: Val) -> Self {
        Self { left: Val::Px(16.0), right: Val::Px(16.0), top: Val::Auto, bottom: Val::Px(0.0), width: Val::Auto, height: t }
    }
    fn vert_left(t: Val) -> Self {
        Self { left: Val::Px(0.0), right: Val::Auto, top: Val::Px(16.0), bottom: Val::Px(16.0), width: t, height: Val::Auto }
    }
    fn vert_right(t: Val) -> Self {
        Self { left: Val::Auto, right: Val::Px(0.0), top: Val::Px(16.0), bottom: Val::Px(16.0), width: t, height: Val::Auto }
    }
    fn corner(left_side: bool, top_side: bool, cz: Val) -> Self {
        Self {
            left: if left_side { Val::Px(0.0) } else { Val::Auto },
            right: if left_side { Val::Auto } else { Val::Px(0.0) },
            top: if top_side { Val::Px(0.0) } else { Val::Auto },
            bottom: if top_side { Val::Auto } else { Val::Px(0.0) },
            width: cz,
            height: cz,
        }
    }
    fn into_node(self) -> Node {
        Node {
            position_type: PositionType::Absolute,
            left: self.left,
            right: self.right,
            top: self.top,
            bottom: self.bottom,
            width: self.width,
            height: self.height,
            ..default()
        }
    }
}

fn resize_cursor(octant: CompassOctant) -> SystemCursorIcon {
    match octant {
        CompassOctant::North | CompassOctant::South => SystemCursorIcon::NsResize,
        CompassOctant::East | CompassOctant::West => SystemCursorIcon::EwResize,
        CompassOctant::NorthWest | CompassOctant::SouthEast => SystemCursorIcon::NwseResize,
        CompassOctant::NorthEast | CompassOctant::SouthWest => SystemCursorIcon::NeswResize,
    }
}

// ── Interaction systems ──────────────────────────────────────────────────────

pub(crate) fn window_btn_click(
    q: Query<(&UiInteraction, &SplashWinBtn), Changed<UiInteraction>>,
    queue: Option<ResMut<WindowActionQueue>>,
) {
    let Some(mut queue) = queue else { return };
    for (interaction, btn) in &q {
        if *interaction != UiInteraction::Pressed {
            continue;
        }
        queue.push(match btn.0 {
            WinBtn::Min => WindowAction::Minimize,
            WinBtn::Max => WindowAction::ToggleMaximize,
            WinBtn::Close => WindowAction::Close,
        });
    }
}

pub(crate) fn drag_handle(
    q: Query<&UiInteraction, (With<SplashDragHandle>, Changed<UiInteraction>)>,
    queue: Option<ResMut<WindowActionQueue>>,
) {
    let Some(mut queue) = queue else { return };
    // The OS frame's own title bar moves the window.
    if renzora_shell_api::EDITOR_OS_FRAME {
        return;
    }
    if q.iter().any(|i| *i == UiInteraction::Pressed) {
        queue.push(WindowAction::StartDrag);
    }
}

pub(crate) fn resize_zone_click(
    q: Query<(&UiInteraction, &SplashResizeZone), Changed<UiInteraction>>,
    queue: Option<ResMut<WindowActionQueue>>,
) {
    let Some(mut queue) = queue else { return };
    for (interaction, zone) in &q {
        if *interaction == UiInteraction::Pressed {
            queue.push(WindowAction::StartResize(zone.0));
        }
    }
}

pub(crate) fn url_click(q: Query<(&UiInteraction, &SplashUrl), Changed<UiInteraction>>) {
    for (interaction, url) in &q {
        if *interaction == UiInteraction::Pressed {
            open_url(&url.0);
        }
    }
}

pub(crate) fn open_url(url: &str) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        #[cfg(target_os = "windows")]
        let _ = std::process::Command::new("cmd").args(["/C", "start", "", url]).spawn();
        #[cfg(target_os = "macos")]
        let _ = std::process::Command::new("open").arg(url).spawn();
        #[cfg(all(unix, not(target_os = "macos")))]
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = url;
    }
}
