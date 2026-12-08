//! Drag-value — a scrubbable numeric field (drag horizontally to change).
//!
//! Beyond scrubbing, it behaves like Godot's SpinBox:
//!  * the field **fills** with the accent colour to show the value within its
//!    [`DragRange`] (only when a range is set), and
//!  * a click (press without a drag) enters keyboard-edit mode — type a number,
//!    `Enter`/click-away to commit, `Esc` to cancel.
//!
//! The fill used to be a 2px rail along the bottom edge with a round grabber
//! riding it. A 2px line at the very bottom of a 22px field is the least
//! readable place to put the one thing the row is about: in a stack of inspector
//! rows you read the numbers and the rail registers as chrome. Filling the field
//! itself puts the value where the eye already is, and a column of rows reads as
//! a bar chart of how full each one is.
//!
//! The bar sits in a small inset well rather than filling the field edge to
//! edge. Full-bleed, it stopped reading as a bar at all — the field simply
//! looked like it had turned blue, and a panel of them was a wall of accent. The
//! gap on all four sides keeps the field's own background visible around it.

use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::input::mouse::MouseWheel;
use bevy::input::ButtonState;
use bevy::prelude::*;
use bevy::window::SystemCursorIcon;

use crate::interaction::PASS_THROUGH;
use crate::reactive::Bound;
use crate::style::{Role, Styled, WidgetState};
use crate::theme::*;
use crate::UiInteraction;

use super::common::{format_num, text_node, INFINITY_STAND_IN, INFINITY_STAND_IN_MIN};

#[derive(Component)]
pub(crate) struct EmberDragValue {
    step: f32,
    text: Entity,
    /// The value bar behind the number (accent colour): its width is the value's
    /// fraction of the range, measured across the inset well it sits in, so a
    /// full bar is the range's max. `None` for the flat variant; hidden until a
    /// [`DragRange`] is present, since without one there is no fraction to draw.
    fill: Option<Entity>,
    last_x: Option<f32>,
    /// Cursor X at press start — used to tell a click (edit) from a drag (scrub).
    press_x: Option<f32>,
    /// Whether the current press has moved past the click threshold.
    moved: bool,
    /// The current press began on the bottom slider rail, so it sets the value
    /// absolutely from the cursor's position across the track (a fast min→max
    /// sweep) instead of the number area's fine relative scrub.
    rail_drag: bool,
    /// Un-snapped accumulator for the relative scrub of a [`DragSnap`] field:
    /// sub-step drag motion collects here, the model only sees snapped values.
    /// `None` outside a scrub.
    scrub_val: Option<f32>,
    /// Keyboard-edit mode: the field shows `buffer` and accepts typed digits.
    editing: bool,
    buffer: String,
    /// Just entered edit by a click — the whole value reads as "selected", so the
    /// first keystroke (or Delete/Backspace) replaces it wholesale (Godot-style).
    select_all: bool,
    /// Full-field highlight shown while `select_all` (the "everything selected"
    /// look). Every variant has one: it is the only thing a *flat* field can
    /// show to say it is being edited, having neither a border nor a background
    /// to put a focus ring on.
    highlight: Entity,
    /// A thin vertical-line text caret, shown while editing (and not selected) so
    /// an emptied field reads as a cursor rather than a lone axis label.
    caret: Entity,
}

/// Optional inclusive clamp for a [`drag_value`]. Insert alongside the widget
/// to bound its scrub range (matches egui's `DragValue::range`). When the range
/// is a slider's (see [`slider`]) it also fills the field to show where the
/// value sits in it.
#[derive(Component, Clone, Copy)]
pub struct DragRange {
    pub min: f32,
    pub max: f32,
}

/// The most of the field's own steps a range may span and still be drawn and
/// dragged as a slider.
const SLIDER_MAX_STEPS: f32 = 2000.0;

/// `range`, if it is one to treat as a slider: the fill bar, the rail sweep,
/// a scrub that maps the field's width to the whole range, and a wheel notch
/// of 1% of it.
///
/// A range that is only a floor or a ceiling is not. Fields everywhere bound a
/// size to `0.0..f32::MAX` or `0.0..10_000.0` just to keep it positive, and as
/// a slider each pixel of drag moved tens of units (or straight to infinity),
/// so a shadow offset or a dead zone could not be dragged at all. Those keep
/// the clamp and scrub at the field's own step.
fn slider(range: Option<&DragRange>, step: f32) -> Option<&DragRange> {
    range.filter(|r| {
        let span = r.max - r.min;
        span.is_finite() && span > 0.0 && span <= SLIDER_MAX_STEPS * step.max(1e-6)
    })
}

/// Optional model quantization for a [`drag_value`]: every write into
/// `Bound<f32>` (scrub, rail sweep, wheel nudge, keyboard commit) snaps to the
/// nearest multiple of `0` — insert `DragSnap(1.0)` for an integer field.
///
/// This exists because a field whose *state* quantizes (an inspector `set_fn`
/// rounding into a `u32`) must have a model that quantizes identically:
/// `bind_2way` compares model against re-read state, and a fractional model
/// (517.3) against a rounded read-back (517) registers as an external change
/// that stomps the model mid-drag — the value visibly "fights" the cursor.
/// Snapping at the model level keeps the round-trip exact. Fine scrub control
/// is preserved by accumulating the un-snapped drag in `scrub_val` and only
/// snapping what's published to the model.
#[derive(Component, Clone, Copy)]
pub struct DragSnap(pub f32);

/// Snap `v` to the field's [`DragSnap`] step, if any.
fn apply_snap(v: f32, snap: Option<&DragSnap>) -> f32 {
    match snap {
        Some(DragSnap(step)) if *step > 0.0 => (v / step).round() * step,
        _ => v,
    }
}

