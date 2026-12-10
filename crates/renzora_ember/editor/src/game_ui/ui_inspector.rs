//! UI Inspector — declarative `FieldDef` builders for selected UiWidget /
//! UiCanvas entities.
//!
//! The egui custom-drawer functions that used to live here have been removed;
//! their native (bevy_ui) replacements live in the `renzora_game_ui_editor`
//! crate. This module now only exposes the declarative `*_fields()` builders
//! the `InspectorEntry` registrations in `lib.rs` consume.

use bevy::prelude::*;

use renzora_ember::game_ui::components::{self, UiCanvas};

/// Snapshot of the selected widget's properties for editing.
/// Convert a Val to design-space pixels given a reference dimension.
fn val_to_design_px(v: bevy::ui::Val, reference: f32) -> f32 {
    match v {
        bevy::ui::Val::Percent(p) => p * reference / 100.0,
        bevy::ui::Val::Px(px) => px,
        _ => 0.0,
    }
}

fn position_type_to_u8(pt: bevy::ui::PositionType) -> u8 {
    match pt {
        bevy::ui::PositionType::Relative => 0,
        bevy::ui::PositionType::Absolute => 1,
    }
}

fn u8_to_position_type(v: u8) -> bevy::ui::PositionType {
    match v {
        1 => bevy::ui::PositionType::Absolute,
        _ => bevy::ui::PositionType::Relative,
    }
}

fn flex_direction_to_u8(fd: bevy::ui::FlexDirection) -> u8 {
    match fd {
        bevy::ui::FlexDirection::Row => 0,
        bevy::ui::FlexDirection::Column => 1,
        bevy::ui::FlexDirection::RowReverse => 2,
        bevy::ui::FlexDirection::ColumnReverse => 3,
    }
}

fn u8_to_flex_direction(v: u8) -> bevy::ui::FlexDirection {
    match v {
        1 => bevy::ui::FlexDirection::Column,
        2 => bevy::ui::FlexDirection::RowReverse,
        3 => bevy::ui::FlexDirection::ColumnReverse,
        _ => bevy::ui::FlexDirection::Row,
    }
}

fn justify_content_to_u8(jc: bevy::ui::JustifyContent) -> u8 {
    match jc {
        bevy::ui::JustifyContent::Start => 0,
        bevy::ui::JustifyContent::Center => 1,
        bevy::ui::JustifyContent::End => 2,
        bevy::ui::JustifyContent::SpaceBetween => 3,
        bevy::ui::JustifyContent::SpaceAround => 4,
        bevy::ui::JustifyContent::SpaceEvenly => 5,
        _ => 0,
    }
}

fn u8_to_justify_content(v: u8) -> bevy::ui::JustifyContent {
    match v {
        1 => bevy::ui::JustifyContent::Center,
        2 => bevy::ui::JustifyContent::End,
        3 => bevy::ui::JustifyContent::SpaceBetween,
        4 => bevy::ui::JustifyContent::SpaceAround,
        5 => bevy::ui::JustifyContent::SpaceEvenly,
        _ => bevy::ui::JustifyContent::Start,
    }
}

fn align_items_to_u8(ai: bevy::ui::AlignItems) -> u8 {
    match ai {
        bevy::ui::AlignItems::Start => 0,
        bevy::ui::AlignItems::Center => 1,
        bevy::ui::AlignItems::End => 2,
        bevy::ui::AlignItems::Stretch => 3,
        _ => 0,
    }
}

fn u8_to_align_items(v: u8) -> bevy::ui::AlignItems {
    match v {
        1 => bevy::ui::AlignItems::Center,
        2 => bevy::ui::AlignItems::End,
        3 => bevy::ui::AlignItems::Stretch,
        _ => bevy::ui::AlignItems::Start,
    }
}

/// Resolve the canvas reference resolution for `entity` (from a `UiCanvas` on it
/// or its parent), used to convert layout `Val`s ↔ design-space pixels.
fn canvas_ref(world: &World, entity: Entity) -> (f32, f32) {
    if let Some(c) = world.get::<UiCanvas>(entity) {
        return (c.reference_width, c.reference_height);
    }
    if let Some(child_of) = world.get::<bevy::prelude::ChildOf>(entity) {
        if let Some(c) = world.get::<UiCanvas>(child_of.parent()) {
            return (c.reference_width, c.reference_height);
        }
    }
    (1280.0, 720.0)
}

const POS_LABELS: &[&str] = &["Relative", "Absolute"];
const DIR_LABELS: &[&str] = &["Row", "Column", "Row Rev", "Col Rev"];
const JUSTIFY_LABELS: &[&str] = &["Start", "Center", "End", "Between", "Around", "Evenly"];
const ALIGN_LABELS: &[&str] = &["Start", "Center", "End", "Stretch"];

