//! Play focus: while a game runs in the Game panel, the panel is the whole
//! workspace.
//!
//! Pressing Play with Embed Game in Editor on sets the active workspace's
//! layout aside, shows the Game panel on its own, and closes the bottom dock.
//! When the game ends, however it ends (Stop, its window closing, a crash),
//! the layout and the bottom dock come back exactly as they were. The top bar
//! stays, so Stop is always one click away.
//!
//! **The layout is never saved while focused.** Layout saving
//! (`persist_dock_layout`) writes the live dock tree to `layout.json`; written
//! now, the game-only tree would replace the user's layout for good, and an
//! editor closed or crashed mid-play would come back with nothing but a Game
//! tab. So saving waits ([`PlayFocus::active`]), and the restore marks the dock
//! changed so the real layout is written as usual afterwards.
//!
//! **A workspace switched to during play is left alone.** Switching stores the
//! live tree into the workspace being left, which here is the game-only one.
//! The set-aside tree belongs to that workspace, so the restore writes it back
//! into its slot rather than over whichever workspace is open by then.

use bevy::prelude::*;
use renzora_ember::dock::{Dock, DockDirty, DockTree};
use renzora_ember::font::{glyph, ui_font};
use renzora_ember::interaction::PASS_THROUGH;
use renzora_ember::theme::{play_green, rgb, text_muted, text_primary};
use renzora_ember::widgets::CHIP_RADIUS;
use renzora_ember::UiInteraction;

use crate::bottom_dock::BottomDock;
use crate::ShellLayouts;

/// The top bar's play controls while focused: what is playing on the left,
/// Restart and Stop in the middle, the editor's tools (the companion) on the
/// right. Replaces the editor's own top-bar contents, which are put away,
/// rather than leaving a lone Stop in the corner of an empty editor bar.
#[derive(Component)]
pub(crate) struct PlaySessionBar;

#[derive(Component, Clone, Copy, PartialEq)]
pub(crate) enum PlaySessionBtn {
    Restart,
    Stop,
}

/// Restart was pressed: the game is stopped, then started again once it is
/// gone. Play focus holds through the gap, so the editor does not flash back
/// to the full workspace between the two.
#[derive(Resource, Default)]
pub(crate) struct RestartPending(bool);

