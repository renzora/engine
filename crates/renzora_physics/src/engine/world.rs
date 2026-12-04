//! The physics world: bodies, colliders, joints, and one step of simulation.
//!
//! A step runs in a fixed order:
//! 1. kinematic bodies turn their target placement into a velocity;
//! 2. the broad phase finds colliders whose boxes are close, asking the tree
//!    ([`crate::engine::bvh`]) only about colliders that moved;
//! 3. the narrow phase builds contact manifolds for those pairs (in parallel
//!    when there are many), carrying last step's impulses over to points that
//!    are still there (warm starting), and lets a contact hook edit them;
//! 4. sleeping islands touched by awake bodies are woken;
//! 5. the solver ([`crate::engine::solver`]) runs its substeps, joints and contacts;
//! 6. bodies marked for continuous collision are swept back to their first
//!    touch if they passed through something;
//! 7. resting islands go to sleep.
//!
//! Everything iterates in a fixed order (pairs in a sorted map, bodies by
//! slot), and the parallel narrow phase merges its results in that order, so
//! the same world stepped the same way gives bit-identical results, run after
//! run. [`World::snapshot`] and [`World::restore`] build on that for rollback.
//!
//! Bodies, colliders and joints live in slot arrays addressed by generational
//! handles, so a handle to something removed never reaches whatever reused
//! its slot.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::atomic::AtomicU32;
use std::sync::Arc;

/// A small fixed hash (FxHash's multiply-rotate) for pair keys. Fixed, not
/// randomly seeded like the standard one: a map built by the same inserts in
/// the same order is laid out the same, so iterating it is deterministic run
/// to run and machine to machine. And a pair key is two small integers, for
/// which SipHash is many times the work it needs.
#[derive(Default, Clone, Copy)]
pub(crate) struct PairHasher(u64);

impl Hasher for PairHasher {
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(b as u64);
        }
    }

    fn write_u32(&mut self, n: u32) {
        self.write_u64(n as u64);
    }

    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

pub(crate) type PairMap<V> = HashMap<(u32, u32), V, BuildHasherDefault<PairHasher>>;

use glam::{BVec3, Mat3, Quat, Vec3};

use crate::engine::bvh::Bvh;
use crate::engine::contact::{perpendicular, ContactPoint};
use crate::engine::joint::{Joint, JointDesc, JointHandle, JointImpulses};
use crate::engine::shape::{shift_inertia, Aabb, Iso, Shape};
use crate::engine::solver;

/// A body in a [`World`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BodyHandle {
    pub index: u32,
    pub generation: u32,
}

/// A collider in a [`World`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ColliderHandle {
    pub index: u32,
    pub generation: u32,
}

/// Storage that hands out `(index, generation)` slots and reuses freed ones.
#[derive(Clone, Debug)]
pub(crate) struct Slots<T> {
    items: Vec<Option<T>>,
    gens: Vec<u32>,
    free: Vec<u32>,
}

impl<T> Default for Slots<T> {
    fn default() -> Self {
        Self { items: Vec::new(), gens: Vec::new(), free: Vec::new() }
    }
}

impl<T> Slots<T> {
    fn insert(&mut self, item: T) -> (u32, u32) {
        if let Some(i) = self.free.pop() {
            self.items[i as usize] = Some(item);
            (i, self.gens[i as usize])
        } else {
            self.items.push(Some(item));
            self.gens.push(0);
            ((self.items.len() - 1) as u32, 0)
        }
    }

    fn remove(&mut self, index: u32, generation: u32) -> Option<T> {
        let i = index as usize;
        if self.gens.get(i) != Some(&generation) {
            return None;
        }
        let item = self.items[i].take()?;
        self.gens[i] = self.gens[i].wrapping_add(1);
        self.free.push(index);
        Some(item)
    }

    fn get(&self, index: u32, generation: u32) -> Option<&T> {
        let i = index as usize;
        if self.gens.get(i) != Some(&generation) {
            return None;
        }
        self.items[i].as_ref()
    }

    fn get_mut(&mut self, index: u32, generation: u32) -> Option<&mut T> {
        let i = index as usize;
        if self.gens.get(i) != Some(&generation) {
            return None;
        }
        self.items[i].as_mut()
    }

    pub(crate) fn at(&self, index: u32) -> Option<&T> {
        self.items.get(index as usize).and_then(Option::as_ref)
    }

    pub(crate) fn at_mut(&mut self, index: u32) -> Option<&mut T> {
        self.items.get_mut(index as usize).and_then(Option::as_mut)
    }

    pub(crate) fn generation(&self, index: u32) -> u32 {
        self.gens[index as usize]
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (u32, &T)> {
        self.items.iter().enumerate().filter_map(|(i, t)| t.as_ref().map(|t| (i as u32, t)))
    }

    /// Every slot, empty or not, so a pass that already knows which indices
    /// it owns can write them from several threads.
    pub(crate) fn slots_mut(&mut self) -> &mut [Option<T>] {
        &mut self.items
    }


    pub(crate) fn capacity(&self) -> usize {
        self.items.len()
    }

    fn len(&self) -> usize {
        self.items.len() - self.free.len()
    }
}

/// How a body moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BodyKind {
    /// Moved by forces and contacts.
    #[default]
    Dynamic,
    /// Moved only by its owner, through its velocity or a target placement.
    /// Pushes dynamic bodies and is never pushed.
    Kinematic,
    /// Never moves.
    Static,
}

/// Everything needed to add a body.
#[derive(Clone, Debug)]
pub struct BodyDesc {
    pub kind: BodyKind,
    pub iso: Iso,
    pub linvel: Vec3,
    pub angvel: Vec3,
    /// Total mass; zero or less weighs the body by its colliders' volume
    /// times their density.
    pub mass: f32,
    /// The overrides for what the colliders would otherwise decide.
    pub mass_props: MassOverride,
    pub gravity_scale: f32,
    pub linear_damping: f32,
    pub angular_damping: f32,
    /// World axes the body may not move along.
    pub lock_linear: BVec3,
    /// World axes the body may not turn about.
    pub lock_angular: BVec3,
    /// Continuous collision: after each step, sweep the body from where it
    /// was to where it went and stop it at the first thing in between. For a
    /// bullet or a thrown ball that must never pass through a thin wall.
    pub ccd: bool,
    /// In a contact between two moving bodies, the one with the higher
    /// dominance is not pushed at all, as if it were infinitely heavy: a
    /// player that crates never shove back. Equal dominance (the default, 0)
    /// is ordinary physics. Joints ignore it.
    pub dominance: i8,
    /// The fastest the body may move, in units a second. Infinite by default.
    pub max_linear_speed: f32,
    /// The fastest the body may turn, in radians a second. Infinite by default.
    pub max_angular_speed: f32,
    /// Whether the body may fall asleep when still. A body that must react to
    /// something the engine cannot see (a script reading its velocity every
    /// frame, a sensor-driven trap) keeps this off.
    pub can_sleep: bool,
    /// The owner's tag for this body, returned in contacts and queries.
    pub user: u64,
}

/// What a body's colliders would decide about its mass, overridden.
///
/// Each override replaces only its own part: setting the centre of mass on a
/// car (low, so it does not roll over) keeps the inertia the hull gives it,
/// shifted to the new centre.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MassOverride {
    /// The centre of mass in the body's own frame.
    pub center_of_mass: Option<Vec3>,
    /// The principal moments of inertia about the centre of mass, along the
    /// body's own axes. A zero moment is left to the colliders.
    pub inertia: Option<Vec3>,
}

impl Default for BodyDesc {
    fn default() -> Self {
        Self {
            kind: BodyKind::Dynamic,
            iso: Iso::IDENTITY,
            linvel: Vec3::ZERO,
            angvel: Vec3::ZERO,
            mass: 0.0,
            mass_props: MassOverride::default(),
            gravity_scale: 1.0,
            linear_damping: 0.0,
            angular_damping: 0.0,
            lock_linear: BVec3::FALSE,
            lock_angular: BVec3::FALSE,
            ccd: false,
            dominance: 0,
            max_linear_speed: f32::INFINITY,
            max_angular_speed: f32::INFINITY,
            can_sleep: true,
            user: 0,
        }
    }
}

/// A body: a placement, a velocity and the mass of its colliders.
#[derive(Clone, Debug)]
pub struct Body {
    pub kind: BodyKind,
    pub user: u64,
    pub gravity_scale: f32,
    pub linear_damping: f32,
    pub angular_damping: f32,
    pub lock_linear: BVec3,
    pub lock_angular: BVec3,
    pub ccd: bool,
    pub dominance: i8,
    pub max_linear_speed: f32,
    pub max_angular_speed: f32,
    pub can_sleep: bool,
    pub(crate) mass_override: f32,
    pub(crate) mass_props: MassOverride,
    pub(crate) iso: Iso,
    pub(crate) local_com: Vec3,
    pub(crate) linvel: Vec3,
    pub(crate) angvel: Vec3,
    pub(crate) force: Vec3,
    pub(crate) torque: Vec3,
    pub(crate) inv_mass: f32,
    /// Inverse inertia about the centre of mass, in the body's own frame.
    pub(crate) inv_inertia: Mat3,
    pub(crate) sleeping: bool,
    pub(crate) sleep_time: f32,
    pub(crate) colliders: Vec<u32>,
    pub(crate) kinematic_target: Option<Iso>,
    /// Where it was when its colliders were last placed, so the refresh
    /// before a step skips a body nothing moved since the last one.
    pub(crate) placed: Option<Iso>,
}

impl Body {
    pub fn iso(&self) -> Iso {
        self.iso
    }

    pub fn linvel(&self) -> Vec3 {
        self.linvel
    }

    pub fn angvel(&self) -> Vec3 {
        self.angvel
    }

    pub fn is_sleeping(&self) -> bool {
        self.sleeping
    }

    pub fn mass(&self) -> f32 {
        if self.inv_mass > 0.0 {
            1.0 / self.inv_mass
        } else {
            0.0
        }
    }

    /// The centre of mass in world space.
    pub fn center_of_mass(&self) -> Vec3 {
        self.iso.transform_point(self.local_com)
    }

