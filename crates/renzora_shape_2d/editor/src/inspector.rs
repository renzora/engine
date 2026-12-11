//! The Shape 2D card: what the shape is, its fill, and its gradient, stroke,
//! glow and drop shadow, each a group whose rows show only while it is on.
//!
//! On a UI element the shape is only the outline its box is painted in (see
//! `ShapeOutlineOnly`): the card keeps the kind, its corners and cuts, and the
//! points, and hides the paint and the size, which the box decides.

use bevy::prelude::*;
use renzora_editor_api::{FieldDef, FieldType, FieldValue, InspectorEntry};
use renzora_physics_api::physics::{CollisionShapeData, CollisionShapeType};
use renzora_shape_2d::{
    GradientKind, PointMode, Shape2d, Shape2dKind, ShapeBlend, ShapeOutlineOnly, ShapePointsEditing, StrokeAlign,
};

use crate::edit::ShapePointSelection;

const KINDS: &[&str] = &["Rectangle", "Ellipse", "Regular Polygon", "Star", "Skew", "Chamfer", "Arc", "Polygon"];

pub(crate) fn kind_label(kind: Shape2dKind) -> &'static str {
    match kind {
        Shape2dKind::Rectangle => "Rectangle",
        Shape2dKind::Ellipse => "Ellipse",
        Shape2dKind::RegularPolygon => "Regular Polygon",
        Shape2dKind::Star => "Star",
        Shape2dKind::Skew => "Skew",
        Shape2dKind::Chamfer => "Chamfer",
        Shape2dKind::Arc => "Arc",
        Shape2dKind::Polygon => "Polygon",
    }
}

/// Change a shape's kind so it looks as much as possible as it did: a shape
/// made a polygon keeps its outline as points, and a polygon made anything
/// else keeps the size of its bounds.
fn set_kind(shape: &mut Shape2d, label: &str) {
    let kind = Shape2dKind::ALL.into_iter().find(|k| kind_label(*k) == label).unwrap_or_default();
    if kind == shape.kind {
        return;
    }
    if kind == Shape2dKind::Polygon {
        *shape = shape.to_polygon();
        return;
    }
    if shape.kind == Shape2dKind::Polygon {
        if let Some((lo, hi)) = shape.bounds() {
            shape.size = (hi - lo).max(Vec2::splat(1.0));
        }
    }
    shape.kind = kind;
}

/// The shape, when this card paints it. A shape that is only an outline (a UI
/// element's, see `ShapeOutlineOnly`) is painted by its owner and sized by it,
/// so the rows for its fill, texture, effects and size read `None` and hide.
fn painted(world: &World, entity: Entity) -> Option<&Shape2d> {
    if world.get::<ShapeOutlineOnly>(entity).is_some() {
        return None;
    }
    world.get::<Shape2d>(entity)
}

/// A group of paint rows, hidden whole on an outline-only shape.
fn paint_group(name: &'static str, fields: Vec<FieldDef>) -> FieldDef {
    FieldDef {
        get_fn: |world, entity| painted(world, entity).map(|_| FieldValue::ReadOnly(String::new())),
        ..FieldDef::group(name, fields)
    }
}

