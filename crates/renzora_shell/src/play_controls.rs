//! The top bar's Play control: one button that starts the game, and stops it,
//! and a caret beside it for *which scene* the game starts in.
//!
//! Play starts the boot scene, as the shipped game does. The caret's menu also
//! offers the scene open in the editor, so a level can be played on its own
//! without making it the boot scene (which is a project setting, and wrong to
//! change just to try something). The scenes dropdown has the same per scene.
//!
//! The caret used to choose where Play ran (viewport, window, VR headset, or a
//! "Scripts" simulate mode). Four answers to "where does my game run" was three
//! too many, and the in-editor ones let a slow game slow the editor. The game
//! now always runs as its own process; see `renzora_viewport::play_mode`.
//!
//! The caret also offers Simulate, which is not a way to run the game: it runs
//! physics on the scene being edited, inside the editor, and Stop puts the
//! scene back. Play reads Stop while it runs.

use bevy::prelude::*;
use bevy::ui::BackgroundGradient;

use renzora_ember::font::{glyph, ui_font};
use renzora_ember::interaction::PASS_THROUGH;
use renzora_ember::theme::{play_green, rgb, text_muted, text_primary};
use renzora_ember::widgets::{chip_border, chip_gradient, CHIP_RADIUS};
use renzora_ember::UiInteraction;

/// The Play button, in the top bar's right zone just ahead of the Marketplace.
/// It sits in the top bar rather than the viewport's tool strip because running
/// the game is not a viewport action, and this bar is on screen in every
/// workspace. It led the left zone until the scene switcher took that spot:
/// the left end says what you are editing, the right end runs and ships it.
pub(crate) fn build_play_group(commands: &mut Commands, font: &bevy::text::FontSource) -> Entity {
    let play = build_play_button(commands, font);
    let caret = build_play_caret(commands);
    let group = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                // Joined: Play and its caret are one split button. No margin of
                // its own: the top bar's right zone spaces every chip the same,
                // and an extra 6px here set Play further from the Marketplace
                // than the Marketplace is from the update chip.
                column_gap: Val::Px(0.0),
                ..default()
            },
            Name::new("play-group"),
        ))
        .id();
    commands.entity(group).add_children(&[play, caret]);
    group
}

/// The caret beside Play, which opens the choice of scene to play.
#[derive(Component)]
pub(crate) struct TopBarPlayCaret;

/// The right half of the split button: square on its left where it meets Play,
/// rounded on its right, and no left border, so Play's right border is the one
/// line between the two.
fn build_play_caret(commands: &mut Commands) -> Entity {
    let btn = commands
        .spawn((
            Node {
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                align_self: AlignSelf::Stretch,
                padding: UiRect::horizontal(Val::Px(4.0)),
                border: UiRect { left: Val::Px(0.0), right: Val::Px(1.0), top: Val::Px(1.0), bottom: Val::Px(1.0) },
                border_radius: BorderRadius::right(Val::Px(CHIP_RADIUS)),
                ..default()
            },
            BackgroundColor(Color::NONE),
            BackgroundGradient::default(),
            BorderColor::all(Color::NONE),
            UiInteraction::default(),
            renzora_ember::UiCursor::default(),
            TopBarPlayCaret,
            renzora_ember::cursor_icon::HoverCursor(bevy::window::SystemCursorIcon::Pointer),
            Name::new("top-bar-play-caret"),
        ))
        .id();
    let icon = glyph(commands, "caret-down", text_primary(), 11.0);
    commands.entity(icon).insert(PASS_THROUGH);
    commands.entity(btn).add_child(icon);
    btn
}

/// The scene the editor has open, project relative. Falls back to the boot
/// scene when nothing has been opened yet.
fn open_scene(project: &renzora_project_api::CurrentProject) -> String {
    project
        .config
        .editor_last_scene
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| project.config.main_scene.clone())
}

/// Ask Play to start the game in `scene` rather than the boot scene.
pub(crate) fn request_play_scene(world: &mut World, scene: String) {
    if let Some(mut pm) = world.get_resource_mut::<renzora_project_api::PlayModeState>() {
        pm.play_scene = Some(scene);
        pm.request_play = true;
    }
}