/// How far (px) the cursor may travel during a press and still count as a click
/// (which enters keyboard edit) rather than a drag (which scrubs).
const CLICK_SLOP: f32 = 3.0;
/// Bottom band (logical px) of a boxed field that counts as the slider rail — a
/// press here drives the value absolutely (the quick min→max sweep). The band is
/// no longer drawn (the value fills the whole field now); it is still where the
/// sweep lives.
const RAIL_PX: f32 = 6.0;
/// Gap (logical px) between the field's edge and the value fill, horizontally
/// and vertically. The vertical gap slims the bar down off the field's full
/// height, which is what keeps a filled row from reading as a solid block of
/// accent. The two are equal so the gap runs evenly round the bar: a narrower
/// side gap pressed the bar's start against the field's curved corner, and the
/// start read as squared off.
const FILL_INSET_X: f32 = 3.0;
const FILL_INSET_Y: f32 = 3.0;
/// The bar's corner radius: rounded at both ends, to sit in the field's own
/// rounded box rather than look cut out of it.
const FILL_RADIUS: f32 = 3.0;
/// Width (logical px) of the brighter edge at the bar's leading end, the mark
/// for exactly where the value sits. Without it the end of a translucent bar
/// was a soft boundary the eye had to find.
const FILL_EDGE_W: f32 = 2.0;
/// Opacity of the value bar. It is a tint over the field's own background, not a
/// solid block of accent: at full opacity a panel of ranged fields was a column
/// of saturated bars competing with the numbers they were behind, and a filled
/// bar read as a *coloured object* — indistinguishable at a glance from the
/// colour swatch a `Color` row draws in the same place. Backing off to a tint
/// leaves one saturated thing per row, and it is the one that is actually a
/// colour.
const FILL_ALPHA: f32 = 0.34;

/// Settings for the drag-value widget. `rail_quick_drag` toggles the boxed
/// field's bottom-rail "sweep": when on, a press on the bottom slider rail sets
/// the value absolutely (fast min→max) instead of the fine relative scrub the
/// number area does. On by default; the editor exposes a Settings toggle that
/// drives this resource.
#[derive(Resource)]
pub struct DragValueConfig {
    pub rail_quick_drag: bool,
}

impl Default for DragValueConfig {
    fn default() -> Self {
        Self { rail_quick_drag: true }
    }
}

/// Multiplier on the scrub step while Shift is held: a tenth of the travel per
/// pixel, so the same drag that crosses the whole range covers a tenth of it.
const FINE_SCRUB: f32 = 0.1;

/// Value change per pixel of horizontal drag.
///
/// A field that draws a fill maps its **own width** to its range, so the bar
/// keeps pace with the cursor. It used to scrub at the widget's authored `step`
/// regardless, and a step coarser than `span / width` (0.01/px on a 0..1 field
/// ~170px wide is 1.7 ranges per sweep) ran the fill visibly ahead of the
/// pointer: you dragged 40px and watched the bar fill past your cursor and pin
/// itself at max.
///
/// Everything else keeps the authored step. An unranged field has no width to
/// map (there is no end to drag to), and a flat one draws no bar to keep pace
/// with, so in both cases the step is the only thing that defines the feel.
fn scrub_step(
    dv: &EmberDragValue,
    range: Option<&DragRange>,
    computed: &bevy::ui::ComputedNode,
    fine: bool,
) -> f32 {
    let mut step = dv.step;
    if let (Some(r), true) = (slider(range, dv.step), dv.fill.is_some()) {
        // The well the bar travels in, not the box: that is the span a full bar
        // actually covers.
        let w = computed.size().x * computed.inverse_scale_factor() - 2.0 * FILL_INSET_X;
        if w > 1.0 {
            step = (r.max - r.min) / w;
        }
    }
    if fine {
        step *= FINE_SCRUB;
    }
    step
}

/// Map a press's normalized X within the box to a range value, accounting for
/// the track's 4px side insets. Returns `None` for a degenerate width.
fn rail_value(norm_x: f32, computed: &bevy::ui::ComputedNode, r: &DragRange) -> Option<f32> {
    let w = computed.size().x * computed.inverse_scale_factor();
    if w <= 8.0 {
        return None;
    }
    let f = (((norm_x * w) - 4.0) / (w - 8.0)).clamp(0.0, 1.0);
    Some(r.min + f * (r.max - r.min))
}

/// Set true for the frame the wheel turns *and* a value field owns the gesture,
/// so the scroll area beneath swallows the wheel. Read by
/// [`super::scroll_area::scroll_wheel`]. A wheel-enabled knob
/// ([`super::KnobWheel`]) raises it too, after this field pass has written it.
#[derive(Resource, Default)]
pub(crate) struct WheelOverDragValue(pub bool);

/// True whenever any [`drag_value`] field is in keyboard-edit mode (the user
/// clicked it and is typing a number).
///
/// A drag-value is its own widget and does **not** share [`super::EmberTextInput`],
/// so the editor's input-focus tracker — which otherwise only watches text
/// inputs — can't see that a numeric field is being typed into. Without this,
/// typing digits into an inspector field also fires global keyboard shortcuts
/// (the numpad camera view-angle keys, gizmo G/R/S, …). The focus tracker reads
/// this resource and treats an editing drag-value as "keyboard is taken".
#[derive(Resource, Default)]
pub struct AnyDragValueEditing(pub bool);

