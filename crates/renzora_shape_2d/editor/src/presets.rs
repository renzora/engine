//! The shapes in Add Entity.
//!
//! Each arrives 100 units across, the size a new Sprite gets, so a shape and a
//! sprite added side by side start at the same scale.

use bevy::prelude::*;
use renzora_editor_api::{AppEditorExt, EntityPreset};
use renzora_shape_2d::{Shape2d, Shape2dKind};

pub(crate) fn register(app: &mut App) {
    app.register_entity_preset(EntityPreset {
        id: "rectangle_2d",
        display_name: "Rectangle 2D",
        icon: "square",
        category: "nodes_2d",
        spawn_fn: |world| world.spawn((Name::new("Rectangle 2D"), Shape2d::default())).id(),
    });
    app.register_entity_preset(EntityPreset {
        id: "circle_2d",
        display_name: "Circle 2D",
        icon: "circle",
        category: "nodes_2d",
        spawn_fn: |world| {
            world.spawn((Name::new("Circle 2D"), Shape2d { kind: Shape2dKind::Ellipse, ..default() })).id()
        },
    });
    // A free polygon starts as a hill, not a square: flat along the bottom with
    // an uneven top, which says at a glance that its points are meant to be
    // moved, and is already the commonest thing one is drawn for.
    app.register_entity_preset(EntityPreset {
        id: "polygon_2d",
        display_name: "Polygon 2D",
        icon: "polygon",
        category: "nodes_2d",
        spawn_fn: |world| {
            let hill = vec![
                Vec2::new(-80.0, -40.0),
                Vec2::new(80.0, -40.0),
                Vec2::new(80.0, 0.0),
                Vec2::new(30.0, 40.0),
                Vec2::new(-20.0, 20.0),
                Vec2::new(-80.0, 30.0),
            ];
            world.spawn((Name::new("Polygon 2D"), Shape2d::polygon(hill))).id()
        },
    });
}
