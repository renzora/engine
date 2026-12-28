//! Keeping a core world in step with the scene.
//!
//! [`sync`] runs every frame and reconciles rather than reacting to change
//! events: each body and collider entity is compared with what the world
//! holds for it, and only a difference costs anything. That makes the order
//! things arrive in irrelevant (a collider before its body, a body added to a
//! collider's parent later, a strip followed by a re-add) because the next
//! frame simply finds the difference and fixes it.

use bevy::ecs::entity::{EntityHashMap, EntityHashSet};
use bevy::prelude::*;
use renzora_physics_api::physics::{
    BodyAsleep, BodyVelocity, CoefficientCombine, CollisionShapeData, Contact, JointKind, PhysicsBodyData,
    PhysicsBodyType, PhysicsCommand, PhysicsCommands, PhysicsContacts, PhysicsJoint, PhysicsSettings, ResolvedCollider,
    RuntimePhysics,
};
use crate::engine::{
    Body, BodyDesc, BodyKind, ColliderDesc, CombineRule, Iso, JointDesc, JointKind as CoreJointKind, MassOverride,
};

use super::shapes::{collider_parts, flatten};
use super::{BodyEntry, ColliderEntry, Dim, JointEntry, PlacedFrom, RenzoraPhysics, Sim};

fn kind_of(body: &PhysicsBodyData) -> BodyKind {
    match body.body_type {
        PhysicsBodyType::RigidBody => BodyKind::Dynamic,
        PhysicsBodyType::StaticBody => BodyKind::Static,
        PhysicsBodyType::KinematicBody => BodyKind::Kinematic,
    }
}

fn locks(body: &PhysicsBodyData) -> (BVec3, BVec3) {
    (
        BVec3::new(body.lock_translation_x, body.lock_translation_y, body.lock_translation_z),
        BVec3::new(body.lock_rotation_x, body.lock_rotation_y, body.lock_rotation_z),
    )
}

fn mass_override(body: &PhysicsBodyData) -> MassOverride {
    MassOverride { center_of_mass: body.center_of_mass, inertia: body.inertia }
}

/// A speed limit as saved (zero: none) to the engine's (infinite: none).
fn limit(speed: f32) -> f32 {
    if speed > 0.0 {
        speed
    } else {
        f32::INFINITY
    }
}

fn combine(rule: CoefficientCombine) -> CombineRule {
    match rule {
        CoefficientCombine::Average => CombineRule::Average,
        CoefficientCombine::GeometricMean => CombineRule::GeometricMean,
        CoefficientCombine::Min => CombineRule::Min,
        CoefficientCombine::Multiply => CombineRule::Multiply,
        CoefficientCombine::Max => CombineRule::Max,
    }
}

/// Where an entity is in the world now, from its parent's last propagated
/// placement and its own current `Transform`. Its own `GlobalTransform` is
/// not used: it is a frame old whenever this frame's code moved the entity.
fn world_of(transform: &Transform, parent: Option<&ChildOf>, globals: &Query<&GlobalTransform>) -> GlobalTransform {
    match parent.and_then(|p| globals.get(p.parent()).ok()) {
        Some(pg) => pg.mul_transform(*transform),
        None => GlobalTransform::from(*transform),
    }
}

fn iso_of(global: &GlobalTransform, planar: bool) -> Iso {
    let (_, rot, pos) = global.to_scale_rotation_translation();
    let iso = Iso::new(pos, rot);
    if planar {
        flatten(iso)
    } else {
        iso
    }
}

/// Close enough to be the same placement. The rotation test is on the
/// quaternions' dot product, whose tolerance must stay representable in
/// f32: `1.0 - 1e-9` rounds to exactly 1.0, nothing passes, and every
/// collider read as moved on every frame, which drops its contacts.
fn near(a: Iso, b: Iso) -> bool {
    a.pos.distance_squared(b.pos) < 1e-10 && a.rot.dot(b.rot).abs() > 1.0 - 1e-6
}

// `Ref`s rather than plain borrows so a pass can tell what changed since the
// last one, and skip what did not: see `untouched` in `sync`.
// `RuntimePhysics` is read for when it arrived: an entity can join the query
// long after its other components last changed.
type BodyItem<'a> = (
    Entity,
    Ref<'a, PhysicsBodyData>,
    Ref<'a, Transform>,
    Option<Ref<'a, ChildOf>>,
    Ref<'a, GlobalTransform>,
    Ref<'a, RuntimePhysics>,
);
type ColliderItem<'a> = (
    Entity,
    Ref<'a, ResolvedCollider>,
    Ref<'a, Transform>,
    Option<Ref<'a, ChildOf>>,
    Option<Ref<'a, CollisionShapeData>>,
    Ref<'a, GlobalTransform>,
    Ref<'a, RuntimePhysics>,
);