/// Keep [`AnyDragValueEditing`] in sync with whether any field is editing.
/// Run condition for [`track_drag_value_editing`]. While the flag is up it runs
/// every frame, so a field despawned mid-edit still lowers it. While it is down
/// only a field starting to edit can raise it, and that is a change to the
/// field.
pub(crate) fn drag_value_editing_may_change(
    editing: Res<AnyDragValueEditing>,
    changed: Query<(), Changed<EmberDragValue>>,
) -> bool {
    editing.0 || !changed.is_empty()
}

pub(crate) fn track_drag_value_editing(
    values: Query<&EmberDragValue>,
    mut editing: ResMut<AnyDragValueEditing>,
) {
    let any = values.iter().any(|dv| dv.editing);
    if editing.0 != any {
        editing.0 = any;
    }
}

/// Tracks which "thing" the current scroll gesture belongs to. A gesture is owned
/// by a value field only if the cursor was over one when it *started*; mid-gesture
/// the owner sticks, so a panel scroll that drifts across a field keeps scrolling
/// the panel instead of snagging on the field.
#[derive(Resource, Default)]
pub(crate) struct WheelGesture {
    /// `Time::elapsed_secs` of the last wheel event.
    last_t: f32,
    /// Whether the in-progress gesture started over a value field.
    field_owned: bool,
}

/// Idle gap (seconds) between wheel events that ends a gesture. The next event
/// past this gap re-decides ownership from where the cursor is then.
pub(crate) const GESTURE_GAP: f32 = 0.18;

/// A scrubbable numeric field with the standard inset (dark box + border) look.
/// `axis` is an optional colored prefix (e.g. "X").
///
/// The live value lives in `Bound<f32>`, so `bind_2way` can drive it both ways;
/// insert a [`DragRange`] to clamp the scrub and show the bottom slider line.
pub fn drag_value(
    commands: &mut Commands,
    font: &bevy::text::FontSource,
    axis: &str,
    axis_color: (u8, u8, u8),
    value: f32,
    step: f32,
) -> Entity {
    drag_value_impl(commands, font, axis, axis_color, value, step, false)
}

/// Like [`drag_value`] but *flat*: no inset box, no border, transparent
/// background — for inline use on a toolbar pill where the number should blend
/// into the surrounding fill rather than read as its own dark field.
pub fn drag_value_flat(
    commands: &mut Commands,
    font: &bevy::text::FontSource,
    axis: &str,
    axis_color: (u8, u8, u8),
    value: f32,
    step: f32,
) -> Entity {
    drag_value_impl(commands, font, axis, axis_color, value, step, true)
}

#[allow(clippy::too_many_arguments)]
fn drag_value_impl(
    commands: &mut Commands,
    font: &bevy::text::FontSource,
    axis: &str,
    axis_color: (u8, u8, u8),
    value: f32,
    step: f32,
    flat: bool,
) -> Entity {
    let box_e = commands
        .spawn((
            Node {
                min_width: Val::Px(if flat { 44.0 } else { 58.0 }),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                column_gap: Val::Px(5.0),
                border: if flat {
                    UiRect::all(Val::Px(0.0))
                } else {
                    UiRect::all(Val::Px(1.0))
                },
                border_radius: BorderRadius::all(Val::Px(4.0)),
                // Still no clip now that nothing hangs outside the box: a number
                // too wide for a narrow field should spill rather than be cut
                // mid-digit, which is what it has always done.
                ..default()
            },
            BackgroundColor(if flat { Color::NONE } else { rgb(popup_bg()) }),
            UiInteraction::default(),
            // Lets the drag system tell a press on the bottom slider rail (an
            // absolute min→max sweep) from one on the number area (fine scrub).
            crate::UiCursor::default(),
            // Scrub affordance on hover; flips to the text I-beam while editing.
            crate::cursor_icon::HoverCursor(SystemCursorIcon::EwResize),
            Name::new("drag-value"),
        ))
        .id();
    // The boxed look is owned by the `Styled` style system (so it repaints with
    // the theme); the flat variant deliberately opts out so nothing repaints a
    // background over it.
    if !flat {
        commands
            .entity(box_e)
            .insert((BorderColor::all(rgb(border())), Styled::new(Role::Input)));
    }
    let text = text_node(commands, font, &format_num(value), 12.0, text_primary());

    // The value fill: the field itself, filled from the left to the value's
    // fraction of its range. Only the boxed variant draws it (the flat one has
    // no field to fill), and it stays hidden until a `DragRange` is seen.
    //
    // It rides inside an inset well rather than filling the box edge to edge: a
    // full-bleed bar reads as the field having changed colour, and a column of
    // them is a wall of accent. The gap keeps the field's own dark background
    // visible all the way round, so the bar stays a *value* drawn inside a field.
    //
    // The well is what the width percentage is measured against. Insetting the
    // bar itself instead would make 100% overflow the box by the inset.
    let fill = if flat {
        None
    } else {
        let well = commands
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(FILL_INSET_X),
                    right: Val::Px(FILL_INSET_X),
                    top: Val::Px(FILL_INSET_Y),
                    bottom: Val::Px(FILL_INSET_Y),
                    ..default()
                },
                PASS_THROUGH,
                Name::new("drag-value-fill-well"),
            ))
            .id();
        let bar = commands
            .spawn((
                Node {
                    width: Val::Percent(0.0),
                    height: Val::Percent(100.0),
                    display: Display::None,
                    border_radius: BorderRadius::all(Val::Px(FILL_RADIUS)),
                    ..default()
                },
                BackgroundColor(rgb(accent()).with_alpha(FILL_ALPHA)),
                PASS_THROUGH,
                Name::new("drag-value-fill"),
            ))
            .id();
        let edge = commands
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    right: Val::Px(0.0),
                    top: Val::Px(0.0),
                    bottom: Val::Px(0.0),
                    width: Val::Px(FILL_EDGE_W),
                    border_radius: BorderRadius::right(Val::Px(FILL_RADIUS)),
                    ..default()
                },
                BackgroundColor(rgb(accent()).with_alpha(0.85)),
                PASS_THROUGH,
                Name::new("drag-value-fill-edge"),
            ))
            .id();
        commands.entity(bar).add_child(edge);
        commands.entity(well).add_child(bar);
        Some((well, bar))
    };

    // Full-field selection highlight (behind the text), shown only while the
    // freshly-clicked value reads as "selected". Hidden by default.
    //
    // **Both variants get one**, unlike the value fill above. The fill is a
    // gauge and needs a field to be drawn inside, which is why the flat variant
    // has none; this is a *text-editing* affordance and needs nothing but the
    // box every variant already has. Skipping it for flat meant a flat field
    // had no editing indicator whatsoever: it has no border and no background
    // to draw a focus ring on, and the caret is deliberately hidden while the
    // whole value is selected — so clicking one of the toolbar's snap steps or
    // the camera-speed field put it in an editing state with nothing at all on
    // screen to say so, until the first keystroke replaced the selection.
    let highlight = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                right: Val::Px(0.0),
                bottom: Val::Px(0.0),
                display: Display::None,
                border_radius: BorderRadius::all(Val::Px(3.0)),
                ..default()
            },
            BackgroundColor(rgb(accent()).with_alpha(0.35)),
            PASS_THROUGH,
            Name::new("drag-value-highlight"),
        ))
        .id();

    // A thin vertical-line caret to the right of the value while editing.
    let caret = commands
        .spawn((
            Node {
                width: Val::Px(2.0),
                height: Val::Px(14.0),
                margin: UiRect::left(Val::Px(1.0)),
                display: Display::None,
                ..default()
            },
            // Text-coloured, not accent: the value fill behind it is accent, and
            // an accent caret on a maxed-out field is invisible exactly when you
            // are typing into it.
            BackgroundColor(rgb(text_primary())),
            PASS_THROUGH,
            Name::new("drag-value-caret"),
        ))
        .id();

    let mut kids = Vec::new();
    // Fill first, then the select-all highlight over it, then the number: the
    // value fill is the field's background, not something drawn on the text.
    if let Some((well, _)) = fill {
        kids.push(well);
    }
    kids.push(highlight);
    if !axis.is_empty() {
        kids.push(text_node(commands, font, axis, 11.0, axis_color));
    }
    kids.push(text);
    kids.push(caret);
    commands.entity(box_e).insert((
        EmberDragValue {
            step,
            text,
            fill: fill.map(|(_, bar)| bar),
            last_x: None,
            press_x: None,
            moved: false,
            rail_drag: false,
            scrub_val: None,
            editing: false,
            buffer: String::new(),
            select_all: false,
            highlight,
            caret,
        },
        Bound::<f32>(value),
    ));
    commands.entity(box_e).add_children(&kids);
    box_e
}