/// Write an attribute back to the `.html` the node came from.
///
/// Every `set_fn` here updates the live `Node` *and* calls this. Updating only
/// the entity was the bug: the live tree is rebuilt from the file on every
/// hot-reload, and a rebuild is what any drag, insert or delete triggers — so an
/// inspector edit looked applied and then quietly reverted the next time you
/// touched the canvas. `write_attr_to_markup` was written for exactly this and
/// had no caller.
///
/// A no-op on anything without `MarkupSource`, so widgets spawned outside a
/// template are unaffected.
fn persist(world: &mut World, entity: Entity, attr: &str, value: &str) {
    renzora_ember::markup::writeback::write_attr_to_markup(world, entity, attr, value);
}

/// The markup spelling of a [`DIR_LABELS`] index.
fn markup_dir(i: u8) -> &'static str {
    match i {
        1 => "column",
        2 => "row_reverse",
        3 => "column_reverse",
        _ => "row",
    }
}

/// The markup spelling of a [`JUSTIFY_LABELS`] index.
///
/// The inspector says "Start"; the parser wants `flex_start`. `start` and `end`
/// are separate, subtly different values in bevy's layout and not what these
/// controls mean.
fn markup_justify(i: u8) -> &'static str {
    match i {
        1 => "center",
        2 => "flex_end",
        3 => "space_between",
        4 => "space_around",
        5 => "space_evenly",
        _ => "flex_start",
    }
}

/// The markup spelling of an [`ALIGN_LABELS`] index.
///
/// Deliberately not shared with [`markup_justify`]: the two label lists agree
/// for the first three and diverge at index 3, where align has `Stretch` and
/// justify has `Between`. One mapping would have written `space_between` into
/// an `align_items`.
fn markup_align(i: u8) -> &'static str {
    match i {
        1 => "center",
        2 => "flex_end",
        3 => "stretch",
        _ => "flex_start",
    }
}

fn label_index(labels: &[&str], s: &str) -> u8 {
    labels.iter().position(|l| *l == s).unwrap_or(0) as u8
}