/// One number of the shape, by a getter and setter. `$show` hides the row for
/// the kinds it means nothing to (a polygon has no width to type in).
///
/// Without a range the row scrubs `$speed` per pixel, which is what a size or
/// an offset wants. A range turns the row into a slider whose whole width is
/// that range, so it is only for a genuinely bounded value like opacity: given
/// 0 to 10000 a slider moves tens of units a pixel, and given f32::MIN to MAX
/// it jumps straight to infinity. Lower limits live in the setter instead.
///
/// Written `float!(paint "Name", ...)`, the row is a paint row: hidden on an
/// outline-only shape (see [`painted`]).
macro_rules! float {
    (paint $name:literal, $speed:expr, $min:expr, $max:expr, |$f:ident| $show:expr, $get:expr, |$g:ident, $v:ident| $set:expr) => {
        FieldDef {
            get_fn: |world, entity| {
                let $f = painted(world, entity)?;
                ($show).then(|| FieldValue::Float($get))
            },
            ..float!($name, $speed, $min, $max, |$f| $show, $get, |$g, $v| $set)
        }
    };
    ($name:literal, $speed:expr, |$f:ident| $show:expr, $get:expr, |$g:ident, $v:ident| $set:expr) => {
        float!($name, $speed, 0.0, 0.0, |$f| $show, $get, |$g, $v| $set)
    };
    ($name:literal, $speed:expr, $min:expr, $max:expr, |$f:ident| $show:expr, $get:expr, |$g:ident, $v:ident| $set:expr) => {
        FieldDef {
            name: $name,
            field_type: FieldType::Float { speed: $speed, min: $min, max: $max },
            get_fn: |world, entity| {
                let $f = world.get::<Shape2d>(entity)?;
                ($show).then(|| FieldValue::Float($get))
            },
            set_fn: |world, entity, val| {
                if let (FieldValue::Float($v), Some(mut $g)) = (val, world.get_mut::<Shape2d>(entity)) {
                    $set;
                }
            },
        }
    };
}

/// One colour of the shape. `$show` hides the row while its effect is off, so
/// an unused effect is one checkbox on the card and nothing else.
macro_rules! color {
    ($name:literal, |$f:ident| $show:expr, $get:expr, |$g:ident, $v:ident| $set:expr) => {
        FieldDef {
            name: $name,
            field_type: FieldType::ColorRgba,
            get_fn: |world, entity| {
                let $f = world.get::<Shape2d>(entity)?;
                ($show).then(|| FieldValue::ColorRgba($get))
            },
            set_fn: |world, entity, val| {
                if let (FieldValue::ColorRgba($v), Some(mut $g)) = (val, world.get_mut::<Shape2d>(entity)) {
                    $set;
                }
            },
        }
    };
}

/// An effect's on switch.
macro_rules! toggle {
    ($name:literal, $get:expr, |$g:ident, $v:ident| $set:expr) => {
        FieldDef {
            name: $name,
            field_type: FieldType::Bool,
            get_fn: |world, entity| world.get::<Shape2d>(entity).map(|s| FieldValue::Bool($get(s))),
            set_fn: |world, entity, val| {
                if let (FieldValue::Bool($v), Some(mut $g)) = (val, world.get_mut::<Shape2d>(entity)) {
                    $set;
                }
            },
        }
    };
}

const GRADIENTS: &[&str] = &["None", "Linear", "Radial", "Conic"];
const ALIGNS: &[&str] = &["Inside", "Center", "Outside"];

/// `ShapeBlend::label` for each mode. Overlay and Difference need a backdrop
/// and draw normally without one (see `ShapeBlend`); listed all the same, so
/// a mode set from a script shows as what it is.
const BLENDS: &[&str] = &["Normal", "Add", "Multiply", "Screen", "Darken", "Lighten", "Overlay", "Difference"];

fn gradient_label(kind: GradientKind) -> &'static str {
    match kind {
        GradientKind::None => "None",
        GradientKind::Linear => "Linear",
        GradientKind::Radial => "Radial",
        GradientKind::Conic => "Conic",
    }
}

fn align_label(align: StrokeAlign) -> &'static str {
    match align {
        StrokeAlign::Inside => "Inside",
        StrokeAlign::Center => "Center",
        StrokeAlign::Outside => "Outside",
    }
}