/// Build the play bar, a child of the top bar, hidden until a game has the
/// workspace.
pub(crate) fn build_play_session(commands: &mut Commands, font: &bevy::text::FontSource) -> Entity {
    let bar = commands
        .spawn((
            // Over the whole bar rather than in its row, so the buttons sit in
            // the true middle whatever the bar's right end still holds (the
            // window buttons, when the editor draws them). Pass-through, so
            // those stay clickable underneath.
            Node {
                display: Display::None,
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                right: Val::Px(0.0),
                top: Val::Px(0.0),
                bottom: Val::Px(0.0),
                padding: UiRect::horizontal(Val::Px(12.0)),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                ..default()
            },
            PASS_THROUGH,
            PlaySessionBar,
            Name::new("play-session"),
        ))
        .id();

    // Left third: what is playing. A dot in the play green, then the project.
    let left = commands
        .spawn((
            Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), align_items: AlignItems::Center, column_gap: Val::Px(6.0), ..default() },
            PASS_THROUGH,
        ))
        .id();
    let dot = glyph(commands, "play", play_green(), 12.0);
    commands.entity(dot).insert(PASS_THROUGH);
    let label = commands
        .spawn((Text::new(""), ui_font(font, 11.0), TextColor(rgb(text_muted())), PASS_THROUGH))
        .id();
    renzora_ember::reactive::tracked::bind_text(commands, label, |w| {
        let name = w
            .get_resource::<renzora_project_api::CurrentProject>()
            .map(|p| p.config.name.clone())
            .unwrap_or_default();
        if name.is_empty() {
            renzora_lang_api::t("play.session.playing")
        } else {
            format!("{}  ·  {name}", renzora_lang_api::t("play.session.playing"))
        }
    });
    commands.entity(left).add_children(&[dot, label]);

    // Middle: Restart and Stop, side by side.
    let middle = commands
        .spawn((Node { align_items: AlignItems::Center, column_gap: Val::Px(6.0), ..default() }, PASS_THROUGH))
        .id();
    let restart = session_button(commands, font, PlaySessionBtn::Restart, "arrow-counter-clockwise", text_primary(), "play.session.restart");
    let stop = session_button(commands, font, PlaySessionBtn::Stop, "stop", (232, 80, 80), "common.stop");
    commands.entity(middle).add_children(&[restart, stop]);

    // Right third: the editor's tools (the companion's button), which stay
    // useful while playing: the profiler and the debug probes live there. The
    // same width as the left third, so the buttons sit in the true middle.
    let right = commands
        .spawn((
            Node {
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                justify_content: JustifyContent::FlexEnd,
                align_items: AlignItems::Center,
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();
    let tools = crate::top_bar::build_shell_actions(commands, true);
    commands.entity(right).add_child(tools);
    commands.entity(bar).add_children(&[left, middle, right]);
    bar
}

/// One of the bar's buttons: a glyph and a label in a pill that brightens on
/// hover.
fn session_button(
    commands: &mut Commands,
    font: &bevy::text::FontSource,
    which: PlaySessionBtn,
    icon: &str,
    icon_color: (u8, u8, u8),
    label_key: &str,
) -> Entity {
    let btn = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                column_gap: Val::Px(5.0),
                padding: UiRect::axes(Val::Px(10.0), Val::Px(3.0)),
                border_radius: BorderRadius::all(Val::Px(CHIP_RADIUS)),
                ..default()
            },
            BackgroundColor(SESSION_BUTTON_FILL),
            UiInteraction::default(),
            which,
            renzora_ember::cursor_icon::HoverCursor(bevy::window::SystemCursorIcon::Pointer),
            Name::new("play-session-button"),
        ))
        .id();
    let g = glyph(commands, icon, icon_color, 13.0);
    commands.entity(g).insert(PASS_THROUGH);
    let label = commands
        .spawn((
            Text::new(renzora_lang_api::t(label_key)),
            ui_font(font, 11.0),
            TextColor(rgb(text_primary())),
            PASS_THROUGH,
        ))
        .id();
    commands.entity(btn).add_children(&[g, label]);
    // Darker than the bar, so the two buttons read as solid controls set into
    // it; hover lifts them a little, a press a little more.
    renzora_ember::reactive::tracked::bind_bg(commands, btn, move |w| match w.get::<UiInteraction>(btn) {
        Some(UiInteraction::Pressed) => Color::srgba(0.0, 0.0, 0.0, 0.25),
        Some(UiInteraction::Hovered) => Color::srgba(0.0, 0.0, 0.0, 0.40),
        _ => SESSION_BUTTON_FILL,
    });
    btn
}

/// The play bar buttons' resting fill.
const SESSION_BUTTON_FILL: Color = Color::srgba(0.0, 0.0, 0.0, 0.55);

/// Stop and Restart: ask Play mode, the same way the Play button does.
pub(crate) fn play_session_clicks(
    btns: Query<(&UiInteraction, &PlaySessionBtn), Changed<UiInteraction>>,
    play_mode: Option<ResMut<renzora_project_api::PlayModeState>>,
    mut restart: ResMut<RestartPending>,
) {
    let Some(mut pm) = play_mode else { return };
    for (interaction, which) in &btns {
        if *interaction != UiInteraction::Pressed {
            continue;
        }
        pm.request_stop = true;
        if *which == PlaySessionBtn::Restart {
            restart.0 = true;
        }
    }
}

/// The second half of Restart: once the stopped game is gone, start it again.
pub(crate) fn finish_restart(
    mut restart: ResMut<RestartPending>,
    play_mode: Option<ResMut<renzora_project_api::PlayModeState>>,
) {
    let Some(mut pm) = play_mode else { return };
    if restart.0 && !pm.game_launched && !pm.request_stop {
        pm.request_play = true;
        // The same scene as the run being restarted, not the boot scene.
        pm.play_scene = pm.playing_scene.clone();
        restart.0 = false;
    }
}