/// A full-precision, round-trippable string for the edit buffer (so committing
/// an untouched field doesn't snap it to the 1-decimal display rounding).
fn edit_string(v: f32) -> String {
    // An infinity stand-in spelled out in full is 38 digits; show the symbol the
    // field displays, which `parse_commit` reads back to the same value.
    if v.abs() >= INFINITY_STAND_IN_MIN || v.is_infinite() {
        return format_num(v);
    }
    format!("{v}")
}

/// Parse the edit buffer into a (range-clamped) value.
///
/// `∞`, `inf` and `infinity` are accepted and stored as [`INFINITY_STAND_IN`],
/// never as a real infinity, which would not survive a save.
fn parse_commit(buffer: &str, range: Option<&DragRange>) -> Option<f32> {
    let t = buffer.trim();
    let (neg, body) = match t.strip_prefix('-') {
        Some(rest) => (true, rest.trim()),
        None => (false, t.strip_prefix('+').unwrap_or(t).trim()),
    };
    let mut v: f32 = if body == "∞" || body.eq_ignore_ascii_case("inf") || body.eq_ignore_ascii_case("infinity") {
        if neg { -INFINITY_STAND_IN } else { INFINITY_STAND_IN }
    } else {
        let parsed: f32 = t.parse().ok()?;
        if parsed.is_infinite() {
            parsed.signum() * INFINITY_STAND_IN
        } else {
            parsed
        }
    };
    if let Some(r) = range {
        v = v.clamp(r.min, r.max);
    }
    Some(v)
}

/// Value change per wheel notch: 1% of the range for a slider, else a step
/// scaled off the drag speed (so the notch is always perceptible).
fn wheel_step(step: f32, range: Option<&DragRange>) -> f32 {
    match slider(range, step) {
        Some(r) => ((r.max - r.min) / 100.0).max(1e-4),
        None => (step * 10.0).max(0.001),
    }
}

