//! The Shape 2D card.

use bevy::prelude::*;
use renzora_editor_api::{FieldDef, FieldType, FieldValue, InspectorEntry};
use renzora_physics_api::physics::{CollisionShapeData, CollisionShapeType};
use renzora_shape_2d::{Shape2d, Shape2dKind};

const KINDS: &[&str] = &["Rectangle", "Ellipse", "Regular Polygon", "Polygon"];

fn kind_label(kind: Shape2dKind) -> &'static str {
    match kind {
        Shape2dKind::Rectangle => "Rectangle",
        Shape2dKind::Ellipse => "Ellipse",
        Shape2dKind::RegularPolygon => "Regular Polygon",
        Shape2dKind::Polygon => "Polygon",
    }
}

/// Change a shape's kind so it looks as much as possible as it did: a shape
/// made a polygon keeps its outline as points, and a polygon made anything
/// else keeps the size of its bounds.
fn set_kind(shape: &mut Shape2d, label: &str) {
    let kind = match label {
        "Ellipse" => Shape2dKind::Ellipse,
        "Regular Polygon" => Shape2dKind::RegularPolygon,
        "Polygon" => Shape2dKind::Polygon,
        _ => Shape2dKind::Rectangle,
    };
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

/// One number of the shape, by a getter and setter. `$show` hides the row for
/// the kinds it means nothing to (a polygon has no width to type in).
macro_rules! float {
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
            float!("Width", 1.0, 1.0, 100_000.0, |s| s.kind != Shape2dKind::Polygon, s.size.x, |s, v| s.size.x = v.max(1.0)),
            float!("Height", 1.0, 1.0, 100_000.0, |s| s.kind != Shape2dKind::Polygon, s.size.y, |s, v| s.size.y = v.max(1.0)),
            FieldDef {
                name: "Sides",
                field_type: FieldType::Int { min: 3.0, max: 64.0 },
                get_fn: |world, entity| {
                    let s = world.get::<Shape2d>(entity)?;
                    (s.kind == Shape2dKind::RegularPolygon).then_some(FieldValue::Float(s.sides as f32))
                },
                set_fn: |world, entity, val| {
                    if let (FieldValue::Float(v), Some(mut s)) = (val, world.get_mut::<Shape2d>(entity)) {
                        s.sides = (v.round() as u32).clamp(3, 64);
                    }
                },
            },
            // A polygon is shaped in the view, not here; say so where its width
            // and height would be.
            FieldDef {
                name: "Points",
                field_type: FieldType::ReadOnly,
                get_fn: |world, entity| {
                    let s = world.get::<Shape2d>(entity)?;
                    (s.kind == Shape2dKind::Polygon)
                        .then(|| FieldValue::ReadOnly(format!("{}, dragged in the 2D view", s.points.len())))
                },
                set_fn: |_, _, _| {},
            },
            FieldDef {
                name: "Edit Points",
                field_type: FieldType::Button { icon: "polygon" },
                // Only for the kinds that are not points yet.
                get_fn: |world, entity| {
                    let s = world.get::<Shape2d>(entity)?;
                    (s.kind == Shape2dKind::Polygon).then_some(FieldValue::Bool(false))
                },
                set_fn: |world, entity, _| {
                    let before = world.get::<Shape2d>(entity).cloned();
                    if let Some(mut s) = world.get_mut::<Shape2d>(entity) {
                        *s = s.to_polygon();
                    }
                    renzora_undo::record_component_change(world, entity, before, "Edit shape points", None);
                },
            },
            FieldDef {
                name: "Color",
                field_type: FieldType::ColorRgba,
                get_fn: |world, entity| world.get::<Shape2d>(entity).map(|s| FieldValue::ColorRgba(s.color)),
                set_fn: |world, entity, val| {
                    if let (FieldValue::ColorRgba(c), Some(mut s)) = (val, world.get_mut::<Shape2d>(entity)) {
                        s.color = c;
                    }
                },
            },
            FieldDef {
                name: "Texture",
                field_type: FieldType::Asset {
                    extensions: renzora_project_api::IMAGE_EXTENSIONS.iter().map(|e| (*e).to_string()).collect(),
                },
                get_fn: |world, entity| {
                    world
                        .get::<Shape2d>(entity)
                        .map(|s| FieldValue::Asset((!s.texture.is_empty()).then(|| s.texture.clone())))
                },
                set_fn: |world, entity, val| {
                    if let (FieldValue::Asset(path), Some(mut s)) = (val, world.get_mut::<Shape2d>(entity)) {
                        s.texture = path.unwrap_or_default();
                    }
                },
            },
            FieldDef::group(
                "Texture Tiling",
                vec![
                    float!("Tile Width", 1.0, 0.01, 100_000.0, |s| true, s.texture_size.x, |s, v| s.texture_size.x = v.max(0.01)),
                    float!("Tile Height", 1.0, 0.01, 100_000.0, |s| true, s.texture_size.y, |s, v| s.texture_size.y = v.max(0.01)),
                    float!("Offset X", 0.5, f32::MIN, f32::MAX, |s| true, s.texture_offset.x, |s, v| s.texture_offset.x = v),
                    float!("Offset Y", 0.5, f32::MIN, f32::MAX, |s| true, s.texture_offset.y, |s, v| s.texture_offset.y = v),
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
            // Solid ground in one click: the collider takes the shape's outline,
            // concave included (the physics splits it into convex pieces).
            FieldDef {
                name: "Collider from Shape",
                field_type: FieldType::Button { icon: "bounding-box" },
                get_fn: |_, _| None,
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
        ],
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
