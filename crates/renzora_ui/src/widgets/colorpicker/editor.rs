//! The full colour editor: the HSV picker plus a hex box, R/G/B fields, an
//! optional alpha track, the colour it had before, an eyedropper, a copy button
//! and the colours used recently.
//!
//! This is what a colour field's popup holds (see `inspector::color_field`),
//! and [`color_editor`] puts the same thing inline.
//!
//! The typed fields write from plain systems and not from a two-way binding.
//! Clicking outside a popup both commits the field being typed in and hides the
//! popup, and a binding inside a hidden popup is parked: it would hold the typed
//! colour back and apply it the next time the popup opened.

use std::sync::Arc;

use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use bevy::window::{PrimaryWindow, SystemCursorIcon};
use renzora_lang_api::t_or;
use renzora_scene_api::HideInHierarchy;

use super::{bind_hsv_picker, hsv_picker_parts};
use crate::cursor_icon::HoverCursor;
use crate::font::EmberFonts;
use crate::interaction::BLOCK;
use crate::reactive::tracked::{bind_2way, bind_display, bind_with};
use crate::reactive::{Bound, Rx};
use crate::style::{Styled, WidgetState};
use crate::theme::*;
use crate::widgets::{
    clipboard, drag_value, icon_button, slider, text_input, DragRange, DragSnap, EmberTextInput,
    HoverTooltip, ModalSurface, Popup,
};
use crate::UiInteraction;

/// The picker row's width: square, hue strip, side buttons and their gaps.
/// Everything under it is held to the same width.
const WIDTH: f32 = 180.0;
const RECENT_MAX: usize = 8;

type GetColor = Arc<dyn Fn(&Rx) -> [f32; 4] + Send + Sync>;
type SetColor = Arc<dyn Fn(&mut World, [f32; 4]) + Send + Sync>;

/// The colour being edited: how to read it, how to write it, and whether its
/// alpha means anything.
#[derive(Clone)]
pub(crate) struct ColorTarget {
    get: GetColor,
    set: SetColor,
    alpha: bool,
}

impl ColorTarget {
    pub(crate) fn rgb(
        get: impl Fn(&Rx) -> [f32; 3] + Send + Sync + 'static,
        set: impl Fn(&mut World, [f32; 3]) + Send + Sync + 'static,
    ) -> Self {
        Self {
            get: Arc::new(move |w| {
                let c = get(w);
                [c[0], c[1], c[2], 1.0]
            }),
            set: Arc::new(move |w, c| set(w, [c[0], c[1], c[2]])),
            alpha: false,
        }
    }

    pub(crate) fn rgba(
        get: impl Fn(&Rx) -> [f32; 4] + Send + Sync + 'static,
        set: impl Fn(&mut World, [f32; 4]) + Send + Sync + 'static,
    ) -> Self {
        Self { get: Arc::new(get), set: Arc::new(set), alpha: true }
    }

    pub(crate) fn read(&self, w: &Rx) -> [f32; 4] {
        (self.get)(w)
    }

    fn current(&self, world: &World) -> [f32; 4] {
        self.read(&Rx::new(world))
    }

    /// Write `c` unless it is what is already there. A write is an undo step
    /// and marks the scene edited, so leaving a field untouched must not make
    /// one.
    fn write(&self, world: &mut World, c: [f32; 4]) {
        if self.current(world) != c {
            (self.set)(world, c);
        }
    }

    fn write_rgb(&self, world: &mut World, c: [f32; 3]) {
        let a = self.current(world)[3];
        self.write(world, [c[0], c[1], c[2], a]);
    }

    fn hex(&self, c: [f32; 4]) -> String {
        to_hex(c, self.alpha)
    }
}

// ── Hex ──────────────────────────────────────────────────────────────────────

fn to_byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// `#RRGGBB`, with `AA` on the end when `alpha` is set.
fn to_hex(c: [f32; 4], alpha: bool) -> String {
    let [r, g, b, a] = c.map(to_byte);
    if alpha {
        format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
    } else {
        format!("#{r:02X}{g:02X}{b:02X}")
    }
}