/// Hover over a field → highlight its border (accent) and let **Shift+wheel**
/// nudge the value. A plain wheel is left for the panel scrollbar: scrolling past
/// a field would otherwise snag on it and change the value, which reads as the
/// field "fighting" the scroll. Requiring Shift makes the panel always win and
/// the scrub an explicit, opt-in gesture. The scrub is swallowed from the panel
/// (via [`WheelOverDragValue`]) only while a field actually owns the gesture —
/// i.e. a Shift+scroll that began over a field; mid-gesture the owner sticks so a
/// drift across another field doesn't hand off.
pub(crate) fn drag_value_scroll(
    mut wheel: MessageReader<MouseWheel>,
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    mut capture: ResMut<WheelOverDragValue>,
    mut gesture: ResMut<WheelGesture>,
    mut values: Query<(
        &UiInteraction,
        &EmberDragValue,
        &mut Bound<f32>,
        Option<&DragRange>,
        Option<&DragSnap>,
        Option<&mut Styled>,
    )>,
) {
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    let mut dy = 0.0;
    for ev in wheel.read() {
        dy += ev.y;
    }

    // Pass 1: hover → accent-border highlight; note whether any field is hovered.
    let mut over_any = false;
    for (interaction, dv, _bound, _range, _snap, styled) in &mut values {
        let hovered = matches!(interaction, UiInteraction::Hovered | UiInteraction::Pressed);
        if hovered {
            over_any = true;
        }
        // A hovered (or dragging) field lights the accent border — unless it's
        // mid-edit, which already owns the Active state.
        if !dv.editing {
            if let Some(mut s) = styled {
                let want = if hovered {
                    WidgetState::Active
                } else {
                    WidgetState::Normal
                };
                if s.state != want {
                    s.state = want;
                }
            }
        }
    }

    // Decide whether a field owns this wheel gesture (sticky for the gesture's
    // duration; re-decided only after an idle gap). A field can only own the
    // gesture while Shift is held — without it the wheel belongs to the panel.
    let mut field_scrub = false;
    if dy != 0.0 {
        let now = time.elapsed_secs();
        if now - gesture.last_t > GESTURE_GAP {
            gesture.field_owned = shift && over_any; // new gesture: owner = where it began
        }
        gesture.last_t = now;
        field_scrub = shift && gesture.field_owned && over_any;
    }

    // Pass 2: only if a field owns the gesture, scrub the hovered field(s).
    if field_scrub {
        for (interaction, dv, mut bound, range, snap, _) in &mut values {
            let hovered = matches!(interaction, UiInteraction::Hovered | UiInteraction::Pressed);
            if hovered && !dv.editing {
                // A snapped field's notch must be at least one snap step, or
                // small wheel steps would round away to nothing.
                let step = match snap {
                    Some(DragSnap(s)) if *s > 0.0 => wheel_step(dv.step, range).max(*s),
                    _ => wheel_step(dv.step, range),
                };
                let mut v = bound.0 + dy * step;
                if let Some(r) = range {
                    v = v.clamp(r.min, r.max);
                }
                let v = apply_snap(v, snap);
                if v != bound.0 {
                    bound.0 = v;
                }
            }
        }
    }

    capture.0 = field_scrub;
}

/// Drag → update the model (`Bound<f32>`, clamped by an optional [`DragRange`]).
/// A press that never moves past [`CLICK_SLOP`] is a click and enters edit mode.
///
/// Hold **Shift** while dragging for the fine scrub ([`FINE_SCRUB`]) — the same
/// gesture on a field whose range is huge (a planet radius) or tiny (a 0..1
/// softness) as on any other.
pub(crate) fn drag_value_drag(
    windows: Query<&Window>,
    keys: Res<ButtonInput<KeyCode>>,
    config: Option<Res<DragValueConfig>>,
    mut values: Query<(
        &UiInteraction,
        &mut EmberDragValue,
        &mut Bound<f32>,
        Option<&DragRange>,
        Option<&DragSnap>,
        Option<&mut Styled>,
        &mut crate::cursor_icon::HoverCursor,
        &crate::UiCursor,
        &bevy::ui::ComputedNode,
    )>,
) {
    let cursor_x = windows.iter().find_map(|w| w.cursor_position())
        .map(|p| p.x);
    // On unless a Settings toggle turns it off.
    let rail_enabled = config.as_ref().map(|c| c.rail_quick_drag).unwrap_or(true);
    let fine = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    for (interaction, mut dv, mut bound, range, snap, styled, mut cursor, rel, computed) in
        &mut values
    {
        if dv.editing {
            continue;
        }
        if *interaction == UiInteraction::Pressed {
            match dv.last_x {
                None => {
                    dv.last_x = cursor_x;
                    dv.press_x = cursor_x;
                    dv.moved = false;
                    dv.scrub_val = Some(bound.0);
                    // Rail sweep: a boxed, ranged field whose press lands in the
                    // bottom rail band drives the value absolutely from here on.
                    dv.rail_drag = false;
                    // `fill.is_some()` is the boxed-variant test: the flat field
                    // has no fill and no rail band.
                    if rail_enabled && dv.fill.is_some() {
                        if let (Some(r), Some(norm)) = (slider(range, dv.step), rel.normalized) {
                            let h = computed.size().y * computed.inverse_scale_factor();
                            if (1.0 - norm.y) * h <= RAIL_PX {
                                dv.rail_drag = true;
                                dv.moved = true; // acts immediately; never edits
                                if let Some(v) = rail_value(norm.x, computed, r) {
                                    let v = apply_snap(v, snap);
                                    if v != bound.0 {
                                        bound.0 = v;
                                    }
                                }
                            }
                        }
                    }
                }
                Some(last) => {
                    if let Some(cx) = cursor_x {
                        if dv.rail_drag {
                            // Absolute: track the cursor across the rail (clamped
                            // to min/max even when dragged past the box edges).
                            if let (Some(r), Some(norm)) = (range, rel.normalized) {
                                if let Some(v) = rail_value(norm.x, computed, r) {
                                    let v = apply_snap(v, snap);
                                    if v != bound.0 {
                                        bound.0 = v;
                                    }
                                }
                            }
                            dv.last_x = Some(cx);
                        } else {
                            if let Some(px) = dv.press_x {
                                if (cx - px).abs() > CLICK_SLOP {
                                    dv.moved = true;
                                }
                            }
                            if dv.moved {
                                let delta = cx - last;
                                if delta != 0.0 {
                                    // Accumulate the raw scrub separately from the
                                    // model so a snapped field keeps its sub-step
                                    // motion (the model only sees snapped values;
                                    // deriving each step from it would round the
                                    // fine motion away and make slow drags stick).
                                    let base = dv.scrub_val.unwrap_or(bound.0);
                                    let step = scrub_step(&dv, range, computed, fine);
                                    let mut v = base + delta * step;
                                    if let Some(r) = range {
                                        v = v.clamp(r.min, r.max);
                                    }
                                    dv.scrub_val = Some(v);
                                    let v = apply_snap(v, snap);
                                    if v != bound.0 {
                                        bound.0 = v;
                                    }
                                }
                            }
                            dv.last_x = Some(cx);
                        }
                    }
                }
            }
        } else if dv.last_x.is_some() {
            // Released. A press that never moved (and wasn't a rail sweep) is a
            // click → enter edit mode with the whole value selected.
            if !dv.moved && !dv.rail_drag {
                begin_edit(&mut dv, bound.0, styled, &mut cursor);
            }
            dv.last_x = None;
            dv.press_x = None;
            dv.moved = false;
            dv.rail_drag = false;
            dv.scrub_val = None;
        }
    }
}