/// What changing makes a body worth visiting: the same list `untouched` checks
/// in `sync`, as a query filter, so the unchanged ones are never visited at all.
type BodyChanged = Or<(
    Added<RuntimePhysics>,
    Changed<PhysicsBodyData>,
    Changed<Transform>,
    Changed<GlobalTransform>,
    Changed<ChildOf>,
)>;
/// The same for a collider.
type ColliderChanged = Or<(
    Added<RuntimePhysics>,
    Changed<ResolvedCollider>,
    Changed<Transform>,
    Changed<GlobalTransform>,
    Changed<ChildOf>,
    Changed<CollisionShapeData>,
)>;

/// Bring the world in line with the scene's bodies and colliders.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn sync<D: Dim>(
    mut physics: ResMut<RenzoraPhysics>,
    bodies: Query<BodyItem, D::Filter>,
    colliders: Query<ColliderItem, D::Filter>,
    changed_bodies: Query<BodyItem, (D::Filter, BodyChanged)>,
    changed_colliders: Query<ColliderItem, (D::Filter, ColliderChanged)>,
    globals: Query<&GlobalTransform>,
    parents: Query<&ChildOf>,
    reparented: Query<(), (Changed<ChildOf>, With<Transform>)>,
) {
    let sim = physics.sim_mut(D::DIM);

    // An entity already in the world is skipped outright when nothing it is
    // built from changed since the last pass: its data, its transform, its
    // parent link, or its place in the world, which Bevy marks changed only
    // when it or something above it actually moved. The checks further down
    // are exact but cost several lookups per entity, and a town of 21,000
    // static slabs paid about 3 ms a frame for them with nothing moving.
    //
    // Bevy updates `GlobalTransform` after this runs, so a parent moved this
    // frame reaches its children next frame, the same frame late the exact
    // checks always were.
    //
    // Skipping also assumes the entity is still in the world, rather than
    // looking it up: 42,000 lookups into maps that size are scattered memory
    // reads, and were most of the 1.4 to 1.9 ms the town still cost. The few
    // ways an entry leaves without its entity changing set `recheck`, and that
    // pass looks every entity up as before.
    //
    // Outside those passes only what changed is visited at all, by query
    // filter: walking all of them to skip each one still cost 0.45 ms a frame
    // at 21,000 bodies. What left the world is then found by count instead of
    // by visit, which these all-archetypal queries answer without iterating.
    let untouched = |changes: &[bool]| !changes.iter().any(|c| *c);
    let recheck = std::mem::take(&mut sim.recheck);
    let any_stripped = !sim.stripped.is_empty();

    // A stripped entity comes back when its data changes; its shape coming
    // back counts for its body too, so both return in this one pass.
    if !sim.stripped.is_empty() {
        for (entity, resolved, ..) in &colliders {
            if resolved.is_changed() {
                sim.stripped.remove(&entity);
            }
        }
        for (entity, data, ..) in &bodies {
            if data.is_changed() {
                sim.stripped.remove(&entity);
            }
        }
    }

    // Every entity the query matches, less the stripped ones it also matches:
    // what the world should hold once the pass has added what is new.
    let stripped_in = |is_in: &dyn Fn(Entity) -> bool| sim.stripped.iter().filter(|e| is_in(**e)).count();
    let bodies_matched = bodies.count() - if any_stripped { stripped_in(&|e| bodies.contains(e)) } else { 0 };
    let colliders_matched =
        colliders.count() - if any_stripped { stripped_in(&|e| colliders.contains(e)) } else { 0 };

    // Bodies. Every one matched ends up in `sim.bodies`, so when the two
    // counts match nothing was removed, and the set that finds what was is
    // built only on a frame when something was. Building it every frame for
    // every body and collider cost a 4000-body scene half a millisecond.
    //
    // Whether a body joined or left the world this pass: either can change
    // which body a collider further down belongs to.
    let mut bodies_changed = false;
    let body_items: Box<dyn Iterator<Item = BodyItem<'_>> + '_> =
        if recheck { Box::new(bodies.iter()) } else { Box::new(changed_bodies.iter()) };
    for (entity, data, transform, parent, global, runtime) in body_items {
        if any_stripped && sim.stripped.contains(&entity) {
            continue;
        }
        let changes = [
            runtime.is_added(),
            data.is_changed(),
            transform.is_changed(),
            global.is_changed(),
            parent.as_ref().is_some_and(|p| p.is_changed()),
        ];
        if untouched(&changes) && (!recheck || sim.bodies.contains_key(&entity)) {
            continue;
        }
        let transform: &Transform = &transform;
        let parent = parent.as_deref();
        let (lock_linear, lock_angular) = locks(&data);
        // Placing an entity in the world costs a matrix decomposition; most
        // bodies, most frames, are exactly where the simulation put them, so
        // it is done only for a new body or one something else moved.
        let place = || {
            let global = world_of(transform, parent, &globals);
            (iso_of(&global, D::PLANAR), global.translation().z)
        };
        // A dynamic parent is left out: the writeback poses a child from the
        // parent's simulated placement, so the parent moving is the simulation
        // at work, not something else moving the child, and following it would
        // set every jointed chain's links back onto themselves each frame.
        let parent_seen = parent
            .map(|p| p.parent())
            .filter(|p| {
                !sim
                    .bodies
                    .get(p)
                    .and_then(|e| sim.world.body(e.handle))
                    .is_some_and(|b| b.kind == BodyKind::Dynamic)
            })
            .and_then(|p| globals.get(p).ok())
            .copied();
        match sim.bodies.get_mut(&entity) {
            None => {
                let (iso, depth) = place();
                let handle = sim.world.add_body(BodyDesc {
                    kind: kind_of(&data),
                    iso,
                    mass: data.mass,
                    gravity_scale: data.gravity_scale,
                    linear_damping: data.linear_damping,
                    angular_damping: data.angular_damping,
                    lock_linear,
                    lock_angular,
                    ccd: data.ccd,
                    mass_props: mass_override(&data),
                    dominance: data.dominance,
                    max_linear_speed: limit(data.max_linear_speed),
                    max_angular_speed: limit(data.max_angular_speed),
                    can_sleep: !data.never_sleep,
                    user: entity.to_bits(),
                    ..Default::default()
                });
                sim.bodies.insert(entity, BodyEntry { handle, seen: *transform, parent_seen, depth });
                bodies_changed = true;
            }
            Some(entry) => {
                let handle = entry.handle;
                if data.is_changed() {
                    sim.world.set_body_kind(handle, kind_of(&data));
                    sim.world.set_body_mass(handle, data.mass);
                    sim.world.set_mass_override(handle, mass_override(&data));
                    sim.world.set_body_locks(handle, lock_linear, lock_angular);
                    if let Some(b) = sim.world.body_mut(handle) {
                        b.ccd = data.ccd;
                        b.gravity_scale = data.gravity_scale;
                        b.linear_damping = data.linear_damping;
                        b.angular_damping = data.angular_damping;
                        b.dominance = data.dominance;
                        b.max_linear_speed = limit(data.max_linear_speed);
                        b.max_angular_speed = limit(data.max_angular_speed);
                        b.can_sleep = !data.never_sleep;
                    }
                    if data.never_sleep {
                        sim.world.wake(handle);
                    }
                }
                if *transform != entry.seen || parent_seen != entry.parent_seen {
                    // Moved by something other than the simulation, itself or
                    // by its parent.
                    let (iso, depth) = place();
                    entry.seen = *transform;
                    entry.parent_seen = parent_seen;
                    entry.depth = depth;
                    match kind_of(&data) {
                        BodyKind::Kinematic => sim.world.set_kinematic_target(handle, iso),
                        _ => sim.world.set_body_iso(handle, iso),
                    }
                }
            }
        }
    }
    if sim.bodies.len() != bodies_matched {
        let seen: EntityHashSet = bodies.iter().map(|(e, ..)| e).filter(|e| !sim.stripped.contains(e)).collect();
        let gone: Vec<Entity> = sim.bodies.keys().filter(|e| !seen.contains(*e)).copied().collect();
        for entity in gone {
            if let Some(b) = sim.bodies.remove(&entity) {
                bodies_changed = true;
                sim.world.remove_body(b.handle);
                sim.colliders.retain(|_, c| c.owner != Some(entity));
                sim.forces.remove(&entity);
            }
        }
    }

    // Colliders, the same way.
    //
    // Which body owns a collider is found by walking up its parents, so a
    // body coming or going, or anything anywhere being reparented, can change
    // it without touching the collider itself. Such a pass checks every one.
    // A body leaving also drops its colliders' entries, which this covers too.
    let structure_changed = bodies_changed || !reparented.is_empty();
    let collider_items: Box<dyn Iterator<Item = ColliderItem<'_>> + '_> = if recheck || structure_changed {
        Box::new(colliders.iter())
    } else {
        Box::new(changed_colliders.iter())
    };
    for (entity, resolved, transform, parent, data, global, runtime) in collider_items {
        if any_stripped && sim.stripped.contains(&entity) {
            continue;
        }
        let changes = [
            structure_changed,
            runtime.is_added(),
            resolved.is_changed(),
            transform.is_changed(),
            global.is_changed(),
            parent.as_ref().is_some_and(|p| p.is_changed()),
            data.as_ref().is_some_and(|d| d.is_changed()),
        ];
        if untouched(&changes) && (!recheck || sim.colliders.contains_key(&entity)) {
            continue;
        }
        let transform: &Transform = &transform;
        let parent = parent.as_deref();
        let owner = if sim.bodies.contains_key(&entity) {
            Some(entity)
        } else {
            parents.iter_ancestors(entity).find(|a| sim.bodies.contains_key(a))
        };
        let one_way = D::PLANAR && data.is_some_and(|d| d.one_way);
        let top_level_body = owner == Some(entity) && parent.is_none();
        // Everything the placement below is worked out from. Not needed for a
        // top-level body's own collider, whose placement is its body's.
        let placed_from = PlacedFrom {
            transform: *transform,
            parent: parent.and_then(|p| globals.get(p.parent()).ok()).copied(),
            owner: owner.filter(|o| *o != entity).and_then(|o| globals.get(o).ok()).copied(),
        };
        // Nothing about a collider needs working out again unless its shape,
        // its setup or its placement changed. Checked without placing it in
        // the world, which most of this loop's time otherwise went on.
        //
        // A collider on its own top-level body moves with the body, so only
        // its scale counts, and a simulated body skips this every frame it
        // moves. Anything else is skipped while what it was placed from is
        // unchanged: scenery under a group entity, or a part of a body that
        // is at rest.
        if let Some(c) = sim.colliders.get(&entity) {
            let placement_same = if top_level_body {
                (c.scale - transform.scale).abs().max_element() <= 1e-5
            } else {
                c.placed_from == placed_from
            };
            let unchanged = placement_same
                && c.owner == owner
                && c.one_way == one_way
                && (!resolved.is_changed() || *resolved == c.resolved)
                && c.handles.iter().all(|h| sim.world.collider(*h).is_some());
            if unchanged {
                continue;
            }
        }
        let global = world_of(transform, parent, &globals);
        let scale = global.to_scale_rotation_translation().0;
        let rel = match owner {
            Some(o) if o == entity => Iso::IDENTITY,
            Some(o) => {
                let body_global = globals.get(o).copied().unwrap_or_default();
                let relative = GlobalTransform::from(body_global.affine().inverse() * global.affine());
                iso_of(&relative, D::PLANAR)
            }
            None => iso_of(&global, D::PLANAR),
        };
        let existing = sim.colliders.get(&entity);
        let rebuild = existing.is_none_or(|c| {
            (resolved.is_changed() && *resolved != c.resolved)
                || c.owner != owner
                || c.one_way != one_way
                || (c.scale - scale).abs().max_element() > 1e-5
                || c.handles.iter().any(|h| sim.world.collider(*h).is_none())
        });
        if rebuild {
            if let Some(old) = sim.colliders.remove(&entity) {
                for h in old.handles {
                    sim.world.remove_collider(h);
                }
            }
            let parts = collider_parts(&resolved, scale, D::PLANAR);
            let body = owner.and_then(|o| sim.bodies.get(&o)).map(|b| b.handle);
            let handles = parts
                .iter()
                .map(|(shape, local)| {
                    let up = one_way.then(|| local.rot.inverse() * Vec3::Y);
                    sim.world.add_collider(
                        ColliderDesc {
                            shape: shape.clone(),
                            local: rel.mul(local),
                            density: resolved.density,
                            friction: resolved.friction,
                            restitution: resolved.restitution,
                            friction_combine: combine(resolved.friction_combine),
                            restitution_combine: combine(resolved.restitution_combine),
                            rolling_resistance: resolved.rolling_resistance,
                            sensor: resolved.sensor,
                            memberships: resolved.layers.memberships,
                            filters: resolved.layers.filters,
                            one_way: up,
                            user: entity.to_bits(),
                        },
                        body,
                    )
                })
                .collect();
            sim.colliders.insert(
                entity,
                ColliderEntry { handles, owner, scale, rel, parts, one_way, resolved: (*resolved).clone(), placed_from },
            );
        } else if let Some(entry) = sim.colliders.get_mut(&entity) {
            entry.placed_from = placed_from;
            if !near(entry.rel, rel) {
                entry.rel = rel;
                for (h, (_, local)) in entry.handles.iter().zip(&entry.parts) {
                    let placed = rel.mul(local);
                    sim.world.edit_collider(*h, |c| c.local = placed);
                }
            }
        }
    }
    if sim.colliders.len() != colliders_matched {
        let seen: EntityHashSet = colliders.iter().map(|(e, ..)| e).filter(|e| !sim.stripped.contains(e)).collect();
        let gone: Vec<Entity> = sim.colliders.keys().filter(|e| !seen.contains(*e)).copied().collect();
        for entity in gone {
            if let Some(c) = sim.colliders.remove(&entity) {
                for h in c.handles {
                    sim.world.remove_collider(h);
                }
            }
        }
    }
}

