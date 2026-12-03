//! Renzora Physics as a physics backend, for both worlds.
//!
//! The simulation is the rest of [`crate::engine`], which knows nothing of
//! Bevy; this module is the only part of it that does. It keeps one core world
//! per dimension in step with the scene: it reads the engine's physics data
//! off entities, steps on the fixed clock, and writes placements, velocities
//! and contacts back. It puts no components of its own on entities: the state
//! lives in the [`RenzoraPhysics`] resource, keyed by entity, so there is
//! nothing to strip from a saved scene and switching backends only has to
//! clear that resource.
//!
//! One backend, `"renzora"`, claims both dimensions. It is the first
//! registered, so it is what "Default" means in Project Settings > Physics.
//!
//! | contract | here |
//! |---|---|
//! | `RuntimePhysics` + `PhysicsBodyData` | a core body (`sync`) |
//! | `ResolvedCollider` | one core collider per convex part (`shapes`) |
//! | `PhysicsCommands` | forces held until the next frame's commands, impulses, velocities |
//! | `PhysicsSettings` | each world's gravity, substeps, pause and time scale |
//! | `BodyVelocity`, `PhysicsContacts` | read from the core world after it steps |
//!
//! The 2D world is the core world in planar mode: bodies sit at Z = 0 in
//! it whatever their sprite's draw depth, so two sprites at different depths
//! still collide, and the depth is put back when the placement is written.

use bevy::ecs::entity::{EntityHashMap, EntityHashSet};
use bevy::ecs::query::QueryFilter;
use bevy::prelude::*;
use renzora_physics_api::physics::{
    physics_backend_selected, AppPhysicsBackendExt, BodyVelocity, Caps, CastBatch, OverlapBatch, PhysicsBackend,
    PhysicsCommands, PhysicsContacts, PhysicsDim, PhysicsJoint, PhysicsSet, PhysicsSettings, RuntimePhysics,
    RuntimePhysics2d,
};
use crate::engine::{BodyHandle, ColliderHandle, Iso, World as CoreWorld, WorldSettings};

mod query;
pub mod shapes;
mod sync;

/// The name this backend registers under, and the one project settings use.
pub const NAME: &str = "renzora";

/// One of the two worlds, as a type, so each system is written once.
pub trait Dim: Send + Sync + 'static {
    const DIM: PhysicsDim;
    const PLANAR: bool;
    /// Picks this world's entities out of a query.
    type Filter: QueryFilter + 'static;
}

pub struct World3d;
pub struct World2d;

impl Dim for World3d {
    const DIM: PhysicsDim = PhysicsDim::D3;
    const PLANAR: bool = false;
    type Filter = Without<RuntimePhysics2d>;
}

impl Dim for World2d {
    const DIM: PhysicsDim = PhysicsDim::D2;
    const PLANAR: bool = true;
    type Filter = With<RuntimePhysics2d>;
}

/// A body and what it was last seen as.
#[derive(Clone, Debug)]
pub(crate) struct BodyEntry {
    pub handle: BodyHandle,
    /// The entity's `Transform` as last read or written. A different one
    /// means something else moved the entity, which then moves the body.
    pub seen: Transform,
    /// The parent's placement as last read, unless the parent is a dynamic
    /// body (whose moves are the simulation's own, see `sync`). A different
    /// one means the parent was moved, and the body has to follow it: its own
    /// `Transform` is unchanged by that, so `seen` alone never noticed, and a
    /// building under a moved group kept colliding where the group had been.
    pub parent_seen: Option<GlobalTransform>,
    /// A 2D body's draw depth, which the planar world does not keep.
    pub depth: f32,
}

/// An entity's collider: its parts and where they hang.
#[derive(Clone, Debug)]
pub(crate) struct ColliderEntry {
    pub handles: Vec<ColliderHandle>,
    /// The body entity the parts move with; `None` for fixed scenery.
    pub owner: Option<Entity>,
    pub scale: Vec3,
    /// The entity relative to its owner body, or in the world without one.
    pub rel: Iso,
    /// The shape's parts in the entity's own frame (scaled), for casts that
    /// sweep this collider.
    pub parts: Vec<shapes::Part>,
    pub one_way: bool,
    /// What the parts were built from. Compared by value: the engine may
    /// re-insert an unchanged collider, and rebuilding drops its contacts.
    pub resolved: renzora_physics_api::physics::ResolvedCollider,
    /// What `rel` and `scale` were last worked out from: the entity's own
    /// `Transform`, its parent's placement, and its owner body's placement
    /// when the owner is an ancestor. While none of them moves, neither can
    /// the collider, so the sync skips placing it. Without this every collider
    /// below a folder was placed again every frame: 2.3 ms in a town of 26,000
    /// entities whose buildings sit under group entities.
    pub placed_from: PlacedFrom,
}