/// What a frame of input did to an editing field.
enum EditAction {
    None,
    Live,
    Commit,
    Cancel,
}

/// Keyboard edit: type into the focused field; `Enter`/click-away commits,
/// `Esc` cancels.
pub(crate) fn drag_value_edit(
    mut keys: MessageReader<KeyboardInput>,
    mouse: Res<ButtonInput<MouseButton>>,
    mut values: Query<(
        &UiInteraction,
        &mut EmberDragValue,
        &mut Bound<f32>,
        Option<&DragRange>,
        Option<&DragSnap>,
        Option<&mut Styled>,
        &mut crate::cursor_icon::HoverCursor,
    )>,
    mut texts: Query<&mut Text>,
    mut nodes: Query<&mut Node>,
) {
    // Collect this frame's key presses once (the query is iterated per-field).
    let mut typed: Vec<Key> = Vec::new();
    for ev in keys.read() {
        if ev.state == ButtonState::Pressed {
            typed.push(ev.logical_key.clone());
        }
    }
    let clicked = mouse.just_pressed(MouseButton::Left);

    for (interaction, mut dv, mut bound, range, snap, styled, mut cursor) in &mut values {
        if !dv.editing {
            continue;
        }

        // A press anywhere but this field commits and blurs (off-click dismiss).
        let action = if clicked && *interaction != UiInteraction::Pressed {
            EditAction::Commit
        } else {
            let mut a = EditAction::None;
            for key in &typed {
                match key {
                    Key::Character(s) => {
                        // First keystroke over a fully-selected value replaces it.
                        if dv.select_all {
                            dv.buffer.clear();
                            dv.select_all = false;
                        }
                        for c in s.chars() {
                            if c.is_ascii_digit()
                                || matches!(c, '.' | '-' | '+' | 'e' | 'E')
                            {
                                dv.buffer.push(c);
                            }
                        }
                        a = EditAction::Live;
                    }
                    // Delete clears the field; Backspace clears it when everything
                    // is selected, else removes the last character.
                    Key::Delete => {
                        dv.buffer.clear();
                        dv.select_all = false;
                        a = EditAction::Live;
                    }
                    Key::Backspace => {
                        if dv.select_all {
                            dv.buffer.clear();
                            dv.select_all = false;
                        } else {
                            dv.buffer.pop();
                        }
                        a = EditAction::Live;
                    }
                    Key::Enter => {
                        a = EditAction::Commit;
                        break;
                    }
                    Key::Escape => {
                        a = EditAction::Cancel;
                        break;
                    }
                    _ => {}
                }
            }
            a
        };

        match action {
            EditAction::None => {}
            EditAction::Live => {
                let buf = dv.buffer.clone();
                if let Ok(mut t) = texts.get_mut(dv.text) {
                    *t = Text::new(buf);
                }
            }
            EditAction::Commit | EditAction::Cancel => {
                let commit = matches!(action, EditAction::Commit);
                end_edit(&mut dv, &mut bound, range, snap, commit, styled, &mut cursor, &mut texts);
            }
        }

        sync_edit_chrome(&dv, bound.0, range, &mut nodes);
    }
}

/// Enter keyboard edit with the whole value selected, so the first keystroke
/// replaces it. Shared by a click on the field and by Tab landing on it, which
/// must leave the field in the same state.
fn begin_edit(
    dv: &mut EmberDragValue,
    value: f32,
    styled: Option<Mut<Styled>>,
    cursor: &mut crate::cursor_icon::HoverCursor,
) {
    dv.editing = true;
    dv.buffer = edit_string(value);
    dv.select_all = true;
    cursor.0 = SystemCursorIcon::Text;
    if let Some(mut s) = styled {
        s.state = WidgetState::Active;
    }
}

/// Leave keyboard edit, writing the typed value into the model when `commit`
/// (Enter, click-away, Tab) and dropping it otherwise (Esc). The number is
/// redrawn here rather than left to `drag_value_apply`, which only runs on a
/// changed model: a commit that leaves the value as it was would otherwise
/// keep showing the edit buffer.
#[allow(clippy::too_many_arguments)]
fn end_edit(
    dv: &mut EmberDragValue,
    bound: &mut Mut<Bound<f32>>,
    range: Option<&DragRange>,
    snap: Option<&DragSnap>,
    commit: bool,
    styled: Option<Mut<Styled>>,
    cursor: &mut crate::cursor_icon::HoverCursor,
    texts: &mut Query<&mut Text>,
) {
    if commit {
        if let Some(v) = parse_commit(&dv.buffer, range) {
            let v = apply_snap(v, snap);
            if v != bound.0 {
                bound.0 = v;
            }
        }
    }
    dv.editing = false;
    dv.select_all = false;
    dv.buffer.clear();
    cursor.0 = SystemCursorIcon::EwResize;
    if let Some(mut s) = styled {
        s.state = WidgetState::Normal;
    }
    let val = bound.0;
    if let Ok(mut t) = texts.get_mut(dv.text) {
        *t = Text::new(format_num(val));
    }
}