/// The engine's joint as a core joint.
fn joint_kind(kind: &JointKind) -> CoreJointKind {
    match *kind {
        JointKind::Fixed => CoreJointKind::Fixed,
        JointKind::Spherical { twist_axis, swing_limit, twist_limit } => {
            CoreJointKind::Spherical { twist_axis, swing_limit, twist_limit }
        }
        JointKind::Revolute { axis, limits } => CoreJointKind::Revolute { axis, limits, motor: None },
        JointKind::Prismatic { axis, limits } => CoreJointKind::Prismatic { axis, limits, motor: None },
        JointKind::Distance { min, max } => CoreJointKind::Distance { min, max },
    }
}

/// Keep each `PhysicsJoint` entity's joint in step, after bodies are.
///
/// Reconciled like everything else: a joint whose bodies do not exist yet
/// (spawned the same frame, a mesh collider still loading) waits and is built
/// the frame they do; one whose data changed, or whose body was rebuilt
/// (which takes its joints with it), is built again. A joint belongs to the
/// world its first body is in.
pub(crate) fn sync_joints<D: Dim>(mut physics: ResMut<RenzoraPhysics>, joints: Query<(Entity, &PhysicsJoint)>) {
    let sim = physics.sim_mut(D::DIM);
    let mut seen = EntityHashSet::default();
    for (entity, joint) in &joints {
        let (Some(a), Some(b)) = (sim.bodies.get(&joint.body1), sim.bodies.get(&joint.body2)) else { continue };
        let (a, b) = (a.handle, b.handle);
        seen.insert(entity);
        let current = sim.joints.get(&entity).is_some_and(|e| {
            e.built_from == *joint && e.bodies == (a, b) && sim.world.joint(e.handle).is_some()
        });
        if current {
            continue;
        }
        if let Some(old) = sim.joints.remove(&entity) {
            sim.world.remove_joint(old.handle);
        }
        let mut desc = JointDesc::new(a, b, joint_kind(&joint.kind));
        desc.anchor_a = joint.anchor1;
        desc.anchor_b = joint.anchor2;
        desc.compliance = joint.compliance;
        desc.collide_connected = joint.collide_connected;
        desc.user = entity.to_bits();
        if let Some(handle) = sim.world.add_joint(desc) {
            sim.joints.insert(entity, JointEntry { handle, built_from: joint.clone(), bodies: (a, b) });
        }
    }
    let gone: Vec<Entity> = sim.joints.keys().filter(|e| !seen.contains(*e)).copied().collect();
    for entity in gone {
        if let Some(old) = sim.joints.remove(&entity) {
            sim.world.remove_joint(old.handle);
        }
    }
}