    /// Whether stepping can move it: an awake dynamic body, a kinematic one
    /// with a velocity or a target, or anything with a placement waiting.
    pub(crate) fn is_active(&self) -> bool {
        self.kinematic_target.is_some()
            || match self.kind {
                BodyKind::Dynamic => !self.sleeping,
                BodyKind::Kinematic => self.linvel != Vec3::ZERO || self.angvel != Vec3::ZERO,
                BodyKind::Static => false,
            }
    }

    pub(crate) fn is_dynamic(&self) -> bool {
        self.kind == BodyKind::Dynamic
    }

    /// Per-axis inverse mass with the locked axes at zero.
    pub(crate) fn inv_mass_vec(&self) -> Vec3 {
        let unlocked = Vec3::select(self.lock_linear, Vec3::ZERO, Vec3::ONE);
        unlocked * self.inv_mass
    }

    /// World inverse inertia with the locked axes cut out.
    pub(crate) fn world_inv_inertia(&self, rot: Quat) -> Mat3 {
        let r = Mat3::from_quat(rot);
        let world = r * self.inv_inertia * r.transpose();
        let m = Mat3::from_diagonal(Vec3::select(self.lock_angular, Vec3::ZERO, Vec3::ONE));
        m * world * m
    }
}

/// How two colliders' coefficients make the one their contact uses.
///
/// When the two disagree, the rule later in this list wins (the order Avian
/// and PhysX use), so ice set to `Min` stays slippery against anything set to
/// `Average`, and a trampoline set to `Max` bounces whatever lands on it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CombineRule {
    #[default]
    Average,
    GeometricMean,
    Min,
    Multiply,
    Max,
}

impl CombineRule {
    /// The coefficient for a contact between `a` (with rule `ra`) and `b`.
    pub fn combine(ra: CombineRule, a: f32, rb: CombineRule, b: f32) -> f32 {
        match ra.max(rb) {
            CombineRule::Average => (a + b) * 0.5,
            CombineRule::GeometricMean => (a * b).max(0.0).sqrt(),
            CombineRule::Min => a.min(b),
            CombineRule::Multiply => a * b,
            CombineRule::Max => a.max(b),
        }
    }
}

/// Everything needed to add a collider.
#[derive(Clone, Debug)]
pub struct ColliderDesc {
    pub shape: Shape,
    /// Placement relative to its body, or in the world when it has none.
    pub local: Iso,
    /// Mass per unit volume, which weighs its body when the body gives no
    /// mass of its own, and shares a given mass out between colliders when it
    /// does: a hammer's steel head and wooden handle.
    pub density: f32,
    pub friction: f32,
    pub restitution: f32,
    pub friction_combine: CombineRule,
    pub restitution_combine: CombineRule,
    /// Resistance to rolling, as a fraction of the normal force: a ball on a
    /// rug slows to a stop where one on ice rolls on. Zero rolls forever.
    pub rolling_resistance: f32,
    /// Detects overlaps without pushing anything.
    pub sensor: bool,
    /// The layers this collider is on.
    pub memberships: u32,
    /// The layers it collides with.
    pub filters: u32,
    /// For a one-way platform, its up in the collider's own frame: things
    /// pass through from below and land on top.
    pub one_way: Option<Vec3>,
    pub user: u64,
}

impl ColliderDesc {
    pub fn new(shape: Shape) -> Self {
        Self {
            shape,
            local: Iso::IDENTITY,
            density: 1.0,
            friction: 0.5,
            restitution: 0.0,
            friction_combine: CombineRule::Average,
            restitution_combine: CombineRule::Average,
            rolling_resistance: 0.0,
            sensor: false,
            memberships: 1,
            filters: u32::MAX,
            one_way: None,
            user: 0,
        }
    }
}

/// A shape attached to a body (or to the world).
#[derive(Clone, Debug)]
pub struct Collider {
    pub shape: Shape,
    pub local: Iso,
    pub density: f32,
    pub friction: f32,
    pub restitution: f32,
    pub friction_combine: CombineRule,
    pub restitution_combine: CombineRule,
    pub rolling_resistance: f32,
    pub sensor: bool,
    pub memberships: u32,
    pub filters: u32,
    pub one_way: Option<Vec3>,
    pub user: u64,
    pub(crate) body: Option<BodyHandle>,
    pub(crate) iso: Iso,
    pub(crate) aabb: Aabb,
    /// Its leaf in the tree; `u32::MAX` for an unbounded shape.
    pub(crate) proxy: u32,
}

impl Collider {
    pub fn body(&self) -> Option<BodyHandle> {
        self.body
    }

    /// Where the collider is in the world, as of the last step or edit.
    pub fn iso(&self) -> Iso {
        self.iso
    }

    pub fn aabb(&self) -> Aabb {
        self.aabb
    }

    /// The two-sided layer test: each must be on a layer the other collides with.
    pub fn interacts_with(&self, other: &Collider) -> bool {
        (self.memberships & other.filters) != 0 && (other.memberships & self.filters) != 0
    }
}

/// World-wide settings.
#[derive(Clone, Debug)]
pub struct WorldSettings {
    pub gravity: Vec3,
    /// Solver substeps per step. More is stiffer and slower.
    pub substeps: u32,
    /// How many world units make a metre: 1 for a world in metres, the
    /// pixel scale for a 2D world in pixels. Every built-in distance and speed
    /// (contact margins, sleep thresholds, the push-out speed) scales by it,
    /// so a pixel world behaves like a metre world drawn bigger.
    pub length_unit: f32,
    /// Lock every body to the XY plane: Z stays put and bodies turn only
    /// about Z. This is the 2D world.
    pub planar: bool,
    /// Contact stiffness, in cycles per second.
    pub contact_hertz: f32,
    pub contact_damping_ratio: f32,
    /// Joint stiffness for rigid joints, in cycles per second, and damping.
    pub joint_hertz: f32,
    pub joint_damping_ratio: f32,
    /// Fastest a contact pushes overlapping bodies apart, in metres per second.
    pub push_out_speed: f32,
    pub sleep_enabled: bool,
    /// Seconds an island must be still before it sleeps.
    pub time_to_sleep: f32,
    /// Split the narrow phase across threads when a step has at least this
    /// many close pairs. Zero never does.
    pub parallel_threshold: usize,
    /// Keep a pair's contact points while its colliders barely move relative
    /// to each other, measuring only their separations again (see
    /// `world::pairs`). Off builds every pair's points every step.
    pub recycle_contacts: bool,
}

impl Default for WorldSettings {
    fn default() -> Self {
        Self {
            gravity: Vec3::new(0.0, -9.81, 0.0),
            substeps: 4,
            length_unit: 1.0,
            planar: false,
            // Box2D's 30 Hz is tuned for 2D stacks a few boxes high. Contact
            // stiffness is set by the two bodies at a contact, not the weight
            // on it, so the bottom of a tall stack compresses in proportion
            // to the stack's height: at 30 Hz a 50-box tower sank 0.8 m, never
            // went still enough to sleep, and buckled. 45 Hz, avian's value
            // (1.5 × 30), holds it: it sinks 0.3 m and sleeps. 60 Hz sank
            // less but rang for longer before sleeping, which doubled the
            // 820-box pyramid's cost. The cap of a quarter of the substep
            // rate still applies, so a low substep count cannot go unstable.
            contact_hertz: 45.0,
            contact_damping_ratio: 10.0,
            joint_hertz: 60.0,
            joint_damping_ratio: 2.0,
            push_out_speed: 3.0,
            sleep_enabled: true,
            time_to_sleep: 0.5,
            parallel_threshold: 512,
            recycle_contacts: true,
        }
    }
}

mod pairs;

pub(crate) use pairs::{CachedManifold, Pair, PairStore, NO_COLOR};
use pairs::Task;

/// One collider as the broad phase's pair tests see it (see `World::pair_view`).
#[derive(Clone, Copy, Debug, Default)]
struct PairCol {
    live: bool,
    aabb: Aabb,
    /// The tree's enlarged box (the real one for an unbounded shape).
    fat: Aabb,
    proxy: bool,
    /// Its body's velocity, and how far turning sweeps its surface this step.
    reach: (Vec3, f32),
    /// Its body's slot, `u32::MAX` for none.
    body: u32,
    kind: BodyKind,
    awake: bool,
    sensor: bool,
    unbounded: bool,
    memberships: u32,
    filters: u32,
    /// How far its surface reaches from its middle when its body turns; zero
    /// for fixed scenery, which never turns. For contact recycling.
    extent: f32,
}

/// Something touching something else, from [`World::contacts`].
#[derive(Clone, Copy, Debug)]
pub struct ContactInfo {
    pub a: ColliderHandle,
    pub b: ColliderHandle,
    /// Unit normal from `a` toward `b`. Zero for a sensor overlap.
    pub normal: Vec3,
    /// The deepest point, in world space.
    pub point: Vec3,
    /// Total normal impulse this step.
    pub impulse: f32,
    pub sensor: bool,
}

/// A contact about to be solved, open to a [`ContactHook`].
pub struct ContactEdit<'a> {
    pub a: ColliderHandle,
    pub b: ColliderHandle,
    pub user_a: u64,
    pub user_b: u64,
    /// From `a` toward `b`.
    pub normal: Vec3,
    pub points: &'a mut Vec<ContactPoint>,
    pub friction: f32,
    pub restitution: f32,
    pub rolling_resistance: f32,
    /// Make the surface move along itself (a conveyor belt): `b` is carried
    /// at this velocity relative to `a`, along the contact plane.
    pub tangent_velocity: Vec3,
}

/// Game code's say over contacts: called for every solid contact manifold
/// before it is solved, from the physics threads (several pairs at once on a
/// busy step, so it must not depend on the order pairs come in). Return
/// `false` to ignore the contact this step (a ghost, a team that passes
/// through its own walls), or edit it in place. A world with a hook builds
/// every pair's points every step: contact recycling would skip the call.
pub trait ContactHook: Send + Sync {
    fn modify(&self, edit: &mut ContactEdit) -> bool;
}

#[derive(Clone, Default)]
struct HookSlot(Option<Arc<dyn ContactHook>>);

impl std::fmt::Debug for HookSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() { "Some(ContactHook)" } else { "None" })
    }
}