/// Show the value bar, the select-all highlight and the caret that match the
/// field's edit state.
///
/// The value bar stands down while the field is being typed into. Both it and
/// the select-all highlight are translucent accent washes over the same field,
/// so together they read as one confusing half-lit box, and an editing field is
/// a text box, not a gauge. `drag_value_apply` owns the bar the rest of the
/// time; this runs on the frame the edit ends too, so the bar comes back even
/// when the value it was showing never changed.
///
/// While everything is selected the highlight shows (no caret); once the
/// selection is replaced the caret takes over.
fn sync_edit_chrome(
    dv: &EmberDragValue,
    value: f32,
    range: Option<&DragRange>,
    nodes: &mut Query<&mut Node>,
) {
    let mut set = |e: Entity, shown: bool| {
        if let Ok(mut n) = nodes.get_mut(e) {
            let d = if shown { Display::Flex } else { Display::None };
            if n.display != d {
                n.display = d;
            }
        }
    };
    if let Some(f) = dv.fill {
        set(f, !dv.editing && slider(range, dv.step).is_some_and(|r| fill_fraction(value, r) > 0.0));
    }
    set(dv.highlight, dv.editing && dv.select_all);
    set(dv.caret, dv.editing && !dv.select_all);
}

/// The drag-value side of a Tab stop, for `form::form_tab_focus`. The
/// `Without<EmberTextInput>` is what lets that system hold this beside its
/// text-input query: both take `&mut Styled`, and Bevy panics on two queries
/// that could reach one entity's component mutably.
pub(crate) type TabStops<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut EmberDragValue,
        &'static mut Bound<f32>,
        Option<&'static DragRange>,
        Option<&'static DragSnap>,
        Option<&'static mut Styled>,
        &'static mut crate::cursor_icon::HoverCursor,
    ),
    Without<super::text_input::EmberTextInput>,
>;

/// The field being typed into, if any: Tab's starting point when no text input
/// has focus.
pub(crate) fn editing_field(fields: &TabStops) -> Option<Entity> {
    fields.iter().find(|f| f.1.editing).map(|f| f.0)
}

/// Tab is leaving `field`: commit what was typed, as Enter would. Tab used to
/// pass straight through a number field, so the digits stayed in the edit
/// buffer and were thrown away by the next click (GH #88).
pub(crate) fn tab_commit(
    fields: &mut TabStops,
    field: Entity,
    texts: &mut Query<&mut Text>,
    nodes: &mut Query<&mut Node>,
) {
    let Ok((_, mut dv, mut bound, range, snap, styled, mut cursor)) = fields.get_mut(field) else {
        return;
    };
    if !dv.editing {
        return;
    }
    end_edit(&mut dv, &mut bound, range, snap, true, styled, &mut cursor, texts);
    sync_edit_chrome(&dv, bound.0, range, nodes);
}

/// Tab has landed on `field`: start editing it with the value selected, the
/// same as clicking it.
pub(crate) fn tab_focus(fields: &mut TabStops, field: Entity, nodes: &mut Query<&mut Node>) {
    let Ok((_, mut dv, bound, range, _, styled, mut cursor)) = fields.get_mut(field) else {
        return;
    };
    begin_edit(&mut dv, bound.0, styled, &mut cursor);
    sync_edit_chrome(&dv, bound.0, range, nodes);
}

/// How full the value bar is: `v`'s fraction of the range, 0..1.
///
/// A bar at exactly zero is hidden rather than drawn zero-wide, since its
/// leading-edge mark would otherwise sit alone at the field's start.
fn fill_fraction(v: f32, r: &DragRange) -> f32 {
    ((v - r.min) / (r.max - r.min).max(1e-4)).clamp(0.0, 1.0)
}

/// Model (`Bound<f32>`) → displayed text + the value fill (drag or external
/// `bind_2way` push). The fill shows only for ranged fields.
pub(crate) fn drag_value_apply(
    values: Query<(&EmberDragValue, &Bound<f32>, Option<&DragRange>), Changed<Bound<f32>>>,
    mut texts: Query<&mut Text>,
    mut nodes: Query<&mut Node>,
) {
    for (dv, b, range) in &values {
        // While typing, the text mirrors the buffer (owned by the edit system).
        if !dv.editing {
            if let Ok(mut text) = texts.get_mut(dv.text) {
                *text = Text::new(format_num(b.0));
            }
        }
        let Some(fill) = dv.fill else {
            continue;
        };
        let Ok(mut n) = nodes.get_mut(fill) else {
            continue;
        };
        match slider(range, dv.step) {
            Some(r) => {
                let f = fill_fraction(b.0, r);
                n.display = if f > 0.0 { Display::Flex } else { Display::None };
                n.width = Val::Percent(f * 100.0);
            }
            None => n.display = Display::None,
        }
    }
}

#[cfg(test)]
mod slider_tests {
    use super::*;