/// One fixed step of the world, then the new placements written back.
pub(crate) fn step<D: Dim>(
    mut physics: ResMut<RenzoraPhysics>,
    settings: Res<PhysicsSettings>,
    time: Res<Time>,
    mut transforms: Query<(&mut Transform, Option<&ChildOf>)>,
    globals: Query<&GlobalTransform>,
) {
    if !settings.is_running() {
        return;
    }
    let sim = physics.sim_mut(D::DIM);
    sim.world.settings.gravity = if D::PLANAR { settings.gravity.truncate().extend(0.0) } else { settings.gravity };
    sim.world.settings.substeps = settings.substeps.max(1);
    let dt = time.delta_secs() * settings.time_scale.max(0.0);
    if dt <= 0.0 {
        return;
    }
    for (entity, (force, torque)) in &sim.forces {
        if let Some(b) = sim.bodies.get(entity) {
            sim.world.add_force(b.handle, *force);
            sim.world.add_torque(b.handle, *torque);
        }
    }
    let started = std::time::Instant::now();
    sim.world.step(dt);
    let t = sim.world.timings();
    sim.frame.seconds += started.elapsed().as_secs_f32();
    sim.frame.steps += 1;
    sim.frame.collide += t.collide;
    sim.frame.solve += t.solve;
    sim.frame.other += t.other;
    write_placements(sim, D::PLANAR, &mut transforms, &globals);
}

