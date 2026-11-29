//! The Camera Follow 2D card.

use bevy::prelude::*;
use renzora_camera_2d::CameraFollow2d;
use renzora_editor_api::{FieldDef, FieldType, FieldValue, InspectorEntry};
use renzora_scene_api::{EditorCamera2d, HideInHierarchy, PaintedTile};

/// One number of the component, by a getter and setter on it. Spelled as a
/// macro because the card is a dozen of these and each needs its own `fn`.
macro_rules! float {
    ($name:literal, $speed:expr, $min:expr, $max:expr, |$f:ident| $get:expr, |$g:ident, $v:ident| $set:expr) => {
        FieldDef {
            name: $name,
            field_type: FieldType::Float { speed: $speed, min: $min, max: $max },
            get_fn: |world, entity| world.get::<CameraFollow2d>(entity).map(|$f| FieldValue::Float($get)),
            set_fn: |world, entity, val| {
                if let (FieldValue::Float($v), Some(mut $g)) = (val, world.get_mut::<CameraFollow2d>(entity)) {
                    $set;
                }
            },
        }
    };
}

/// The entities a camera can follow, as the Target dropdown lists them: named,
/// shown in the Hierarchy, and not a painted tile (a level holds thousands, and
/// a camera following one floor tile is never what was meant). Sorted, with
/// "None" first.
fn target_options(world: &World, camera: Entity) -> Vec<String> {
    let mut names: Vec<String> = world
        .iter_entities()
        .filter(|e| {
            e.id() != camera
                && e.contains::<Name>()
                && !e.contains::<HideInHierarchy>()
                && !e.contains::<PaintedTile>()
                && !e.contains::<EditorCamera2d>()
        })
        .filter_map(|e| e.get::<Name>().map(|n| n.as_str().to_string()))
        .collect();
    names.sort_unstable_by_key(|n| n.to_lowercase());
    names.dedup();
    names.insert(0, "None".to_string());
    names
}

/// The world's game area, from the project's resolution: what a Camera 2D at
/// the origin shows. Limits start there, which fits a one-screen level and is
/// a sensible box to drag out from for a bigger one.
fn game_area(world: &World) -> (Vec2, Vec2) {
    let (w, h) = world
        .get_resource::<renzora_project_api::CurrentProject>()
        .map(|p| (p.config.viewport.width.max(1) as f32, p.config.viewport.height.max(1) as f32))
        .unwrap_or((1920.0, 1080.0));
    (Vec2::new(0.0, -h), Vec2::new(w, 0.0))
}

pub(crate) fn entry() -> InspectorEntry {
    InspectorEntry {
        type_id: "camera_follow_2d",
        display_name: "Camera Follow 2D",
        icon: "crosshair",
        category: "camera",
        has_fn: |world, entity| world.get::<CameraFollow2d>(entity).is_some(),
        add_fn: Some(|world, entity| {
            let (limit_min, limit_max) = game_area(world);
            world.entity_mut(entity).insert(CameraFollow2d { limit_min, limit_max, ..Default::default() });
        }),
        remove_fn: Some(|world, entity| {
            world.entity_mut(entity).remove::<CameraFollow2d>();
        }),
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: vec![
            FieldDef {
                name: "Target",
                field_type: FieldType::DynamicEnum { options: target_options },
                get_fn: |world, entity| {
                    let f = world.get::<CameraFollow2d>(entity)?;
                    let options = target_options(world, entity);
                    let idx = options.iter().skip(1).position(|n| *n == f.target).map_or(0, |i| i + 1);
                    Some(FieldValue::Float(idx as f32))
                },
                set_fn: |world, entity, val| {
                    let FieldValue::Float(i) = val else { return };
                    let options = target_options(world, entity);
                    let name = match i as usize {
                        0 => String::new(),
                        i => options.get(i).cloned().unwrap_or_default(),
                    };
                    if let Some(mut f) = world.get_mut::<CameraFollow2d>(entity) {
                        f.target = name;
                    }
                },
            },
            float!("Follow Speed", 0.1, 0.0, 60.0, |f| f.follow_speed, |f, v| f.follow_speed = v),
            FieldDef {
                name: "Pixel Snap",
                field_type: FieldType::Bool,
                get_fn: |world, entity| world.get::<CameraFollow2d>(entity).map(|f| FieldValue::Bool(f.pixel_snap)),
                set_fn: |world, entity, val| {
                    if let (FieldValue::Bool(v), Some(mut f)) = (val, world.get_mut::<CameraFollow2d>(entity)) {
                        f.pixel_snap = v;
                    }
                },
            },
            FieldDef::group(
                "Dead Zone",
                vec![
                    float!("Half Width", 0.5, 0.0, 10_000.0, |f| f.dead_zone.x, |f, v| f.dead_zone.x = v),
                    float!("Half Height", 0.5, 0.0, 10_000.0, |f| f.dead_zone.y, |f, v| f.dead_zone.y = v),
                ],
            ),
            FieldDef::group(
                "Offset",
                vec![
                    float!("X", 0.5, f32::MIN, f32::MAX, |f| f.offset.x, |f, v| f.offset.x = v),
                    float!("Y", 0.5, f32::MIN, f32::MAX, |f| f.offset.y, |f, v| f.offset.y = v),
                ],
            ),
            FieldDef::toggle_group(
                FieldDef {
                    name: "Limits",
                    field_type: FieldType::Bool,
                    get_fn: |world, entity| world.get::<CameraFollow2d>(entity).map(|f| FieldValue::Bool(f.limits)),
                    set_fn: |world, entity, val| {
                        if let (FieldValue::Bool(v), Some(mut f)) = (val, world.get_mut::<CameraFollow2d>(entity)) {
                            f.limits = v;
                        }
                    },
                },
                vec![
                    float!("Left", 1.0, f32::MIN, f32::MAX, |f| f.limit_min.x, |f, v| f.limit_min.x = v),
                    float!("Right", 1.0, f32::MIN, f32::MAX, |f| f.limit_max.x, |f, v| f.limit_max.x = v),
                    float!("Top", 1.0, f32::MIN, f32::MAX, |f| f.limit_max.y, |f, v| f.limit_max.y = v),
                    float!("Bottom", 1.0, f32::MIN, f32::MAX, |f| f.limit_min.y, |f, v| f.limit_min.y = v),
                    FieldDef {
                        name: "Fit to Game Area",
                        field_type: FieldType::Button { icon: "frame-corners" },
                        get_fn: |_, _| None,
                        set_fn: |world, entity, _| {
                            let (min, max) = game_area(world);
                            let before = world.get::<CameraFollow2d>(entity).cloned();
                            if let Some(mut f) = world.get_mut::<CameraFollow2d>(entity) {
                                f.limit_min = min;
                                f.limit_max = max;
                            }
                            renzora_undo::record_component_change(world, entity, before, "Fit limits", None);
                        },
                    },
                ],
            ),
        ],
    }
}
