//! Text input — a single-line editable field (click to focus, type to edit).

use bevy::input::keyboard::Key;
use bevy::input::ButtonState;
use bevy::prelude::*;
use bevy::text::TextLayoutInfo;
use bevy::ui::ComputedNode;
use crate::UiCursor;
use bevy::window::{Ime, SystemCursorIcon, WindowEvent};

use super::ime::{byte_to_char, compose, composed_caret, ImeComposition};
use crate::reactive::Rx;
use crate::font::ui_font;
use crate::interaction::{BLOCK, PASS_THROUGH};
use crate::style::{Role, Styled, WidgetState};
use crate::theme::*;
use crate::UiInteraction;

/// Horizontal padding inside the input box (matches the box's `padding` x), so
/// the caret/click math measures from where the text actually starts.
///
/// **A caller that replaces the input's `Node` must keep this as its horizontal
/// padding.** The caret, the selection highlight and click-to-caret all position
/// from `PAD_X`, not from the box's actual padding, so a different value renders
/// the text at one offset and the caret at another — the caret sits outside the
/// first glyph and every click lands a character or two off. Public for exactly
/// that reason: a caller restyling the box needs to be able to name it.
pub const PAD_X: f32 = 8.0;
/// Caret height + vertical offset (the box is `padding` y = 5 over a ~12px font).
const CARET_H: f32 = 14.0;
const CARET_TOP: f32 = 6.0;
/// Advance (px/char) used before the field has been measured, or while empty.
const FALLBACK_ADVANCE: f32 = 6.0;

/// Marks a single-line [`text_input`] (not the multi-line `textarea`, which
/// shares [`EmberTextInput`]) so the caret-positioning / measure / click systems
/// only touch single-line fields.
#[derive(Component)]
pub(crate) struct SingleLineInput;

/// Shared state for text-input-like widgets (single line + textarea). Public so
/// panels in other crates can read the typed `value` (and clear it on submit).
#[derive(Component)]
pub struct EmberTextInput {
    pub value: String,
    pub focused: bool,
    pub text_entity: Entity,
    pub placeholder: String,
    pub caret: Entity,
    /// When true, the value renders masked (`••••`) — for password fields.
    pub password: bool,
    /// When true, the whole value is "selected" (highlighted): the next typed
    /// character replaces it, and Backspace/Delete clears it. Set on a fresh
    /// focus where the caller wants select-all (e.g. inline rename), and cleared
    /// the moment the user edits.
    pub select_all: bool,
    /// Caret position as a char index into `value` (`0..=len`). Insert/Backspace/
    /// Delete and the arrow keys act here; a click places it (single-line fields).
    pub caret_index: usize,
    /// Measured average advance (logical px per char) of the current value, from
    /// the text node's [`TextLayoutInfo`] — the same probe-style measurement the
    /// code editor uses to map clicks↔columns. `FALLBACK_ADVANCE` until measured.
    /// Only a fallback: exact positions come from `offsets` once measured.
    pub advance: f32,
    /// Exact caret x offsets (logical px from the text's left edge), one per
    /// caret slot `0..=chars`, read from the parley layout's per-cluster
    /// advances. An average advance is wrong for proportional fonts (the caret
    /// lands mid-glyph and click rounding skips slots); these are the real
    /// glyph boundaries. Empty until measured — fall back to `advance`.
    pub offsets: Vec<f32>,
    /// Anchor (char index) of a drag selection: the selection spans from here to
    /// `caret_index` (either direction). `None`, or anchor == caret, means no
    /// selection. Set on press by the drag-select system; collapsed by caret
    /// motion and consumed (deleted/replaced) by edits. Single-line fields only.
    pub sel_anchor: Option<usize>,
    /// Extra left indent (logical px) of the text past [`PAD_X`], for an icon
    /// drawn inside the box (see [`search_input`]). The caret, the selection
    /// and click-to-caret all add it, so they stay on the text it pushes right.
    pub lead: f32,
}

impl EmberTextInput {
    /// Where the text starts, in logical px from the box's left edge.
    fn text_left(&self) -> f32 {
        PAD_X + self.lead
    }

    /// The normalized `(start, end)` char range of the drag selection, or
    /// `None` when nothing is selected. `start < end` always.
    pub fn selection_range(&self) -> Option<(usize, usize)> {
        let a = self.sel_anchor?;
        let b = self.caret_index;
        if a == b {
            return None;
        }
        Some((a.min(b), a.max(b)))
    }

    /// Caret x (logical px from the text's left edge) for char boundary `idx`.
    /// Uses the measured per-glyph `offsets` when they cover the current value,
    /// else estimates from the average advance (pre-measure / layout lag).
    pub fn caret_x(&self, idx: usize) -> f32 {
        self.offsets
            .get(idx)
            .copied()
            .unwrap_or(idx as f32 * self.advance)
    }
}

/// The chars of `s` in the char-index range `[a, b)`.
fn char_slice(s: &str, a: usize, b: usize) -> String {
    let (start, end) = (byte_offset(s, a), byte_offset(s, b));
    s[start..end].to_string()
}

/// Marks the drag-selection highlight bar; points at the input box it belongs
/// to (spawned behind the text so glyphs render over it).
#[derive(Component)]
pub(crate) struct SelectionHighlight(Entity);

/// The text + color to display for an input's current value (masked for password
/// fields; the muted placeholder when empty).
pub(crate) fn display_for(value: &str, placeholder: &str, password: bool) -> (String, (u8, u8, u8)) {
    if value.is_empty() {
        (placeholder.to_string(), text_muted())
    } else if password {
        ("\u{2022}".repeat(value.chars().count()), text_primary())
    } else {
        (value.to_string(), text_primary())
    }
}

/// Spawn a blinking-caret bar (hidden until the input is focused).
pub(crate) fn caret(commands: &mut Commands) -> Entity {
    commands
        .spawn((
            Node {
                width: Val::Px(1.0),
                height: Val::Px(14.0),
                margin: UiRect::left(Val::Px(1.0)),
                display: Display::None,
                ..default()
            },
            BackgroundColor(rgb(accent())),
            PASS_THROUGH,
            Name::new("caret"),
        ))
        .id()
}

/// A single-line text input. Click to focus, type to edit (basic: character
/// entry + backspace; no cursor/selection yet).
pub fn text_input(
    commands: &mut Commands,
    font: &bevy::text::FontSource,
    placeholder: &str,
    value: &str,
) -> Entity {
    build_input(commands, font, placeholder, value, false)
}