/// Put away the chrome around the Game panel while focused: every dock tab bar
/// (the Game tab's own included) and the status bar. The bottom dock's strip
/// is handled where it is drawn (`sync_collapsed_bottom_bar`), since that
/// system sets its display every frame.
///
/// Tab bars are rebuilt whenever the dock is, arriving shown, so this checks
/// them every frame while focused rather than once. Leaving focus rebuilds the
/// dock, which brings them back; the status bar is put back here.
///
/// In the top bar only Play and Stop stay (and the window's own buttons, when
/// the editor draws them): the menu, quick actions and scene switcher on the
/// left, the workspace ribbon in the middle, and the plugin buttons on the
/// right are put away. The update chip hides itself (its display is reactive,
/// see `build_update_chip`).
#[allow(clippy::type_complexity)]
pub(crate) fn hide_chrome(
    focus: Res<PlayFocus>,
    mut tab_bars: Query<&mut Node, (With<renzora_ember::dock::components::DockTabBar>, Without<crate::status_bar::ChromeBar>)>,
    mut bars: Query<(&mut Node, &crate::status_bar::ChromeBar), Without<renzora_ember::dock::components::DockTabBar>>,
    mut named: Query<
        (Entity, &Name, &mut Node),
        (
            Without<renzora_ember::dock::components::DockTabBar>,
            Without<crate::status_bar::ChromeBar>,
            Without<PlaySessionBar>,
        ),
    >,
    mut session: Query<
        &mut Node,
        (
            With<PlaySessionBar>,
            Without<renzora_ember::dock::components::DockTabBar>,
            Without<crate::status_bar::ChromeBar>,
        ),
    >,
    mut was: Local<bool>,
    mut top_bar_parts: Local<Vec<Entity>>,
) {
    /// The top bar's pieces that go, by the names `top_bar` gives them. The
    /// Play button goes too: the play bar's own Stop stands in for it.
    const TOP_BAR_PARTS: [&str; 4] = ["top-left", "top-center", "top-bar-actions", "play-group"];

    let on = focus.active();
    if !on && !*was {
        return;
    }
    let entering = on && !*was;
    *was = on;
    if entering {
        *top_bar_parts = named
            .iter()
            .filter(|(_, name, _)| TOP_BAR_PARTS.contains(&name.as_str()))
            .map(|(e, ..)| e)
            .collect();
    }
    if on {
        for mut node in &mut tab_bars {
            if node.display != Display::None {
                node.display = Display::None;
            }
        }
    }
    let want = if on { Display::None } else { Display::Flex };
    for (mut node, bar) in &mut bars {
        if matches!(bar, crate::status_bar::ChromeBar::Status) && node.display != want {
            node.display = want;
        }
    }
    for &e in top_bar_parts.iter() {
        if let Ok((_, _, mut node)) = named.get_mut(e) {
            if node.display != want {
                node.display = want;
            }
        }
    }
    if !on {
        top_bar_parts.clear();
    }
    let shown = if on { Display::Flex } else { Display::None };
    for mut node in &mut session {
        if node.display != shown {
            node.display = shown;
        }
    }
}

