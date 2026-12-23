//! What the editor shows for the component. `renzora::plugin!` finds this file by
//! its name and leaves it out of the exported game.

use bevy::prelude::*;
use renzora::{AppEditorExt, InspectorEntry};

use crate::Spin;

pub(crate) fn register(app: &mut App) {
    app.register_inspector(InspectorEntry {
        type_id: "my_plugin_spin",
        display_name: "Spin",
        icon: "arrows-clockwise",
        category: "gameplay",
        has_fn: |world, entity| world.get::<Spin>(entity).is_some(),
        // This is what puts it in the Add Component menu.
        add_fn: Some(|world, entity| {
            world.entity_mut(entity).insert(Spin::default());
        }),
        remove_fn: Some(|world, entity| {
            world.entity_mut(entity).remove::<Spin>();
        }),
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: vec![renzora::float_field!("Speed", Spin, speed, 1.0, -720.0, 720.0)],
    });
}