/// Where the last step's time went, in milliseconds, for profilers and
/// debug overlays.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StepTimings {
    /// Finding close pairs and building their contacts.
    pub collide: f32,
    /// Solving joints and contacts and moving the bodies.
    pub solve: f32,
    /// Continuous collision sweeps, sleep and bookkeeping.
    pub other: f32,
    /// Within `collide`: moving tree leaves and listing candidate pairs.
    pub broad: f32,
    /// Within `collide`: building contact points for the candidates.
    pub narrow: f32,
    /// Within `collide`: dropping pairs no longer close. (Matching new points
    /// to last step's is part of `narrow` now, done pair by pair in place.)
    pub merge: f32,
    /// Within `solve`: gathering bodies, contacts and joints, and colouring.
    pub solve_setup: f32,
    /// Within `solve`: the substeps themselves.
    pub solve_iterate: f32,
    /// Within `solve`: writing impulses and placements back.
    pub solve_store: f32,
    /// Pairs whose contact points were carried over rather than built again
    /// (see `WorldSettings::recycle_contacts`).
    pub recycled: u32,
    /// Waking islands something touched, and putting still ones to sleep.
    /// The first is within `solve`, the second within `other`.
    pub islands: f32,
}

/// The simulation.
#[derive(Clone, Debug, Default)]
pub struct World {
    pub settings: WorldSettings,
    pub(crate) bodies: Slots<Body>,
    /// The index of every body that is not static, in index order, so a pass
    /// over the bodies that can move visits them in the same order a pass
    /// over all of them would. Static bodies never move, sleep or wake, and a
    /// level is mostly them: the step's seven passes over every body cost
    /// about half a millisecond for 21,000 static slabs and one character.
    /// Kept by `add_body`, `remove_body` and `set_body_kind`, the only places
    /// a body's kind is set.
    pub(crate) movable: Vec<u32>,
    pub(crate) colliders: Slots<Collider>,
    pub(crate) joints: Slots<Joint>,
    /// Every tracked pair, in one array (see `world::pairs`). Its order
    /// depends only on what happened in the world, so every pass over it
    /// runs in the same order every run.
    pub(crate) pairs: PairStore,
    tree: Bvh,
    /// Colliders with no bounds (half-spaces), kept out of the tree.
    unbounded: Vec<u32>,
    /// Colliders whose tree leaf moved since pairs were last found.
    moved: Vec<u32>,
    /// `moved` by collider index, rebuilt each step for the pair queries.
    /// Scratch only; kept to reuse its memory.
    was_moved: Vec<bool>,
    /// The pair tests' view of every collider (see `pair_view`). Scratch
    /// only; kept to reuse its memory.
    view: Vec<PairCol>,
    /// The moving links (see `body_links`) as the waking pass found them,
    /// and whether they still hold when the sleep pass runs. Scratch only.
    links: Vec<(u32, u32)>,
    links_fresh: bool,
    /// The colliders `place_and_grow` places, with their new placement and
    /// box. Scratch only.
    refresh: Vec<(u32, Iso, Aabb)>,
    /// Body pairs a joint keeps from colliding, with how many joints do.
    no_collide: PairMap<u32>,
    hook: HookSlot,
    step_count: u64,
    pub(crate) timings: StepTimings,
    /// The solver's arrays, reused step to step (see `solver::Scratch`).
    pub(crate) scratch: solver::Scratch,
}

/// Contacts made up to this far apart (in metres, times the length unit),
/// plus how far the pair closes this step, so a falling body is caught on
/// the step it would have landed, never one step deep.
const SPECULATIVE: f32 = 0.02;
/// How much bigger than a collider its tree leaf is, in metres: it can move
/// this far before the tree must be touched. Box3D's 5 cm was tried on the
/// 4000-body pile: a sixth fewer pairs, but as many more leaves escaping,
/// and the step came out the same.
const FAT_MARGIN: f32 = 0.1;
/// Two points within this distance (metres) are one point carried over.
const MATCH_DISTANCE: f32 = 0.05;
/// A contact this close (metres) counts as touching for events.
pub(crate) const TOUCHING: f32 = 0.01;
/// Below these speeds (metres per second, radians per second) a body is still.
///
/// Between Box2D's 0.05 and avian's 0.15. At 0.05/0.08 a 50-box tower kept
/// ringing faster than that for long enough to buckle before it could sleep,
/// and an 820-box pyramid stayed awake twice as long as it needed to.
const SLEEP_LINEAR: f32 = 0.1;
const SLEEP_ANGULAR: f32 = 0.1;
const NO_PROXY: u32 = u32::MAX;
/// Bodies that can move, from which a step runs on a physics thread rather
/// than the caller's; see `World::step`. Handing the step over costs about
/// 15 µs: a 64-body heap stepped in 0.083 ms that way against 0.068 on the
/// caller's thread, while a 125-body one took 0.21 against 0.27 and a
/// 245-body one 0.38 against 0.50.
const STEP_ON_POOL: usize = 100;

fn body_pair(a: u32, b: u32) -> (u32, u32) {
    (a.min(b), a.max(b))
}

impl World {
    pub fn new(settings: WorldSettings) -> Self {
        Self { settings, tree: Bvh::new(), ..Default::default() }
    }

    pub fn body_count(&self) -> usize {
        self.bodies.len()
    }

    pub fn collider_count(&self) -> usize {
        self.colliders.len()
    }

    pub fn joint_count(&self) -> usize {
        self.joints.len()
    }

    /// Install (or with `None`, remove) the contact hook.
    pub fn set_contact_hook(&mut self, hook: Option<Arc<dyn ContactHook>>) {
        self.hook = HookSlot(hook);
    }

    // ----- snapshots -----

    /// The whole simulation, to [`restore`](Self::restore) later: rewinding
    /// a networked game to the server's state, or trying a step and taking it
    /// back. Stepping a restored world the same way gives the same results,
    /// bit for bit.
    pub fn snapshot(&self) -> World {
        self.clone()
    }

    pub fn restore(&mut self, snapshot: &World) {
        *self = snapshot.clone();
    }

