//! The inline snap pills and the camera-speed widget — the two controls that
//! live in the bar itself rather than inside a dropdown.

use bevy::prelude::*;

use renzora_viewport_api::{SnapSettings, ViewportSettings};
use renzora_editor_framework::EditorCommands;
use renzora_ember::font::{icon_text, EmberFonts};
use renzora_ember::reactive::tracked::bind_2way;
use renzora_ember::reactive::Rx;
use renzora_ember::theme::{hover_bg, rgb, text_primary, value_text};
use renzora_ember::widgets::{drag_value_flat, dropdown_compact, DragRange};
use renzora_ember::UiInteraction;
use renzora_theme::ThemeManager;

use super::{col, HeaderBg, WidgetBg, BTN_H};

/// Which setting the icon toggle in a toolbar pill enables/disables.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub(super) enum SnapToggle {
    Translate,
    Rotate,
    Scale,
    /// Not a snap: the 2D grid's own pill (show it, and its cell size). It
    /// shares the snap pills' look and wiring so the grid is one click, where
    /// it used to be a switch inside the Overlays dropdown.
    Grid2d,
    /// Whether moving a 2D sprite lands its edges on whole pixels.
    PixelSnap2d,
    /// Moved 2D sprites snap to other objects' edges and centres.
    SmartSnap2d,
    /// Not a snap either: whether the game's UI draws over the viewport. One
    /// click on the bar, in 2D and 3D alike, because it is switched off and on
    /// constantly while laying out a level under a HUD.
    GameUi,
}

/// The snap-pair pill, tagged with which snap it represents so its *whole*
/// background fills accent when that snap is enabled.
#[derive(Component, Clone, Copy)]
pub(super) struct SnapPillOf(SnapToggle);

/// Keep the bar + widget pills matched to the active theme so the toolbar reads
/// identically wherever it is mounted.
pub(super) fn update_header_chrome(
    theme: Option<Res<ThemeManager>>,
    mut panels: Query<&mut BackgroundColor, (With<HeaderBg>, Without<WidgetBg>)>,
    mut widgets: Query<&mut BackgroundColor, (With<WidgetBg>, Without<HeaderBg>)>,
) {
    let Some(theme) = theme else { return };
    let t = &theme.active_theme;
    let panel = col(t.surfaces.panel);
    let widget = col(t.widgets.inactive_bg);
    for mut bg in &mut panels {
        if bg.0 != panel {
            bg.0 = panel;
        }
    }
    for mut bg in &mut widgets {
        if bg.0 != widget {
            bg.0 = widget;
        }
    }
}

pub(super) fn snap_val(w: &Rx, f: impl Fn(&SnapSettings) -> f32) -> f32 {
    w.get_resource::<ViewportSettings>()
        .map(|s| f(&s.snap))
        .unwrap_or(0.0)
}

pub(super) fn set_snap(w: &mut World, f: impl Fn(&mut SnapSettings) -> &mut f32, v: f32) {
    if let Some(mut s) = w.get_resource_mut::<ViewportSettings>() {
        *f(&mut s.snap) = v;
    }
}

/// An icon toggle (enable/disable) + a scrubbable snap amount, in a pill.
#[allow(clippy::too_many_arguments)]
pub(super) fn snap_pair(
    commands: &mut Commands,
    fonts: &EmberFonts,
    which: SnapToggle,
    icon: &str,
    min: f32,
    max: f32,
    step: f32,
    get: impl Fn(&Rx) -> f32 + Send + Sync + 'static,
    set: impl Fn(&mut World, f32) + Send + Sync + 'static,
) -> Entity {
    // The pill chrome is shared with the UI editor's toolbar — see
    // `renzora_ember::widgets::toolbar`. Only the wiring is viewport-specific:
    // which setting the toggle flips, and what the number is bound to.
    let pill = renzora_ember::widgets::toolbar_pill(commands, fonts, icon, min, max, step);
    commands.entity(pill.toggle).insert(which);
    commands.entity(pill.root).insert(SnapPillOf(which));
    // **No `DragSnap`.** These carried `DragSnap(1.0)` on the claim that "the
    // model quantizes to 1", which was never true — `set_snap` assigns the value
    // straight through, and `SnapSettings`' own default scale snap is **0.25**.
    // The field therefore could not represent its own default: typing 0.25
    // rounded to 0 and then clamped up to the old minimum of 1, so touching the
    // scale snap once lost the setting with no way to type it back.
    //
    // A finer snap (0.05, 0.01) only moves the problem: whatever the step, some
    // legitimate value is not a multiple of it and gets silently rounded, which
    // is the same bug with a smaller radius. A snap *step* is a number the user
    // chooses, not one to quantize; the drag `step` per axis is what keeps
    // scrubbing landing somewhere sensible.
    bind_2way(commands, pill.value, get, move |w, v: &f32| set(w, *v));
    pill.root
}

