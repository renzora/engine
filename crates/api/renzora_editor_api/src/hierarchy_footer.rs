//! The Hierarchy panel's footer: a fixed row of icon buttons under the tree
//! (New Group, Duplicate, Delete, plus whatever other crates add), and the
//! placement rule everything created from it follows.
//!
//! The registry lives here, in the contract, so a crate such as the tilemap
//! editor can add a button without linking the hierarchy crate. The hierarchy
//! registers its own built-in buttons through the same call, so there is one
//! path for both.
//!
//! **Placement.** In 2D the Hierarchy is the draw order: the row at the top
//! draws in front. A new item therefore goes where the user is looking, which
//! is directly above the selected entity in that entity's own parent, or at the
//! top of the scene when nothing is selected. Put anywhere else it could land
//! behind everything and look as if the button did nothing.

use bevy::prelude::*;
use renzora_scene_api::HierarchyOrder;
use std::sync::Arc;

use crate::selection::EditorSelection;

pub type HierarchyFooterPredicate = Arc<dyn Fn(&World) -> bool + Send + Sync>;
pub type HierarchyFooterActivator = Arc<dyn Fn(&mut World) + Send + Sync>;

/// One button in the Hierarchy panel's footer.
#[derive(Clone)]
pub struct HierarchyFooterButton {
    /// Stable id (e.g. `"hierarchy.new_group"`, `"tilemap.new_layer"`).
    pub id: &'static str,
    /// Phosphor icon glyph name.
    pub icon: &'static str,
    /// Hover tooltip.
    pub tooltip: &'static str,
    /// Left to right, lower first. The built-ins use 0 (New Group), 100
    /// (Duplicate) and 1000 (Delete), so a creation button belongs between 0
    /// and 100.
    pub order: i32,
    /// Whether the button is shown right now. Read every frame, so keep it to
    /// a few resource reads.
    pub visible: HierarchyFooterPredicate,
    /// Run when the button is pressed, as a deferred editor command. One press
    /// should record one undo step.
    pub activate: HierarchyFooterActivator,
}

impl HierarchyFooterButton {
    pub fn new(id: &'static str, icon: &'static str, tooltip: &'static str) -> Self {
        Self {
            id,
            icon,
            tooltip,
            order: 0,
            visible: Arc::new(|_| true),
            activate: Arc::new(|_| {}),
        }
    }

    pub fn order(mut self, order: i32) -> Self {
        self.order = order;
        self
    }

    pub fn visible_if(mut self, f: impl Fn(&World) -> bool + Send + Sync + 'static) -> Self {
        self.visible = Arc::new(f);
        self
    }

    pub fn on_activate(mut self, f: impl Fn(&mut World) + Send + Sync + 'static) -> Self {
        self.activate = Arc::new(f);
        self
    }
}

/// Every registered footer button. Filled at plugin build time through
/// `App::register_hierarchy_footer_button`; the hierarchy reads it once when
/// it builds the panel.
#[derive(Resource, Default, Clone)]
pub struct HierarchyFooterRegistry {
    entries: Vec<HierarchyFooterButton>,
}

impl HierarchyFooterRegistry {
    /// Add a button. A second registration under an id already present
    /// replaces the first, so a plugin that builds twice does not show its
    /// button twice.
    pub fn register(&mut self, entry: HierarchyFooterButton) {
        match self.entries.iter_mut().find(|e| e.id == entry.id) {
            Some(existing) => *existing = entry,
            None => self.entries.push(entry),
        }
    }

    /// All buttons, left to right.
    pub fn sorted(&self) -> Vec<HierarchyFooterButton> {
        let mut out = self.entries.clone();
        out.sort_by_key(|e| e.order);
        out
    }
}

/// Ask the Hierarchy to open its inline rename field on an entity, the way a
/// double-click does. The hierarchy takes the request on its next frame; the
/// field appears once the row exists, which selecting the entity arranges.
#[derive(Resource, Default)]
pub struct HierarchyRenameRequest(pub Option<Entity>);