/// See [`ColliderEntry::placed_from`].
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct PlacedFrom {
    pub transform: Transform,
    pub parent: Option<GlobalTransform>,
    pub owner: Option<GlobalTransform>,
}

/// One world: the core simulation and the map from entities into it.
#[derive(Debug)]
pub struct Sim {
    pub world: CoreWorld,
    // Keyed with Bevy's entity hasher rather than SipHash: the sync looks
    // every body and collider up several times a frame, and at thousands of
    // bodies the default hasher alone was a measurable part of it.
    pub(crate) bodies: EntityHashMap<BodyEntry>,
    pub(crate) colliders: EntityHashMap<ColliderEntry>,
    /// Taken out by `Strip`; kept out until their data changes.
    pub(crate) stripped: EntityHashSet,
    /// Forces and torques from commands, applied on every step until the
    /// next frame's commands replace them.
    pub(crate) forces: EntityHashMap<(Vec3, Vec3)>,
    /// Each `PhysicsJoint` entity's joint, and what it was built from.
    pub(crate) joints: EntityHashMap<JointEntry>,
    /// This frame's stepping so far, for `PhysicsStats`: wall time, how many
    /// steps, and the core's own split of it. Emptied when it is reported.
    pub(crate) frame: FrameSteps,
    /// Set when entries left the maps above without their entities changing
    /// (a new or reset world, a strip), so the next sync checks every entity
    /// against them. Otherwise an unchanged entity is assumed to still be in
    /// them, which is what lets the sync skip it without a lookup.
    pub(crate) recheck: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FrameSteps {
    pub seconds: f32,
    pub steps: u32,
    /// The core's phases, in milliseconds as it reports them.
    pub collide: f32,
    pub solve: f32,
    pub other: f32,
}

/// A joint and the data it was built from, to see when either goes stale.
#[derive(Clone, Debug)]
pub(crate) struct JointEntry {
    pub handle: crate::engine::JointHandle,
    pub built_from: renzora_physics_api::physics::PhysicsJoint,
    pub bodies: (crate::engine::BodyHandle, crate::engine::BodyHandle),
}

impl Sim {
    fn new(planar: bool) -> Self {
        Self {
            world: CoreWorld::new(WorldSettings { planar, ..Default::default() }),
            bodies: EntityHashMap::default(),
            colliders: EntityHashMap::default(),
            stripped: EntityHashSet::default(),
            forces: EntityHashMap::default(),
            joints: EntityHashMap::default(),
            frame: FrameSteps::default(),
            recheck: true,
        }
    }

    /// Forget everything, keeping the world's kind.
    fn reset(&mut self) {
        *self = Self::new(self.world.settings.planar);
    }

    /// Take an entity's body and colliders out of the world.
    pub(crate) fn remove_entity(&mut self, entity: Entity) {
        // Its children's colliders can go with its body below.
        self.recheck = true;
        if let Some(c) = self.colliders.remove(&entity) {
            for h in c.handles {
                self.world.remove_collider(h);
            }
        }
        if let Some(b) = self.bodies.remove(&entity) {
            self.world.remove_body(b.handle);
            // Its colliders went with it; children's entries are rebuilt.
            self.colliders.retain(|_, c| c.owner != Some(entity));
        }
        self.forces.remove(&entity);
    }

    /// The body an entity's collider belongs to, by its owner entity.
    pub(crate) fn owner_of(&self, collider: &crate::engine::Collider) -> Option<Entity> {
        collider.body().and_then(|b| self.world.body(b)).map(|b| Entity::from_bits(b.user))
    }
}

/// Both worlds.
#[derive(Resource, Debug)]
pub struct RenzoraPhysics {
    pub world_3d: Sim,
    pub world_2d: Sim,
}

impl Default for RenzoraPhysics {
    fn default() -> Self {
        Self { world_3d: Sim::new(false), world_2d: Sim::new(true) }
    }
}

impl RenzoraPhysics {
    pub fn sim(&self, dim: PhysicsDim) -> &Sim {
        match dim {
            PhysicsDim::D3 => &self.world_3d,
            PhysicsDim::D2 => &self.world_2d,
        }
    }

    pub fn sim_mut(&mut self, dim: PhysicsDim) -> &mut Sim {
        match dim {
            PhysicsDim::D3 => &mut self.world_3d,
            PhysicsDim::D2 => &mut self.world_2d,
        }
    }
}

pub struct RenzoraBackend;

impl PhysicsBackend for RenzoraBackend {
    fn name(&self) -> &str {
        NAME
    }

