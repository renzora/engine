//! Inspector entries for dynamic loading's two components: a Load Zone, which
//! loads its assets when a target comes near, and the Load Zone Target that
//! marks what it measures to (the player). The behaviour is the engine's
//! (`renzora_engine::asset_loading`); this is only how they are added and
//! edited.

use bevy::prelude::*;
use renzora_asset_api::{LoadZone, LoadZoneTarget};
use renzora_editor_api::{AppEditorExt, InspectorEntry};

pub(crate) fn register(app: &mut App) {
    app.register_inspector(load_zone_entry())
        .inspector_reads::<LoadZone>("load_zone");
    app.register_inspector(load_zone_target_entry())
        .inspector_reads::<LoadZoneTarget>("load_zone_target");
}

fn load_zone_entry() -> InspectorEntry {
    InspectorEntry {
        type_id: "load_zone",
        display_name: "Load Zone",
        icon: "download-simple",
        category: "object",
        has_fn: |world, entity| world.get::<LoadZone>(entity).is_some(),
        add_fn: Some(|world, entity| {
            world.entity_mut(entity).insert(LoadZone::default());
        }),
        remove_fn: Some(|world, entity| {
            world.entity_mut(entity).remove::<LoadZone>();
        }),
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: vec![
            renzora_editor_api::string_field!("Group", LoadZone, group),
            renzora_editor_api::string_field!("Paths", LoadZone, paths),
            renzora_editor_api::float_field!("Radius", LoadZone, radius, 1.0, 0.0, 1_000_000.0),
            renzora_editor_api::float_field!("Unload Radius", LoadZone, unload_radius, 1.0, 0.0, 1_000_000.0),
        ],
    }
}

fn load_zone_target_entry() -> InspectorEntry {
    InspectorEntry {
        type_id: "load_zone_target",
        display_name: "Load Zone Target",
        icon: "crosshair",
        category: "object",
        has_fn: |world, entity| world.get::<LoadZoneTarget>(entity).is_some(),
        add_fn: Some(|world, entity| {
            world.entity_mut(entity).insert(LoadZoneTarget);
        }),
        remove_fn: Some(|world, entity| {
            world.entity_mut(entity).remove::<LoadZoneTarget>();
        }),
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: vec![],
    }
}