/// Read `RGB`, `RGBA`, `RRGGBB` or `RRGGBBAA`, with or without a leading `#` or
/// `0x`. The alpha is `None` when the text has none, so the caller can keep the
/// one it has.
fn parse_hex(text: &str) -> Option<([f32; 3], Option<f32>)> {
    let digits = hex_digits(text);
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let wide = match digits.len() {
        3 | 4 => digits.chars().flat_map(|c| [c, c]).collect(),
        6 | 8 => digits.to_string(),
        _ => return None,
    };
    let channel = |i: usize| {
        wide.get(i * 2..i * 2 + 2)
            .and_then(|s| u8::from_str_radix(s, 16).ok())
            .map(|v| v as f32 / 255.0)
    };
    Some(([channel(0)?, channel(1)?, channel(2)?], channel(3)))
}

fn hex_digits(text: &str) -> &str {
    let t = text.trim();
    t.strip_prefix('#')
        .or_else(|| t.strip_prefix("0x"))
        .or_else(|| t.strip_prefix("0X"))
        .unwrap_or(t)
}

// ── Components ───────────────────────────────────────────────────────────────

/// On a colour field's popup panel: what its editor will edit, and the editor
/// once the popup has been opened.
#[derive(Component)]
pub(crate) struct ColorPanel {
    pub(crate) target: ColorTarget,
    pub(crate) editor: Option<Entity>,
}

#[derive(Component)]
pub(crate) struct ColorEditor {
    target: ColorTarget,
    /// The colour when the editor opened, which the "previous" swatch restores.
    original: [f32; 4],
    before: Entity,
}

#[derive(Component)]
pub(crate) struct HexInput {
    target: ColorTarget,
    /// The colour when typing began, for Esc. `None` while nobody is typing.
    typing_from: Option<[f32; 4]>,
}

#[derive(Component)]
pub(crate) struct ChannelInput {
    target: ColorTarget,
    index: usize,
    /// The value the field and the colour last agreed on, whichever side it
    /// came from. The binding reads the colour a frame behind a drag, so
    /// without this the field took its own last write for someone else's edit
    /// and jumped back to it, and wrote a value it was only showing over a
    /// newer colour from the square. Both showed as flicker.
    synced: f32,
}

#[derive(Component, Clone, Copy)]
pub(crate) struct ColorAction {
    editor: Entity,
    kind: ActionKind,
}

#[derive(Clone, Copy)]
enum ActionKind {
    Restore,
    Pick,
    Copy,
    Recent(usize),
}

/// The window-sized surface that takes the eyedropper's click.
#[derive(Component)]
pub(crate) struct EyedropperOverlay {
    target: ColorTarget,
    picked: bool,
}

/// Colours used this session, newest first, shared by every colour editor.
#[derive(Resource, Default)]
pub(crate) struct RecentColors(Vec<[f32; 4]>);

impl RecentColors {
    fn push(&mut self, c: [f32; 4]) {
        let key = to_hex(c, true);
        self.0.retain(|o| to_hex(*o, true) != key);
        self.0.insert(0, c);
        self.0.truncate(RECENT_MAX);
    }
}

// ── Building ─────────────────────────────────────────────────────────────────

/// The full colour editor, inline, bound to an RGB `[f32; 3]` (0..1).
///
/// In a row that has space only for a swatch, use `inspector::color_field`,
/// which opens this in a popup.
pub fn color_editor(
    commands: &mut Commands,
    fonts: &EmberFonts,
    get: impl Fn(&Rx) -> [f32; 3] + Send + Sync + 'static,
    set: impl Fn(&mut World, [f32; 3]) + Send + Sync + 'static,
) -> Entity {
    build_editor(commands, fonts, ColorTarget::rgb(get, set))
}