/// A [`text_input`] whose value renders masked (`••••`) — for passwords.
pub fn password_input(
    commands: &mut Commands,
    font: &bevy::text::FontSource,
    placeholder: &str,
    value: &str,
) -> Entity {
    build_input(commands, font, placeholder, value, true)
}

fn build_input(
    commands: &mut Commands,
    font: &bevy::text::FontSource,
    placeholder: &str,
    value: &str,
    password: bool,
) -> Entity {
    let (disp, col) = display_for(value, placeholder, password);
    let box_e = commands
        .spawn((
            Node {
                min_width: Val::Px(180.0),
                padding: UiRect::axes(Val::Px(8.0), Val::Px(5.0)),
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(4.0)),
                // Single-line input: clip overflowing text instead of letting it
                // wrap the box taller (the caret math assumes one line).
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(rgb(popup_bg())),
            BorderColor::all(rgb(border())),
            UiInteraction::default(),
            // Needed to map a click's x to a caret index (code-editor technique).
            UiCursor::default(),
            SingleLineInput,
            Styled::new(Role::Input),
            crate::cursor_icon::HoverCursor(SystemCursorIcon::Text),
            Name::new("text-input"),
        ))
        .id();
    let text = commands
        .spawn((
            Text::new(disp),
            ui_font(font, 12.0),
            TextColor(rgb(col)),
            bevy::text::TextLayout::no_wrap(),
            // Selection highlight (drawn behind the glyphs when `select_all`).
            BackgroundColor(Color::NONE),
        ))
        .id();
    // The text rides in its own clipping node rather than relying on the box's
    // `overflow`. Callers restyle the box by inserting a whole new `Node`, and
    // nearly every one of them dropped the clip doing it, so a long value ran out
    // of the box and under whatever sat beside it (the inspector's entity name
    // under its colour dot and eye). A child the caller never touches keeps the
    // clip whatever the box's `Node` says. `min_width: 0` is what lets it shrink
    // below the text's own width at all.
    let clip = commands
        .spawn((
            Node {
                flex_grow: 1.0,
                flex_shrink: 1.0,
                min_width: Val::Px(0.0),
                align_items: AlignItems::Center,
                overflow: Overflow::clip(),
                ..default()
            },
            PASS_THROUGH,
            Name::new("text-input-clip"),
        ))
        .id();
    commands.entity(clip).add_child(text);
    // Drag-selection highlight, positioned/sized by `text_input_selection_pos`.
    // Spawned before the text child so the glyphs draw over it.
    let sel = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(PAD_X),
                top: Val::Px(CARET_TOP),
                width: Val::Px(0.0),
                height: Val::Px(CARET_H),
                display: Display::None,
                ..default()
            },
            BackgroundColor(rgb(accent()).with_alpha(0.45)),
            PASS_THROUGH,
            SelectionHighlight(box_e),
            Name::new("selection"),
        ))
        .id();
    // Absolute caret positioned by `text_input_caret_pos` at `PAD_X + idx*advance`
    // (out of flow, so it floats over the text without affecting its layout).
    let car = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(PAD_X),
                top: Val::Px(CARET_TOP),
                width: Val::Px(1.0),
                height: Val::Px(CARET_H),
                display: Display::None,
                ..default()
            },
            BackgroundColor(Color::WHITE),
            PASS_THROUGH,
            Name::new("caret"),
        ))
        .id();
    commands.entity(box_e).insert(EmberTextInput {
        value: value.to_string(),
        focused: false,
        text_entity: text,
        placeholder: placeholder.to_string(),
        caret: car,
        password,
        select_all: false,
        caret_index: value.chars().count(),
        advance: FALLBACK_ADVANCE,
        offsets: Vec::new(),
        sel_anchor: None,
        lead: 0.0,
    });
    commands.entity(box_e).add_children(&[sel, clip, car]);
    box_e
}

/// How far a [`search_input`]'s text sits past [`PAD_X`]: the magnifier and
/// the gap after it. A caller that replaces the box's `Node` must keep its left
/// padding at `PAD_X + SEARCH_LEAD`.
pub const SEARCH_LEAD: f32 = 19.0;

/// A [`text_input`] with a magnifying glass inside its left edge, for filter
/// and search fields.
///
/// The glass is inside the box rather than beside it, so the field reads as
/// one control. Putting it there used to be impossible: the caret and
/// click-to-caret assumed the text began at [`PAD_X`], so any icon that pushed
/// the text right put the caret off it. The input's `lead` now carries the
/// extra indent and every one of those positions adds it.
pub fn search_input(
    commands: &mut Commands,
    fonts: &crate::font::EmberFonts,
    placeholder: &str,
    value: &str,
) -> Entity {
    let input = build_input(commands, &fonts.ui, placeholder, value, false);
    let glass = crate::font::icon_text(commands, &fonts.phosphor, "magnifying-glass", text_muted(), 13.0);
    commands.entity(glass).insert(PASS_THROUGH);
    // Out of flow, full height, so the glyph centres vertically however tall
    // the caller makes the box.
    let slot = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(PAD_X),
                top: Val::Px(0.0),
                bottom: Val::Px(0.0),
                align_items: AlignItems::Center,
                ..default()
            },
            PASS_THROUGH,
            Name::new("search-input-glass"),
        ))
        .id();
    commands.entity(slot).add_child(glass);
    commands.entity(input).add_child(slot);
    commands.entity(input).insert(crate::style::StyleOwnsPadding);
    commands.entity(input).entry::<Node>().and_modify(|mut n| {
        n.padding = UiRect::new(Val::Px(PAD_X + SEARCH_LEAD), Val::Px(PAD_X), Val::Px(5.0), Val::Px(5.0));
    });
    commands.entity(input).entry::<EmberTextInput>().and_modify(|mut i| {
        i.lead = SEARCH_LEAD;
    });
    input
}

