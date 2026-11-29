//! The Parallax 2D card.

use bevy::prelude::*;
use renzora_camera_2d::Parallax2d;
use renzora_editor_api::{FieldDef, FieldType, FieldValue, InspectorEntry};

/// One number of the component by a getter and setter, as the follow card
/// spells them.
macro_rules! float {
    ($name:literal, $speed:expr, $min:expr, $max:expr, |$f:ident| $get:expr, |$g:ident, $v:ident| $set:expr) => {
        FieldDef {
            name: $name,
            field_type: FieldType::Float { speed: $speed, min: $min, max: $max },
            get_fn: |world, entity| world.get::<Parallax2d>(entity).map(|$f| FieldValue::Float($get)),
            set_fn: |world, entity, val| {
                if let (FieldValue::Float($v), Some(mut $g)) = (val, world.get_mut::<Parallax2d>(entity)) {
                    $set;
                }
            },
        }
    };
}

macro_rules! toggle {
    ($name:literal, |$f:ident| $get:expr, |$g:ident, $v:ident| $set:expr) => {
        FieldDef {
            name: $name,
            field_type: FieldType::Bool,
            get_fn: |world, entity| world.get::<Parallax2d>(entity).map(|$f| FieldValue::Bool($get)),
            set_fn: |world, entity, val| {
                if let (FieldValue::Bool($v), Some(mut $g)) = (val, world.get_mut::<Parallax2d>(entity)) {
                    $set;
                }
            },
        }
    };
}

pub(crate) fn entry() -> InspectorEntry {
    InspectorEntry {
        type_id: "parallax_2d",
        display_name: "Parallax 2D",
        icon: "stack",
        category: "rendering",
        has_fn: |world, entity| world.get::<Parallax2d>(entity).is_some(),
        add_fn: Some(|world, entity| {
            world.entity_mut(entity).insert(Parallax2d::default());
        }),
        remove_fn: Some(|world, entity| {
            world.entity_mut(entity).remove::<Parallax2d>();
        }),
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: vec![
            FieldDef::group(
                "Scroll Scale",
                vec![
                    float!("X", 0.01, -10.0, 10.0, |f| f.scroll_scale.x, |f, v| f.scroll_scale.x = v),
                    float!("Y", 0.01, -10.0, 10.0, |f| f.scroll_scale.y, |f, v| f.scroll_scale.y = v),
                ],
            ),
            FieldDef::group(
                "Auto Scroll",
                vec![
                    float!("X", 0.5, f32::MIN, f32::MAX, |f| f.auto_scroll.x, |f, v| f.auto_scroll.x = v),
                    float!("Y", 0.5, f32::MIN, f32::MAX, |f| f.auto_scroll.y, |f, v| f.auto_scroll.y = v),
                ],
            ),
            FieldDef::group(
                "Repeat",
                vec![
                    toggle!("Repeat X", |f| f.repeat_x, |f, v| f.repeat_x = v),
                    toggle!("Repeat Y", |f| f.repeat_y, |f, v| f.repeat_y = v),
                    float!("Step X", 1.0, 0.0, f32::MAX, |f| f.repeat_size.x, |f, v| f.repeat_size.x = v),
                    float!("Step Y", 1.0, 0.0, f32::MAX, |f| f.repeat_size.y, |f, v| f.repeat_size.y = v),
                ],
            ),
        ],
    }
}