/// The caret's press, and where it is on screen to open the menu under it.
type CaretPress<'w, 's> = Query<
    'w,
    's,
    (&'static UiInteraction, &'static renzora_ember::UiCursor, &'static bevy::ui::ComputedNode),
    (Changed<UiInteraction>, With<TopBarPlayCaret>),
>;

/// Open the caret's menu under it, its right edge on the caret's: play the
/// game (from the boot scene), or play the scene that is open.
pub(crate) fn play_caret_click(
    carets: CaretPress,
    windows: Query<&Window>,
    fonts: Option<Res<renzora_ember::font::EmberFonts>>,
    project: Option<Res<renzora_project_api::CurrentProject>>,
    mut commands: Commands,
) {
    let Some((_, rcp, cn)) = carets.iter().find(|(i, ..)| **i == UiInteraction::Pressed) else { return };
    let (Some(fonts), Some(project)) = (fonts, project) else { return };
    let Some((win_w, cursor)) = windows.iter().find_map(|w| w.cursor_position().map(|c| (w.width(), c))) else {
        return;
    };
    let rect = renzora_ember::widgets::trigger_rect(cursor, rcp, cn);
    let (menu, root) = renzora_ember::widgets::screen_menu_parts(&mut commands, rect.min.x, rect.max.y + 2.0);
    // The button sits at the top bar's right end, so the menu opens leftward
    // from it rather than hanging past it toward the window's edge.
    let right = (win_w - rect.max.x).max(0.0);
    commands.queue(move |w: &mut World| {
        if let Some(mut node) = w.get_mut::<Node>(root) {
            node.left = Val::Auto;
            node.right = Val::Px(right);
        }
    });

    let scene = open_scene(&project);
    let items = [
        renzora_ember::widgets::menu_item(&mut commands, &fonts, "play", &renzora_lang_api::t_or("play.game", "Play Game"), |w| {
            if let Some(mut pm) = w.get_resource_mut::<renzora_project_api::PlayModeState>() {
                pm.request_play = true;
            }
        }),
        renzora_ember::widgets::menu_item(
            &mut commands,
            &fonts,
            "play-circle",
            &renzora_lang_api::t_or("play.current_scene", "Play Current Scene"),
            move |w| request_play_scene(w, scene.clone()),
        ),
        // Physics on the scene being edited, in the editor; Stop restores it.
        renzora_ember::widgets::menu_item(&mut commands, &fonts, "atom", &renzora_lang_api::t("common.simulate"), |w| {
            if let Some(mut pm) = w.get_resource_mut::<renzora_project_api::PlayModeState>() {
                pm.request_simulate = true;
            }
        }),
    ];
    commands.entity(menu).add_children(&items);
}

/// Whether Play currently reads Stop: the game is running, or the editor is
/// simulating. Either way a press stops it.
fn stoppable(
    runtime: &Option<Res<renzora_viewport::external_runtime::ExternalRuntime>>,
    play_mode: Option<&renzora_project_api::PlayModeState>,
) -> bool {
    runtime.as_ref().is_some_and(|r| r.is_alive()) || play_mode.is_some_and(|p| p.is_simulating())
}

/// The caret takes the Play chip's colours, and goes while the game runs or
/// the editor simulates: there is nothing to choose while Play reads Stop.
pub(crate) fn update_play_caret(
    runtime: Option<Res<renzora_viewport::external_runtime::ExternalRuntime>>,
    play_mode: Option<Res<renzora_project_api::PlayModeState>>,
    theme: Option<Res<renzora_theme::ThemeManager>>,
    mut carets: Query<(&mut Node, &mut BackgroundGradient, &mut BorderColor, &UiInteraction), With<TopBarPlayCaret>>,
) {
    let Some(theme) = theme else { return };
    let [r, g, b, _] = theme.active_theme.semantic.success.to_array();
    let color = Color::srgb_u8(r, g, b);
    let running = stoppable(&runtime, play_mode.as_deref());
    for (mut node, mut bg, mut edge, interaction) in &mut carets {
        let display = if running { Display::None } else { Display::Flex };
        if node.display != display {
            node.display = display;
        }
        let hot = *interaction != UiInteraction::None;
        let want = chip_gradient(color, hot);
        if *bg != want {
            *bg = want;
        }
        let want = chip_border(color, hot);
        if *edge != want {
            *edge = want;
        }
    }
}

/// The Play / Stop button (icon + text).
#[derive(Component)]
pub(crate) struct TopBarPlayBtn;
/// The play button's phosphor glyph (swaps play ↔ stop with state).
#[derive(Component)]
pub(crate) struct TopBarPlayIcon;
/// The play button's "Play" / "Stop" text label.
#[derive(Component)]
pub(crate) struct TopBarPlayLabel;

/// Build the top-bar Play button: a phosphor glyph + a "Play" label in one
/// clickable pill. The glyph + label live as `PASS_THROUGH` children so the
/// hover/click lands on the parent (where `UiInteraction` lives).
///
/// Shaped exactly like the Marketplace chip beside it (`top_bar`'s
/// `shell_action_button`): the same padding, rounding, glyph size, gradient
/// and a primary-coloured label, with only the hue telling them apart. Side by
/// side, a square green chip with green text next to a round violet one with
/// white text read as two unrelated controls.
fn build_play_button(commands: &mut Commands, font: &bevy::text::FontSource) -> Entity {
    let btn = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(5.0),
                padding: UiRect::axes(Val::Px(8.0), Val::Px(3.0)),
                border: UiRect::all(Val::Px(1.0)),
                // Square on the right, where the caret joins it.
                border_radius: BorderRadius::left(Val::Px(CHIP_RADIUS)),
                ..default()
            },
            BackgroundColor(Color::NONE),
            BackgroundGradient::default(),
            BorderColor::all(Color::NONE),
            UiInteraction::default(),
            TopBarPlayBtn,
            renzora_ember::cursor_icon::HoverCursor(bevy::window::SystemCursorIcon::Pointer),
            Name::new("top-bar-play"),
        ))
        .id();
    let icon = glyph(commands, "play", play_green(), 14.0);
    commands
        .entity(icon)
        .insert((TopBarPlayIcon, PASS_THROUGH));
    let label = commands
        .spawn((
            Text::new(renzora_lang_api::t("common.play")),
            ui_font(font, 11.0),
            TextColor(rgb(text_primary())),
            TopBarPlayLabel,
            PASS_THROUGH,
        ))
        .id();
    commands.entity(btn).add_children(&[icon, label]);
    btn
}