/// [`color_editor`] with an alpha track, for a straight-alpha `[f32; 4]`.
pub fn color_editor_rgba(
    commands: &mut Commands,
    fonts: &EmberFonts,
    get: impl Fn(&Rx) -> [f32; 4] + Send + Sync + 'static,
    set: impl Fn(&mut World, [f32; 4]) + Send + Sync + 'static,
) -> Entity {
    build_editor(commands, fonts, ColorTarget::rgba(get, set))
}

fn build_editor(commands: &mut Commands, fonts: &EmberFonts, target: ColorTarget) -> Entity {
    let root = commands
        .spawn((
            Node {
                width: Val::Px(WIDTH),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(6.0),
                ..default()
            },
            Name::new("color-editor"),
        ))
        .id();

    // Seeded with a grey; the binding pulls the real colour in on its first run.
    let (picker, side) = hsv_picker_parts(commands, 0.0, 0.0, 0.5);
    {
        let (get, set) = (target.clone(), target.clone());
        bind_hsv_picker(
            commands,
            picker,
            move |w| {
                let c = get.read(w);
                [c[0], c[1], c[2]]
            },
            move |w, rgb| set.write_rgb(w, rgb),
        );
    }

    let before = swatch_button(commands, 28.0, 22.0, t_or("color_editor.restore", "Previous colour, click to restore"));
    commands.entity(before).insert(ColorAction { editor: root, kind: ActionKind::Restore });
    let pick = icon_button(commands, fonts, "eyedropper");
    commands.entity(pick).insert((
        ColorAction { editor: root, kind: ActionKind::Pick },
        HoverTooltip::new(t_or("color_editor.pick", "Pick a colour from the window")),
    ));
    let copy = icon_button(commands, fonts, "copy");
    commands.entity(copy).insert((
        ColorAction { editor: root, kind: ActionKind::Copy },
        HoverTooltip::new(t_or("color_editor.copy", "Copy hex")),
    ));
    commands.entity(side).add_children(&[before, pick, copy]);

    let mut rows = vec![picker];
    if target.alpha {
        rows.push(alpha_track(commands, &target));
    }
    rows.push(hex_box(commands, fonts, &target));
    rows.push(channel_row(commands, fonts, &target));
    rows.push(recent_row(commands, root));
    commands.entity(root).add_children(&rows);

    commands.queue(move |world: &mut World| {
        let original = target.current(world);
        if let Ok(mut e) = world.get_entity_mut(root) {
            e.insert(ColorEditor { target, original, before });
        }
        set_background(world, before, original);
    });
    root
}

fn alpha_track(commands: &mut Commands, target: &ColorTarget) -> Entity {
    let track = slider(commands, 1.0);
    commands.entity(track).entry::<Node>().and_modify(|mut n| {
        n.width = Val::Percent(100.0);
        n.height = Val::Px(16.0);
    });
    let (get, set) = (target.clone(), target.clone());
    bind_2way(
        commands,
        track,
        move |w| get.read(w)[3],
        move |w, a: &f32| {
            let c = set.current(w);
            set.write(w, [c[0], c[1], c[2], *a]);
        },
    );
    track
}

fn hex_box(commands: &mut Commands, fonts: &EmberFonts, target: &ColorTarget) -> Entity {
    let hint = if target.alpha { "#RRGGBBAA" } else { "#RRGGBB" };
    let input = text_input(commands, &fonts.ui, hint, "");
    commands.entity(input).entry::<Node>().and_modify(|mut n| {
        n.min_width = Val::Px(0.0);
        n.width = Val::Percent(100.0);
    });
    commands.entity(input).insert(HexInput { target: target.clone(), typing_from: None });
    let get = target.clone();
    bind_with(commands, input, move |w| get.hex(get.read(w)), |w, e, hex: &String| {
        show_hex(w, e, hex.clone());
    });
    input
}