    fn caps(&self) -> Caps {
        Caps::DIM_3D
            .union(Caps::DIM_2D)
            .union(Caps::TRIMESH)
            .union(Caps::JOINTS)
            .union(Caps::CCD)
            .union(Caps::ROLLING_RESISTANCE)
            .union(Caps::MASS_PROPERTIES)
            .union(Caps::DOMINANCE)
            .union(Caps::SPEED_LIMITS)
            .union(Caps::COMBINE_RULES)
    }

    fn cast(&self, world: &World, batch: &mut CastBatch) {
        if let Some(physics) = world.get_resource::<RenzoraPhysics>() {
            query::cast(physics, batch);
        }
    }

    fn overlap(&self, world: &World, batch: &mut OverlapBatch) {
        if let Some(physics) = world.get_resource::<RenzoraPhysics>() {
            query::overlap(physics, batch);
        }
    }

    /// Everything this backend built lives in its resource, so letting go of
    /// a world is clearing that world. Re-selected, it rebuilds from the
    /// entities on its next sync.
    fn detach(&self, world: &mut World, dim: PhysicsDim) {
        if let Some(mut physics) = world.get_resource_mut::<RenzoraPhysics>() {
            physics.sim_mut(dim).reset();
        }
    }
}

#[derive(Default)]
pub struct RenzoraPhysicsPlugin;

impl Plugin for RenzoraPhysicsPlugin {
    fn build(&self, app: &mut App) {
        info!("[plugin] RenzoraPhysicsPlugin");
        app.init_resource::<PhysicsSettings>()
            .init_resource::<PhysicsCommands>()
            .init_resource::<RenzoraPhysics>();
        app.add_physics_backend(RenzoraBackend);
        add_world::<World3d>(app);
        add_world::<World2d>(app);
    }
}

fn add_world<D: Dim>(app: &mut App) {
    let active = physics_backend_selected(NAME, D::DIM);
    app.add_systems(
        Update,
        (sync::sync::<D>, sync::sync_joints::<D>)
            .chain()
            .in_set(PhysicsSet::Sync)
            .run_if(active.clone())
            .run_if(has_scene_physics::<D>),
    );
    app.add_systems(FixedPostUpdate, sync::step::<D>.run_if(active.clone()));
    app.add_systems(
        Update,
        (
            // Each only writes onto entities carrying its component.
            sync::write_velocities::<D>.run_if(any_with_component::<BodyVelocity>),
            sync::write_contacts::<D>.run_if(any_with_component::<PhysicsContacts>),
            sync::report_stats::<D>.run_if(stats_to_report::<D>),
        )
            .in_set(PhysicsSet::Writeback)
            .run_if(active.clone()),
    );
    app.add_systems(PostUpdate, sync::apply_commands::<D>.in_set(PhysicsSet::Commands).run_if(active.clone()));
    app.add_systems(FixedUpdate, sync::apply_fixed_commands::<D>.in_set(PhysicsSet::Commands).run_if(active));
}

/// Run condition for the sync: an entity to mirror into the world, or
/// something still in the world to take out of it. With neither, `sync` and
/// `sync_joints` have nothing to add, rebuild or remove; a stripped entity's
/// data change is judged against their own last run, so it is still seen once
/// the gate opens.
#[allow(clippy::type_complexity)]
fn has_scene_physics<D: Dim>(
    physics: Res<RenzoraPhysics>,
    scene: Query<(), Or<(With<RuntimePhysics>, With<PhysicsJoint>)>>,
) -> bool {
    let sim = physics.sim(D::DIM);
    !scene.is_empty() || !sim.bodies.is_empty() || !sim.colliders.is_empty() || !sim.joints.is_empty()
}

/// Run condition for `report_stats`: a step to report, or the stats not yet
/// showing the "no step this frame" line it would write. Paused, as the
/// editor is, that line is written once and then left alone.
fn stats_to_report<D: Dim>(
    physics: Res<RenzoraPhysics>,
    stats: Option<Res<renzora_physics_api::physics::PhysicsStats>>,
) -> bool {
    if physics.sim(D::DIM).frame.steps != 0 {
        return true;
    }
    stats.is_some_and(|s| {
        let w = s.world(D::DIM);
        w.steps != 0 || w.step_ms != Some(0.0) || w.extra.is_empty()
    })
}

/// Read-only access other crates (the editor's debug view) can use to see
/// what the simulation holds for an entity.
pub fn body_of(physics: &RenzoraPhysics, dim: PhysicsDim, entity: Entity) -> Option<&crate::engine::Body> {
    let sim = physics.sim(dim);
    sim.bodies.get(&entity).and_then(|b| sim.world.body(b.handle))
}