/// The rows for a shape's fill gradient, stroke, glow and drop shadow.
fn effect_rows() -> Vec<FieldDef> {
    vec![
        paint_group(
            "Gradient",
            vec![
                FieldDef {
                    name: "Type",
                    field_type: FieldType::Enum { options: GRADIENTS },
                    get_fn: |world, entity| {
                        world.get::<Shape2d>(entity).map(|s| FieldValue::Enum(gradient_label(s.gradient.kind).into()))
                    },
                    set_fn: |world, entity, val| {
                        if let (FieldValue::Enum(label), Some(mut s)) = (val, world.get_mut::<Shape2d>(entity)) {
                            s.gradient.kind = match label.as_str() {
                                "Linear" => GradientKind::Linear,
                                "Radial" => GradientKind::Radial,
                                "Conic" => GradientKind::Conic,
                                _ => GradientKind::None,
                            };
                        }
                    },
                },
                // A gradient with its own stops (made by a UI import) shows
                // how many; the two-colour form edits its end colour here.
                FieldDef {
                    name: "Stops",
                    field_type: FieldType::ReadOnly,
                    get_fn: |world, entity| {
                        let s = world.get::<Shape2d>(entity)?;
                        (s.gradient.kind != GradientKind::None && !s.gradient.stops.is_empty())
                            .then(|| FieldValue::ReadOnly(format!("{} colours", s.gradient.stops.len())))
                    },
                    set_fn: |_, _, _| {},
                },
                color!(
                    "End Color",
                    |s| s.gradient.kind != GradientKind::None && s.gradient.stops.is_empty(),
                    s.gradient.end_color,
                    |s, c| s.gradient.end_color = c
                ),
                float!(
                    "Angle",
                    1.0,
                    |s| matches!(s.gradient.kind, GradientKind::Linear | GradientKind::Conic),
                    s.gradient.angle,
                    |s, v| s.gradient.angle = v
                ),
            ],
        ),
        paint_group(
            "Stroke",
            vec![
                toggle!("Enabled", |s: &Shape2d| s.stroke.enabled, |s, v| s.stroke.enabled = v),
                float!("Width", 0.25, |s| s.stroke.enabled, s.stroke.width, |s, v| s.stroke.width = v.max(0.0)),
                color!("Color", |s| s.stroke.enabled, s.stroke.color, |s, c| s.stroke.color = c),
                // A gap above 0 breaks the line into dashes; round ends with no
                // dash make dots.
                float!("Dash", 0.5, |s| s.stroke.enabled, s.stroke.dash, |s, v| s.stroke.dash = v.max(0.0)),
                float!("Gap", 0.5, |s| s.stroke.enabled, s.stroke.gap, |s, v| s.stroke.gap = v.max(0.0)),
                toggle!("Round Ends", |s: &Shape2d| s.stroke.round_dashes, |s, v| s.stroke.round_dashes = v),
                FieldDef {
                    name: "Align",
                    field_type: FieldType::Enum { options: ALIGNS },
                    get_fn: |world, entity| {
                        let s = world.get::<Shape2d>(entity)?;
                        s.stroke.enabled.then(|| FieldValue::Enum(align_label(s.stroke.align).into()))
                    },
                    set_fn: |world, entity, val| {
                        if let (FieldValue::Enum(label), Some(mut s)) = (val, world.get_mut::<Shape2d>(entity)) {
                            s.stroke.align = match label.as_str() {
                                "Inside" => StrokeAlign::Inside,
                                "Outside" => StrokeAlign::Outside,
                                _ => StrokeAlign::Center,
                            };
                        }
                    },
                },
            ],
        ),
        paint_group(
            "Glow",
            vec![
                toggle!("Enabled", |s: &Shape2d| s.glow.enabled, |s, v| s.glow.enabled = v),
                float!("Size", 0.5, |s| s.glow.enabled, s.glow.size, |s, v| s.glow.size = v.max(0.0)),
                color!("Color", |s| s.glow.enabled, s.glow.color, |s, c| s.glow.color = c),
            ],
        ),
        paint_group(
            "Shadow",
            vec![
                toggle!("Enabled", |s: &Shape2d| s.shadow.enabled, |s, v| s.shadow.enabled = v),
                // Cast inside the shape, for a well or a pressed button.
                toggle!("Inset", |s: &Shape2d| s.shadow.inset, |s, v| s.shadow.inset = v),
                float!("Offset X", 0.5, |s| s.shadow.enabled, s.shadow.offset.x, |s, v| s.shadow.offset.x = v),
                float!("Offset Y", 0.5, |s| s.shadow.enabled, s.shadow.offset.y, |s, v| s.shadow.offset.y = v),
                float!("Blur", 0.5, |s| s.shadow.enabled, s.shadow.blur, |s, v| s.shadow.blur = v.max(0.0)),
                color!("Color", |s| s.shadow.enabled, s.shadow.color, |s, c| s.shadow.color = c),
            ],
        ),
    ]
}