/// Put `hex` in the box, unless the user is typing in it.
fn show_hex(world: &mut World, input: Entity, hex: String) {
    if let Some(mut i) = world.get_mut::<EmberTextInput>(input) {
        if !i.focused && i.value != hex {
            i.caret_index = hex.chars().count();
            i.sel_anchor = None;
            i.select_all = false;
            i.value = hex;
        }
    }
}

fn channel_row(commands: &mut Commands, fonts: &EmberFonts, target: &ColorTarget) -> Entity {
    let row = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                column_gap: Val::Px(4.0),
                ..default()
            },
            Name::new("color-channels"),
        ))
        .id();
    let axes = [("R", (225, 95, 95)), ("G", (105, 190, 105)), ("B", (100, 145, 235))];
    for (index, (label, color)) in axes.into_iter().enumerate() {
        let field = drag_value(commands, &fonts.ui, label, color, 0.0, 1.0);
        crate::inspector::fill_control(commands, field);
        commands.entity(field).insert((
            DragRange { min: 0.0, max: 255.0 },
            DragSnap(1.0),
            ChannelInput { target: target.clone(), index, synced: 0.0 },
        ));
        let get = target.clone();
        bind_with(commands, field, move |w| channel_value(get.read(w), index), |w, e, v: &f32| {
            let Some(mut channel) = w.get_mut::<ChannelInput>(e) else { return };
            if channel.synced == *v {
                return;
            }
            channel.synced = *v;
            if let Some(mut b) = w.get_mut::<Bound<f32>>(e) {
                b.0 = *v;
            }
        });
        commands.entity(row).add_child(field);
    }
    row
}

fn channel_value(c: [f32; 4], index: usize) -> f32 {
    (c[index] * 255.0).round()
}

fn recent_row(commands: &mut Commands, editor: Entity) -> Entity {
    let row = commands
        .spawn((
            Node { column_gap: Val::Px(4.0), ..default() },
            Name::new("color-recent"),
        ))
        .id();
    // A fixed set of slots, hidden until filled: rebuilding a list here would
    // despawn the swatch under the cursor on the click that used it.
    for slot in 0..RECENT_MAX {
        let chip = swatch_button(commands, 18.0, 18.0, t_or("color_editor.recent", "Recent colour"));
        commands.entity(chip).insert(ColorAction { editor, kind: ActionKind::Recent(slot) });
        let recent = move |w: &Rx| w.get_resource::<RecentColors>().and_then(|r| r.0.get(slot).copied());
        bind_display(commands, chip, move |w| recent(w).is_some());
        bind_with(commands, chip, recent, |w, e, c: &Option<[f32; 4]>| {
            if let Some(c) = c {
                set_background(w, e, *c);
            }
        });
        commands.entity(row).add_child(chip);
    }
    row
}

fn swatch_button(commands: &mut Commands, width: f32, height: f32, tooltip: String) -> Entity {
    commands
        .spawn((
            Node {
                width: Val::Px(width),
                height: Val::Px(height),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(4.0)),
                ..default()
            },
            BackgroundColor(Color::NONE),
            BorderColor::all(rgb(border())),
            UiInteraction::default(),
            HoverCursor(SystemCursorIcon::Pointer),
            HoverTooltip::new(tooltip),
            Name::new("color-chip"),
        ))
        .id()
}

fn set_background(world: &mut World, e: Entity, c: [f32; 4]) {
    if let Some(mut bg) = world.get_mut::<BackgroundColor>(e) {
        bg.0 = Color::srgba(c[0], c[1], c[2], c[3]);
    }
}

// ── Systems ──────────────────────────────────────────────────────────────────

/// Build a colour field's editor the first time its popup opens, and keep the
/// "previous" swatch and the recent colours up to date as it opens and closes.
///
/// Built on demand because an inspector can show dozens of colour rows and most
/// are never opened; each editor is about sixty entities.
pub(crate) fn color_popup_changed(
    popups: Query<&Popup, Changed<Popup>>,
    panels: Query<(), With<ColorPanel>>,
    mut commands: Commands,
) {
    for p in &popups {
        if !panels.contains(p.panel) {
            continue;
        }
        let (panel, open) = (p.panel, p.open);
        commands.queue(move |world: &mut World| sync_panel(world, panel, open));
    }
}

