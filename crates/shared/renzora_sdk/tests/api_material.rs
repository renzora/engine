//! Every path and example on docs/r1-alpha8/api/material.md, compiled. A failure here means the page needs the same change.
#![allow(unused_imports, dead_code, unused_variables)]
use renzora_sdk as renzora;

use renzora::bevy::prelude::*;

// Pointing an entity at a material.
use renzora::{MaterialAlphaOverride, MaterialOwned, MaterialRef, MaterialResolved, MaterialTarget};
use renzora::PbrAlphaMode;

// The material node catalogue.
use renzora::{MaterialNodeCatalog, MaterialNodeDefinition, MaterialNodePin};

// The node-graph vocabulary.
use renzora::{GraphComment, NodeId, PinDir, PinTemplate, PinType, PinValue};

// The modules, and their older `core` paths.
use renzora::{graph, material_nodes, material_ref};
use renzora::core::{graph as core_graph, material_nodes as core_material_nodes, material_ref as core_material_ref};

fn assign(mut commands: Commands, mesh: Handle<Mesh>) {
    commands.spawn((
        Mesh3d(mesh),
        MaterialRef("materials/rock.material".into()),
        Transform::default(),
    ));
}

fn swap(mut commands: Commands, entity: Entity) {
    commands
        .entity(entity)
        .insert(MaterialRef("materials/gold.material".into()))
        .remove::<MaterialResolved>();
}

fn overlay(mut commands: Commands, entity: Entity) {
    commands.entity(entity).insert(MaterialAlphaOverride::BLEND);
}

fn can_drop(path: &std::path::Path, has_mesh: bool, has_sprite: bool) -> bool {
    MaterialTarget::of_file(path).is_some_and(|t| t.fits(has_mesh, has_sprite))
}

fn list_nodes(catalog: Res<MaterialNodeCatalog>) {
    for category in catalog.categories() {}
    if let Some(node) = catalog.get("procedural/noise_fbm") {
        for pin in node.inputs() {
            info!("{} ({})", pin.name, pin.pin_type);
        }
    }
}

fn pins() {
    let speed = PinTemplate::input("speed", "Speed", PinType::Float).with_default(PinValue::Float(1.0));
    assert!(PinType::compatible(PinType::Int, PinType::Float));
    let v = PinValue::Int(3).as_float();
}

#[test]
fn every_documented_path_resolves() {}