/// The 2D grid pill: the grid icon shows or hides the grid in one click, and
/// the number beside it is the cell size in whole world units (a fractional
/// tile size is never what a tile artist wants). Its own setting, not the
/// translate snap: tying the two made the snap pill silently restyle the grid.
pub(super) fn grid_2d_pill(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let pill = renzora_ember::widgets::toolbar_pill(commands, fonts, "grid-four", 1.0, 1024.0, 0.2);
    commands.entity(pill.toggle).insert((
        SnapToggle::Grid2d,
        renzora_ember::widgets::HoverTooltip::new(renzora_lang_api::t_or("viewport.grid_toggle", "Grid (cell size)")),
    ));
    commands.entity(pill.root).insert((SnapPillOf(SnapToggle::Grid2d), Name::new("vp-grid-2d")));
    commands.entity(pill.value).insert(renzora_ember::widgets::DragSnap(1.0));
    bind_2way(
        commands,
        pill.value,
        |w: &Rx| w.get_resource::<ViewportSettings>().map(|s| s.grid_size_2d).unwrap_or(16.0),
        |w: &mut World, v: &f32| {
            if let Some(mut s) = w.get_resource_mut::<ViewportSettings>() {
                let want = v.round().max(1.0);
                if s.grid_size_2d != want {
                    s.grid_size_2d = want;
                }
            }
        },
    );
    pill.root
}

/// The Game UI toggle: lit while the game's UI draws over the viewport.
pub(super) fn game_ui_toggle(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    toggle_button_2d(
        commands,
        fonts,
        "app-window",
        SnapToggle::GameUi,
        renzora_lang_api::t_or("viewport.game_ui_toggle", "Game UI (show the game's UI over the scene)"),
        "vp-game-ui",
    )
}

/// The 2D pixel-snap toggle: lit while moves land sprites on whole pixels.
pub(super) fn pixel_snap_2d_toggle(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    toggle_button_2d(
        commands,
        fonts,
        "dots-nine",
        SnapToggle::PixelSnap2d,
        renzora_lang_api::t_or("viewport.pixel_snap", "Pixel snap (moves land on whole pixels)"),
        "vp-pixel-snap-2d",
    )
}

/// The 2D smart-snap toggle: lit while moved sprites line up with others.
pub(super) fn smart_snap_2d_toggle(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    toggle_button_2d(
        commands,
        fonts,
        "magnet",
        SnapToggle::SmartSnap2d,
        renzora_lang_api::t_or("viewport.smart_snap", "Smart snap (line up with other objects)"),
        "vp-smart-snap-2d",
    )
}

use renzora_scene_api::grid::GridShape;

/// The grid shapes the dropdown offers, in its order.
const GRID_SHAPES: [GridShape; 4] = [GridShape::Square, GridShape::Isometric, GridShape::HexPointy, GridShape::HexFlat];

/// The 2D **grid shape** dropdown: square, isometric, pointy hex or flat hex,
/// bound to `ViewportSettings::grid_shape_2d`. A dropdown rather than a button
/// that steps through them: with four shapes, a click-to-cycle button made
/// reaching the one before the current shape take three clicks, and its icon
/// could not say which hex was meant.
pub(super) fn grid_shape_2d_dropdown(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let labels = [
        renzora_lang_api::t_or("viewport.grid_square", "Square"),
        renzora_lang_api::t_or("viewport.grid_iso", "Isometric"),
        renzora_lang_api::t_or("viewport.grid_hex_pointy", "Hex (pointy)"),
        renzora_lang_api::t_or("viewport.grid_hex_flat", "Hex (flat)"),
    ];
    let refs: Vec<&str> = labels.iter().map(|s| s.as_str()).collect();
    let dd = dropdown_compact(commands, fonts, &refs, 0, 92.0);
    commands.entity(dd).insert((
        renzora_ember::widgets::HoverTooltip::new(renzora_lang_api::t_or(
            "viewport.grid_shape",
            "Grid shape (the 2D grid's cells; snapped moves land on them)",
        )),
        Name::new("vp-grid-shape-2d"),
    ));
    bind_2way(
        commands,
        dd,
        |w: &Rx| {
            w.get_resource::<ViewportSettings>()
                .and_then(|s| GRID_SHAPES.iter().position(|g| *g == s.grid_shape_2d))
                .unwrap_or(0)
        },
        |w: &mut World, i: &usize| {
            if let (Some(mut s), Some(shape)) = (w.get_resource_mut::<ViewportSettings>(), GRID_SHAPES.get(*i).copied()) {
                if s.grid_shape_2d != shape {
                    s.grid_shape_2d = shape;
                }
            }
        },
    );
    dd
}