/// This frame's stepping into the shared `PhysicsStats`, then start counting
/// the next frame's.
pub(crate) fn report_stats<D: Dim>(
    mut physics: ResMut<RenzoraPhysics>,
    stats: Option<ResMut<renzora_physics_api::physics::PhysicsStats>>,
) {
    let sim = physics.sim_mut(D::DIM);
    let frame = std::mem::take(&mut sim.frame);
    let Some(mut stats) = stats else { return };
    let w = stats.world_mut(D::DIM);
    w.step_ms = Some(frame.seconds * 1e3);
    w.steps = frame.steps;
    // The core reports its phases in milliseconds already.
    let ms = |v: f32| format!("{v:.2} ms");
    w.extra = vec![
        ("Collision".into(), ms(frame.collide)),
        ("Solver".into(), ms(frame.solve)),
        ("CCD, sleep, other".into(), ms(frame.other)),
        ("Substeps".into(), sim.world.settings.substeps.to_string()),
        ("Threads".into(), core_count().to_string()),
    ];
}

/// How many cores the machine offers, asked once: the answer is a system call,
/// and on Android each one also reads files an app may not open, which filled
/// the system log with refusals every frame.
fn core_count() -> usize {
    static CORES: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *CORES.get_or_init(|| std::thread::available_parallelism().map_or(1, |n| n.get()))
}

