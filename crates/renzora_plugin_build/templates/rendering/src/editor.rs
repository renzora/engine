//! What the editor shows for the effect. `renzora::plugin!` finds this file by its
//! name and leaves it out of the exported game.

use bevy::prelude::*;
use renzora::{AppEditorExt, InspectorEntry};

use crate::EffectSettings;

pub(crate) fn register(app: &mut App) {
    app.register_inspector(InspectorEntry {
        type_id: "my_plugin_effect",
        display_name: "My Plugin",
        icon: "sparkle",
        category: "post_process",
        has_fn: |world, entity| world.get::<EffectSettings>(entity).is_some(),
        add_fn: Some(|world, entity| {
            world.entity_mut(entity).insert(EffectSettings::default());
        }),
        remove_fn: Some(|world, entity| {
            world.entity_mut(entity).remove::<EffectSettings>();
        }),
        is_enabled_fn: Some(|world, entity| world.get::<EffectSettings>(entity).is_some_and(|s| s.enabled)),
        set_enabled_fn: Some(|world, entity, on| {
            if let Some(mut settings) = world.get_mut::<EffectSettings>(entity) {
                settings.enabled = on;
            }
        }),
        fields: vec![renzora::float_field!("Strength", EffectSettings, strength, 0.01, 0.0, 1.0)],
    });
}