/// Two-way bind a [`text_input`] to a `String` piece of state. While the input
/// is focused, the user's edits flow to state; while unfocused, external changes
/// flow back into the input (without clobbering typing).
pub fn bind_text_input(
    commands: &mut Commands,
    input: Entity,
    get: impl Fn(&Rx) -> String + Send + Sync + 'static,
    set: impl Fn(&mut World, String) + Send + Sync + 'static,
) {
    // Anchored to the input: this clones the value, placeholder and the `get`
    // result every frame, and did so for every text input in every pane the user
    // had ever opened — including hidden dock tabs, which a bare `react` cannot
    // skip because it has no entity to locate.
    crate::reactive::react_anchored(commands, input, move |world: &mut World| {
        if world.get_entity(input).is_err() {
            return false;
        }
        let Some((focused, widget_val, text_e, ph, password)) = world
            .get::<EmberTextInput>(input)
            .map(|i| (i.focused, i.value.clone(), i.text_entity, i.placeholder.clone(), i.password))
        else {
            return true;
        };
        let state_val = get(&Rx::new(&*world));
        if focused {
            // User is editing → push to state.
            if widget_val != state_val {
                set(world, widget_val);
            }
        } else if widget_val != state_val {
            // External change → reflect into the input + its displayed text.
            if let Some(mut i) = world.get_mut::<EmberTextInput>(input) {
                i.value = state_val.clone();
                // Keep the caret within the new value.
                let n = state_val.chars().count();
                if i.caret_index > n {
                    i.caret_index = n;
                }
            }
            let (disp, col) = display_for(&state_val, &ph, password);
            if let Some(mut t) = world.get_mut::<Text>(text_e) {
                t.0 = disp;
            }
            if let Some(mut c) = world.get_mut::<TextColor>(text_e) {
                c.0 = rgb(col);
            }
        }
        true
    });
}

/// Max gap (seconds) between two presses on the same input to count as a
/// double-click (which selects the whole value).
const DOUBLE_CLICK_SECS: f32 = 0.4;

#[allow(clippy::type_complexity)]
pub(crate) fn text_input_focus(
    mouse: Res<ButtonInput<MouseButton>>,
    time: Res<Time>,
    mut inputs: Query<(
        Entity,
        &UiInteraction,
        &mut EmberTextInput,
        // Optional: a screen that paints its own fields (the launcher) takes
        // them off the theme, and a field without `Styled` must still focus.
        // Requiring it here once made every such field unclickable.
        Option<&mut Styled>,
        &ComputedNode,
        Option<&UiCursor>,
    )>,
    // Last press: which input it landed on (if any) + when, for double-click detection.
    mut last_click: Local<Option<(Entity, f32)>>,
) {
    // Only react to the press itself. The input under the press (if any) takes
    // focus; a press anywhere else — empty space or another widget — blurs every
    // input (off-click to dismiss).
    if !mouse.just_pressed(MouseButton::Left) {
        return;
    }
    let clicked = inputs
        .iter()
        .find(|(_, i, _, _, _, _)| matches!(i, UiInteraction::Pressed))
        .map(|(e, _, _, _, _, _)| e);

    // A second press on the same input within the threshold → double-click.
    let now = time.elapsed_secs();
    let double_click = matches!(
        (clicked, *last_click),
        (Some(c), Some((last_e, last_t))) if c == last_e && now - last_t < DOUBLE_CLICK_SECS
    );
    *last_click = clicked.map(|e| (e, now));

    for (e, _, mut inp, styled, cn, rcp) in &mut inputs {
        let focus = Some(e) == clicked;
        if inp.focused != focus {
            inp.focused = focus;
            if let Some(mut styled) = styled {
                styled.state = if focus {
                    WidgetState::Active
                } else {
                    WidgetState::Normal
                };
            }
        }
        if !focus {
            if inp.sel_anchor.is_some() {
                inp.sel_anchor = None;
            }
            continue;
        }
        if double_click && !inp.value.is_empty() {
            // Double-click selects the whole value (next type/Backspace wipes it).
            inp.select_all = true;
            inp.sel_anchor = None;
            continue;
        }
        // Single click → drop any selection and drop the caret where it landed.
        inp.select_all = false;
        inp.sel_anchor = None;
        if let Some(nrm) = rcp.and_then(|r| r.normalized) {
            // Click x in the box's local logical space → char index via the
            // measured advance (the code editor's column hit-test, no gutter).
            inp.caret_index = index_at_cursor(&inp, cn, nrm);
        } else {
            inp.caret_index = inp.value.chars().count();
        }
    }
}

/// Byte offset of char index `i` in `s` (`s.len()` when `i` is at/after the end).
fn byte_offset(s: &str, i: usize) -> usize {
    s.char_indices().nth(i).map(|(b, _)| b).unwrap_or(s.len())
}

/// Delete whatever is selected (select-all or a drag range) ahead of an edit
/// key acting, leaving `idx` where the removed span began. No-op when nothing
/// is selected. `range` is the pre-computed [`EmberTextInput::selection_range`].
fn wipe_selection(inp: &mut EmberTextInput, range: Option<(usize, usize)>, idx: &mut usize) {
    if inp.select_all {
        inp.value.clear();
        inp.select_all = false;
        *idx = 0;
    } else if let Some((a, b)) = range {
        let (s, e) = (byte_offset(&inp.value, a), byte_offset(&inp.value, b));
        inp.value.replace_range(s..e, "");
        *idx = a;
    }
    inp.sel_anchor = None;
}

/// Char index under the cursor, from the box's [`UiCursor`] and
/// the measured advance — the same hit-test `text_input_focus` uses for clicks.
/// The caret's (and selection's) top and height in the box: as tall as the
/// text's font, centred on the box's height. Before the box is laid out it
/// falls back to the fixed offsets sized for the default 28px box.
fn caret_band(cn: &ComputedNode, font: Option<&TextFont>) -> (Val, Val) {
    let height = match font.map(|f| &f.font_size) {
        Some(bevy::text::FontSize::Px(px)) => (px * 1.2).round(),
        _ => CARET_H,
    };
    let box_h = cn.size().y * cn.inverse_scale_factor();
    if box_h <= 0.0 {
        return (Val::Px(CARET_TOP), Val::Px(height));
    }
    (Val::Px(((box_h - height) * 0.5).round()), Val::Px(height))
}