/// Declarative `FieldDef`s for a `Node` layout — the bevy_ui-native equivalent of
/// `render_layout_inspector`. Enums map via the `*_to_u8`/`u8_to_*` helpers; X/Y/
/// Width/Height convert `Val` ↔ design-space pixels using the canvas reference.
pub fn layout_fields() -> Vec<renzora_editor_api::FieldDef> {
    use bevy::ui::{Node, Val};
    use renzora_editor_api::{FieldDef, FieldType, FieldValue};

    vec![
        FieldDef {
            name: "Position",
            field_type: FieldType::Enum { options: POS_LABELS },
            get_fn: |w, e| {
                w.get::<Node>(e).map(|n| {
                    FieldValue::Enum(POS_LABELS[position_type_to_u8(n.position_type) as usize].into())
                })
            },
            set_fn: |w, e, v| {
                if let FieldValue::Enum(s) = v {
                    let i = label_index(POS_LABELS, &s);
                    if let Some(mut n) = w.get_mut::<Node>(e) {
                        n.position_type = u8_to_position_type(i);
                    }
                    // Without this the change lived only on the built node,
                    // and the next rebuild put the old one back.
                    persist(w, e, "position", if i == 1 { "absolute" } else { "relative" });
                }
            },
        },
        FieldDef {
            name: "X",
            field_type: FieldType::Float { speed: 1.0, min: f32::MIN, max: f32::MAX },
            get_fn: |w, e| {
                let (crw, _) = canvas_ref(w, e);
                w.get::<Node>(e).map(|n| FieldValue::Float(val_to_design_px(n.left, crw)))
            },
            set_fn: |w, e, v| {
                if let FieldValue::Float(f) = v {
                    let (crw, _) = canvas_ref(w, e);
                    let pct = f / crw * 100.0;
                    if let Some(mut n) = w.get_mut::<Node>(e) {
                        n.left = Val::Percent(pct);
                    }
                    persist(w, e, "left", &format!("{pct:.2}%"));
                }
            },
        },
        FieldDef {
            name: "Y",
            field_type: FieldType::Float { speed: 1.0, min: f32::MIN, max: f32::MAX },
            get_fn: |w, e| {
                let (_, crh) = canvas_ref(w, e);
                w.get::<Node>(e).map(|n| FieldValue::Float(val_to_design_px(n.top, crh)))
            },
            set_fn: |w, e, v| {
                if let FieldValue::Float(f) = v {
                    let (_, crh) = canvas_ref(w, e);
                    let pct = f / crh * 100.0;
                    if let Some(mut n) = w.get_mut::<Node>(e) {
                        n.top = Val::Percent(pct);
                    }
                    persist(w, e, "top", &format!("{pct:.2}%"));
                }
            },
        },
        FieldDef {
            name: "Width",
            field_type: FieldType::Float { speed: 1.0, min: 0.0, max: f32::MAX },
            get_fn: |w, e| {
                let (crw, _) = canvas_ref(w, e);
                w.get::<Node>(e).map(|n| FieldValue::Float(val_to_design_px(n.width, crw)))
            },
            set_fn: |w, e, v| {
                if let FieldValue::Float(f) = v {
                    let (crw, _) = canvas_ref(w, e);
                    let pct = f / crw * 100.0;
                    if let Some(mut n) = w.get_mut::<Node>(e) {
                        n.width = Val::Percent(pct);
                    }
                    persist(w, e, "width", &format!("{pct:.2}%"));
                }
            },
        },
        FieldDef {
            name: "Height",
            field_type: FieldType::Float { speed: 1.0, min: 0.0, max: f32::MAX },
            get_fn: |w, e| {
                let (_, crh) = canvas_ref(w, e);
                w.get::<Node>(e).map(|n| FieldValue::Float(val_to_design_px(n.height, crh)))
            },
            set_fn: |w, e, v| {
                if let FieldValue::Float(f) = v {
                    let (_, crh) = canvas_ref(w, e);
                    let pct = f / crh * 100.0;
                    if let Some(mut n) = w.get_mut::<Node>(e) {
                        n.height = Val::Percent(pct);
                    }
                    persist(w, e, "height", &format!("{pct:.2}%"));
                }
            },
        },
        FieldDef {
            name: "Direction",
            field_type: FieldType::Enum { options: DIR_LABELS },
            get_fn: |w, e| {
                w.get::<Node>(e).map(|n| {
                    FieldValue::Enum(DIR_LABELS[flex_direction_to_u8(n.flex_direction) as usize].into())
                })
            },
            set_fn: |w, e, v| {
                if let FieldValue::Enum(s) = v {
                    let i = label_index(DIR_LABELS, &s);
                    if let Some(mut n) = w.get_mut::<Node>(e) {
                        n.flex_direction = u8_to_flex_direction(i);
                    }
                    persist(w, e, "flex_direction", markup_dir(i));
                }
            },
        },
        FieldDef {
            name: "Justify",
            field_type: FieldType::Enum { options: JUSTIFY_LABELS },
            get_fn: |w, e| {
                w.get::<Node>(e).map(|n| {
                    FieldValue::Enum(JUSTIFY_LABELS[justify_content_to_u8(n.justify_content) as usize].into())
                })
            },
            set_fn: |w, e, v| {
                if let FieldValue::Enum(s) = v {
                    let i = label_index(JUSTIFY_LABELS, &s);
                    if let Some(mut n) = w.get_mut::<Node>(e) {
                        n.justify_content = u8_to_justify_content(i);
                    }
                    persist(w, e, "justify_content", markup_justify(i));
                }
            },
        },
        FieldDef {
            name: "Align",
            field_type: FieldType::Enum { options: ALIGN_LABELS },
            get_fn: |w, e| {
                w.get::<Node>(e).map(|n| {
                    FieldValue::Enum(ALIGN_LABELS[align_items_to_u8(n.align_items) as usize].into())
                })
            },
            set_fn: |w, e, v| {
                if let FieldValue::Enum(s) = v {
                    let i = label_index(ALIGN_LABELS, &s);
                    if let Some(mut n) = w.get_mut::<Node>(e) {
                        n.align_items = u8_to_align_items(i);
                    }
                    persist(w, e, "align_items", markup_align(i));
                }
            },
        },
    ]
}

/// Declarative fields for `UiWidget`: the element's tag, read-only, and the
/// Locked toggle.
pub fn widget_fields() -> Vec<renzora_editor_api::FieldDef> {
    use renzora_editor_api::{FieldDef, FieldType, FieldValue};
    vec![
        FieldDef {
            name: "Type",
            field_type: FieldType::ReadOnly,
            // The markup tag is what a node is; a node without one (a live
            // template's) is shown as a plain node.
            get_fn: |w, e| {
                w.get::<components::UiWidget>(e)?;
                let tag = w
                    .get::<components::UiMarkup>(e)
                    .map_or_else(|| "node".to_string(), |m| m.tag.clone());
                Some(FieldValue::ReadOnly(tag))
            },
            set_fn: |_, _, _| {},
        },
        renzora_editor_api::bool_field!("Locked", components::UiWidget, locked),
    ]
}