    /// A fingerprint of every body's placement and velocity, for checking two
    /// worlds (two machines, a replay) agree.
    pub fn state_hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for (i, b) in self.bodies.iter() {
            i.hash(&mut h);
            for v in [b.iso.pos, b.linvel, b.angvel] {
                v.to_array().iter().for_each(|x| x.to_bits().hash(&mut h));
            }
            b.iso.rot.to_array().iter().for_each(|x| x.to_bits().hash(&mut h));
        }
        h.finish()
    }

    // ----- bodies -----

    pub fn add_body(&mut self, desc: BodyDesc) -> BodyHandle {
        let mut body = Body {
            kind: desc.kind,
            user: desc.user,
            gravity_scale: desc.gravity_scale,
            linear_damping: desc.linear_damping,
            angular_damping: desc.angular_damping,
            lock_linear: desc.lock_linear,
            lock_angular: desc.lock_angular,
            ccd: desc.ccd,
            dominance: desc.dominance,
            max_linear_speed: desc.max_linear_speed,
            max_angular_speed: desc.max_angular_speed,
            can_sleep: desc.can_sleep,
            mass_override: desc.mass,
            mass_props: desc.mass_props,
            iso: desc.iso,
            local_com: Vec3::ZERO,
            linvel: desc.linvel,
            angvel: desc.angvel,
            force: Vec3::ZERO,
            torque: Vec3::ZERO,
            inv_mass: 0.0,
            inv_inertia: Mat3::ZERO,
            sleeping: false,
            sleep_time: 0.0,
            colliders: Vec::new(),
            kinematic_target: None,
            placed: None,
        };
        if self.settings.planar {
            body.lock_linear.z = true;
            body.lock_angular.x = true;
            body.lock_angular.y = true;
        }
        let (index, generation) = self.bodies.insert(body);
        self.note_kind(index, desc.kind);
        let h = BodyHandle { index, generation };
        self.update_mass(h);
        h
    }

    /// Keep `movable` in step with a body's kind.
    fn note_kind(&mut self, index: u32, kind: BodyKind) {
        match (self.movable.binary_search(&index), kind) {
            (Err(at), BodyKind::Dynamic | BodyKind::Kinematic) => self.movable.insert(at, index),
            (Ok(at), BodyKind::Static) => {
                self.movable.remove(at);
            }
            _ => {}
        }
    }

    /// Every body that is not static, in index order.
    pub fn moving_bodies(&self) -> impl Iterator<Item = (BodyHandle, &Body)> {
        self.movable.iter().filter_map(|&i| {
            self.bodies.at(i).map(|b| (BodyHandle { index: i, generation: self.bodies.generation(i) }, b))
        })
    }

    pub fn remove_body(&mut self, h: BodyHandle) {
        let Some(body) = self.bodies.get(h.index, h.generation) else { return };
        let colliders = body.colliders.clone();
        // Its joints go with it, waking whatever they held.
        let joints: Vec<JointHandle> = self
            .joints
            .iter()
            .filter(|(_, j)| j.desc.a == h || j.desc.b == h)
            .map(|(i, _)| JointHandle { index: i, generation: self.joints.generation(i) })
            .collect();
        for j in joints {
            self.remove_joint(j);
        }
        for c in colliders {
            self.drop_pairs_of(c);
            self.remove_proxy(c);
            let generation = self.colliders.generation(c);
            self.colliders.remove(c, generation);
        }
        self.note_kind(h.index, BodyKind::Static);
        self.bodies.remove(h.index, h.generation);
    }

    pub fn body(&self, h: BodyHandle) -> Option<&Body> {
        self.bodies.get(h.index, h.generation)
    }

    pub fn body_mut(&mut self, h: BodyHandle) -> Option<&mut Body> {
        self.bodies.get_mut(h.index, h.generation)
    }

    /// Change how a body moves, weighing it again.
    pub fn set_body_kind(&mut self, h: BodyHandle, kind: BodyKind) {
        if let Some(b) = self.body_mut(h) {
            if b.kind != kind {
                b.kind = kind;
                b.sleeping = false;
                b.sleep_time = 0.0;
                if kind == BodyKind::Static {
                    b.linvel = Vec3::ZERO;
                    b.angvel = Vec3::ZERO;
                }
                // The step clears forces only on the bodies it visits, which
                // a static one is not; one pushed while static must not
                // carry the push into its first step as something that moves.
                b.force = Vec3::ZERO;
                b.torque = Vec3::ZERO;
                self.note_kind(h.index, kind);
                self.update_mass(h);
            }
        }
    }

    /// Set the total mass (zero or less: by volume).
    pub fn set_body_mass(&mut self, h: BodyHandle, mass: f32) {
        if let Some(b) = self.body_mut(h) {
            if b.mass_override != mass {
                b.mass_override = mass;
                self.update_mass(h);
            }
        }
    }

    /// Override the centre of mass or the inertia the colliders give.
    pub fn set_mass_override(&mut self, h: BodyHandle, overrides: MassOverride) {
        if let Some(b) = self.body_mut(h) {
            if b.mass_props != overrides {
                b.mass_props = overrides;
                self.update_mass(h);
            }
        }
    }

    pub fn set_body_locks(&mut self, h: BodyHandle, linear: BVec3, angular: BVec3) {
        let planar = self.settings.planar;
        if let Some(b) = self.body_mut(h) {
            b.lock_linear = linear;
            b.lock_angular = angular;
            if planar {
                b.lock_linear.z = true;
                b.lock_angular.x = true;
                b.lock_angular.y = true;
            }
        }
    }

    /// Teleport a body. Its colliders follow at once, so a query made before
    /// the next step already sees it there.
    pub fn set_body_iso(&mut self, h: BodyHandle, iso: Iso) {
        let Some(b) = self.body_mut(h) else { return };
        b.iso = iso;
        b.kinematic_target = None;
        b.sleeping = false;
        b.sleep_time = 0.0;
        let colliders = b.colliders.clone();
        for &c in &colliders {
            self.refresh_collider(c);
        }
        self.wake_touching(&colliders);
    }

    /// Move a kinematic body to `iso` over the next step, pushing what is in
    /// the way as it goes (a teleport would leave it overlapping instead).
    pub fn set_kinematic_target(&mut self, h: BodyHandle, iso: Iso) {
        // A target on a static body only ever placed it, at the start of the
        // next step; the step no longer visits static bodies, so it is placed
        // now instead.
        if self.body(h).is_some_and(|b| b.kind == BodyKind::Static) {
            self.set_body_iso(h, iso);
            return;
        }
        let Some(b) = self.body_mut(h) else { return };
        b.kinematic_target = Some(iso);
        b.sleeping = false;
        let colliders = b.colliders.clone();
        self.wake_touching(&colliders);
    }

    pub fn set_linvel(&mut self, h: BodyHandle, v: Vec3) {
        if let Some(b) = self.body_mut(h) {
            b.linvel = v * Vec3::select(b.lock_linear, Vec3::ZERO, Vec3::ONE);
            b.sleeping = false;
            b.sleep_time = 0.0;
        }
    }

    pub fn set_angvel(&mut self, h: BodyHandle, w: Vec3) {
        if let Some(b) = self.body_mut(h) {
            b.angvel = w * Vec3::select(b.lock_angular, Vec3::ZERO, Vec3::ONE);
            b.sleeping = false;
            b.sleep_time = 0.0;
        }
    }

    /// A force for the next step, through the centre of mass.
    pub fn add_force(&mut self, h: BodyHandle, f: Vec3) {
        if let Some(b) = self.body_mut(h) {
            b.force += f;
            b.sleeping = false;
            b.sleep_time = 0.0;
        }
    }

    pub fn add_torque(&mut self, h: BodyHandle, t: Vec3) {
        if let Some(b) = self.body_mut(h) {
            b.torque += t;
            b.sleeping = false;
            b.sleep_time = 0.0;
        }
    }

    /// The forces and torques queued so far are dropped.
    pub fn clear_forces(&mut self, h: BodyHandle) {
        if let Some(b) = self.body_mut(h) {
            b.force = Vec3::ZERO;
            b.torque = Vec3::ZERO;
        }
    }

    /// Change velocity at once by `impulse / mass`.
    pub fn apply_impulse(&mut self, h: BodyHandle, impulse: Vec3) {
        if let Some(b) = self.body_mut(h) {
            if b.is_dynamic() {
                b.linvel += b.inv_mass_vec() * impulse;
                b.sleeping = false;
                b.sleep_time = 0.0;
            }
        }
    }

    pub fn apply_angular_impulse(&mut self, h: BodyHandle, impulse: Vec3) {
        if let Some(b) = self.body_mut(h) {
            if b.is_dynamic() {
                let inv_i = b.world_inv_inertia(b.iso.rot);
                b.angvel += inv_i * impulse;
                b.sleeping = false;
                b.sleep_time = 0.0;
            }
        }
    }

    /// A force for the next step, applied at `point` in the world: off the
    /// centre of mass it turns the body too (a thruster on one wing).
    pub fn add_force_at_point(&mut self, h: BodyHandle, f: Vec3, point: Vec3) {
        if let Some(b) = self.body_mut(h) {
            let r = point - b.center_of_mass();
            b.force += f;
            b.torque += r.cross(f);
            b.sleeping = false;
            b.sleep_time = 0.0;
        }
    }

    /// Change velocity at once, as a blow at `point` in the world would: a
    /// bullet hitting a crate's corner spins it.
    pub fn apply_impulse_at_point(&mut self, h: BodyHandle, impulse: Vec3, point: Vec3) {
        let Some(b) = self.body(h) else { return };
        let r = point - b.center_of_mass();
        self.apply_impulse(h, impulse);
        self.apply_angular_impulse(h, r.cross(impulse));
    }

    /// The velocity of the body's material at `point` in the world.
    pub fn velocity_at_point(&self, h: BodyHandle, point: Vec3) -> Vec3 {
        self.body(h).map_or(Vec3::ZERO, |b| b.linvel + b.angvel.cross(point - b.iso.pos))
    }

    pub fn wake(&mut self, h: BodyHandle) {
        if let Some(b) = self.body_mut(h) {
            b.sleeping = false;
            b.sleep_time = 0.0;
        }
    }

    /// Put a body to sleep now, still. It wakes the usual ways (something
    /// hits it, it is pushed or moved), and at the next step if what it rests
    /// on or is jointed to is still awake, since an island sleeps whole.
    pub fn sleep(&mut self, h: BodyHandle) {
        let time = self.settings.time_to_sleep;
        if let Some(b) = self.body_mut(h) {
            if b.is_dynamic() && b.can_sleep {
                b.sleeping = true;
                b.sleep_time = time;
                b.linvel = Vec3::ZERO;
                b.angvel = Vec3::ZERO;
                b.force = Vec3::ZERO;
                b.torque = Vec3::ZERO;
            }
        }
    }

    /// Weigh a body from its colliders: mass, centre and inertia.
    fn update_mass(&mut self, h: BodyHandle) {
        let Some(body) = self.bodies.get(h.index, h.generation) else { return };
        if body.kind != BodyKind::Dynamic {
            if let Some(b) = self.bodies.get_mut(h.index, h.generation) {
                b.inv_mass = 0.0;
                b.inv_inertia = Mat3::ZERO;
                b.local_com = Vec3::ZERO;
            }
            return;
        }
        // Each collider's share: (mass, centre, rotation, inertia per unit
        // density about its own centre).
        let mut parts = Vec::new();
        for &c in &body.colliders {
            if let Some(col) = self.colliders.at(c) {
                if col.sensor || col.density <= 0.0 {
                    continue;
                }
                let (v, c, i) = col.shape.mass_properties();
                parts.push((v * col.density, col.local.transform_point(c), col.local.rot, i * col.density));
            }
        }
        let natural: f32 = parts.iter().map(|p| p.0).sum();
        let override_mass = body.mass_override;
        let overrides = body.mass_props;
        let (mass, mut com, mut inertia) = if natural <= 1e-9 {
            let m = if override_mass > 0.0 { override_mass } else { 1.0 };
            let u = self.settings.length_unit;
            (m, Vec3::ZERO, Mat3::from_diagonal(Vec3::splat(0.1 * m * u * u)))
        } else {
            // A given mass keeps the colliders' proportions: every part is
            // scaled by the same factor, so a dense head stays the heavy end.
            let scale = if override_mass > 0.0 { override_mass / natural } else { 1.0 };
            let com = parts.iter().map(|p| p.1 * p.0).sum::<Vec3>() / natural;
            let mut inertia = Mat3::ZERO;
            for (m, c, rot, i) in &parts {
                inertia += shift_inertia(*i * scale, *rot, m * scale, *c - com);
            }
            (natural * scale, com, inertia)
        };
        if let Some(c) = overrides.center_of_mass {
            // The same matter turning about a different point: carry the
            // inertia over with the parallel-axis theorem.
            inertia = shift_inertia(inertia, Quat::IDENTITY, mass, c - com);
            com = c;
        }
        if let Some(moments) = overrides.inertia {
            for k in 0..3 {
                if moments[k] > 0.0 {
                    // Replacing one principal moment drops the products that
                    // tie its axis to the others, which a principal axis has none of.
                    for j in 0..3 {
                        inertia.col_mut(k)[j] = 0.0;
                        inertia.col_mut(j)[k] = 0.0;
                    }
                    inertia.col_mut(k)[k] = moments[k];
                }
            }
        }
        let inv_inertia = if inertia.determinant().abs() > 1e-20 { inertia.inverse() } else { Mat3::ZERO };
        if let Some(b) = self.bodies.get_mut(h.index, h.generation) {
            b.inv_mass = 1.0 / mass.max(1e-9);
            b.inv_inertia = inv_inertia;
            b.local_com = com;
        }
    }

    // ----- colliders -----

    /// Add a collider, to `body` or (with `None`) fixed in the world.
    pub fn add_collider(&mut self, desc: ColliderDesc, body: Option<BodyHandle>) -> ColliderHandle {
        let body = body.filter(|b| self.body(*b).is_some());
        let base = body.and_then(|b| self.body(b)).map_or(Iso::IDENTITY, Body::iso);
        let iso = base.mul(&desc.local);
        let aabb = desc.shape.aabb(&iso);
        let col = Collider {
            shape: desc.shape,
            local: desc.local,
            density: desc.density,
            friction: desc.friction,
            restitution: desc.restitution,
            friction_combine: desc.friction_combine,
            restitution_combine: desc.restitution_combine,
            rolling_resistance: desc.rolling_resistance,
            sensor: desc.sensor,
            memberships: desc.memberships,
            filters: desc.filters,
            one_way: desc.one_way,
            user: desc.user,
            body,
            iso,
            aabb,
            proxy: NO_PROXY,
        };
        let (index, generation) = self.colliders.insert(col);
        self.add_proxy(index);
        if let Some(b) = body {
            if let Some(body) = self.body_mut(b) {
                body.colliders.push(index);
                body.sleeping = false;
            }
            self.update_mass(b);
        }
        ColliderHandle { index, generation }
    }

    fn add_proxy(&mut self, index: u32) {
        let Some(col) = self.colliders.at(index) else { return };
        if col.shape.is_unbounded() {
            self.unbounded.push(index);
            return;
        }
        let fat = col.aabb.grown(FAT_MARGIN * self.settings.length_unit);
        let proxy = self.tree.insert(index, fat);
        if let Some(col) = self.colliders.at_mut(index) {
            col.proxy = proxy;
        }
        self.moved.push(index);
    }

    fn remove_proxy(&mut self, index: u32) {
        let Some(col) = self.colliders.at_mut(index) else { return };
        let proxy = std::mem::replace(&mut col.proxy, NO_PROXY);
        if proxy != NO_PROXY {
            self.tree.remove(proxy);
        }
        self.unbounded.retain(|&u| u != index);
    }

    pub fn remove_collider(&mut self, h: ColliderHandle) {
        if self.collider(h).is_none() {
            return;
        }
        self.drop_pairs_of(h.index);
        self.remove_proxy(h.index);
        let Some(col) = self.colliders.remove(h.index, h.generation) else { return };
        if let Some(b) = col.body {
            if let Some(body) = self.body_mut(b) {
                body.colliders.retain(|&c| c != h.index);
                body.sleeping = false;
                body.sleep_time = 0.0;
            }
            self.update_mass(b);
        }
    }

    pub fn collider(&self, h: ColliderHandle) -> Option<&Collider> {
        self.colliders.get(h.index, h.generation)
    }

    /// Edit a collider's settings. Its body is weighed again and its pairs
    /// rebuilt, since a new shape or layer can change both.
    pub fn edit_collider(&mut self, h: ColliderHandle, edit: impl FnOnce(&mut Collider)) {
        let Some(col) = self.colliders.get_mut(h.index, h.generation) else { return };
        edit(col);
        let body = col.body;
        self.drop_pairs_of(h.index);
        self.remove_proxy(h.index);
        self.refresh_collider(h.index);
        self.add_proxy(h.index);
        if let Some(b) = body {
            self.wake(b);
            self.update_mass(b);
        }
    }

    /// Forget every pair a collider is in, waking whatever was touching it:
    /// a body asleep on a floor that is taken away must fall, not hang.
    fn drop_pairs_of(&mut self, collider: u32) {
        let mut others = Vec::new();
        self.pairs.retain(|p| {
            let k = p.key;
            if k.0 == collider || k.1 == collider {
                others.push(if k.0 == collider { k.1 } else { k.0 });
                false
            } else {
                true
            }
        });
        for o in others {
            if let Some(b) = self.colliders.at(o).and_then(|c| c.body) {
                self.wake(b);
            }
        }
    }

    /// Wake every body in a pair with one of `colliders`. A pair between two
    /// still things is not measured again, so a static body moved out from
    /// under a sleeping one would otherwise leave it floating.
    fn wake_touching(&mut self, colliders: &[u32]) {
        let others: Vec<u32> = self
            .pairs
            .iter()
            .map(|p| p.key)
            .filter_map(|k| {
                if colliders.contains(&k.0) {
                    Some(k.1)
                } else if colliders.contains(&k.1) {
                    Some(k.0)
                } else {
                    None
                }
            })
            .collect();
        for o in others {
            if let Some(b) = self.colliders.at(o).and_then(|c| c.body) {
                self.wake(b);
            }
        }
    }

    pub(crate) fn collider_handle(&self, index: u32) -> ColliderHandle {
        ColliderHandle { index, generation: self.colliders.generation(index) }
    }

    pub fn colliders(&self) -> impl Iterator<Item = (ColliderHandle, &Collider)> {
        self.colliders.iter().map(|(i, c)| (ColliderHandle { index: i, generation: self.colliders.generation(i) }, c))
    }

    pub fn bodies(&self) -> impl Iterator<Item = (BodyHandle, &Body)> {
        self.bodies.iter().map(|(i, b)| (BodyHandle { index: i, generation: self.bodies.generation(i) }, b))
    }

    /// Recompute a collider's world placement and box, and move its tree
    /// leaf if it left its fat box.
    fn refresh_collider(&mut self, index: u32) {
        let Some(col) = self.colliders.at(index) else { return };
        let base = col.body.and_then(|b| self.bodies.get(b.index, b.generation)).map_or(Iso::IDENTITY, |b| b.iso);
        let iso = base.mul(&col.local);
        let margin = FAT_MARGIN * self.settings.length_unit;
        let Some(col) = self.colliders.at_mut(index) else { return };
        col.iso = iso;
        col.aabb = col.shape.aabb(&iso);
        if col.proxy != NO_PROXY && self.tree.update(col.proxy, col.aabb, margin) {
            self.moved.push(index);
        }
    }

    /// A body's colliders, for `place_and_grow`, if it can have moved since
    /// they were last placed: awake and not static (fixed scenery is placed
    /// only when it is edited), and not still where it was.
    ///
    /// The colliders of moving bodies are placed after the solve, and again
    /// before the next step's pairs are found in case something moved a body
    /// in between; that second time skips a body still where its colliders
    /// were placed, which in a step nothing outside touched is all of them.
    /// Both lists are built in the step's passes over the bodies, never a
    /// pass of their own. Each collider's placement and box are worked out on
    /// every thread; only a leaf that left its fat box is then grown, on one,
    /// in place (rebuilt with the rest in the next broad phase). Done twice
    /// over and on one thread, with every escaped leaf taken out of the tree
    /// and put back, it was most of a 4000-body step's "other" time.
    fn list_for_refresh(b: &mut Body, list: &mut Vec<(u32, Iso, Aabb)>) {
        if b.kind == BodyKind::Static || b.sleeping || b.placed == Some(b.iso) {
            return;
        }
        b.placed = Some(b.iso);
        list.extend(b.colliders.iter().map(|&i| (i, Iso::IDENTITY, Aabb::EMPTY)));
    }

    /// Place the listed colliders where their bodies are now, and grow the
    /// tree leaves that left their fat boxes.
    fn place_and_grow(&mut self, mut list: Vec<(u32, Iso, Aabb)>) {
        let place = |item: &mut (u32, Iso, Aabb)| {
            let Some(col) = self.colliders.at(item.0) else { return };
            let base = col.body.and_then(|b| self.bodies.get(b.index, b.generation)).map_or(Iso::IDENTITY, |b| b.iso);
            item.1 = base.mul(&col.local);
            item.2 = col.shape.aabb(&item.1);
        };
        let threshold = self.settings.parallel_threshold;
        match (threshold > 0 && list.len() >= 1024).then(super::pool::get).flatten() {
            Some(pool) => pool.for_each_mut(&mut list, || (), |_, item| place(item)),
            None => list.iter_mut().for_each(place),
        }
        let margin = FAT_MARGIN * self.settings.length_unit;
        for &(i, iso, aabb) in &list {
            let Some(col) = self.colliders.at_mut(i) else { continue };
            col.iso = iso;
            col.aabb = aabb;
            if col.proxy != NO_PROXY && self.tree.enlarge(col.proxy, aabb, margin) {
                self.moved.push(i);
            }
        }
        self.refresh = list;
    }

    /// Every collider (by index) a tree box `aabb` may touch, plus the
    /// unbounded ones. For queries.
    pub(crate) fn candidates(&self, aabb: &Aabb, out: &mut Vec<u32>) {
        self.tree.query(aabb, |_, item| {
            out.push(item);
            true
        });
        out.extend_from_slice(&self.unbounded);
    }

    pub(crate) fn tree(&self) -> &Bvh {
        &self.tree
    }

    pub(crate) fn unbounded(&self) -> &[u32] {
        &self.unbounded
    }

    // ----- joints -----

    /// Join two bodies. The joint's rest pose is their relative turn now.
    pub fn add_joint(&mut self, desc: JointDesc) -> Option<JointHandle> {
        let (a, b) = (self.body(desc.a)?, self.body(desc.b)?);
        let rest = (a.iso.rot.inverse() * b.iso.rot).normalize();
        let (ia, ib) = (desc.a.index, desc.b.index);
        let no_collide = !desc.collide_connected;
        let (index, generation) = self.joints.insert(Joint { desc, rest, impulses: JointImpulses::default() });
        if no_collide {
            *self.no_collide.entry(body_pair(ia, ib)).or_default() += 1;
            // Contacts they already have go.
            let colliders: Vec<u32> = [ia, ib]
                .iter()
                .filter_map(|&i| self.bodies.at(i))
                .flat_map(|b| b.colliders.iter().copied())
                .collect();
            let all = &self.colliders;
            self.pairs.retain(|p| {
                let k = p.key;
                let owners = |c: u32| all.at(c).and_then(|c| c.body).map(|b| b.index);
                !(colliders.contains(&k.0)
                    && colliders.contains(&k.1)
                    && owners(k.0) != owners(k.1))
            });
        }
        self.wake_index(ia);
        self.wake_index(ib);
        Some(JointHandle { index, generation })
    }

    pub fn remove_joint(&mut self, h: JointHandle) {
        let Some(joint) = self.joints.remove(h.index, h.generation) else { return };
        let (ia, ib) = (joint.desc.a.index, joint.desc.b.index);
        if !joint.desc.collide_connected {
            let key = body_pair(ia, ib);
            if let Some(n) = self.no_collide.get_mut(&key) {
                *n -= 1;
                if *n == 0 {
                    self.no_collide.remove(&key);
                }
            }
        }
        self.wake_index(ia);
        self.wake_index(ib);
    }

    pub fn joint(&self, h: JointHandle) -> Option<&Joint> {
        self.joints.get(h.index, h.generation)
    }

    /// Change a joint's motor, limits or kind in place, keeping its rest pose.
    pub fn edit_joint(&mut self, h: JointHandle, edit: impl FnOnce(&mut JointDesc)) {
        let Some(j) = self.joints.get_mut(h.index, h.generation) else { return };
        edit(&mut j.desc);
        let (a, b) = (j.desc.a.index, j.desc.b.index);
        self.wake_index(a);
        self.wake_index(b);
    }

    fn wake_index(&mut self, i: u32) {
        if let Some(b) = self.bodies.at_mut(i) {
            b.sleeping = false;
            b.sleep_time = 0.0;
        }
    }

    // ----- contacts -----

    /// Every pair touching now: solid contacts and sensor overlaps.
    pub fn contacts(&self) -> impl Iterator<Item = ContactInfo> + '_ {
        self.pairs.iter().filter(|p| p.touching && !p.passing).map(|p| {
            let (a, b) = p.key;
            let mut info = ContactInfo {
                a: self.collider_handle(a),
                b: self.collider_handle(b),
                normal: Vec3::ZERO,
                point: Vec3::ZERO,
                impulse: 0.0,
                sensor: p.sensor,
            };
            let mut deepest = f32::MAX;
            for m in &p.manifolds {
                for pt in &m.points {
                    info.impulse += pt.normal_impulse;
                    if pt.separation < deepest {
                        deepest = pt.separation;
                        info.point = pt.point;
                        info.normal = m.normal;
                    }
                }
            }
            info
        })
    }

    /// Pairs of colliders close enough to be tracked, touching or not, with
    /// the smallest separation each has. For diagnostics and debug views.
    pub fn pair_separations(&self) -> Vec<(ColliderHandle, ColliderHandle, Option<f32>)> {
        self.pairs
            .iter()
            .map(|p| {
                let sep = p.manifolds.iter().flat_map(|m| m.points.iter().map(|q| q.separation)).reduce(f32::min);
                (self.collider_handle(p.key.0), self.collider_handle(p.key.1), sep)
            })
            .collect()
    }

    // ----- stepping -----

    /// Advance the world by `dt` seconds.
    pub fn step(&mut self, dt: f32) {
        if dt <= 0.0 || !dt.is_finite() {
            return;
        }
        // A big world steps on one of the physics threads, not the caller's.
        // Those threads are kept to one L3 cache (see `affinity`); the
        // caller's thread can be anywhere, and the step's serial passes
        // (colouring, the solver's setup, the write-back) read and write
        // everything the parallel ones just touched. Run from a thread on the
        // other die of a 5950X, a 1000-body heap stepped in 2.0 ms; from one
        // on the same die, 1.6. A small world is not worth the hand-off; see
        // `STEP_ON_POOL`.
        if self.settings.parallel_threshold > 0 && self.movable.len() >= STEP_ON_POOL {
            if let Some(pool) = super::pool::get().filter(|p| p.pinned()) {
                pool.run(|| self.step_here(dt));
                return;
            }
        }
        self.step_here(dt);
    }

    fn step_here(&mut self, dt: f32) {
        self.step_count += 1;
        let t0 = std::time::Instant::now();
        // One pass over the bodies to start: is anything active, kinematic
        // targets turned into velocities, and which colliders something moved
        // since they were last placed (see `list_for_refresh`).
        let mut list = std::mem::take(&mut self.refresh);
        list.clear();
        let mut active = false;
        for &i in &self.movable {
            let Some(b) = self.bodies.at_mut(i) else { continue };
            active |= b.is_active();
            Self::drive_kinematic(b, dt);
            Self::list_for_refresh(b, &mut list);
        }
        // A world at rest: nothing awake, nothing added or moved since the
        // last step. Every pair would only be told to keep its contacts and
        // every body would stay where it is, yet walking them all still cost
        // 1.4 ms a step for a sleeping 4000-body heap. Anything that could
        // change that (a push, a teleport, a new collider, a removed floor)
        // wakes a body or records a moved collider, and the next step runs.
        let at_rest = self.moved.is_empty() && !active;
        // Placed either way: the pass above marked them placed.
        self.place_and_grow(list);
        if at_rest {
            self.timings = StepTimings::default();
            return;
        }
        self.update_pairs(dt);
        let t1 = std::time::Instant::now();
        self.wake_touched_islands();
        let woke = t1.elapsed();
        // Where each swept body started, for continuous collision.
        let swept: Vec<(u32, Iso)> = self
            .bodies
            .iter()
            .filter(|(_, b)| b.ccd && b.is_dynamic() && !b.sleeping)
            .map(|(i, b)| (i, b.iso))
            .collect();
        solver::solve(self, dt);
        let t2 = std::time::Instant::now();
        // One pass over the bodies for everything after the solve: forces
        // spent, kinematic targets reached, sleep timers, and which
        // colliders need placing. Each was a pass of its own, and a pass over
        // a few thousand bodies costs about 0.1 ms for the walk alone.
        let mut list = std::mem::take(&mut self.refresh);
        list.clear();
        let (sleep, unit) = (self.settings.sleep_enabled, self.settings.length_unit);
        for &i in &self.movable {
            let Some(b) = self.bodies.at_mut(i) else { continue };
            b.force = Vec3::ZERO;
            b.torque = Vec3::ZERO;
            if let Some(target) = b.kinematic_target.take() {
                b.iso = target;
                b.linvel = Vec3::ZERO;
                b.angvel = Vec3::ZERO;
            }
            Self::tick_sleep(b, dt, unit, sleep);
            Self::list_for_refresh(b, &mut list);
        }
        // A swept body is placed by its sweep; placing the list after reads
        // where every body ended.
        for (i, start) in swept {
            self.sweep_body(i, start);
        }
        self.place_and_grow(list);
        let t3 = std::time::Instant::now();
        self.update_sleep();
        let ms = |d: std::time::Duration| d.as_secs_f32() * 1000.0;
        self.timings.collide = ms(t1 - t0);
        self.timings.solve = ms(t2 - t1);
        self.timings.other = ms(t2.elapsed());
        self.timings.islands = ms(woke + t3.elapsed());
    }

    /// Where the last step's time went.
    pub fn timings(&self) -> StepTimings {
        self.timings
    }

    /// A kinematic target becomes the velocity that reaches it this step.
    fn drive_kinematic(b: &mut Body, dt: f32) {
        let Some(target) = b.kinematic_target else { return };
        if b.kind != BodyKind::Kinematic {
            b.iso = target;
            b.kinematic_target = None;
            return;
        }
        b.linvel = (target.pos - b.iso.pos) / dt;
        let mut dq = target.rot * b.iso.rot.inverse();
        if dq.w < 0.0 {
            dq = -dq;
        }
        let (axis, angle) = dq.to_axis_angle();
        b.angvel = if angle.abs() > 1e-7 { axis * angle / dt } else { Vec3::ZERO };
    }

    /// Continuous collision for one body: if anything lies between where it
    /// started this step and where it ended, put it back at the first touch.
    /// The sweep is a straight line without the turn, which is what a fast,
    /// small body needs; its velocity is kept, so the next step's contact
    /// stops or bounces it properly.
    fn sweep_body(&mut self, index: u32, start: Iso) {
        let Some(body) = self.bodies.at(index) else { return };
        let end = body.iso;
        let delta = end.pos - start.pos;
        let dist = delta.length();
        let unit = self.settings.length_unit;
        // Moving less than a contact margin, the speculative contacts have
        // already caught anything in the way.
        if dist < SPECULATIVE * unit * 4.0 {
            return;
        }
        let dir = delta / dist;
        let own = body.colliders.clone();
        let handle = BodyHandle { index, generation: self.bodies.generation(index) };
        let mut first = dist;
        for c in own {
            let Some(col) = self.colliders.at(c) else { continue };
            if col.sensor {
                continue;
            }
            let shape = col.shape.clone();
            let from = start.mul(&col.local);
            let me = col.clone();
            let hit = self.cast_shape(&shape, from, dir, first, true, |_, other| {
                other.body != Some(handle) && !other.sensor && other.interacts_with(&me) && self.pair_allowed(&me, other)
            });
            if let Some(h) = hit {
                first = first.min(h.distance);
            }
        }
        if first < dist {
            let back = (first - TOUCHING * unit).max(0.0);
            if let Some(b) = self.bodies.at_mut(index) {
                b.iso.pos = start.pos + dir * back;
            }
            let colliders = self.bodies.at(index).map(|b| b.colliders.clone()).unwrap_or_default();
            for c in colliders {
                self.refresh_collider(c);
            }
        }
    }

    /// Whether a joint keeps these two colliders' bodies from colliding.
    fn pair_allowed(&self, a: &Collider, b: &Collider) -> bool {
        match (a.body, b.body) {
            (Some(x), Some(y)) => !self.no_collide.contains_key(&body_pair(x.index, y.index)),
            _ => true,
        }
    }

    /// How far a collider's body carries it this step, for growing its box.
    fn reach(&self, col: &Collider, dt: f32) -> f32 {
        col.body
            .and_then(|b| self.body(b))
            .filter(|b| !b.sleeping)
            .map_or(0.0, |b| (b.linvel.length() + self.sweep_by_turning(col, b)) * dt)
    }

    /// How fast a collider's surface can sweep outward by turning. A sphere
    /// turning sweeps nothing: counting a rolling ball's spin as reach once
    /// gave a pile of them six times the contacts it needed.
    fn sweep_by_turning(&self, col: &Collider, b: &Body) -> f32 {
        if matches!(col.shape, Shape::Sphere { .. }) {
            0.0
        } else {
            b.angvel.length() * col.aabb.half_extents().length()
        }
    }

    /// What the pair tests need of every collider, gathered once a step into
    /// one array by collider index. Walking 35 000 pairs read each side's
    /// collider, tree node and body (twice) from wherever they lay in memory,
    /// about 57 ns a pair of cache misses; reading two of these instead is a
    /// fraction of that. Index `i` of a free slot is `live: false`.
    ///
    /// `view` is last step's, refilled: a fresh one every step cost a few
    /// hundred kilobytes of newly faulted pages.
    fn pair_view(&self, dt: f32, mut view: Vec<PairCol>) -> Vec<PairCol> {
        view.clear();
        view.resize(self.colliders.capacity(), PairCol::default());
        for (i, col) in self.colliders.iter() {
            let body = col.body.and_then(|b| self.body(b).map(|body| (b.index, body)));
            let awake = body.is_some_and(|(_, b)| b.kind != BodyKind::Static && !b.sleeping);
            let (vel, turn) = match body {
                Some((_, b)) if !b.sleeping => (b.linvel, self.sweep_by_turning(col, b)),
                _ => (Vec3::ZERO, 0.0),
            };
            view[i as usize] = PairCol {
                live: true,
                aabb: col.aabb,
                fat: if col.proxy == NO_PROXY { col.aabb } else { self.tree.fat_aabb(col.proxy) },
                proxy: col.proxy != NO_PROXY,
                reach: (vel, turn * dt),
                body: body.map_or(u32::MAX, |(i, _)| i),
                kind: body.map_or(BodyKind::Static, |(_, b)| b.kind),
                awake,
                sensor: col.sensor,
                unbounded: col.shape.is_unbounded(),
                memberships: col.memberships,
                filters: col.filters,
                extent: match body {
                    Some((_, b)) if b.kind != BodyKind::Static && !col.shape.is_unbounded() => {
                        col.aabb.half_extents().length()
                    }
                    _ => 0.0,
                },
            };
        }
        view
    }

    /// Broad phase and narrow phase: find what is near, build its manifolds.
    fn update_pairs(&mut self, dt: f32) {
        let started = std::time::Instant::now();
        let unit = self.settings.length_unit;
        let spec = SPECULATIVE * unit;
        let fat = FAT_MARGIN * unit;

        // A moving body's leaf must hold where it is going this step too.
        // Walked from the awake bodies, so a sleeping heap's colliders are
        // not even looked at.
        let mut grown = Vec::new();
        for (_, body) in self.moving_bodies() {
            if body.kind == BodyKind::Static || body.sleeping {
                continue;
            }
            for &i in &body.colliders {
                let Some(col) = self.colliders.at(i) else { continue };
                if col.proxy == NO_PROXY {
                    continue;
                }
                let reach = self.reach(col, dt);
                if reach > 0.0 {
                    grown.push((i, col.proxy, col.aabb.grown(spec + reach)));
                }
            }
        }
        for (i, proxy, tight) in grown {
            if self.tree.enlarge(proxy, tight, fat) {
                self.moved.push(i);
            }
        }

        // What becomes of a pair this step. A pair left unstamped (one that
        // should no longer collide, or whose fat boxes parted) is dropped by
        // the `retain` at the end.
        enum Verdict {
            /// Both sides asleep or still: keep last step's contacts as they are.
            Keep,
            /// Fat boxes overlap, real boxes do not: kept, with no contacts.
            Clear,
            /// Close enough to build contacts.
            Work { margin: f32, sensor: bool },
        }
        let mut moved = std::mem::take(&mut self.moved);
        let view = std::mem::take(&mut self.view);
        let view = self.pair_view(dt, view);
        let no_collide = &self.no_collide;
        // `should_collide`, `collider_awake` and `closing`, on the view.
        let judge = |a: &PairCol, b: &PairCol| -> Option<Verdict> {
            if !a.live || !b.live {
                return None;
            }
            if a.body != u32::MAX && a.body == b.body {
                return None;
            }
            if (a.memberships & b.filters) == 0 || (b.memberships & a.filters) == 0 {
                return None;
            }
            if !no_collide.is_empty()
                && a.body != u32::MAX
                && b.body != u32::MAX
                && no_collide.contains_key(&body_pair(a.body, b.body))
            {
                return None;
            }
            let still = |k: BodyKind| k != BodyKind::Dynamic;
            if a.kind == BodyKind::Static && b.kind == BodyKind::Static {
                return None;
            }
            // A kinematic body pushes; it needs no contacts with other
            // unpushable things, but a sensor still sees it.
            if still(a.kind) && still(b.kind) && !(a.sensor || b.sensor) {
                return None;
            }
            if !a.awake && !b.awake {
                return Some(Verdict::Keep);
            }
            let sensor = a.sensor || b.sensor;
            // How far the two can close on each other this step: their
            // relative speed, not each one's own. Two bodies sliding along
            // together close on nothing, however fast they go.
            let closing = (a.reach.0 - b.reach.0).length() * dt + a.reach.1 + b.reach.1;
            let margin = if sensor { 0.0 } else { spec + closing };
            // A pair is kept while the tree's fat boxes overlap, which in a
            // dense heap is several times the pairs actually within reach.
            // Their real boxes say so for nearly nothing; only those go on
            // to build contacts.
            if !(a.unbounded || b.unbounded) && !a.aabb.grown(margin).overlaps(&b.aabb) {
                return Some(Verdict::Clear);
            }
            Some(Verdict::Work { margin, sensor })
        };

        // Pairs found before stay while the tree's fat boxes overlap. Each is
        // judged where it lies in the store and told what the narrow phase is
        // to do with it, on every thread at once since a verdict reads only
        // the view and writes only its own pair. One left unstamped (no
        // longer close, or no longer meant to collide) is dropped at the end.
        // A pair's stamp is only ever compared with this step's, and a pair
        // not stamped in a step is dropped at its end, so the low 32 bits
        // are enough (see `Pair::stamp`).
        let stamp = self.step_count as u32;
        let judge_existing = |p: &mut Pair| {
            let (a, b) = (&view[p.key.0 as usize], &view[p.key.1 as usize]);
            let close = !a.proxy || !b.proxy || a.fat.overlaps(&b.fat);
            if !close {
                return;
            }
            p.bodies = (a.body, b.body);
            p.dormant = false;
            match judge(a, b) {
                None => {}
                Some(Verdict::Keep) => {
                    p.stamp = stamp;
                    p.dormant = true;
                }
                Some(Verdict::Clear) => {
                    p.stamp = stamp;
                    p.clear();
                }
                Some(Verdict::Work { margin, sensor }) => {
                    p.stamp = stamp;
                    p.task = Task::Collide { margin, sensor };
                }
            }
        };
        // Judged in the narrow phase's own pass over the store (below), so
        // each pair is visited once a step, not twice; Box3D keeps or drops a
        // contact the same way, at the top of its collide task.
        let threshold = self.settings.parallel_threshold;
        let pool = (threshold > 0 && self.pairs.len() >= threshold).then(super::pool::get).flatten();

        // New pairs, around each leaf that moved: only those not already in
        // the store, and only those are sorted, so they are added in key
        // order (deterministic) at the price of a handful a step.
        //
        // The queries only read the tree and the store, so they run on every
        // thread, each into a list of its own. They were the largest part of
        // a collapsing heap's broad phase, up to 3 ms on one thread for
        // 800 to 1600 moved leaves. Where two leaves that both moved meet,
        // only the lower one's query reports the pair (Box2D's rule), so it is
        // looked up in the store once rather than twice.
        moved.sort_unstable();
        moved.dedup();
        let mut was_moved = std::mem::take(&mut self.was_moved);
        was_moved.clear();
        was_moved.resize(self.colliders.capacity(), false);
        for &i in &moved {
            was_moved[i as usize] = true;
        }
        let query = |k: usize, out: &mut Vec<(u32, u32)>| {
            let i = moved[k];
            let Some(col) = self.colliders.at(i) else { return };
            if col.proxy == NO_PROXY {
                return;
            }
            let fat_box = self.tree.fat_aabb(col.proxy);
            self.tree.query(&fat_box, |_, j| {
                if j == i || (j < i && was_moved.get(j as usize).copied().unwrap_or(false)) {
                    return true;
                }
                let key = (i.min(j), i.max(j));
                if !self.pairs.contains(&key) {
                    out.push(key);
                }
                true
            });
        };
        let mut fresh: Vec<(u32, u32)> = match pool.filter(|_| moved.len() >= 64) {
            Some(pool) => pool.collect(moved.len(), query),
            None => {
                let mut out = Vec::new();
                (0..moved.len()).for_each(|k| query(k, &mut out));
                out
            }
        };
        self.was_moved = was_moved;
        // An endless floor is near every moving thing.
        for &u in &self.unbounded {
            for (i, c) in view.iter().enumerate() {
                let i = i as u32;
                let key = (u.min(i), u.max(i));
                if i != u && c.live && c.awake && !self.pairs.contains(&key) {
                    fresh.push(key);
                }
            }
        }
        fresh.sort_unstable();
        fresh.dedup();
        for key in fresh {
            let task = match judge(&view[key.0 as usize], &view[key.1 as usize]) {
                // Not in the store yet, so there are no contacts to keep.
                None | Some(Verdict::Keep) => continue,
                Some(Verdict::Clear) => Task::None,
                Some(Verdict::Work { margin, sensor }) => Task::Collide { margin, sensor },
            };
            let mut pair = Pair::new(key);
            pair.stamp = stamp;
            pair.task = task;
            pair.bodies = (view[key.0 as usize].body, view[key.1 as usize].body);
            self.pairs.insert(pair);
        }

        let broad_done = std::time::Instant::now();
        // The narrow phase: every pair given work brings its own contact
        // points up to date in place, on threads when there are many. Each
        // pair's result depends only on that pair, so the outcome is the same
        // however the work is shared out.
        let recycled = AtomicU32::new(0);
        let narrow = pairs::Narrow {
            colliders: &self.colliders,
            view: &view,
            hook: self.hook.0.as_ref(),
            unit,
            recycle: self.settings.recycle_contacts,
            recycled: &recycled,
        };
        // Meanwhile the leaves grown this step get a good shape again for the
        // next step's queries (and this frame's rays): the narrow phase never
        // reads the tree, so the rebuild runs on one thread beside it, as
        // Box3D's does. On its own it cost a collapsing 4000-body heap up to
        // 0.7 ms a step. Its time is counted in the narrow phase's.
        //
        // A pair already in the store before this step is judged first (a
        // pair found this step already carries this step's stamp and task).
        let pool = (threshold > 0 && self.pairs.len() >= threshold).then(super::pool::get).flatten();
        let tree = &mut self.tree;
        let work = |p: &mut Pair, s: &mut pairs::Scratch| {
            if p.stamp != stamp {
                judge_existing(p);
            }
            pairs::update(p, &narrow, s);
        };
        match pool {
            Some(pool) => {
                pool.join(
                    || tree.rebuild(),
                    || pool.for_each_mut(self.pairs.list_mut(), pairs::Scratch::default, |s, p| work(p, s)),
                );
            }
            None => {
                tree.rebuild();
                let mut scratch = pairs::Scratch::default();
                for p in self.pairs.list_mut() {
                    work(p, &mut scratch);
                }
            }
        }

        let narrow_done = std::time::Instant::now();
        let ms = |d: std::time::Duration| d.as_secs_f32() * 1000.0;
        self.timings.broad = ms(broad_done - started);
        self.timings.narrow = ms(narrow_done - broad_done);
        self.timings.recycled = recycled.into_inner();
        self.pairs.retain(|p| p.stamp == stamp);
        self.view = view;
        self.timings.merge = ms(narrow_done.elapsed());
    }

    /// Bodies joined by solid contacts or joints, by body slot, for islands.
    /// `all` includes the dormant pairs (both sides asleep or fixed); without
    /// it only the links with a side that can move are listed, which is all a
    /// step needs unless a sleeping island has to be walked.
    fn body_links(&self, all: bool) -> Vec<(u32, u32)> {
        let mut links = Vec::new();
        self.body_links_into(all, &mut links);
        links
    }

    /// [`World::body_links`] into `links`, cleared first, to reuse its memory.
    fn body_links_into(&self, all: bool, links: &mut Vec<(u32, u32)>) {
        links.clear();
        for p in self.pairs.iter() {
            if (p.dormant && !all) || p.sensor || p.passing || p.manifolds.is_empty() {
                continue;
            }
            match p.bodies {
                (u32::MAX, u32::MAX) => {}
                (a, u32::MAX) | (u32::MAX, a) => links.push((a, a)),
                (a, b) => links.push((a, b)),
            }
        }
        for (_, j) in self.joints.iter() {
            links.push((j.desc.a.index, j.desc.b.index));
        }
    }

    /// An awake body touching (or jointed to) a sleeping one wakes that one's
    /// whole island before the solver runs, so the sleeper is pushed, not
    /// treated as a wall.
    ///
    /// Whether anything does is found from the moving links alone. Only when
    /// something has (rare, next to the steps where nothing does) is the
    /// whole sleeping island walked, which needs every link; it used to be
    /// built into a map every step, a large share of a mostly sleeping
    /// world's step.
    fn wake_touched_islands(&mut self) {
        // Nothing asleep and no kinematic body moving: nothing to wake, and
        // the pass over every pair below is skipped. A collapsing heap is
        // all awake, every step.
        let could_wake = self.moving_bodies().any(|(_, b)| {
            (b.sleeping && b.is_dynamic())
                || (b.kind == BodyKind::Kinematic && (b.linvel != Vec3::ZERO || b.angvel != Vec3::ZERO))
        });
        self.links_fresh = false;
        if !could_wake {
            return;
        }
        let mut links = std::mem::take(&mut self.links);
        self.body_links_into(false, &mut links);
        let mut seeds = Vec::new();
        for &(a, b) in &links {
            if a == b {
                continue;
            }
            let (Some(ba), Some(bb)) = (self.bodies.at(a), self.bodies.at(b)) else { continue };
            if !ba.is_dynamic() || !bb.is_dynamic() {
                // A moving kinematic body wakes what it touches.
                let (dynamic, other) = if ba.is_dynamic() { (a, bb) } else { (b, ba) };
                if other.kind == BodyKind::Kinematic && (other.linvel != Vec3::ZERO || other.angvel != Vec3::ZERO) {
                    seeds.push(dynamic);
                }
                continue;
            }
            if ba.sleeping != bb.sleeping {
                seeds.push(if ba.sleeping { a } else { b });
            }
        }
        // Nothing woken: the moving links are the same when the sleep pass
        // after the solve asks, so it reuses them rather than walking every
        // pair again (the solve changes no pair's contacts or dormancy).
        self.links = links;
        if seeds.is_empty() {
            self.links_fresh = true;
            return;
        }
        let mut adjacency: HashMap<u32, Vec<u32>> = HashMap::new();
        for (a, b) in self.body_links(true) {
            if a == b {
                continue;
            }
            let both_dynamic = self.bodies.at(a).is_some_and(|b| b.is_dynamic())
                && self.bodies.at(b).is_some_and(|b| b.is_dynamic());
            if both_dynamic {
                adjacency.entry(a).or_default().push(b);
                adjacency.entry(b).or_default().push(a);
            }
        }
        let mut woken = vec![false; self.bodies.capacity()];
        let mut stack = seeds;
        while let Some(i) = stack.pop() {
            let Some(body) = self.bodies.at_mut(i) else { continue };
            if !body.sleeping && body.sleep_time == 0.0 {
                continue;
            }
            body.sleeping = false;
            body.sleep_time = 0.0;
            woken[i as usize] = true;
            if let Some(n) = adjacency.get(&i) {
                stack.extend(n.iter().copied());
            }
        }
        // The woken bodies' pairs take part in this step.
        let is_woken = |i: u32| woken.get(i as usize).copied().unwrap_or(false);
        for p in self.pairs.list_mut() {
            if p.dormant && (is_woken(p.bodies.0) || is_woken(p.bodies.1)) {
                p.dormant = false;
            }
        }
    }

    /// Bodies at rest long enough sleep, island by island: a body never
    /// sleeps while something it rests on, carries or is jointed to is still
    /// moving.
    ///
    /// The bodies' timers are counted in the step's pass after the solve
    /// (`tick_sleep`).
    fn update_sleep(&mut self) {
        if !self.settings.sleep_enabled {
            return;
        }
        // An island sleeps only when every body in it has been still for
        // `time_to_sleep`, so with no awake body that long still, nothing
        // can fall asleep this step and the islands need not be found. That
        // is every step of a heap still settling; Box3D likewise only ever
        // looks at the sleepiest island.
        let time_to_sleep = self.settings.time_to_sleep;
        let sleepy = self.moving_bodies().any(|(_, b)| b.is_dynamic() && !b.sleeping && b.sleep_time >= time_to_sleep);
        if !sleepy {
            return;
        }
        let n = self.bodies.capacity();
        let mut parent: Vec<u32> = (0..n as u32).collect();
        fn find(p: &mut [u32], mut i: u32) -> u32 {
            while p[i as usize] != i {
                p[i as usize] = p[p[i as usize] as usize];
                i = p[i as usize];
            }
            i
        }
        let mut restless = vec![false; n];
        // Only links with a moving side: after the waking above, nothing
        // awake touches anything asleep, so a sleeping body's links could
        // only join it to other sleepers, which stay asleep as they are.
        let mut links = std::mem::take(&mut self.links);
        if !self.links_fresh {
            self.body_links_into(false, &mut links);
        }
        for &(a, b) in &links {
            let (Some(ba), Some(bb)) = (self.bodies.at(a), self.bodies.at(b)) else { continue };
            if ba.is_dynamic() && bb.is_dynamic() {
                let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
                parent[ra as usize] = rb;
            } else {
                // Riding a moving kinematic body keeps a body awake.
                let (d, other) = if ba.is_dynamic() { (a, bb) } else { (b, ba) };
                if other.kind == BodyKind::Kinematic && (other.linvel != Vec3::ZERO || other.angvel != Vec3::ZERO) {
                    restless[d as usize] = true;
                }
            }
        }
        self.links = links;
        let mut island_awake = vec![false; n];
        for (h, b) in self.moving_bodies() {
            let i = h.index;
            if !b.is_dynamic() {
                continue;
            }
            let r = find(&mut parent, i) as usize;
            if b.sleep_time < time_to_sleep || restless[i as usize] {
                island_awake[r] = true;
            }
        }
        for &i in &self.movable {
            let r = find(&mut parent, i) as usize;
            let Some(b) = self.bodies.at_mut(i) else { continue };
            if !b.is_dynamic() {
                continue;
            }
            if island_awake[r] {
                b.sleeping = false;
            } else if !b.sleeping {
                b.sleeping = true;
                b.linvel = Vec3::ZERO;
                b.angvel = Vec3::ZERO;
            }
        }
    }

    /// A body's time at rest: counted up while it is still, back to zero
    /// when it moves.
    fn tick_sleep(b: &mut Body, dt: f32, unit: f32, enabled: bool) {
        if !b.is_dynamic() || b.sleeping {
            return;
        }
        let still = b.linvel.length_squared() < (SLEEP_LINEAR * unit).powi(2)
            && b.angvel.length_squared() < SLEEP_ANGULAR * SLEEP_ANGULAR;
        // A body that may not sleep keeps its timer at zero, which keeps
        // its whole island awake with it, as it must: what rests on it
        // has to feel it move.
        if enabled && still && b.can_sleep {
            b.sleep_time += dt;
        } else {
            b.sleep_time = 0.0;
        }
    }

    /// The tangent pair the solver uses for friction along `normal`.
    pub(crate) fn tangents(&self, normal: Vec3) -> [Vec3; 2] {
        if self.settings.planar {
            let t = Vec3::Z.cross(normal);
            if t.length_squared() > 1e-8 {
                return [t.normalize(), Vec3::Z];
            }
        }
        let t1 = perpendicular(normal);
        [t1, normal.cross(t1)]
    }
}

/// If one collider of the pair is a one-way platform, its world up and
/// whether the pair's normals (which run from the lower collider index to
/// the higher) must be flipped to point away from the platform.
fn one_way_up(a: &Collider, b: &Collider) -> Option<(Vec3, bool)> {
    if let Some(up) = a.one_way {
        return Some(((a.iso.rot * up).normalize_or_zero(), false));
    }
    b.one_way.map(|up| ((b.iso.rot * up).normalize_or_zero(), true))
}

#[cfg(test)]
mod tests;