/// Clamped to `0..=len`, including while the cursor is dragged outside the box
/// (normalized keeps extrapolating, which is what lets a drag select to the
/// ends).
fn index_at_cursor(inp: &EmberTextInput, cn: &ComputedNode, nrm: Vec2) -> usize {
    let width = cn.size().x * cn.inverse_scale_factor();
    let local_x = (nrm.x + 0.5) * width - inp.text_left();
    let n = inp.value.chars().count();
    if inp.offsets.len() == n + 1 {
        // Nearest measured glyph boundary — exact for proportional fonts.
        inp.offsets
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                (local_x - **a).abs().total_cmp(&(local_x - **b).abs())
            })
            .map(|(i, _)| i)
            .unwrap_or(n)
    } else {
        let adv = inp.advance.max(0.1);
        let idx = (local_x / adv).round().max(0.0) as usize;
        idx.min(n)
    }
}

/// Drag selection: press in an input anchors a selection at the caret, moving
/// the mouse while held sweeps `caret_index` (so the selection spans anchor →
/// cursor), release collapses an empty selection back to a plain caret.
///
/// Runs after [`text_input_focus`] so the press frame anchors at the caret
/// that click just placed (focus also cleared any previous selection).
#[allow(clippy::type_complexity)]
pub(crate) fn text_input_drag_select(
    mouse: Res<ButtonInput<MouseButton>>,
    mut inputs: Query<
        (
            Entity,
            &UiInteraction,
            &mut EmberTextInput,
            &ComputedNode,
            &UiCursor,
        ),
        With<SingleLineInput>,
    >,
    // The input a left-drag is currently selecting in, if any.
    mut dragging: Local<Option<Entity>>,
) {
    if mouse.just_pressed(MouseButton::Left) {
        *dragging = inputs
            .iter()
            // A double-click just select-all'd — don't fight it with a drag.
            .find(|(_, i, inp, _, _)| {
                matches!(i, UiInteraction::Pressed) && inp.focused && !inp.select_all
            })
            .map(|(e, _, _, _, _)| e);
        if let Some(e) = *dragging {
            if let Ok((_, _, mut inp, _, _)) = inputs.get_mut(e) {
                let at = inp.caret_index;
                inp.sel_anchor = Some(at);
            }
        }
        return;
    }
    let Some(e) = *dragging else { return };
    let Ok((_, _, mut inp, cn, rcp)) = inputs.get_mut(e) else {
        *dragging = None;
        return;
    };
    if !mouse.pressed(MouseButton::Left) {
        // Release: a zero-width selection is just a caret.
        if inp.selection_range().is_none() && inp.sel_anchor.is_some() {
            inp.sel_anchor = None;
        }
        *dragging = None;
        return;
    }
    if let Some(nrm) = rcp.normalized {
        let idx = index_at_cursor(&inp, cn, nrm);
        if idx != inp.caret_index {
            inp.caret_index = idx;
        }
    }
}

/// Show/size the selection highlight bar over the selected span (focused
/// single-line fields only); hidden otherwise.
pub(crate) fn text_input_selection_pos(
    comp: Res<ImeComposition>,
    inputs: Query<(&EmberTextInput, &ComputedNode), With<SingleLineInput>>,
    fonts: Query<&TextFont>,
    mut bars: Query<(&SelectionHighlight, &mut Node)>,
) {
    for (bar, mut n) in &mut bars {
        let Ok((inp, cn)) = inputs.get(bar.0) else { continue };
        let (top, height) = caret_band(cn, fonts.get(inp.text_entity).ok());
        if n.top != top || n.height != height {
            n.top = top;
            n.height = height;
        }
        // A composition draws over the selection it will replace.
        let shown = inp.focused && !comp.is_composing(bar.0);
        match (shown, inp.selection_range()) {
            (true, Some((a, b))) => {
                let (xa, xb) = (inp.caret_x(a), inp.caret_x(b));
                let left = Val::Px(inp.text_left() + xa);
                let width = Val::Px(xb - xa);
                if n.display != Display::Flex || n.left != left || n.width != width {
                    n.display = Display::Flex;
                    n.left = left;
                    n.width = width;
                }
            }
            _ => {
                if n.display != Display::None {
                    n.display = Display::None;
                }
            }
        }
    }
}

/// The inputs [`text_input_type`] edits, shared with [`type_ime`] so a commit
/// lands through the same query the keys go through. The entity is there for
/// the IME: a composition is owned by one input and has to find it again.
type TypingInputs<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut EmberTextInput,
        Option<&'static SingleLineInput>,
    ),
>;