const POINT_MODES: &[&str] = &["Sharp", "Auto", "Smooth", "Corner"];

fn mode_label(mode: PointMode) -> &'static str {
    match mode {
        PointMode::Sharp => "Sharp",
        PointMode::Auto => "Auto",
        PointMode::Smooth => "Smooth",
        PointMode::Corner => "Corner",
    }
}

fn mode_from_label(label: &str) -> PointMode {
    match label {
        "Auto" => PointMode::Auto,
        "Smooth" => PointMode::Smooth,
        "Corner" => PointMode::Corner,
        _ => PointMode::Sharp,
    }
}

/// The index of the point picked on `entity` in the view, if it still exists.
fn picked_index(world: &World, entity: Entity) -> Option<usize> {
    let i = world.get_resource::<ShapePointSelection>()?.point_of(entity)?;
    let s = world.get::<Shape2d>(entity)?;
    (s.kind == Shape2dKind::Polygon && i < s.points.len()).then_some(i)
}

/// The shape and the index of its picked point.
fn picked_point(world: &World, entity: Entity) -> Option<(&Shape2d, usize)> {
    let i = picked_index(world, entity)?;
    Some((world.get::<Shape2d>(entity)?, i))
}

/// One coordinate of the picked point. The row is there only while a point is
/// picked, so it reads as that point's and never as the shape's.
macro_rules! point_float {
    ($name:literal, |$p:ident| $get:expr, |$q:ident, $v:ident| $set:expr) => {
        FieldDef {
            name: $name,
            // Unranged: see `float!`.
            field_type: FieldType::Float { speed: 0.5, min: 0.0, max: 0.0 },
            get_fn: |world, entity| {
                let (s, i) = picked_point(world, entity)?;
                let $p = s.points[i];
                Some(FieldValue::Float($get))
            },
            set_fn: |world, entity, val| {
                let FieldValue::Float($v) = val else { return };
                let Some(i) = picked_index(world, entity) else { return };
                if let Some(mut s) = world.get_mut::<Shape2d>(entity) {
                    let $q = &mut s.points[i];
                    $set;
                }
            },
        }
    };
}

/// The texture's own size in pixels, once it has loaded.
fn texture_pixels(world: &World, path: &str) -> Option<Vec2> {
    let handle = world.get_resource::<AssetServer>()?.get_handle::<Image>(path.to_owned())?;
    Some(world.get_resource::<Assets<Image>>()?.get(&handle)?.size_f32())
}