/// Whether any global (autoload) scene supplies a camera.
///
/// The Play gate asks "is there a scene camera", and until now asked it of the
/// *live world*. Global scenes don't load until Play, so a project whose only
/// camera lives in one could never start: the camera isn't there to open the
/// gate, and the gate is what would load it.
///
/// Answered from the scene files rather than the world, since that is the only
/// place the information exists while editing.
#[derive(Resource, Default)]
pub(crate) struct GlobalSceneHasCamera(bool);

/// Recompute [`GlobalSceneHasCamera`] when the autoload list changes.
///
/// A substring test for the component's type name, not a parse: the answer only
/// gates a button, both scene formats spell the type the same way, and a wrong
/// answer degrades safely: a false positive lets Play start, and the game
/// reports the missing camera itself.
pub(crate) fn track_global_scene_cameras(
    project: Option<Res<renzora_project_api::CurrentProject>>,
    mut state: ResMut<GlobalSceneHasCamera>,
    mut last: Local<Option<Vec<String>>>,
) {
    let Some(project) = project else { return };
    if last.as_ref() == Some(&project.config.autoload) {
        return;
    }
    *last = Some(project.config.autoload.clone());
    state.0 = project.config.autoload.iter().any(|rel| {
        std::fs::read_to_string(project.resolve_path(rel))
            .map(|text| text.contains("SceneCamera"))
            .unwrap_or(false)
    });
}