fn sync_panel(world: &mut World, panel: Entity, open: bool) {
    let Some((target, editor)) = world.get::<ColorPanel>(panel).map(|p| (p.target.clone(), p.editor)) else {
        return;
    };
    let now = target.current(world);
    let Some(editor) = editor else {
        if open {
            let built = crate::inspector::inspector_body(world, |commands, fonts| build_editor(commands, fonts, target));
            world.entity_mut(panel).add_child(built);
            if let Some(mut p) = world.get_mut::<ColorPanel>(panel) {
                p.editor = Some(built);
            }
        }
        return;
    };
    let Some((original, before)) = world.get::<ColorEditor>(editor).map(|e| (e.original, e.before)) else {
        return;
    };
    if open {
        if let Some(mut e) = world.get_mut::<ColorEditor>(editor) {
            e.original = now;
        }
        set_background(world, before, now);
    } else if now != original {
        world.resource_mut::<RecentColors>().push(now);
    }
}

/// Typing in the hex box. A full six or eight digits applies as it is typed;
/// the short forms wait for Enter or a click away, because `#FF8` is also how
/// `#FF8000` starts. Esc puts back the colour from before.
pub(crate) fn hex_edit(
    keys: Res<ButtonInput<KeyCode>>,
    mut inputs: Query<(Entity, &mut EmberTextInput, &mut HexInput, Option<&mut Styled>)>,
    mut commands: Commands,
) {
    for (entity, mut input, mut hex, styled) in &mut inputs {
        if !input.focused && hex.typing_from.is_none() {
            continue;
        }
        let started = hex.typing_from;
        let escape = input.focused && keys.just_pressed(KeyCode::Escape);
        let enter = input.focused
            && (keys.just_pressed(KeyCode::Enter) || keys.just_pressed(KeyCode::NumpadEnter));
        if escape || enter {
            input.focused = false;
            input.select_all = false;
            input.sel_anchor = None;
            if let Some(mut s) = styled {
                s.state = WidgetState::Normal;
            }
        }
        let done = !input.focused;
        if done {
            hex.typing_from = None;
        }
        let full = matches!(hex_digits(&input.value).len(), 6 | 8);
        let typed = parse_hex(&input.value).filter(|_| done || full);
        let target = hex.target.clone();
        commands.queue(move |world: &mut World| {
            let now = target.current(world);
            if !done && started.is_none() {
                if let Some(mut h) = world.get_mut::<HexInput>(entity) {
                    h.typing_from = Some(now);
                }
            }
            if escape {
                target.write(world, started.unwrap_or(now));
            } else if let Some((c, a)) = typed {
                let a = a.filter(|_| target.alpha).unwrap_or(now[3]);
                let next = [c[0], c[1], c[2], a];
                // Compared as text: a colour is rarely an exact multiple of
                // 1/255, and focusing the box must not round it to one.
                if target.hex(next) != target.hex(now) {
                    target.write(world, next);
                }
            }
            if done {
                let hex = target.hex(target.current(world));
                show_hex(world, entity, hex);
            }
        });
    }
}

/// An R, G or B field moved: write that one channel.
pub(crate) fn channel_edit(
    mut fields: Query<(&mut ChannelInput, &Bound<f32>), Changed<Bound<f32>>>,
    mut commands: Commands,
) {
    for (mut field, value) in &mut fields {
        // The field also changes when it is showing someone else's edit, and
        // when it is new and its binding has not filled it in yet.
        if field.synced == value.0 {
            continue;
        }
        field.synced = value.0;
        let (target, index, value) = (field.target.clone(), field.index, value.0);
        commands.queue(move |world: &mut World| {
            let mut c = target.current(world);
            c[index] = value / 255.0;
            target.write(world, c);
        });
    }
}