impl HierarchyRenameRequest {
    /// Request a rename of `entity`, creating the resource if nothing has yet.
    pub fn request(world: &mut World, entity: Entity) {
        world.get_resource_or_insert_with(HierarchyRenameRequest::default).0 = Some(entity);
    }
}

/// Put `new` directly above the primary selection, in the selection's parent.
/// With nothing selected it goes to the top of the scene. See the module doc.
pub fn place_above_selection(world: &mut World, new: Entity) {
    let anchor = world.get_resource::<EditorSelection>().and_then(|s| s.get());
    place_above(world, new, anchor);
}

/// Put `new` directly above `anchor`, as its sibling: before it in its parent's
/// `Children` for a child, or one `HierarchyOrder` above it for a scene root.
/// `None`, a despawned anchor, or `new` itself puts it at the top of the scene.
///
/// `new` is moved without keeping its world position: this is for things that
/// were just created, at their parent's origin.
pub fn place_above(world: &mut World, new: Entity, anchor: Option<Entity>) {
    let anchor = anchor.filter(|&a| a != new && world.get_entity(a).is_ok());
    let parent = anchor.and_then(|a| world.get::<ChildOf>(a).map(|c| c.parent()));
    match (anchor, parent) {
        (Some(anchor), Some(parent)) => {
            // A parent cannot go under its own descendant; that would form a
            // loop and break transform propagation for the whole scene.
            if is_self_or_ancestor(world, new, parent) {
                return;
            }
            insert_child_before(world, parent, new, Some(anchor));
        }
        (Some(anchor), None) => place_root(world, new, Some(anchor)),
        (None, _) => place_root(world, new, None),
    }
}

/// Put `new` first among `parent`'s children, i.e. at the top of that group in
/// the Hierarchy, or at the top of the scene for `None`.
pub fn place_first_in(world: &mut World, new: Entity, parent: Option<Entity>) {
    match parent {
        Some(parent) if world.get_entity(parent).is_ok() && !is_self_or_ancestor(world, new, parent) => {
            let first = world
                .get::<Children>(parent)
                .and_then(|kids| kids.iter().find(|&c| c != new));
            insert_child_before(world, parent, new, first);
        }
        _ => place_root(world, new, None),
    }
}

/// Whether `e` is `of` or one of its ancestors.
fn is_self_or_ancestor(world: &World, e: Entity, of: Entity) -> bool {
    let mut cur = Some(of);
    while let Some(c) = cur {
        if c == e {
            return true;
        }
        cur = world.get::<ChildOf>(c).map(|p| p.parent());
    }
    false
}

/// Make `new` a child of `parent` just before `before` (last when `None` or
/// when `before` is not one of its children).
fn insert_child_before(world: &mut World, parent: Entity, new: Entity, before: Option<Entity>) {
    // Taken out first so the index below is counted without it. Bevy's
    // `insert_child` moves an existing child in place, but the index it then
    // means depends on where the child was, which is easy to get wrong.
    if world.get::<ChildOf>(new).is_some() {
        world.entity_mut(new).remove::<ChildOf>();
    }
    // A child is ordered by its parent's `Children`; a root's order would be
    // stale the moment it is a root again.
    world.entity_mut(new).remove::<HierarchyOrder>();
    let len = world.get::<Children>(parent).map(|c| c.len()).unwrap_or(0);
    let index = before
        .and_then(|b| world.get::<Children>(parent).and_then(|kids| kids.iter().position(|c| c == b)))
        .unwrap_or(len)
        .min(len);
    world.entity_mut(parent).insert_child(index, new);
}

/// Make `new` a scene root just above `anchor` (at the top when `None`), and
/// renumber the roots' `HierarchyOrder` so the order holds when saved.
fn place_root(world: &mut World, new: Entity, anchor: Option<Entity>) {
    if world.get::<ChildOf>(new).is_some() {
        world.entity_mut(new).remove::<ChildOf>();
    }
    let mut roots = ordered_roots(world);
    roots.retain(|&e| e != new);
    let at = anchor
        .and_then(|a| roots.iter().position(|&e| e == a))
        .unwrap_or(0);
    roots.insert(at, new);
    renumber(world, &roots);
}

