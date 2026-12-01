//! Putting a loaded scene's children back in the order they were saved in.
//!
//! A scene file does not keep `Children`; a load rebuilds it from each child's
//! `ChildOf`, and the loader meets the children in hash order. Child order is
//! the 2D draw order and the Hierarchy's order, so before this a saved scene
//! reopened with its siblings shuffled: a tilemap's wall layer drew behind its
//! floor, and any group arranged by dragging came back rearranged. The saver
//! stamps each child's place as a [`SiblingIndex`] into the file (see
//! `save::stamp_sibling_indices`); this reads it back and removes it.

use std::collections::HashSet;

use bevy::prelude::*;
use renzora_scene_api::SiblingIndex;

/// Sort the children of every parent that `loaded` entities hang under by
/// their [`SiblingIndex`], then drop the indices. Children without one (a
/// scene saved before indices were written, or a child something else added
/// during the load) keep their relative order after the indexed ones.
pub(crate) fn restore_sibling_order(world: &mut World, loaded: &[Entity]) {
    let mut parents: Vec<Entity> = Vec::new();
    let mut seen = HashSet::new();
    for &e in loaded {
        let Ok(entity) = world.get_entity(e) else { continue };
        if !entity.contains::<SiblingIndex>() {
            continue;
        }
        if let Some(parent) = entity.get::<ChildOf>().map(|c| c.parent()) {
            if seen.insert(parent) {
                parents.push(parent);
            }
        }
    }
    for parent in parents {
        let Some(kids) = world.get::<Children>(parent).map(|c| c.to_vec()) else { continue };
        let mut sorted = kids.clone();
        // Stable, so equal keys (the unindexed tail) keep their order.
        sorted.sort_by_key(|k| world.get::<SiblingIndex>(*k).map_or(u32::MAX, |s| s.0));
        if sorted != kids {
            world.entity_mut(parent).replace_children(&sorted);
        }
    }
    for &e in loaded {
        if let Ok(mut entity) = world.get_entity_mut(e) {
            entity.remove::<SiblingIndex>();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn children_come_back_in_their_saved_order() {
        let mut world = World::new();
        let parent = world.spawn_empty().id();
        // Attached in the "wrong" order, as a load meets them.
        let c = world.spawn((SiblingIndex(2), ChildOf(parent))).id();
        let a = world.spawn((SiblingIndex(0), ChildOf(parent))).id();
        let b = world.spawn((SiblingIndex(1), ChildOf(parent))).id();
        restore_sibling_order(&mut world, &[c, a, b]);
        let order: Vec<Entity> = world.get::<Children>(parent).unwrap().to_vec();
        assert_eq!(order, vec![a, b, c]);
        assert!(world.get::<SiblingIndex>(a).is_none(), "the index does not outlive the load");
    }

    #[test]
    fn unindexed_children_keep_their_order_after_the_indexed_ones() {
        let mut world = World::new();
        let parent = world.spawn_empty().id();
        let old_1 = world.spawn(ChildOf(parent)).id();
        let second = world.spawn((SiblingIndex(1), ChildOf(parent))).id();
        let old_2 = world.spawn(ChildOf(parent)).id();
        let first = world.spawn((SiblingIndex(0), ChildOf(parent))).id();
        restore_sibling_order(&mut world, &[old_1, second, old_2, first]);
        let order: Vec<Entity> = world.get::<Children>(parent).unwrap().to_vec();
        assert_eq!(order, vec![first, second, old_1, old_2]);
    }
}
