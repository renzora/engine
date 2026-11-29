//! Duplicate entities as one undo step.
//!
//! Here, beside [`crate::delete_entities_with_undo_reselect`], so every
//! Duplicate in the editor (the Hierarchy's footer and context menu, the
//! shortcut) can make the same copy without linking the crate that owns the
//! shortcut.

use bevy::prelude::*;
use renzora_editor_framework::EditorSelection;

/// Deep-clone each of `sources` and everything under it, select the copies,
/// and record one undo step that removes them all. Returns the copies.
///
/// The children come too (`linked_cloning`). A plain `clone_and_spawn` copied
/// the root alone, so duplicating a prefab instance gave an empty instance:
/// its contents are children, and the editor only expands an instance when one
/// is added, never when it is cloned.
///
/// Left out of the copy:
/// - a physics backend's own components. Avian's `RigidBodyColliders` is a
///   linked relationship that lists a body as its own collider, so following it
///   cloned the entity into itself without end; the copy carries the engine's
///   physics data and the backend builds its parts afresh.
/// - `HideInHierarchy` descendants: runtime parts such as a particle effect's
///   renderer children, which the copy's own components rebuild. Cloned, they
///   became visible, named rows drawing a second, frozen copy of the effect.
pub fn duplicate_entities_with_undo(world: &mut World, sources: &[Entity]) -> Vec<Entity> {
    let skip: Vec<bevy::ecs::component::ComponentId> =
        match world.get_resource::<renzora_physics_api::physics::PhysicsBackends>() {
            Some(backends) => {
                let registry = world.resource::<AppTypeRegistry>().read();
                registry
                    .iter()
                    .filter(|r| backends.is_runtime_type(r.type_info().type_path()))
                    .filter_map(|r| world.components().get_id(r.type_id()))
                    .collect()
            }
            None => Vec::new(),
        };
    let mut new_ids: Vec<Entity> = Vec::with_capacity(sources.len());
    for src in sources {
        let Ok(mut src_mut) = world.get_entity_mut(*src) else {
            continue;
        };
        let skip = skip.clone();
        let new = src_mut.clone_and_spawn_with_opt_out(move |builder| {
            builder.linked_cloning(true).deny_by_ids(skip);
        });
        prune_hidden_descendants(world, new);
        // Directly above the source in the Hierarchy, as an image editor puts a
        // duplicated layer. The clone took the source's root order (a tie), or
        // went to the end of the parent's children, both below the source; and
        // since 2D draws the top of the Hierarchy in front, the copy sat behind
        // the original, so a click where they overlap grabbed the original.
        renzora_editor_api::place_above(world, new, Some(*src));
        if let Some(original) = world.get::<Name>(new).map(|n| n.as_str().to_string()) {
            if let Ok(mut ent) = world.get_entity_mut(new) {
                ent.insert(Name::new(format!("{original} (Copy)")));
            }
        }
        new_ids.push(new);
    }
    if let Some(sel) = world.get_resource::<EditorSelection>() {
        sel.set_multiple(new_ids.clone());
    }
    crate::record_spawned(world, &new_ids, "Duplicate");
    new_ids
}

/// Despawn every `HideInHierarchy` entity under `root` (see
/// [`duplicate_entities_with_undo`]).
fn prune_hidden_descendants(world: &mut World, root: Entity) {
    let mut stack = vec![root];
    let mut doomed = Vec::new();
    while let Some(e) = stack.pop() {
        let Some(children) = world.get::<Children>(e) else { continue };
        for child in children.iter() {
            if world.get::<renzora_scene_api::HideInHierarchy>(child).is_some() {
                doomed.push(child);
            } else {
                stack.push(child);
            }
        }
    }
    for e in doomed {
        if let Ok(ent) = world.get_entity_mut(e) {
            ent.despawn();
        }
    }
}