/// Every awake dynamic body's placement onto its entity's `Transform`,
/// relative to its parent. A sleeping body is not written, so a scene at
/// rest stops marking transforms changed.
fn write_placements(
    sim: &mut Sim,
    planar: bool,
    transforms: &mut Query<(&mut Transform, Option<&ChildOf>)>,
    globals: &Query<&GlobalTransform>,
) {
    // Where a parent is now. A parent that is itself a simulated body has
    // just moved, and its propagated `GlobalTransform` is a frame old:
    // dividing a child by that stale placement would carry the parent's whole
    // step of motion into the child as error, which down a chain of nested
    // links reads as the joints stretching.
    let parent_world = |parent: Entity| -> Option<GlobalTransform> {
        let gt = globals.get(parent).ok().copied();
        let moved = sim.bodies.get(&parent).and_then(|e| {
            let b = sim.world.body(e.handle)?;
            (b.kind == BodyKind::Dynamic && !b.is_sleeping()).then_some((b.iso(), e.depth))
        });
        match moved {
            Some((iso, depth)) => {
                let scale = gt.map_or(Vec3::ONE, |g| g.to_scale_rotation_translation().0);
                let pos = if planar { iso.pos.truncate().extend(depth) } else { iso.pos };
                Some(GlobalTransform::from(Transform { translation: pos, rotation: iso.rot, scale }))
            }
            None => gt,
        }
    };
    let mut written = Vec::new();
    for (entity, entry) in sim.bodies.iter() {
        let Some(body) = sim.world.body(entry.handle) else { continue };
        if body.kind != BodyKind::Dynamic || body.is_sleeping() {
            continue;
        }
        let Ok((transform, parent)) = transforms.get(*entity) else { continue };
        let iso = body.iso();
        let (pos, rot) = if planar { (iso.pos.truncate().extend(entry.depth), iso.rot) } else { (iso.pos, iso.rot) };
        let next = match parent.and_then(|p| parent_world(p.parent())) {
            Some(pg) => {
                let scale = pg.to_scale_rotation_translation().0 * transform.scale;
                GlobalTransform::from(Transform { translation: pos, rotation: rot, scale }).reparented_to(&pg)
            }
            None => Transform { translation: pos, rotation: rot, scale: transform.scale },
        };
        written.push((*entity, Transform { scale: transform.scale, ..next }));
    }
    for (entity, next) in written {
        if let Ok((mut transform, _)) = transforms.get_mut(entity) {
            if *transform != next {
                *transform = next;
            }
        }
        if let Some(entry) = sim.bodies.get_mut(&entity) {
            entry.seen = next;
        }
    }
}