/// Every scene root that carries a `HierarchyOrder`, top of the panel first.
/// Equal orders (a copy carries its source's) fall back to the entity index,
/// which the hierarchy renumbers away on its next rebuild in any case.
fn ordered_roots(world: &mut World) -> Vec<Entity> {
    let mut q = world.query_filtered::<(Entity, &HierarchyOrder), Without<ChildOf>>();
    let mut roots: Vec<(u32, u32, Entity)> = q.iter(world).map(|(e, o)| (o.0, e.index_u32(), e)).collect();
    roots.sort_unstable_by_key(|&(o, i, _)| (o, i));
    roots.into_iter().map(|(_, _, e)| e).collect()
}

/// Write `0..n` down the list, touching only the orders that actually move so
/// an unchanged root does not count as edited.
fn renumber(world: &mut World, roots: &[Entity]) {
    for (i, &e) in roots.iter().enumerate() {
        let want = HierarchyOrder(i as u32);
        if world.get::<HierarchyOrder>(e) != Some(&want) {
            world.entity_mut(e).insert(want);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(world: &World, e: Entity) -> Option<u32> {
        world.get::<HierarchyOrder>(e).map(|o| o.0)
    }

    #[test]
    fn a_new_root_goes_directly_above_the_selected_root() {
        let mut world = World::new();
        let a = world.spawn(HierarchyOrder(0)).id();
        let b = world.spawn(HierarchyOrder(1)).id();
        let c = world.spawn(HierarchyOrder(2)).id();
        let new = world.spawn_empty().id();
        place_above(&mut world, new, Some(b));
        assert_eq!(
            [a, new, b, c].map(|e| order(&world, e)),
            [Some(0), Some(1), Some(2), Some(3)]
        );
    }

    #[test]
    fn with_nothing_selected_a_new_root_goes_to_the_top() {
        let mut world = World::new();
        let a = world.spawn(HierarchyOrder(4)).id();
        let b = world.spawn(HierarchyOrder(9)).id();
        let new = world.spawn_empty().id();
        place_above(&mut world, new, None);
        assert_eq!([new, a, b].map(|e| order(&world, e)), [Some(0), Some(1), Some(2)]);
    }

    #[test]
    fn a_new_child_goes_directly_above_the_selected_child() {
        let mut world = World::new();
        let parent = world.spawn_empty().id();
        let x = world.spawn(ChildOf(parent)).id();
        let y = world.spawn(ChildOf(parent)).id();
        let new = world.spawn(HierarchyOrder(3)).id();
        place_above(&mut world, new, Some(y));
        let kids: Vec<Entity> = world.get::<Children>(parent).unwrap().iter().collect();
        assert_eq!(kids, vec![x, new, y]);
        assert_eq!(order(&world, new), None, "a child keeps no root order");
    }

    #[test]
    fn first_in_a_parent_is_the_top_of_its_children() {
        let mut world = World::new();
        let parent = world.spawn_empty().id();
        let x = world.spawn(ChildOf(parent)).id();
        let new = world.spawn(ChildOf(parent)).id();
        place_first_in(&mut world, new, Some(parent));
        let kids: Vec<Entity> = world.get::<Children>(parent).unwrap().iter().collect();
        assert_eq!(kids, vec![new, x]);
    }

    #[test]
    fn an_entity_is_never_placed_under_itself() {
        let mut world = World::new();
        let new = world.spawn(HierarchyOrder(0)).id();
        let child = world.spawn(ChildOf(new)).id();
        let grandchild = world.spawn(ChildOf(child)).id();
        place_above(&mut world, new, Some(grandchild));
        assert!(world.get::<ChildOf>(new).is_none());
    }
}