/// Apply typed keys and IME input to the focused text input.
///
/// Reads [`WindowEvent`] rather than `KeyboardInput` and `Ime` separately:
/// they are two queues, and reading them one after the other cannot recover
/// the order the OS sent them in. Hangul depends on that order, because a
/// syllable's commit and the key that finished it (Space, Backspace, an arrow)
/// arrive interleaved, and applying the key first moves the caret before the
/// syllable lands.
pub(crate) fn text_input_type(
    mut events: MessageReader<WindowEvent>,
    keys: Res<ButtonInput<KeyCode>>,
    mut comp: ResMut<ImeComposition>,
    mut inputs: TypingInputs,
    mut texts: Query<(&mut Text, &mut TextColor)>,
) {
    let ctrl = keys.pressed(KeyCode::ControlLeft)
        || keys.pressed(KeyCode::ControlRight)
        || keys.pressed(KeyCode::SuperLeft)
        || keys.pressed(KeyCode::SuperRight);
    for event in events.read() {
        let ev = match event {
            WindowEvent::KeyboardInput(ev) => ev,
            WindowEvent::Ime(ime) => {
                type_ime(ime, &mut comp, &mut inputs, &mut texts);
                continue;
            }
            _ => continue,
        };
        // `Key::Process` is a key the IME consumed (Windows reports
        // `VK_PROCESSKEY`): the Backspace that removes a jamo, the Space or
        // Enter that finishes a syllable. Its effect arrives as `Ime` messages,
        // so acting on it as well would delete a committed character or type a
        // second space.
        if ev.state != ButtonState::Pressed || matches!(ev.logical_key, Key::Process) {
            continue;
        }
        for (_, mut inp, single) in &mut inputs {
            if !inp.focused {
                continue;
            }
            // Clipboard shortcuts (Ctrl/Cmd + V/C/X/A). Handled up front so
            // the plain character branch never types a literal "v".
            if ctrl {
                match ev.key_code {
                    KeyCode::KeyV => {
                        if let Some(pasted) = clipboard_get() {
                            let pasted = pasted.replace('\r', "");
                            if inp.select_all {
                                inp.value.clear();
                                inp.select_all = false;
                                inp.caret_index = 0;
                            } else if let Some((a, b)) = inp.selection_range() {
                                // Paste over a drag selection: replace it.
                                let (s, e) = (byte_offset(&inp.value, a), byte_offset(&inp.value, b));
                                inp.value.replace_range(s..e, "");
                                inp.caret_index = a;
                            }
                            inp.sel_anchor = None;
                            if single.is_some() {
                                // Single-line: newlines become spaces, insert at caret.
                                let pasted = pasted.replace('\n', " ");
                                let len = inp.value.chars().count();
                                let idx = inp.caret_index.min(len);
                                let b = byte_offset(&inp.value, idx);
                                inp.value.insert_str(b, &pasted);
                                inp.caret_index = idx + pasted.chars().count();
                            } else {
                                inp.value.push_str(&pasted);
                            }
                        }
                    }
                    KeyCode::KeyC => {
                        // Copy the drag selection when there is one, else the whole value.
                        match inp.selection_range() {
                            Some((a, b)) => clipboard_set(&char_slice(&inp.value, a, b)),
                            None => clipboard_set(&inp.value),
                        }
                    }
                    KeyCode::KeyX => {
                        if let Some((a, b)) = inp.selection_range() {
                            clipboard_set(&char_slice(&inp.value, a, b));
                            let (s, e) = (byte_offset(&inp.value, a), byte_offset(&inp.value, b));
                            inp.value.replace_range(s..e, "");
                            inp.caret_index = a;
                            inp.sel_anchor = None;
                        } else {
                            clipboard_set(&inp.value);
                            inp.value.clear();
                            inp.caret_index = 0;
                            inp.select_all = false;
                        }
                    }
                    KeyCode::KeyA => {
                        inp.select_all = true;
                        inp.sel_anchor = None;
                        continue;
                    }
                    _ => continue,
                }
                let (text_e, val, ph, pw) = (inp.text_entity, inp.value.clone(), inp.placeholder.clone(), inp.password);
                if let Ok((mut t, mut c)) = texts.get_mut(text_e) {
                    let (disp, col) = display_for(&val, &ph, pw);
                    *t = Text::new(disp);
                    c.0 = rgb(col);
                }
                break;
            }
            let selected = inp.select_all;
            if single.is_some() {
                // Single-line: edits + caret moves act at `caret_index`. A drag
                // selection behaves like a partial select-all: typing/paste
                // replaces it, Backspace/Delete removes it, caret motion
                // collapses it.
                let len = inp.value.chars().count();
                let mut idx = inp.caret_index.min(len);
                let range = inp.selection_range();
                match &ev.logical_key {
                    Key::Character(s) => {
                        wipe_selection(&mut inp, range, &mut idx);
                        let b = byte_offset(&inp.value, idx);
                        inp.value.insert_str(b, s);
                        idx += s.chars().count();
                    }
                    Key::Space => {
                        wipe_selection(&mut inp, range, &mut idx);
                        let b = byte_offset(&inp.value, idx);
                        inp.value.insert(b, ' ');
                        idx += 1;
                    }
                    Key::Backspace => {
                        if selected || range.is_some() {
                            wipe_selection(&mut inp, range, &mut idx);
                        } else if idx > 0 {
                            let (start, end) =
                                (byte_offset(&inp.value, idx - 1), byte_offset(&inp.value, idx));
                            inp.value.replace_range(start..end, "");
                            idx -= 1;
                        }
                    }
                    Key::Delete => {
                        if selected || range.is_some() {
                            wipe_selection(&mut inp, range, &mut idx);
                        } else if idx < len {
                            let (start, end) =
                                (byte_offset(&inp.value, idx), byte_offset(&inp.value, idx + 1));
                            inp.value.replace_range(start..end, "");
                        }
                    }
                    Key::ArrowLeft => {
                        inp.select_all = false;
                        inp.sel_anchor = None;
                        idx = idx.saturating_sub(1);
                    }
                    Key::ArrowRight => {
                        inp.select_all = false;
                        inp.sel_anchor = None;
                        idx = (idx + 1).min(len);
                    }
                    Key::Home => {
                        inp.select_all = false;
                        inp.sel_anchor = None;
                        idx = 0;
                    }
                    Key::End => {
                        inp.select_all = false;
                        inp.sel_anchor = None;
                        idx = len;
                    }
                    // Enter is a submit/commit gesture other systems own (see
                    // `form::form_enter_submit`); never a literal newline in a
                    // single-line field.
                    _ => continue,
                }
                inp.caret_index = idx;
            } else {
                // Multi-line textarea: append/pop at the end (its pre-caret behavior).
                match &ev.logical_key {
                    Key::Character(s) => {
                        if selected {
                            inp.value.clear();
                            inp.select_all = false;
                        }
                        inp.value.push_str(s);
                    }
                    Key::Space => {
                        if selected {
                            inp.value.clear();
                            inp.select_all = false;
                        }
                        inp.value.push(' ');
                    }
                    Key::Enter => inp.value.push('\n'),
                    Key::Backspace | Key::Delete => {
                        if selected {
                            inp.value.clear();
                            inp.select_all = false;
                        } else if matches!(ev.logical_key, Key::Backspace) {
                            inp.value.pop();
                        }
                    }
                    _ => continue,
                }
            }
            let (text_e, val, ph, pw) = (inp.text_entity, inp.value.clone(), inp.placeholder.clone(), inp.password);
            if let Ok((mut t, mut c)) = texts.get_mut(text_e) {
                let (disp, col) = display_for(&val, &ph, pw);
                *t = Text::new(disp);
                c.0 = rgb(col);
            }
            break;
        }
    }
}