/// Copy each moving body's velocity and sleep state onto its entity.
///
/// Walks the world's bodies, not the entities: a static body never moves and
/// never sleeps, so its `BodyVelocity` stays the zero it started as, and
/// visiting it is a hash lookup for nothing. A town of 21,000 static slabs
/// paid 1.5 ms a frame for those. What a skipped entity shows can then only go
/// stale if it was moving and stopped being (made static, or its body taken
/// out of the world), so `moving` remembers last frame's set and anything that
/// dropped out of it is written once more from whatever the world now says.
pub(crate) fn write_velocities<D: Dim>(
    physics: Res<RenzoraPhysics>,
    mut q: Query<(&mut BodyVelocity, Has<BodyAsleep>), D::Filter>,
    mut commands: Commands,
    mut moving: Local<[EntityHashSet; 2]>,
) {
    let sim = physics.sim(D::DIM);
    let [now, before] = &mut *moving;
    std::mem::swap(now, before);
    now.clear();
    let mut write = |entity: Entity, body: Option<&Body>| {
        let Ok((mut velocity, marked)) = q.get_mut(entity) else { return };
        let asleep = body.is_some_and(|b| b.is_sleeping());
        if asleep != marked {
            if asleep {
                commands.entity(entity).try_insert(BodyAsleep);
            } else {
                commands.entity(entity).try_remove::<BodyAsleep>();
            }
        }
        let (linear, angular) = body.map_or((Vec3::ZERO, Vec3::ZERO), |b| (b.linvel(), b.angvel()));
        let next = if D::PLANAR {
            BodyVelocity { linear: linear.truncate().extend(0.0), angular: Vec3::Z * angular.z }
        } else {
            BodyVelocity { linear, angular }
        };
        velocity.set_if_neq(next);
    };
    for (handle, body) in sim.world.moving_bodies() {
        // The body's own record of its entity, checked against the sync's
        // map so a body the world holds for anything else is left alone.
        let Some(entity) = Entity::try_from_bits(body.user) else { continue };
        if sim.bodies.get(&entity).is_none_or(|e| e.handle != handle) {
            continue;
        }
        now.insert(entity);
        write(entity, Some(body));
    }
    for &entity in before.iter() {
        if !now.contains(&entity) {
            write(entity, sim.bodies.get(&entity).and_then(|b| sim.world.body(b.handle)));
        }
    }
}

/// `write_contacts`' working lists, kept between frames.
#[derive(Default)]
pub(crate) struct ContactScratch {
    /// Every contact this frame, with the entity it is reported on.
    found: Vec<(Entity, Contact)>,
    /// How many contacts each entity index has, then where its run starts.
    start: Vec<u32>,
    /// `found` grouped by entity, in the order found.
    grouped: Vec<Contact>,
    current: Vec<Contact>,
    /// The entities given contacts last frame, and this frame's.
    touched: Vec<Entity>,
    touching: Vec<Entity>,
}

/// Each collider entity's contacts, from the world's touching pairs. A
/// contact is reported on both entities, its normal turned to point at each.
///
/// The contacts are grouped by entity with a counting sort on the entity's
/// index, into lists kept from frame to frame. A map from entity to a fresh
/// list per entity, rebuilt every frame, took about 1.5 ms a frame on a
/// collapsing 4000-body heap; it was a quarter of what the step itself cost.
pub(crate) fn write_contacts<D: Dim>(
    physics: Res<RenzoraPhysics>,
    mut q: Query<(Entity, &mut PhysicsContacts, Option<&GlobalTransform>), D::Filter>,
    mut scratch: Local<ContactScratch>,
) {
    let sim = physics.sim(D::DIM);
    let ContactScratch { found, start, grouped, current, touched, touching } = &mut *scratch;
    found.clear();
    for info in sim.world.contacts() {
        let (Some(ca), Some(cb)) = (sim.world.collider(info.a), sim.world.collider(info.b)) else { continue };
        let (ea, eb) = (Entity::from_bits(ca.user), Entity::from_bits(cb.user));
        if ea == eb {
            continue;
        }
        let point = info.point;
        found.push((ea, Contact { entity: eb, point, normal: -info.normal, impulse: info.impulse }));
        found.push((eb, Contact { entity: ea, point, normal: info.normal, impulse: info.impulse }));
    }
    // Counting sort by entity index: count, then each index's start, then
    // place. Stable, so each entity's contacts stay in the order found.
    let slots = found.iter().map(|(e, _)| e.index_u32() as usize + 1).max().unwrap_or(0);
    start.clear();
    start.resize(slots + 1, 0);
    for (e, _) in found.iter() {
        start[e.index_u32() as usize + 1] += 1;
    }
    for i in 1..start.len() {
        start[i] += start[i - 1];
    }
    grouped.clear();
    grouped.resize(found.len(), Contact { entity: Entity::PLACEHOLDER, point: Vec3::ZERO, normal: Vec3::ZERO, impulse: 0.0 });
    {
        let mut next = start.clone();
        for (e, c) in found.iter() {
            let at = &mut next[e.index_u32() as usize];
            grouped[*at as usize] = *c;
            *at += 1;
        }
    }
    // Only entities touching something now, or last frame, can have a list to
    // change: every other one's is empty and stays so. Visiting every collider
    // entity to find that cost 0.18 ms a frame in a level of 21,000.
    touching.clear();
    touching.extend(found.iter().map(|(e, _)| *e));
    touching.sort_unstable();
    touching.dedup();
    let left: Vec<Entity> = touched.iter().filter(|e| touching.binary_search(e).is_err()).copied().collect();
    for entity in touching.iter().chain(&left).copied() {
        let Ok((entity, mut contacts, transform)) = q.get_mut(entity) else { continue };
        let here = transform.map(|t| t.translation()).unwrap_or_default();
        let i = entity.index_u32() as usize;
        let run = match (start.get(i), start.get(i + 1)) {
            (Some(&a), Some(&b)) => &grouped[a as usize..b as usize],
            _ => &[],
        };
        // A run holds this index's contacts; a stale entity that once had
        // the same index has none here, since `found` names live entities.
        current.clear();
        current.extend(run.iter().copied());
        // Several parts of one collider touching one thing are one contact,
        // the deepest; a sensor's carries this entity's own position.
        current.sort_by_key(|c| c.entity.to_bits());
        current.dedup_by(|b, a| {
            if a.entity == b.entity {
                a.impulse += b.impulse;
                true
            } else {
                false
            }
        });
        for c in current.iter_mut() {
            if c.normal == Vec3::ZERO {
                c.point = here;
            } else if D::PLANAR {
                c.point.z = here.z;
            }
        }
        if contacts.0 != *current {
            contacts.0.clear();
            contacts.0.extend_from_slice(current);
        }
    }
    std::mem::swap(touched, touching);
}