/// Click the top-bar Play button: start the game when there is a scene camera
/// to play through, or stop it while it runs.
pub(crate) fn play_btn_click(
    btns: Query<&UiInteraction, (Changed<UiInteraction>, With<TopBarPlayBtn>)>,
    play_mode: Option<ResMut<renzora_project_api::PlayModeState>>,
    runtime: Option<Res<renzora_viewport::external_runtime::ExternalRuntime>>,
    scene_cams: Query<(), With<renzora_scene_api::SceneCamera>>,
    global_cam: Option<Res<GlobalSceneHasCamera>>,
) {
    let Some(mut pm) = play_mode else { return };
    let running = runtime.is_some_and(|r| r.is_alive()) || pm.is_simulating();
    // A camera in a global scene counts even though it isn't loaded yet.
    let has_cam = !scene_cams.is_empty() || global_cam.is_some_and(|g| g.0);
    for interaction in &btns {
        if *interaction != UiInteraction::Pressed {
            continue;
        }
        if running {
            pm.request_stop = true;
        } else if has_cam {
            pm.request_play = true;
        }
    }
}

/// Drive the Play button's glyph, label and colour from whether the game is
/// running: green "Play" when it isn't (muted if there's no scene camera), red
/// "Stop" while it is.
pub(crate) fn update_play_button(
    runtime: Option<Res<renzora_viewport::external_runtime::ExternalRuntime>>,
    play_mode: Option<Res<renzora_project_api::PlayModeState>>,
    theme: Option<Res<renzora_theme::ThemeManager>>,
    scene_cams: Query<(), With<renzora_scene_api::SceneCamera>>,
    global_cam: Option<Res<GlobalSceneHasCamera>>,
    mut icons: Query<&mut renzora_ember::icons::Icon, With<TopBarPlayIcon>>,
    mut labels: Query<(&mut Text, &mut TextColor), With<TopBarPlayLabel>>,
    mut fills: Query<(&mut BackgroundGradient, &mut BorderColor, &UiInteraction), With<TopBarPlayBtn>>,
) {
    let Some(theme) = theme else { return };
    let t = &theme.active_theme;
    let tc = |c: renzora_theme::ThemeColor| {
        let [r, g, b, _] = c.to_array();
        Color::srgb_u8(r, g, b)
    };
    let running = stoppable(&runtime, play_mode.as_deref());
    // Matches `play_btn_click`: a global scene's camera counts, so the button
    // doesn't read as disabled while the click handler would accept it.
    let has_cam = !scene_cams.is_empty() || global_cam.is_some_and(|g| g.0);

    // `icon_name` is a phosphor glyph name (not localized); the label IS localized.
    let (icon_name, color, label_text) = if running {
        ("stop", tc(t.semantic.error), renzora_lang_api::t("common.stop"))
    } else if has_cam {
        ("play", tc(t.semantic.success), renzora_lang_api::t("common.play"))
    } else {
        ("play", tc(t.text.muted), renzora_lang_api::t("common.play"))
    };

    for mut icon in &mut icons {
        if icon.name != icon_name {
            icon.name = icon_name.to_string();
            icon.resolved = false; // force `apply_icons` to re-render the glyph
        }
        if icon.color != Some(color) {
            icon.color = Some(color);
            icon.resolved = false;
        }
    }
    // The label stays the primary text colour, like the Marketplace pill's; the
    // state colour is carried by the glyph and the fill. Muted only when there
    // is no scene camera, so a Play that would do nothing reads as unavailable.
    let label_color = if running || has_cam {
        rgb(text_primary())
    } else {
        rgb(text_muted())
    };
    for (mut text, mut tcolor) in &mut labels {
        if text.0 != label_text {
            text.0 = label_text.clone();
        }
        if tcolor.0 != label_color {
            tcolor.0 = label_color;
        }
    }
    // A tinted gradient so the control reads as a *button*. Derived from the
    // same state colour the icon uses, like the Marketplace chip, and dimmed
    // along with it when there's no scene camera to play through.
    for (mut bg, mut edge, interaction) in &mut fills {
        let hot = *interaction != UiInteraction::None;
        let want = chip_gradient(color, hot);
        if *bg != want {
            *bg = want;
        }
        let want = chip_border(color, hot);
        if *edge != want {
            *edge = want;
        }
    }
}