/// An icon-only toolbar toggle bound to a [`SnapToggle`], which gives it the
/// snap pills' click and lit-when-on handling.
fn toggle_button_2d(
    commands: &mut Commands,
    fonts: &EmberFonts,
    icon: &str,
    which: SnapToggle,
    tooltip: String,
    name: &'static str,
) -> Entity {
    let (btn, _icon) = renzora_ember::widgets::toolbar_icon_button(commands, fonts, icon);
    // The shared icon button is sized for the UI editor's taller toolbar;
    // here it would stand a head above the pills beside it.
    commands.entity(btn).entry::<Node>().and_modify(|mut node| {
        node.width = Val::Px(BTN_H);
        node.height = Val::Px(BTN_H);
    });
    commands.entity(btn).insert((
        which,
        SnapPillOf(which),
        renzora_ember::widgets::HoverTooltip::new(tooltip),
        Name::new(name),
    ));
    btn
}

/// A camera icon + scrubbable move-speed (3D fly-cam).
pub(super) fn cam_speed_widget(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let glyph = icon_text(commands, &fonts.phosphor, "video-camera", text_primary(), 13.0);
    let iconbox = commands
        .spawn((
            Node {
                width: Val::Px(20.0),
                height: Val::Px(BTN_H),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            Name::new("vp-cam-icon"),
        ))
        .id();
    commands.entity(iconbox).add_child(glyph);

    let dv = drag_value_flat(commands, &fonts.ui, "", value_text(), 1.0, 0.5);
    commands.entity(dv).insert(DragRange {
        min: 0.1,
        max: 100.0,
    });
    bind_2way(
        commands,
        dv,
        |w| {
            w.get_resource::<ViewportSettings>()
                .map(|s| s.camera.move_speed)
                .unwrap_or(1.0)
        },
        |w, v: &f32| {
            if let Some(mut s) = w.get_resource_mut::<ViewportSettings>() {
                s.camera.move_speed = *v;
            }
        },
    );

    let row = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(2.0),
                padding: UiRect::horizontal(Val::Px(2.0)),
                border_radius: BorderRadius::all(Val::Px(3.0)),
                ..default()
            },
            BackgroundColor(rgb(hover_bg())),
            WidgetBg,
            Name::new("vp-cam-speed"),
        ))
        .id();
    commands.entity(row).add_children(&[iconbox, dv]);
    row
}

pub(super) fn snap_toggle_click(
    q: Query<(&UiInteraction, &SnapToggle), Changed<UiInteraction>>,
    cmds: Option<Res<EditorCommands>>,
) {
    let Some(cmds) = cmds else { return };
    for (interaction, which) in &q {
        if *interaction != UiInteraction::Pressed {
            continue;
        }
        let which = *which;
        cmds.push(move |w: &mut World| {
            if let Some(mut s) = w.get_resource_mut::<ViewportSettings>() {
                let flag = match which {
                    SnapToggle::Translate => &mut s.snap.translate_enabled,
                    SnapToggle::Rotate => &mut s.snap.rotate_enabled,
                    SnapToggle::Scale => &mut s.snap.scale_enabled,
                    SnapToggle::Grid2d => &mut s.show_grid_2d,
                    SnapToggle::PixelSnap2d => &mut s.pixel_snap_2d,
                    SnapToggle::SmartSnap2d => &mut s.smart_snap_2d,
                    SnapToggle::GameUi => &mut s.show_game_ui,
                };
                *flag = !*flag;
            }
        });
    }
}

pub(super) fn update_snap_toggles(
    settings: Option<Res<ViewportSettings>>,
    theme: Option<Res<ThemeManager>>,
    mut pills: Query<(&SnapPillOf, &mut BackgroundColor)>,
) {
    let (Some(settings), Some(theme)) = (settings, theme) else {
        return;
    };
    let t = &theme.active_theme;
    let accent = col(t.semantic.accent);
    let inactive = col(t.widgets.inactive_bg);

    for (pill, mut bg) in &mut pills {
        let enabled = match pill.0 {
            SnapToggle::Translate => settings.snap.translate_enabled,
            SnapToggle::Rotate => settings.snap.rotate_enabled,
            SnapToggle::Scale => settings.snap.scale_enabled,
            SnapToggle::Grid2d => settings.show_grid_2d,
            SnapToggle::PixelSnap2d => settings.pixel_snap_2d,
            SnapToggle::SmartSnap2d => settings.smart_snap_2d,
            SnapToggle::GameUi => settings.show_game_ui,
        };
        // The whole pill fills accent when the snap is on, so the widget reads as
        // one cohesive filled background (not a bright box beside the number).
        let want = if enabled { accent } else { inactive };
        if bg.0 != want {
            bg.0 = want;
        }
    }
}