/// Size the editor window so the game fills the area under the play bar.
///
/// The game keeps its own aspect ratio (a 480 x 270 pixel-art game is 16:9),
/// so an area of any other shape shows black strips beside or above it. On
/// entering play focus the window is fitted: same width, and the height of the
/// play bar plus the game's aspect at that width; when that would be taller
/// than the window already is, the width shrinks instead, so it never grows.
/// A maximized editor is un-maximized for the fit. On leaving, the window goes
/// back to the size it had, maximized again if it was.
///
/// Skipped when the game stretches to fill whatever it is given
/// (`aspect_mode = "expand"`), since it shows no strips at any shape.
#[allow(clippy::type_complexity)]
pub(crate) fn fit_window_to_game(
    focus: Res<PlayFocus>,
    project: Option<Res<renzora_project_api::CurrentProject>>,
    mut windows: Query<(&mut Window, &bevy::window::RawHandleWrapper), With<bevy::window::PrimaryWindow>>,
    bars: Query<(&bevy::ui::ComputedNode, &crate::status_bar::ChromeBar)>,
    mut saved: Local<Option<(UVec2, bool)>>,
) {
    let Ok((mut window, handle)) = windows.single_mut() else { return };
    match (focus.active(), saved.is_some()) {
        (true, false) => {
            let Some(aspect) = project.as_deref().and_then(game_aspect) else { return };
            let bar = bars
                .iter()
                .find(|(_, b)| matches!(b, crate::status_bar::ChromeBar::Top))
                .map(|(node, _)| node.size().y.round() as u32)
                .unwrap_or(0);
            let size = window.physical_size();
            let maximized = is_maximized(handle);
            *saved = Some((size, maximized));
            let Some(fit) = fitted_size(size, bar, aspect) else { return };
            if maximized {
                window.set_maximized(false);
                window.position = bevy::window::WindowPosition::Centered(bevy::window::MonitorSelection::Current);
            }
            window.resolution.set_physical_resolution(fit.x, fit.y);
        }
        (false, true) => {
            let Some((size, maximized)) = saved.take() else { return };
            window.resolution.set_physical_resolution(size.x, size.y);
            if maximized {
                window.set_maximized(true);
            }
        }
        _ => {}
    }
}

/// The game's aspect ratio (width over height) as the project draws it, or
/// `None` when the game fills any shape and so needs no fitting.
fn game_aspect(project: &renzora_project_api::CurrentProject) -> Option<f32> {
    use renzora_project_api::{AspectMode, StretchMode};
    let cfg = &project.config;
    let (w, h) = match cfg.viewport.stretch_mode {
        StretchMode::Viewport => {
            if cfg.viewport.aspect_mode == AspectMode::Expand {
                return None;
            }
            (cfg.viewport.width as f32, cfg.viewport.height as f32)
        }
        StretchMode::Disabled => (cfg.window.width as f32, cfg.window.height as f32),
    };
    (w > 0.0 && h > 0.0).then_some(w / h)
}

/// The window size whose area below a `bar`-tall strip has `aspect`, never
/// larger than `size` in either direction. `None` when it already fits.
fn fitted_size(size: UVec2, bar: u32, aspect: f32) -> Option<UVec2> {
    let (w, h) = (size.x as f32, size.y as f32);
    let bar = bar as f32;
    let tall = bar + w / aspect;
    let fit = if tall <= h {
        Vec2::new(w, tall)
    } else {
        Vec2::new((h - bar).max(1.0) * aspect, h)
    };
    let fit = fit.round().as_uvec2().max(UVec2::ONE);
    (fit != size).then_some(fit)
}