/// This frame's commands. Last frame's forces are dropped first: a force
/// lasts through every step until the next frame's commands land, so one
/// pushed every frame is steady at any frame rate.
pub(crate) fn apply_commands<D: Dim>(queue: Res<PhysicsCommands>, mut physics: ResMut<RenzoraPhysics>) {
    let sim = physics.sim_mut(D::DIM);
    sim.forces.clear();
    apply_queue(&queue, sim, false);
}

/// What `on_fixed_update` pushed this tick, before the step after it. A
/// body given a force here has its force replaced; others keep theirs.
pub(crate) fn apply_fixed_commands<D: Dim>(queue: Res<PhysicsCommands>, mut physics: ResMut<RenzoraPhysics>) {
    apply_queue(&queue, physics.sim_mut(D::DIM), true);
}

fn apply_queue(queue: &PhysicsCommands, sim: &mut Sim, replace: bool) {
    let mut forces: EntityHashMap<(Vec3, Vec3)> = EntityHashMap::default();
    for command in &queue.0 {
        let entity = command.entity();
        if let PhysicsCommand::Strip { entity } = *command {
            if sim.bodies.contains_key(&entity) || sim.colliders.contains_key(&entity) {
                sim.remove_entity(entity);
                sim.stripped.insert(entity);
            }
            continue;
        }
        let Some(handle) = sim.bodies.get(&entity).map(|b| b.handle) else { continue };
        match *command {
            PhysicsCommand::AddForce { force, .. } => forces.entry(entity).or_default().0 += force,
            PhysicsCommand::AddTorque { torque, .. } => forces.entry(entity).or_default().1 += torque,
            PhysicsCommand::AddImpulse { impulse, .. } => sim.world.apply_impulse(handle, impulse),
            PhysicsCommand::AddAngularImpulse { impulse, .. } => sim.world.apply_angular_impulse(handle, impulse),
            PhysicsCommand::SetLinearVelocity { velocity, .. } => sim.world.set_linvel(handle, velocity),
            PhysicsCommand::SetAngularVelocity { velocity, .. } => sim.world.set_angvel(handle, velocity),
            PhysicsCommand::AddForceAtPoint { force, point, .. } => {
                // Kept with the other forces so it lasts the frame's every
                // step; its turn is taken about where the centre is now.
                let com = sim.world.body(handle).map_or(point, |b| b.center_of_mass());
                let f = forces.entry(entity).or_default();
                f.0 += force;
                f.1 += (point - com).cross(force);
            }
            PhysicsCommand::AddImpulseAtPoint { impulse, point, .. } => {
                sim.world.apply_impulse_at_point(handle, impulse, point)
            }
            PhysicsCommand::Sleep { .. } => sim.world.sleep(handle),
            PhysicsCommand::Wake { .. } => sim.world.wake(handle),
            PhysicsCommand::Strip { .. } => {}
        }
    }
    for (entity, f) in forces {
        if replace {
            sim.forces.insert(entity, f);
        } else {
            let e = sim.forces.entry(entity).or_default();
            e.0 += f.0;
            e.1 += f.1;
        }
        if let Some(b) = sim.bodies.get(&entity) {
            sim.world.wake(b.handle);
        }
    }
}