/// Apply one IME message: track the preedit, or insert a commit at the caret.
fn type_ime(
    ime: &Ime,
    comp: &mut ImeComposition,
    inputs: &mut TypingInputs,
    texts: &mut Query<(&mut Text, &mut TextColor)>,
) {
    let focused = inputs.iter().find(|(_, i, _)| i.focused).map(|(e, _, _)| e);
    match ime {
        Ime::Preedit { value, cursor, .. } => {
            let Some(e) = focused.filter(|_| !value.is_empty()) else {
                comp.clear_text();
                return;
            };
            comp.owner = Some(e);
            comp.text = value.clone();
            // Only a highlighted span places the caret. A collapsed one is
            // `GCS_CURSORPOS`, which the Microsoft Korean IME reports as 0 for
            // the syllable it is building: honouring it drew the caret one
            // cell behind every syllable. The end of the preedit is where the
            // next jamo goes in every IME, so a collapsed cursor falls back to it.
            comp.cursor = cursor
                .filter(|(start, end)| start != end)
                .map(|(_, end)| byte_to_char(value, end));
            comp.discard_commit = false;
        }
        Ime::Commit { value, .. } => {
            comp.clear_text();
            if std::mem::take(&mut comp.discard_commit) || value.is_empty() {
                return;
            }
            let Some(e) = focused else { return };
            let Ok((_, mut inp, single)) = inputs.get_mut(e) else {
                return;
            };
            insert_committed(&mut inp, single.is_some(), value);
            let (text_e, val, ph, pw) = (
                inp.text_entity,
                inp.value.clone(),
                inp.placeholder.clone(),
                inp.password,
            );
            if let Ok((mut t, mut c)) = texts.get_mut(text_e) {
                let (disp, col) = display_for(&val, &ph, pw);
                *t = Text::new(disp);
                c.0 = rgb(col);
            }
        }
        // winit sends any flushed commit before `Disabled`, and starts a new
        // composition with `Enabled`, so past either one there is no
        // duplicate left to discard.
        Ime::Disabled { .. } => {
            comp.clear_text();
            comp.discard_commit = false;
        }
        Ime::Enabled { .. } => comp.discard_commit = false,
    }
}

/// Insert IME-committed text the way a typed character goes in: over the
/// selection, at the caret (single line) or at the end (textarea).
pub(crate) fn insert_committed(inp: &mut EmberTextInput, single_line: bool, s: &str) {
    if single_line {
        let s = s.replace(['\r', '\n'], " ");
        let len = inp.value.chars().count();
        let mut idx = inp.caret_index.min(len);
        let range = inp.selection_range();
        wipe_selection(inp, range, &mut idx);
        let b = byte_offset(&inp.value, idx);
        inp.value.insert_str(b, &s);
        inp.caret_index = idx + s.chars().count();
    } else {
        if inp.select_all {
            inp.value.clear();
            inp.select_all = false;
        }
        inp.value.push_str(s);
    }
}

/// Reflect programmatic `value` changes into the displayed text.
///
/// Panels clear/rewrite `EmberTextInput.value` directly on submit (send a
/// message, create a team, …), but the Text child was only redrawn by the
/// typing system — so a cleared composer kept *showing* the sent message until
/// the next keystroke. This syncs the display (back to the placeholder when
/// emptied) and clamps the caret/selection whenever the value changes for any
/// reason; its own writes bypass change detection so it settles instead of
/// re-triggering itself every frame.
pub(crate) fn text_input_sync(
    mut inputs: Query<&mut EmberTextInput, Changed<EmberTextInput>>,
    mut texts: Query<(&mut Text, &mut TextColor)>,
) {
    for mut inp in &mut inputs {
        let inp = inp.bypass_change_detection();
        let n = inp.value.chars().count();
        if inp.caret_index > n {
            inp.caret_index = n;
        }
        if let Some(a) = inp.sel_anchor {
            if a > n {
                inp.sel_anchor = Some(n);
            }
        }
        if inp.value.is_empty() {
            inp.select_all = false;
            inp.sel_anchor = None;
        }
        let Ok((mut t, mut c)) = texts.get_mut(inp.text_entity) else {
            continue;
        };
        let (disp, col) = display_for(&inp.value, &inp.placeholder, inp.password);
        if t.0 != disp {
            t.0 = disp;
        }
        let col = rgb(col);
        if c.0 != col {
            c.0 = col;
        }
    }
}

/// Close the `Bound<String>` loop so a text input can be `bind_2way`'d.
///
/// Every other interactive widget stores its model in `Bound<T>` and treats the
/// component as presentation, but `EmberTextInput` predates that and owns its
/// `value` outright — too much reads and writes it directly to invert now. So
/// this reconciles the two, which is what lets a plugin's `Str256` field get a
/// text box in the inspector on the same binding machinery as its sliders.
///
/// **Typing wins over the model.** When the field is focused the user is the
/// source of truth, and pulling the model in would fight every keystroke — the
/// binding's setter has already been handed the new text by then anyway. When
/// it is not focused, the model wins, so an external change shows up.
///
/// Neither write bypasses change detection, and it still settles: the equality
/// guard means a write only happens while the two actually differ, and one
/// update makes them agree. Marking the widget dirty is in fact required —
/// [`text_input_sync`] redraws off `Changed<EmberTextInput>`, so a bypassed
/// write here would update the model and leave the box showing the old text.
pub(crate) fn text_input_bound_sync(
    mut inputs: Query<(&mut EmberTextInput, &mut crate::reactive::Bound<String>)>,
) {
    for (mut inp, mut bound) in &mut inputs {
        if inp.value == bound.0 {
            continue;
        }
        if inp.focused {
            bound.0 = inp.value.clone();
        } else {
            let next = bound.0.clone();
            inp.caret_index = inp.caret_index.min(next.chars().count());
            inp.sel_anchor = None;
            inp.value = next;
        }
    }
}