/// Whether the OS has the editor window maximized. Bevy cannot say (winit
/// offers no getter), and the shell's own mirror of it misses a maximize made
/// with the OS title bar, so Windows is asked directly. Embedding, and so play
/// focus, is Windows-only.
fn is_maximized(handle: &bevy::window::RawHandleWrapper) -> bool {
    #[cfg(target_os = "windows")]
    {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn IsZoomed(hwnd: isize) -> i32;
        }
        if let raw_window_handle::RawWindowHandle::Win32(win) = handle.get_window_handle() {
            // SAFETY: `IsZoomed` only reads, and fails harmlessly on a stale handle.
            return unsafe { IsZoomed(win.hwnd.get()) } != 0;
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = handle;
    false
}

#[cfg(test)]
mod tests {
    use super::fitted_size;
    use bevy::math::UVec2;

    #[test]
    fn a_wide_window_narrows_and_a_tall_one_shortens() {
        let aspect = 16.0 / 9.0;
        // Too wide for its height: the width shrinks to the game's shape.
        assert_eq!(fitted_size(UVec2::new(1600, 834), 34, aspect), Some(UVec2::new(1422, 834)));
        // Taller than it needs: the height shrinks.
        assert_eq!(fitted_size(UVec2::new(1280, 1000), 34, aspect), Some(UVec2::new(1280, 754)));
        // Already exact: nothing to do.
        assert_eq!(fitted_size(UVec2::new(1280, 754), 34, aspect), None);
    }
}

/// The Game panel's dock id (`renzora_viewport::game_panel::GAME_PANEL_ID`).
const GAME_PANEL_ID: &str = "game";

/// What play focus set aside, so it can be put back.
#[derive(Resource, Default)]
pub(crate) struct PlayFocus {
    saved: Option<Saved>,
}

struct Saved {
    /// The workspace whose layout was set aside, by index.
    workspace: usize,
    tree: DockTree,
    bottom_open: bool,
}

impl PlayFocus {
    /// Whether the editor is showing the game alone right now.
    pub(crate) fn active(&self) -> bool {
        self.saved.is_some()
    }
}

/// Run condition for [`hide_chrome`] and [`fit_window_to_game`]: focus is on,
/// or has just turned on or off. Both act only while it is on or on the frame
/// it leaves, and leaving is a write to [`PlayFocus`].
pub(crate) fn play_focus_live(focus: Res<PlayFocus>) -> bool {
    focus.active() || focus.is_changed()
}

/// Whether the running game is in the Game panel: a game is running, and it
/// was started embedded. Embedding exists on Windows only; elsewhere the game
/// has its own window and the editor's layout has no reason to change.
fn game_embedded(world: &World) -> bool {
    cfg!(target_os = "windows")
        && world
            .get_resource::<renzora_project_api::PlayModeState>()
            .is_some_and(|p| p.game_launched)
        && world
            .get_resource::<renzora_editor_framework::EditorSettings>()
            .is_some_and(|s| s.embed_game)
}

/// Enter play focus when an embedded game starts, leave it when it ends.
pub(crate) fn play_focus(world: &mut World) {
    // Before the editor's shell is up (the splash, the first frames) there is
    // no dock to change.
    if !(world.contains_resource::<Dock>()
        && world.contains_resource::<ShellLayouts>()
        && world.contains_resource::<BottomDock>()
        && world.contains_resource::<DockDirty>())
    {
        return;
    }
    // Held through a Restart's gap between the old game and the new one.
    let want = game_embedded(world) || world.get_resource::<RestartPending>().is_some_and(|r| r.0);
    let active = world.resource::<PlayFocus>().active();
    if want == active {
        return;
    }
    if want {
        let workspace = world.resource::<ShellLayouts>().active;
        let tree = std::mem::replace(&mut world.resource_mut::<Dock>().tree, DockTree::leaf(GAME_PANEL_ID));
        let bottom_open = std::mem::replace(&mut world.resource_mut::<BottomDock>().open, false);
        world.resource_mut::<PlayFocus>().saved = Some(Saved { workspace, tree, bottom_open });
    } else {
        let Some(saved) = world.resource_mut::<PlayFocus>().saved.take() else { return };
        if world.resource::<ShellLayouts>().active == saved.workspace {
            world.resource_mut::<Dock>().tree = saved.tree;
        } else if let Some(slot) = world.resource_mut::<ShellLayouts>().layouts.get_mut(saved.workspace) {
            slot.1 = saved.tree;
        }
        world.resource_mut::<BottomDock>().open = saved.bottom_open;
        // `hide_chrome` put away every dock tab bar, the bottom panel's
        // included, and nothing puts one back: the main dock's come back
        // because the rebuild below spawns them anew. The bottom panel is a
        // separate tree with its own flag, so without this it reopened with
        // its contents and no tabs.
        if let Some(mut fixed) = world.get_resource_mut::<renzora_ember::dock::FixedDock>() {
            fixed.dirty = true;
        }
    }
    world.resource_mut::<DockDirty>().0 = true;
}
