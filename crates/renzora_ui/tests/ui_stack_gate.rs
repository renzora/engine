//! Guards the Bevy patch that skips `ui_stack_system` on frames where nothing
//! it reads has changed.
//!
//! The stack system walked the whole UI tree every frame to find a changed
//! `ZIndex` or parent, and in the editor almost never found one (0.35 to
//! 0.9 ms a frame). The patch in `bevy/crates/bevy_ui/src/stack.rs` adds
//! `ui_stack_needs_update`, which `bevy_ui`'s plugin puts on it as a run
//! condition. If a Bevy update drops the patch, this file stops compiling.
//!
//! The risk of the gate is a missed trigger: a popup that stays under the
//! panel it opened over until something unrelated changes. The stack system
//! itself is private to Bevy, so each test puts a probe under the same
//! condition, lets the gate close, makes one kind of change the stack reads,
//! and checks the gate opens for exactly that frame.

use bevy::ecs::schedule::Schedule;
use bevy::prelude::*;
use bevy::ui::ui_stack_needs_update;

#[derive(Resource, Default)]
struct Runs(u32);

fn probe(mut runs: ResMut<Runs>) {
    runs.0 += 1;
}

struct Harness {
    world: World,
    schedule: Schedule,
    root: Entity,
    a: Entity,
    b: Entity,
}

impl Harness {
    /// A root with two children, run until the gate has closed.
    fn settled() -> Self {
        let mut world = World::default();
        world.init_resource::<Runs>();
        let mut schedule = Schedule::default();
        schedule.add_systems(probe.run_if(ui_stack_needs_update));
        let root = world.spawn(Node::default()).id();
        let a = world.spawn((Node::default(), ChildOf(root))).id();
        let b = world.spawn((Node::default(), ChildOf(root))).id();
        let mut h = Self { world, schedule, root, a, b };
        assert!(h.frame(), "the first frame must stack the new nodes");
        for _ in 0..3 {
            assert!(!h.frame(), "the gate should shut once nothing changes");
        }
        h
    }

    /// Run one frame the way an `App` update does; true if the gate opened.
    fn frame(&mut self) -> bool {
        let before = self.world.resource::<Runs>().0;
        self.schedule.run(&mut self.world);
        self.world.clear_trackers();
        self.world.resource::<Runs>().0 != before
    }

    /// The gate opens for the change, then shuts again.
    fn opens_once(&mut self, what: &str) {
        assert!(self.frame(), "the stack gate missed: {what}");
        assert!(!self.frame(), "the stack gate stayed open after: {what}");
    }
}

#[test]
fn a_zindex_added_or_changed_opens_the_gate() {
    let mut h = Harness::settled();
    h.world.entity_mut(h.a).insert(ZIndex(5));
    h.opens_once("ZIndex added");
    h.world.entity_mut(h.a).insert(ZIndex(1));
    h.opens_once("ZIndex changed");
}

#[test]
fn a_zindex_removed_opens_the_gate() {
    let mut h = Harness::settled();
    h.world.entity_mut(h.a).insert(ZIndex(5));
    h.opens_once("ZIndex added");
    h.world.entity_mut(h.a).remove::<ZIndex>();
    h.opens_once("ZIndex removed");
}

#[test]
fn a_global_zindex_added_or_removed_opens_the_gate() {
    let mut h = Harness::settled();
    h.world.entity_mut(h.b).insert(GlobalZIndex(9));
    h.opens_once("GlobalZIndex added");
    h.world.entity_mut(h.b).remove::<GlobalZIndex>();
    h.opens_once("GlobalZIndex removed");
}

#[test]
fn a_new_node_opens_the_gate() {
    let mut h = Harness::settled();
    let root = h.root;
    h.world.spawn((Node::default(), ChildOf(root)));
    h.opens_once("node spawned");
}

#[test]
fn a_despawned_node_opens_the_gate() {
    let mut h = Harness::settled();
    h.world.despawn(h.a);
    h.opens_once("node despawned");
}

#[test]
fn a_reparent_opens_the_gate() {
    let mut h = Harness::settled();
    let b = h.b;
    h.world.entity_mut(h.a).insert(ChildOf(b));
    h.opens_once("node reparented");
}

#[test]
fn a_node_becoming_a_root_opens_the_gate() {
    let mut h = Harness::settled();
    h.world.entity_mut(h.a).remove::<ChildOf>();
    h.opens_once("node unparented");
}

#[test]
fn reordered_siblings_open_the_gate() {
    let mut h = Harness::settled();
    let (a, b) = (h.a, h.b);
    h.world.entity_mut(h.root).replace_children(&[b, a]);
    h.opens_once("siblings reordered");
}

#[test]
fn a_ghost_node_added_or_removed_opens_the_gate() {
    let mut h = Harness::settled();
    h.world.entity_mut(h.a).insert(bevy::ui::GhostNode);
    h.opens_once("GhostNode added");
    h.world.entity_mut(h.a).remove::<bevy::ui::GhostNode>();
    h.opens_once("GhostNode removed");
}