/// Measure per-char caret boundaries from the text node's shaped parley layout
/// (via [`bevy::text::ComputedTextBlock`]). Each cluster's advance yields the
/// exact x of every caret slot, so the caret sits between the right glyphs and
/// clicks hit every position — an averaged advance drifts on proportional
/// fonts. Also keeps the average `advance` as the pre-measure fallback. Skips
/// empty fields (the layout holds the placeholder, not the value).
///
/// While an IME composition is showing, the layout holds the value with the
/// preedit spliced in, so that is what gets measured; measuring the value alone
/// would never match the layout and the caret would fall back to the average
/// advance for the whole composition.
pub(crate) fn text_input_measure(
    comp: Res<ImeComposition>,
    mut inputs: Query<(Entity, &mut EmberTextInput), With<SingleLineInput>>,
    layouts: Query<(&TextLayoutInfo, &bevy::text::ComputedTextBlock)>,
) {
    for (e, mut inp) in &mut inputs {
        let shown = if comp.is_composing(e) {
            compose(&inp, true, &comp.text).0
        } else {
            inp.value.clone()
        };
        let n = shown.chars().count();
        if n == 0 {
            if !inp.offsets.is_empty() {
                inp.offsets.clear();
            }
            continue;
        }
        let Ok((info, block)) = layouts.get(inp.text_entity) else {
            continue;
        };
        let sf = if info.scale_factor > 0.0 { info.scale_factor } else { 1.0 };
        let adv = (info.size.x / sf) / n as f32;
        if adv > 0.5 && (adv - inp.advance).abs() > 0.01 {
            inp.advance = adv;
        }
        // What the layout actually shaped (bullets for password fields — same
        // char count as the value, so slots map 1:1).
        let (disp, _) = display_for(&shown, &inp.placeholder, inp.password);
        let mut offsets: Vec<f32> = Vec::with_capacity(n + 1);
        offsets.push(0.0);
        let mut x = 0.0f32;
        // Single line (no_wrap); logical order == visual order for LTR text.
        for line in block.buffer().lines() {
            for run in line.runs() {
                for cluster in run.clusters() {
                    let chars = disp
                        .get(cluster.text_range())
                        .map(|s| s.chars().count())
                        .unwrap_or(1)
                        .max(1);
                    let cadv = cluster.advance() / sf;
                    // A multi-char cluster (ligature) gets evenly split slots.
                    for k in 1..=chars {
                        offsets.push(x + cadv * k as f32 / chars as f32);
                    }
                    x += cadv;
                }
            }
        }
        // Commit only when the layout matches the value — while the shaper is
        // a frame behind a keystroke, stale boundaries would misplace the
        // caret; `caret_x` falls back to the average advance instead.
        if offsets.len() == n + 1 {
            if inp.offsets != offsets {
                inp.offsets = offsets;
            }
        } else if !inp.offsets.is_empty() && inp.offsets.len() != n + 1 {
            inp.offsets.clear();
        }
    }
}

/// Position the absolute caret at `PAD_X +` the measured boundary x of
/// `caret_index` (see [`EmberTextInput::caret_x`]).
///
/// Vertically the caret is centred on the box and as tall as the text's font
/// ([`caret_band`]), so a caller that makes the box taller or the text larger
/// (a sign-in form) gets a caret beside its text and not pinned to the top.
pub(crate) fn text_input_caret_pos(
    comp: Res<ImeComposition>,
    inputs: Query<(Entity, &EmberTextInput, &ComputedNode), With<SingleLineInput>>,
    fonts: Query<&TextFont>,
    mut nodes: Query<&mut Node>,
) {
    for (e, inp, cn) in &inputs {
        let (top, height) = caret_band(cn, fonts.get(inp.text_entity).ok());
        if let Ok(mut n) = nodes.get_mut(inp.caret) {
            if n.top != top || n.height != height {
                n.top = top;
                n.height = height;
            }
        }
        // While composing, the caret follows the IME's caret inside the preedit.
        let idx = if comp.is_composing(e) {
            composed_caret(&comp, compose(inp, true, &comp.text).1)
        } else {
            inp.caret_index
        };
        if let Ok(mut n) = nodes.get_mut(inp.caret) {
            let left = Val::Px(inp.text_left() + inp.caret_x(idx));
            if n.left != left {
                n.left = left;
            }
        }
    }
}

/// Tint the value's background while it's fully selected (`select_all`), so the
/// user sees the whole field highlighted — mirrors an OS text field's select-all.
pub(crate) fn text_input_highlight(
    comp: Res<ImeComposition>,
    inputs: Query<(Entity, &EmberTextInput)>,
    mut backgrounds: Query<&mut BackgroundColor>,
) {
    for (e, inp) in &inputs {
        let Ok(mut bg) = backgrounds.get_mut(inp.text_entity) else {
            continue;
        };
        // The composition has already replaced the selected value on screen.
        let selected = inp.select_all && !comp.is_composing(e);
        let target = if selected && inp.focused && !inp.value.is_empty() {
            rgb(accent()).with_alpha(0.45)
        } else {
            Color::NONE
        };
        if bg.0 != target {
            bg.0 = target;
        }
    }
}

/// Run condition: some text input has focus.
pub(crate) fn any_text_input_focused(inputs: Query<&EmberTextInput>) -> bool {
    inputs.iter().any(|i| i.focused)
}

/// Run condition for [`caret_blink`]: it blinks while an input is focused, and
/// otherwise only has to hide a caret after its input changed (lost focus, or
/// was just built). With nothing focused and nothing changed every caret is
/// already hidden.
pub(crate) fn caret_needs_drive(
    inputs: Query<&EmberTextInput>,
    changed: Query<(), Changed<EmberTextInput>>,
) -> bool {
    !changed.is_empty() || inputs.iter().any(|i| i.focused)
}

/// Run condition for [`text_input_caret_pos`] and [`text_input_selection_pos`].
/// Both place a node from the input's own fields, the IME composition and the
/// box's laid-out height (the caret is centred on it), so when none of those
/// changed they would write what is already there.
pub(crate) fn text_input_view_changed(
    comp: Res<ImeComposition>,
    changed: Query<(), Changed<EmberTextInput>>,
    resized: Query<(), (With<SingleLineInput>, Changed<ComputedNode>)>,
) -> bool {
    comp.is_changed() || !changed.is_empty() || !resized.is_empty()
}

/// Show the caret while its input is focused, blinking.
///
/// `Display` follows focus only; the blink itself is `Visibility`. `Display` is
/// a layout input, so blinking through it made Bevy lay out the input's path to
/// the window root again about three times a second for as long as any box had
/// focus. Visibility is drawn, not laid out.
pub(crate) fn caret_blink(
    time: Res<Time>,
    inputs: Query<&EmberTextInput>,
    mut nodes: Query<(&mut Node, &mut Visibility)>,
) {
    let on = (time.elapsed_secs() * 1.6).fract() < 0.5;
    for inp in &inputs {
        if let Ok((mut n, mut visibility)) = nodes.get_mut(inp.caret) {
            let display = if inp.focused { Display::Flex } else { Display::None };
            if n.display != display {
                n.display = display;
            }
            visibility.set_if_neq(if on { Visibility::Inherited } else { Visibility::Hidden });
        }
    }
}


// ── System clipboard ─────────────────────────────────────────────────────────
// One definition, in `widgets::clipboard`, including the wasm no-ops.

fn clipboard_get() -> Option<String> {
    super::clipboard::get_text()
}

fn clipboard_set(s: &str) {
    super::clipboard::set_text(s);
}

// ── Right-click context menu: Copy / Cut / Paste / Select all ────────────────

