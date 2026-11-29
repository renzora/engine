//! The base-colour row: what an untextured primitive is coloured by.
//!
//! # Why this lives in the Material drawer
//!
//! `MeshColor` is not a material, and a primitive that has one has no
//! `.material` at all — the engine builds it a `StandardMaterial` from the
//! blockout grid tinted by that colour. But "what colour is this thing" is the
//! question the material slot has just answered with *No material*, and sending
//! someone to a separate component for the answer would be sending them away
//! from the place they correctly looked first.
//!
//! It is also why the row disappears the moment a real material is assigned:
//! from then on the material owns the surface, and a tint control that no
//! longer tinted anything would be worse than no control.

use bevy::prelude::*;

use renzora_scene_api::MeshColor;
use renzora_ember::font::EmberFonts;
use renzora_ember::inspector::{color_field_rgba, inspector_row};
use renzora_ember::reactive::Rx;

/// The colour an entity shows when it has neither a `MeshColor` nor a material.
///
/// Matches `rehydrate_meshes`, which falls back to white for a primitive with no
/// stored colour. Reading a different default here would make the swatch
/// disagree with the object beside it.
const UNSET: [f32; 4] = [1.0, 1.0, 1.0, 1.0];

pub(super) fn build_tint_row(
    commands: &mut Commands,
    fonts: &EmberFonts,
    entity: Entity,
) -> Entity {
    let field = color_field_rgba(
        commands,
        move |w: &Rx| {
            w.get::<MeshColor>(entity)
                .map(|c| {
                    let c = c.0.to_srgba();
                    [c.red, c.green, c.blue, c.alpha]
                })
                .unwrap_or(UNSET)
        },
        move |w: &mut World, rgba: [f32; 4]| {
            let colour = Color::srgba(rgba[0], rgba[1], rgba[2], rgba[3]);
            let before = w.get::<MeshColor>(entity).cloned();
            // Insert rather than assume: a primitive spawned before this existed,
            // or one whose colour was never set, has no `MeshColor` to write to,
            // and refusing to colour it would make the row look broken on exactly
            // the objects most likely to need it.
            match w.get_mut::<MeshColor>(entity) {
                Some(mut existing) => existing.0 = colour,
                None => {
                    if let Ok(mut e) = w.get_entity_mut(entity) {
                        e.insert(MeshColor(colour));
                    }
                }
            }
            record_tint(w, entity, before);
        },
    );
    inspector_row(commands, &fonts.ui, "Base Color", field)
}

/// One undo step per colour gesture: a drag across the picker writes every
/// frame, and the shared merge key folds those writes into the first one's
/// `before`, the way the inspector's own fields behave.
fn record_tint(world: &mut World, entity: Entity, before: Option<MeshColor>) {
    fn restore(w: &mut World, snap: &(Entity, Option<MeshColor>)) {
        let Ok(mut e) = w.get_entity_mut(snap.0) else { return };
        match &snap.1 {
            Some(c) => {
                e.insert(c.clone());
            }
            None => {
                e.remove::<MeshColor>();
            }
        }
    }
    let after = world.get::<MeshColor>(entity).cloned();
    let ctx = renzora_undo::active_context(world);
    renzora_undo::record(
        world,
        ctx,
        Box::new(renzora_undo::SnapshotCmd {
            label: "Base Color".to_string(),
            before: (entity, before),
            after: (entity, after),
            restore,
            merge_key: Some(format!("mesh-color-{entity}")),
        }),
    );
}