pub(crate) fn entry() -> InspectorEntry {
    InspectorEntry {
        type_id: "shape_2d",
        display_name: "Shape 2D",
        icon: "polygon",
        category: "rendering",
        has_fn: |world, entity| world.get::<Shape2d>(entity).is_some(),
        add_fn: Some(|world, entity| {
            world.entity_mut(entity).insert(Shape2d::default());
        }),
        remove_fn: Some(|world, entity| {
            world.entity_mut(entity).remove::<Shape2d>();
        }),
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: vec![
            FieldDef {
                name: "Shape",
                field_type: FieldType::Enum { options: KINDS },
                get_fn: |world, entity| world.get::<Shape2d>(entity).map(|s| FieldValue::Enum(kind_label(s.kind).into())),
                set_fn: |world, entity, val| {
                    if let (FieldValue::Enum(label), Some(mut s)) = (val, world.get_mut::<Shape2d>(entity)) {
                        set_kind(&mut s, &label);
                    }
                },
            },
            float!(paint "Width", 1.0, 0.0, 0.0, |s| s.kind != Shape2dKind::Polygon, s.size.x, |s, v| s.size.x = v.max(1.0)),
            float!(paint "Height", 1.0, 0.0, 0.0, |s| s.kind != Shape2dKind::Polygon, s.size.y, |s, v| s.size.y = v.max(1.0)),
            FieldDef {
                name: "Sides",
                field_type: FieldType::Int { min: 3.0, max: 64.0 },
                get_fn: |world, entity| {
                    let s = world.get::<Shape2d>(entity)?;
                    matches!(s.kind, Shape2dKind::RegularPolygon | Shape2dKind::Star)
                        .then_some(FieldValue::Float(s.sides as f32))
                },
                set_fn: |world, entity, val| {
                    if let (FieldValue::Float(v), Some(mut s)) = (val, world.get_mut::<Shape2d>(entity)) {
                        s.sides = (v.round() as u32).clamp(3, 64);
                    }
                },
            },
            float!(
                "Depth",
                0.01,
                0.0,
                1.0,
                |s| s.kind == Shape2dKind::Star,
                s.star_depth,
                |s, v| s.star_depth = v.clamp(0.0, 1.0)
            ),
            float!(
                "Turn",
                1.0,
                |s| matches!(s.kind, Shape2dKind::RegularPolygon | Shape2dKind::Star),
                s.angle,
                |s, v| s.angle = v
            ),
            float!("Lean", 0.5, |s| s.kind == Shape2dKind::Skew, s.skew, |s, v| s.skew = v.clamp(-80.0, 80.0)),
            float!("Cut Top Left", 0.5, |s| s.kind == Shape2dKind::Chamfer, s.chamfer.x, |s, v| s.chamfer.x = v.max(0.0)),
            float!("Cut Top Right", 0.5, |s| s.kind == Shape2dKind::Chamfer, s.chamfer.y, |s, v| s.chamfer.y = v.max(0.0)),
            float!(
                "Cut Bottom Right",
                0.5,
                |s| s.kind == Shape2dKind::Chamfer,
                s.chamfer.z,
                |s, v| s.chamfer.z = v.max(0.0)
            ),
            float!("Cut Bottom Left", 0.5, |s| s.kind == Shape2dKind::Chamfer, s.chamfer.w, |s, v| s.chamfer.w = v.max(0.0)),
            float!("Start", 1.0, |s| s.kind == Shape2dKind::Arc, s.arc_start, |s, v| s.arc_start = v),
            float!(
                "Sweep",
                1.0,
                0.0,
                360.0,
                |s| s.kind == Shape2dKind::Arc,
                s.arc_sweep,
                |s, v| s.arc_sweep = v.clamp(0.0, 360.0)
            ),
            float!(
                "Hollow",
                0.01,
                0.0,
                0.99,
                |s| s.kind == Shape2dKind::Arc,
                s.arc_inner,
                |s, v| s.arc_inner = v.clamp(0.0, 0.99)
            ),
            float!(
                "Corner Radius",
                0.5,
                |s| !matches!(s.kind, Shape2dKind::Ellipse | Shape2dKind::Polygon | Shape2dKind::Arc),
                s.corner_radius,
                |s, v| s.corner_radius = v.max(0.0)
            ),
            // A polygon is shaped in the view, not here; say so where its width
            // and height would be.
            FieldDef {
                name: "Points",
                field_type: FieldType::ReadOnly,
                get_fn: |world, entity| {
                    let s = world.get::<Shape2d>(entity)?;
                    // An outline's points show in the view only while editing.
                    let hint = if world.get::<ShapeOutlineOnly>(entity).is_some()
                        && world.get::<ShapePointsEditing>(entity).is_none()
                    {
                        "Edit Points to drag them"
                    } else {
                        "dragged in the 2D view"
                    };
                    (s.kind == Shape2dKind::Polygon).then(|| FieldValue::ReadOnly(format!("{}, {hint}", s.points.len())))
                },
                set_fn: |_, _, _| {},
            },
            // Every point at once; one point is double-clicked in the view.
            // Ticked only when none is sharp, so a shape with some corners
            // shows unticked and one click rounds the rest. Ticking leaves a
            // point that already has handles alone; unticking sharpens all.
            FieldDef {
                name: "Smooth",
                field_type: FieldType::Bool,
                get_fn: |world, entity| {
                    let s = world.get::<Shape2d>(entity)?;
                    (s.kind == Shape2dKind::Polygon).then(|| {
                        FieldValue::Bool((0..s.points.len()).all(|i| s.curve(i).mode != PointMode::Sharp))
                    })
                },
                set_fn: |world, entity, val| {
                    if let (FieldValue::Bool(on), Some(mut s)) = (val, world.get_mut::<Shape2d>(entity)) {
                        for i in 0..s.points.len() {
                            match (on, s.curve(i).mode) {
                                (true, PointMode::Sharp) => s.set_mode(i, PointMode::Auto),
                                (false, _) => s.set_mode(i, PointMode::Sharp),
                                _ => {}
                            }
                        }
                    }
                },
            },
            // The point picked in the view (see `edit::ShapePointSelection`),
            // to place exactly or retype.
            point_float!("Point X", |p| p.x, |p, v| p.x = v),
            point_float!("Point Y", |p| p.y, |p, v| p.y = v),
            FieldDef {
                name: "Point Type",
                field_type: FieldType::Enum { options: POINT_MODES },
                get_fn: |world, entity| {
                    let (s, i) = picked_point(world, entity)?;
                    Some(FieldValue::Enum(mode_label(s.curve(i).mode).into()))
                },
                set_fn: |world, entity, val| {
                    let FieldValue::Enum(label) = val else { return };
                    let Some(i) = picked_index(world, entity) else { return };
                    if let Some(mut s) = world.get_mut::<Shape2d>(entity) {
                        s.set_mode(i, mode_from_label(&label));
                    }
                },
            },
            FieldDef {
                name: "Edit Points",
                field_type: FieldType::Button { icon: "polygon" },
                // A shape of its own: only for the kinds that are not points
                // yet. An outline: whenever its points are not being edited,
                // since they show only then (see `ShapePointsEditing`).
                get_fn: |world, entity| {
                    let s = world.get::<Shape2d>(entity)?;
                    let hide = if world.get::<ShapeOutlineOnly>(entity).is_some() {
                        world.get::<ShapePointsEditing>(entity).is_some()
                    } else {
                        s.kind == Shape2dKind::Polygon
                    };
                    hide.then_some(FieldValue::Bool(false))
                },
                set_fn: |world, entity, _| {
                    let before = world.get::<Shape2d>(entity).cloned();
                    if before.as_ref().is_some_and(|s| s.kind != Shape2dKind::Polygon) {
                        if let Some(mut s) = world.get_mut::<Shape2d>(entity) {
                            *s = s.to_polygon();
                        }
                        renzora_undo::record_component_change(world, entity, before, "Edit shape points", None);
                    }
                    if world.get::<ShapeOutlineOnly>(entity).is_some() {
                        world.entity_mut(entity).insert(ShapePointsEditing);
                    }
                },
            },
            FieldDef {
                name: "Done Editing Points",
                field_type: FieldType::Button { icon: "check" },
                get_fn: |world, entity| {
                    world.get::<ShapePointsEditing>(entity).is_none().then_some(FieldValue::Bool(false))
                },
                set_fn: |world, entity, _| {
                    world.entity_mut(entity).remove::<ShapePointsEditing>();
                },
            },
            FieldDef {
                name: "Color",
                field_type: FieldType::ColorRgba,
                get_fn: |world, entity| painted(world, entity).map(|s| FieldValue::ColorRgba(s.color)),
                set_fn: |world, entity, val| {
                    if let (FieldValue::ColorRgba(c), Some(mut s)) = (val, world.get_mut::<Shape2d>(entity)) {
                        s.color = c;
                    }
                },
            },
            float!(paint "Opacity", 0.01, 0.0, 1.0, |s| true, s.opacity, |s, v| s.opacity = v.clamp(0.0, 1.0)),
            FieldDef {
                name: "Blend",
                field_type: FieldType::Enum { options: BLENDS },
                get_fn: |world, entity| painted(world, entity).map(|s| FieldValue::Enum(s.blend.label().into())),
                set_fn: |world, entity, val| {
                    if let (FieldValue::Enum(label), Some(mut s)) = (val, world.get_mut::<Shape2d>(entity)) {
                        s.blend = ShapeBlend::parse(&label).unwrap_or_default();
                    }
                },
            },
            FieldDef {
                name: "Texture",
                field_type: FieldType::Asset {
                    extensions: renzora_project_api::IMAGE_EXTENSIONS.iter().map(|e| (*e).to_string()).collect(),
                },
                get_fn: |world, entity| {
                    painted(world, entity).map(|s| FieldValue::Asset((!s.texture.is_empty()).then(|| s.texture.clone())))
                },
                set_fn: |world, entity, val| {
                    if let (FieldValue::Asset(path), Some(mut s)) = (val, world.get_mut::<Shape2d>(entity)) {
                        s.texture = path.unwrap_or_default();
                    }
                },
            },
            paint_group(
                "Texture Tiling",
                vec![
                    float!("Tile Width", 1.0, |s| true, s.texture_size.x, |s, v| s.texture_size.x = v.max(0.01)),
                    float!("Tile Height", 1.0, |s| true, s.texture_size.y, |s, v| s.texture_size.y = v.max(0.01)),
                    float!("Offset X", 0.5, |s| true, s.texture_offset.x, |s, v| s.texture_offset.x = v),
                    float!("Offset Y", 0.5, |s| true, s.texture_offset.y, |s, v| s.texture_offset.y = v),
                    // One texture pixel per world unit, so a pixel-art texture
                    // tiles at the size it was drawn, matching the sprites
                    // beside it.
                    FieldDef {
                        name: "Tile at Image Size",
                        field_type: FieldType::Button { icon: "frame-corners" },
                        get_fn: |world, entity| {
                            let s = world.get::<Shape2d>(entity)?;
                            texture_pixels(world, &s.texture).is_none().then_some(FieldValue::Bool(false))
                        },
                        set_fn: |world, entity, _| {
                            let Some(before) = world.get::<Shape2d>(entity).cloned() else { return };
                            let Some(px) = texture_pixels(world, &before.texture) else { return };
                            if let Some(mut s) = world.get_mut::<Shape2d>(entity) {
                                s.texture_size = px;
                            }
                            renzora_undo::record_component_change(world, entity, Some(before), "Tile at image size", None);
                        },
                    },
                ],
            ),
        ]
        .into_iter()
        .chain(effect_rows())
        .chain([
            // Solid ground in one click: the collider takes the shape's outline,
            // concave included (the physics splits it into convex pieces).
            FieldDef {
                name: "Collider from Shape",
                field_type: FieldType::Button { icon: "bounding-box" },
                // Not on a UI element's outline: a box has no collider.
                get_fn: |world, entity| world.get::<ShapeOutlineOnly>(entity).map(|_| FieldValue::Bool(false)),
                set_fn: |world, entity, _| {
                    let Some(shape) = world.get::<Shape2d>(entity) else { return };
                    let outline = shape.outline();
                    if outline.len() < 3 {
                        return;
                    }
                    let before = world.get::<CollisionShapeData>(entity).cloned();
                    let collider = CollisionShapeData {
                        shape_type: CollisionShapeType::Polygon,
                        points: outline,
                        offset: Vec3::ZERO,
                        rotation: Quat::IDENTITY,
                        ..before.clone().unwrap_or_default()
                    };
                    world.entity_mut(entity).insert(collider);
                    renzora_undo::record_component_change(world, entity, before, "Collider from shape", None);
                },
            },
        ])
        .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_kind_keeps_the_look() {
        let mut s = Shape2d { size: Vec2::new(40.0, 20.0), ..default() };
        set_kind(&mut s, "Polygon");
        assert_eq!(s.kind, Shape2dKind::Polygon);
        assert_eq!(s.points.len(), 4);
        set_kind(&mut s, "Ellipse");
        assert_eq!(s.kind, Shape2dKind::Ellipse);
        assert_eq!(s.size, Vec2::new(40.0, 20.0));
    }
}