/// The open input context menu: (menu root, target input box).
#[derive(Resource, Default)]
pub(crate) struct InputContextMenu(Option<(Entity, Entity)>);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum InputCtxAction {
    Copy,
    Cut,
    Paste,
    SelectAll,
}

#[derive(Component)]
pub(crate) struct InputCtxBtn(InputCtxAction);
#[derive(Component)]
pub(crate) struct InputCtxBackdrop;

/// Right-click on any text input → spawn the Copy/Cut/Paste menu at the cursor.
pub(crate) fn text_input_context_open(
    mut commands: Commands,
    fonts: Option<Res<crate::font::EmberFonts>>,
    mouse: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    mut menu: ResMut<InputContextMenu>,
    inputs: Query<(Entity, &UiInteraction), With<EmberTextInput>>,
) {
    if !mouse.just_pressed(MouseButton::Right) {
        return;
    }
    let Some(fonts) = fonts else { return };
    if let Some((root, _)) = menu.0.take() {
        commands.entity(root).try_despawn();
    }
    let Some((target, _)) = inputs
        .iter()
        .find(|(_, i)| matches!(i, UiInteraction::Hovered | UiInteraction::Pressed))
    else {
        return;
    };
    let cursor = windows
        .iter()
        .next()
        .and_then(|w| w.cursor_position())
        .unwrap_or(Vec2::new(200.0, 200.0));

    let backdrop = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            BackgroundColor(Color::NONE),
            UiInteraction::default(),
            crate::cursor_icon::NoAutoCursor,
            InputCtxBackdrop,
            GlobalZIndex(980),
            Name::new("input_context_menu"),
            // Editor chrome: a named root is otherwise saved as scene content.
            renzora_scene_api::HideInHierarchy,
        ))
        .id();
    let panel = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(cursor.x.max(4.0)),
                top: Val::Px(cursor.y.max(4.0)),
                width: Val::Px(130.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(Val::Px(4.0)),
                row_gap: Val::Px(1.0),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(6.0)),
                ..default()
            },
            BackgroundColor(rgb(popup_bg())),
            BorderColor::all(rgb(border())),
            BLOCK,
        ))
        .id();
    for (label, action) in [
        ("Copy", InputCtxAction::Copy),
        ("Cut", InputCtxAction::Cut),
        ("Paste", InputCtxAction::Paste),
        ("Select all", InputCtxAction::SelectAll),
    ] {
        let row = commands
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    padding: UiRect::axes(Val::Px(8.0), Val::Px(4.0)),
                    border_radius: BorderRadius::all(Val::Px(4.0)),
                    ..default()
                },
                BackgroundColor(Color::NONE),
                UiInteraction::default(),
                InputCtxBtn(action),
            ))
            .id();
        let t = commands
            .spawn((Text::new(label), ui_font(&fonts.ui, 11.0), TextColor(rgb(text_primary()))))
            .id();
        commands.entity(row).add_child(t);
        commands.entity(panel).add_child(row);
    }
    commands.entity(backdrop).add_child(panel);
    menu.0 = Some((backdrop, target));
}

/// Hover feedback + action execution + dismissal for the input context menu.
pub(crate) fn text_input_context_clicks(
    mut commands: Commands,
    mut menu: ResMut<InputContextMenu>,
    mut rows: Query<(&UiInteraction, &InputCtxBtn, &mut BackgroundColor), Changed<UiInteraction>>,
    backdrops: Query<&UiInteraction, (With<InputCtxBackdrop>, Changed<UiInteraction>)>,
    mut inputs: Query<&mut EmberTextInput>,
    mut texts: Query<(&mut Text, &mut TextColor)>,
) {
    let Some((root, target)) = menu.0 else { return };
    let mut close = false;
    for (i, btn, mut bg) in &mut rows {
        match i {
            UiInteraction::Hovered => bg.0 = rgb(hover_bg()),
            UiInteraction::None => bg.0 = Color::NONE,
            UiInteraction::Pressed => {
                if let Ok(mut inp) = inputs.get_mut(target) {
                    match btn.0 {
                        InputCtxAction::Copy => match inp.selection_range() {
                            Some((a, b)) => clipboard_set(&char_slice(&inp.value, a, b)),
                            None => clipboard_set(&inp.value),
                        },
                        InputCtxAction::Cut => {
                            if let Some((a, b)) = inp.selection_range() {
                                clipboard_set(&char_slice(&inp.value, a, b));
                                let (s, e) =
                                    (byte_offset(&inp.value, a), byte_offset(&inp.value, b));
                                inp.value.replace_range(s..e, "");
                                inp.caret_index = a;
                                inp.sel_anchor = None;
                            } else {
                                clipboard_set(&inp.value);
                                inp.value.clear();
                                inp.caret_index = 0;
                                inp.select_all = false;
                            }
                        }
                        InputCtxAction::Paste => {
                            if let Some(pasted) = clipboard_get() {
                                let pasted = pasted.replace('\r', "");
                                if inp.select_all {
                                    inp.value.clear();
                                    inp.select_all = false;
                                    inp.caret_index = 0;
                                } else if let Some((a, b)) = inp.selection_range() {
                                    let (s, e) =
                                        (byte_offset(&inp.value, a), byte_offset(&inp.value, b));
                                    inp.value.replace_range(s..e, "");
                                    inp.caret_index = a;
                                }
                                inp.sel_anchor = None;
                                let len = inp.value.chars().count();
                                let idx = inp.caret_index.min(len);
                                let b = byte_offset(&inp.value, idx);
                                inp.value.insert_str(b, &pasted);
                                inp.caret_index = idx + pasted.chars().count();
                            }
                        }
                        InputCtxAction::SelectAll => {
                            inp.select_all = true;
                            inp.sel_anchor = None;
                        }
                    }
                    let (text_e, val, ph, pw) =
                        (inp.text_entity, inp.value.clone(), inp.placeholder.clone(), inp.password);
                    if let Ok((mut t, mut c)) = texts.get_mut(text_e) {
                        let (disp, col) = display_for(&val, &ph, pw);
                        *t = Text::new(disp);
                        c.0 = rgb(col);
                    }
                }
                close = true;
            }
        }
    }
    for i in &backdrops {
        if *i == UiInteraction::Pressed {
            close = true;
        }
    }
    if close {
        commands.entity(root).try_despawn();
        menu.0 = None;
    }
}