pub(crate) fn color_actions(
    pressed: Query<(&UiInteraction, &ColorAction), Changed<UiInteraction>>,
    mut commands: Commands,
) {
    for (interaction, action) in &pressed {
        if *interaction == UiInteraction::Pressed {
            let action = *action;
            commands.queue(move |world: &mut World| run_action(world, action));
        }
    }
}

fn run_action(world: &mut World, action: ColorAction) {
    let Some((target, original)) =
        world.get::<ColorEditor>(action.editor).map(|e| (e.target.clone(), e.original))
    else {
        return;
    };
    match action.kind {
        ActionKind::Restore => target.write(world, original),
        ActionKind::Copy => clipboard::set_text(&target.hex(target.current(world))),
        ActionKind::Recent(slot) => {
            let Some(c) = world.resource::<RecentColors>().0.get(slot).copied() else { return };
            if target.alpha {
                target.write(world, c);
            } else {
                target.write_rgb(world, [c[0], c[1], c[2]]);
            }
        }
        ActionKind::Pick => {
            // A modal, so nothing under it (the viewport, another widget) also
            // takes the click that picks.
            world.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    ..default()
                },
                GlobalZIndex(10_000),
                ModalSurface,
                BLOCK,
                UiInteraction::default(),
                HoverCursor(SystemCursorIcon::Crosshair),
                EyedropperOverlay { target, picked: false },
                Name::new("color-eyedropper"),
            ));
        }
    }
}