    #[test]
    fn only_a_range_a_few_thousand_steps_wide_is_a_slider() {
        let r = |min, max| DragRange { min, max };
        assert!(slider(Some(&r(0.0, 1.0)), 0.01).is_some());
        assert!(slider(Some(&r(3.0, 64.0)), 0.25).is_some());
        // A floor or a ceiling, not a slider: these scrub at their own step.
        assert!(slider(Some(&r(0.0, 10_000.0)), 0.5).is_none());
        assert!(slider(Some(&r(0.0, f32::MAX)), 1.0).is_none());
        assert!(slider(Some(&r(f32::MIN, f32::MAX)), 0.5).is_none());
        assert!(slider(None, 1.0).is_none());
        // And so their wheel notch is the step's, not 1% of a huge range.
        assert_eq!(wheel_step(0.5, Some(&r(0.0, 10_000.0))), 5.0);
    }
}

#[cfg(test)]
mod tab_tests {
    use super::*;
    use crate::cursor_icon::HoverCursor;
    use bevy::ecs::system::RunSystemOnce;

    /// A flat number field: the component, its model and the three child nodes
    /// it toggles. Nothing else is read by the Tab path.
    fn field(world: &mut World, value: f32) -> Entity {
        let text = world.spawn(Text::new(format_num(value))).id();
        let highlight = world.spawn(Node { display: Display::None, ..default() }).id();
        let caret = world.spawn(Node { display: Display::None, ..default() }).id();
        world
            .spawn((
                Node::default(),
                EmberDragValue {
                    step: 0.1,
                    text,
                    fill: None,
                    last_x: None,
                    press_x: None,
                    moved: false,
                    rail_drag: false,
                    scrub_val: None,
                    editing: false,
                    buffer: String::new(),
                    select_all: false,
                    highlight,
                    caret,
                },
                Bound::<f32>(value),
                HoverCursor(SystemCursorIcon::EwResize),
            ))
            .id()
    }

    /// Put `field` in the state typing `typed` into it leaves it in.
    fn type_into(world: &mut World, field: Entity, typed: &str) {
        let mut dv = world.get_mut::<EmberDragValue>(field).unwrap();
        dv.editing = true;
        dv.select_all = false;
        dv.buffer = typed.to_string();
    }

    fn press_tab(world: &mut World, shift: bool) {
        let mut keys = ButtonInput::<KeyCode>::default();
        keys.press(KeyCode::Tab);
        if shift {
            keys.press(KeyCode::ShiftLeft);
        }
        world.insert_resource(keys);
        world.run_system_once(super::super::form::form_tab_focus).unwrap();
    }

    fn row(world: &mut World, fields: &[Entity]) {
        world.spawn(Node::default()).add_children(fields);
    }

    fn shown(world: &World, node: Entity) -> bool {
        world.get::<Node>(node).unwrap().display != Display::None
    }

    /// The bug: Tab out of a field left the digits in its buffer, and the next
    /// click threw them away.
    #[test]
    fn tab_commits_the_field_it_leaves() {
        let mut world = World::new();
        let (x, y) = (field(&mut world, 1.0), field(&mut world, 2.0));
        row(&mut world, &[x, y]);
        type_into(&mut world, x, "42");

        press_tab(&mut world, false);

        assert_eq!(world.get::<Bound<f32>>(x).unwrap().0, 42.0);
        let dv = world.get::<EmberDragValue>(x).unwrap();
        assert!(!dv.editing, "the field Tab left should stop editing");
        assert_eq!(world.get::<Text>(dv.text).unwrap().0, format_num(42.0));
        assert!(!shown(&world, dv.caret), "the left field keeps no caret");
    }

    #[test]
    fn tab_starts_editing_the_next_field_with_its_value_selected() {
        let mut world = World::new();
        let (x, y) = (field(&mut world, 1.0), field(&mut world, 2.0));
        row(&mut world, &[x, y]);
        type_into(&mut world, x, "42");

        press_tab(&mut world, false);

        let dv = world.get::<EmberDragValue>(y).unwrap();
        assert!(dv.editing && dv.select_all);
        assert_eq!(dv.buffer, edit_string(2.0));
        assert!(shown(&world, dv.highlight), "a selected value shows the highlight");
        assert_eq!(
            world.get::<HoverCursor>(y).unwrap().0,
            SystemCursorIcon::Text
        );
    }

    #[test]
    fn shift_tab_goes_back_and_wraps() {
        let mut world = World::new();
        let (x, y, z) = (field(&mut world, 1.0), field(&mut world, 2.0), field(&mut world, 3.0));
        row(&mut world, &[x, y, z]);
        type_into(&mut world, x, "5");

        press_tab(&mut world, true);

        assert_eq!(world.get::<Bound<f32>>(x).unwrap().0, 5.0);
        assert!(world.get::<EmberDragValue>(z).unwrap().editing);
        assert!(!world.get::<EmberDragValue>(y).unwrap().editing);
    }

    /// Nowhere to tab to is still a reason to accept what was typed.
    #[test]
    fn a_lone_field_still_commits() {
        let mut world = World::new();
        let x = field(&mut world, 1.0);
        row(&mut world, &[x]);
        type_into(&mut world, x, "7");

        press_tab(&mut world, false);

        assert_eq!(world.get::<Bound<f32>>(x).unwrap().0, 7.0);
        assert!(!world.get::<EmberDragValue>(x).unwrap().editing);
    }

    /// An unparseable buffer leaves the value alone, as Enter does.
    #[test]
    fn garbage_keeps_the_old_value() {
        let mut world = World::new();
        let (x, y) = (field(&mut world, 1.0), field(&mut world, 2.0));
        row(&mut world, &[x, y]);
        type_into(&mut world, x, "-");

        press_tab(&mut world, false);

        assert_eq!(world.get::<Bound<f32>>(x).unwrap().0, 1.0);
    }
}