/// The eyedropper's click: read the window back and take the pixel under the
/// cursor. The overlay goes on the button's release, not its press, so the
/// popup's click-outside check still sees it on the frame of the press.
pub(crate) fn eyedropper(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut overlays: Query<(Entity, &mut EyedropperOverlay)>,
    mut commands: Commands,
) {
    for (entity, mut overlay) in &mut overlays {
        let cancel = keys.just_pressed(KeyCode::Escape) || mouse.just_pressed(MouseButton::Right);
        if cancel || (overlay.picked && !mouse.pressed(MouseButton::Left)) {
            commands.entity(entity).try_despawn();
            continue;
        }
        if overlay.picked || !mouse.just_pressed(MouseButton::Left) {
            continue;
        }
        overlay.picked = true;
        let Some(at) = windows.iter().next().and_then(|w| w.physical_cursor_position()) else {
            continue;
        };
        let target = overlay.target.clone();
        commands
            .spawn((Screenshot::primary_window(), HideInHierarchy, Name::new("Color Eyedropper Sample")))
            .observe(move |captured: On<ScreenshotCaptured>, mut commands: Commands| {
                commands.entity(captured.event_target()).try_despawn();
                match captured.image.get_color_at(at.x as u32, at.y as u32) {
                    Ok(color) => {
                        let c = color.to_srgba();
                        let target = target.clone();
                        commands.queue(move |world: &mut World| {
                            target.write_rgb(world, [c.red, c.green, c.blue]);
                        });
                    }
                    Err(e) => renzora_log_api::console_warn(
                        "Colour picker",
                        format!("Could not read the colour on screen: {e}"),
                    ),
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Resource)]
    struct Shown([f32; 4]);

    fn target() -> ColorTarget {
        ColorTarget::rgba(|w| w.resource::<Shown>().0, |w, c| w.resource_mut::<Shown>().0 = c)
    }

    #[test]
    fn hex_reads_every_form() {
        let orange = [1.0, 128.0 / 255.0, 0.0];
        assert_eq!(parse_hex("#FF8000"), Some((orange, None)));
        assert_eq!(parse_hex(" ff8000 "), Some((orange, None)));
        assert_eq!(parse_hex("0xFF8000"), Some((orange, None)));
        assert_eq!(parse_hex("#FF800000"), Some((orange, Some(0.0))));
        assert_eq!(parse_hex("#f00"), Some(([1.0, 0.0, 0.0], None)));
        assert_eq!(parse_hex("#f00f"), Some(([1.0, 0.0, 0.0], Some(1.0))));
    }

    #[test]
    fn hex_refuses_what_is_not_a_colour() {
        for bad in ["", "#", "#12", "#12345", "#1234567", "#GG0000", "red", "ééé", "#+1+1+1"] {
            assert_eq!(parse_hex(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn hex_round_trips() {
        for hex in ["#000000FF", "#12AB9C40", "#FFFFFF00"] {
            let ([r, g, b], a) = parse_hex(hex).unwrap();
            assert_eq!(to_hex([r, g, b, a.unwrap()], true), hex);
        }
    }

    #[test]
    fn recent_colours_are_unique_newest_first_and_capped() {
        let mut recent = RecentColors::default();
        for i in 0..20 {
            recent.push([i as f32 / 20.0, 0.0, 0.0, 1.0]);
        }
        recent.push([0.9, 0.0, 0.0, 1.0]);
        assert_eq!(recent.0.len(), RECENT_MAX);
        assert_eq!(recent.0[0][0], 0.9);
        assert_eq!(recent.0.iter().filter(|c| c[0] == 0.9).count(), 1);
    }

    /// An app with just the hex box's system, and the box focused.
    fn hex_app(start: [f32; 4]) -> (App, Entity) {
        let mut app = App::new();
        app.init_resource::<ButtonInput<KeyCode>>()
            .insert_resource(Shown(start))
            .add_systems(Update, hex_edit);
        let input = {
            let mut commands = app.world_mut().commands();
            let e = text_input(&mut commands, &default(), "", "");
            commands.entity(e).insert(HexInput { target: target(), typing_from: None });
            e
        };
        app.world_mut().flush();
        app.world_mut().get_mut::<EmberTextInput>(input).unwrap().focused = true;
        app.update();
        (app, input)
    }

    fn type_in(app: &mut App, input: Entity, text: &str) {
        app.world_mut().get_mut::<EmberTextInput>(input).unwrap().value = text.into();
        app.update();
    }

    fn press(app: &mut App, key: KeyCode) {
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(key);
        app.update();
    }

    #[test]
    fn a_short_hex_waits_for_enter_and_keeps_the_alpha() {
        let start = [0.0, 0.0, 0.0, 0.5];
        let (mut app, input) = hex_app(start);
        type_in(&mut app, input, "#f00");
        assert_eq!(app.world().resource::<Shown>().0, start);
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.world().resource::<Shown>().0, [1.0, 0.0, 0.0, 0.5]);
        assert_eq!(app.world().get::<EmberTextInput>(input).unwrap().value, "#FF000080");
    }

    #[test]
    fn escape_restores_the_colour_from_before_typing() {
        let start = [0.3, 0.2, 0.1, 1.0];
        let (mut app, input) = hex_app(start);
        type_in(&mut app, input, "#00FF00");
        assert_eq!(app.world().resource::<Shown>().0, [0.0, 1.0, 0.0, 1.0]);
        press(&mut app, KeyCode::Escape);
        assert_eq!(app.world().resource::<Shown>().0, start);
    }

    /// Opening the popup builds the editor and must leave the colour alone: a
    /// new R/G/B field holds 0 for a moment, and that once read as an edit.
    #[test]
    fn opening_a_colour_field_builds_its_editor_and_keeps_the_colour() {
        let start = [0.3333, 0.2, 0.1, 0.5];
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, crate::reactive::ReactivePlugin))
            .init_resource::<bevy::diagnostic::DiagnosticsStore>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<RecentColors>()
            .insert_resource(EmberFonts {
                ui: default(),
                phosphor: default(),
                mono: default(),
                default_ui: default(),
                default_mono: default(),
            })
            .insert_resource(Shown(start))
            .add_systems(Update, (color_popup_changed, hex_edit, channel_edit, color_actions));
        crate::inspector::color_field_rgba(
            &mut app.world_mut().commands(),
            |w| w.resource::<Shown>().0,
            |w, c| w.resource_mut::<Shown>().0 = c,
        );
        app.update();
        let world = app.world_mut();
        assert_eq!(world.query::<&ColorEditor>().iter(world).count(), 0);

        let (panel, mut popup) = {
            let mut q = world.query::<&mut Popup>();
            let popup = q.single_mut(world).unwrap();
            (popup.panel, popup)
        };
        popup.open = true;
        world.get_mut::<Node>(panel).unwrap().display = Display::Flex;
        for _ in 0..4 {
            app.update();
        }
        assert_eq!(app.world().resource::<Shown>().0, start);
        let world = app.world_mut();
        let hex = world.query_filtered::<&EmberTextInput, With<HexInput>>().single(world).unwrap();
        assert_eq!(hex.value, "#55331A80");

        // Moving one channel writes that channel and no other.
        let mut fields = world.query::<(&ChannelInput, &mut Bound<f32>)>();
        for (field, mut value) in fields.iter_mut(world) {
            if field.index == 1 {
                value.0 = 255.0;
            }
        }
        app.update();
        assert_eq!(app.world().resource::<Shown>().0, [start[0], 1.0, start[2], start[3]]);
    }

    /// An app with just an R/G/B row, in the order that is hardest on it: the
    /// bindings run after `input` and before the field's edit is written.
    fn channel_app<M>(input: impl IntoSystem<(), (), M> + 'static) -> App {
        let fonts = EmberFonts {
            ui: default(),
            phosphor: default(),
            mono: default(),
            default_ui: default(),
            default_mono: default(),
        };
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, crate::reactive::ReactivePlugin))
            .init_resource::<bevy::diagnostic::DiagnosticsStore>()
            .insert_resource(Shown([0.0, 0.0, 0.0, 1.0]));
        channel_row(&mut app.world_mut().commands(), &fonts, &target());
        app.add_systems(Update, channel_edit.after(crate::reactive::run_reactions));
        // Settle first: the row's first frames are its own start, not a drag.
        app.update();
        app.update();
        app.add_systems(Update, input.before(crate::reactive::run_reactions));
        app
    }

    /// The colour a drag wrote last frame comes back through the binding while
    /// the drag has already moved on, and must not pull the field back.
    #[test]
    fn dragging_a_channel_does_not_flicker() {
        let mut app = channel_app(|mut fields: Query<(&ChannelInput, &mut Bound<f32>)>| {
            for (field, mut value) in &mut fields {
                if field.index == 0 {
                    value.0 += 10.0;
                }
            }
        });
        for step in 1..=10 {
            app.update();
            let world = app.world_mut();
            let mut fields = world.query::<(&ChannelInput, &Bound<f32>)>();
            let red = fields.iter(world).find(|(f, _)| f.index == 0).unwrap().1 .0;
            assert_eq!(red, step as f32 * 10.0, "field at step {step}");
            assert_eq!(channel_value(world.resource::<Shown>().0, 0), red, "colour at step {step}");
        }
    }

    /// A field showing a colour that changes elsewhere (a drag in the square)
    /// must not write what it shows back over the newer colour.
    #[test]
    fn a_field_showing_another_edit_does_not_write_it_back() {
        let mut app = channel_app(|| {});
        app.add_systems(
            Update,
            (|mut shown: ResMut<Shown>| shown.0[0] += 10.0 / 255.0)
                .after(crate::reactive::run_reactions)
                .before(channel_edit),
        );
        for step in 1..=10 {
            app.update();
            let red = channel_value(app.world().resource::<Shown>().0, 0);
            assert_eq!(red, step as f32 * 10.0, "colour at step {step}");
        }
    }

    #[test]
    fn focusing_the_box_does_not_round_the_colour() {
        let start = [0.3333, 0.2, 0.1, 1.0];
        let (mut app, input) = hex_app(start);
        let shown = to_hex(start, true);
        type_in(&mut app, input, &shown);
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.world().resource::<Shown>().0, start);
    }
}
