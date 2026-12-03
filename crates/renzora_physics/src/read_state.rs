//! Per-entity physics mirror component.
//!
//! [`PhysicsReadState`] holds a script-readable snapshot of the current
//! physics state for each entity with [`PhysicsBodyData`]. It's populated each
//! frame so that Lua's `get("PhysicsReadState.grounded")` has an up-to-date
//! value without having to query the physics backend directly.
//!
//! Both are filled from what the backend writes ([`BodyVelocity`],
//! [`PhysicsContacts`]), so one system each serves the 2D and 3D worlds and
//! every backend.

use bevy::prelude::*;
use renzora_physics_api::physics::{BodyVelocity, CollisionEnded, CollisionStarted, PhysicsContacts};
use serde::{Deserialize, Serialize};

use crate::data::PhysicsBodyData;

/// Snapshot of per-entity physics state, refreshed each frame.
///
/// Read-only from scripts: a write lasts only until the body's velocity,
/// contacts or type next change, when the updater overwrites it. Reflect-registered so the existing `get`/`set`
/// path dispatcher can access fields by name (e.g. `PhysicsReadState.grounded`).
#[derive(Component, Clone, Debug, Default, Reflect, Serialize, Deserialize)]
#[reflect(Component, Serialize, Deserialize)]
pub struct PhysicsReadState {
    /// True if a downward shape cast found ground this frame (below `max_slope`).
    pub grounded: bool,
    /// Linear velocity (world space). For kinematic bodies, this is the last
    /// commanded velocity rather than a solver-integrated value.
    pub velocity: Vec3,
    /// Scalar magnitude of `velocity`.
    pub speed: f32,
    /// Contact normal from the most recent ground hit (or `Vec3::Y` if airborne).
    pub ground_normal: Vec3,
}

/// Auto-inserts `PhysicsReadState`, and the `BodyVelocity` the backend fills
/// it from, on any entity that has `PhysicsBodyData` but not yet one of them.
///
/// Each is checked on its own. `PhysicsReadState` is reflected and saved with
/// the scene, and `BodyVelocity` is not, so a body loaded from a saved scene
/// arrives with the first and without the second. Inserting them together,
/// keyed on the first, left every such body without a `BodyVelocity`: the
/// backend only fills one that exists, so scripts read a velocity of zero
/// forever, and a controller that steers from it never got up to speed.
pub fn auto_init_physics_read_state(
    mut commands: Commands,
    q: Query<(Entity, Has<PhysicsReadState>, Has<BodyVelocity>), With<PhysicsBodyData>>,
) {
    for (entity, has_state, has_velocity) in &q {
        if !has_state {
            commands.entity(entity).try_insert(PhysicsReadState::default());
        }
        if !has_velocity {
            commands.entity(entity).try_insert(BodyVelocity::default());
        }
    }
}

/// Steepest contact, in degrees from level, that still counts as ground for
/// a rigid body: the same 45° the character controller defaults to.
const GROUND_SLOPE_DEGREES: f32 = 45.0;

/// Refreshes `PhysicsReadState` from the backend's `BodyVelocity`. A 2D body's
/// velocity has `z = 0`, so scripts read one shape either way.
///
/// A rigid body's `grounded` and `ground_normal` come from its contacts:
/// grounded while something holds it up from below at a walkable angle. They
/// used to be written only by the kinematic slide, so a crate or a ball read
/// `grounded = false` forever, resting on the floor or not. A kinematic body
/// is left alone here; the slide (or parkour) still writes its own.
///
/// Only entities whose inputs changed are visited: everything written here
/// comes from the velocity, the contacts and the body type, and the backend
/// writes the first two only when they change. Visiting every body cost a
/// town of 21,000 static slabs 0.26 ms a frame to find nothing to do. A newly
/// added state is visited too, since one loaded with a scene carries whatever
/// it was saved with.
#[allow(clippy::type_complexity)]
pub fn update_physics_read_state(
    mut q: Query<
        (&mut PhysicsReadState, Option<&BodyVelocity>, Option<&PhysicsBodyData>, Option<&PhysicsContacts>),
        Or<(
            Added<PhysicsReadState>,
            Changed<BodyVelocity>,
            Changed<PhysicsContacts>,
            Changed<PhysicsBodyData>,
        )>,
    >,
) {
    let min_up = GROUND_SLOPE_DEGREES.to_radians().cos();
    for (mut rs, velocity, data, contacts) in &mut q {
        let v = velocity.map(|v| v.linear).unwrap_or(Vec3::ZERO);
        // Only through `DerefMut` when the value moved: writing an identical
        // value still marks the component changed, and the viewport's
        // render-on-change gate then saw a body at rest (a terrain chunk) as a
        // change every frame and never idled.
        if rs.velocity != v {
            rs.velocity = v;
            rs.speed = v.length();
        }
        let rigid = data.is_some_and(|d| d.body_type == crate::data::PhysicsBodyType::RigidBody);
        if !rigid {
            continue;
        }
        // The contact pushing it most nearly straight up; in 2D "up" is +Y too.
        let ground = contacts
            .into_iter()
            .flat_map(|c| c.0.iter())
            .map(|c| c.normal)
            .filter(|n| n.y >= min_up)
            .max_by(|a, b| a.y.total_cmp(&b.y));
        let (grounded, normal) = match ground {
            Some(n) => (true, n),
            None => (false, Vec3::Y),
        };
        if rs.grounded != grounded || rs.ground_normal != normal {
            rs.grounded = grounded;
            rs.ground_normal = normal;
        }
    }
}

/// Per-entity collision snapshot, refreshed each frame from the backend's
/// contacts. Reflect-registered so Lua `get("CollisionReadState.entered")` can
/// read it by name. This is the engine's first real collision-event source;
/// previously the scripting `on_collision` hook was an unpopulated stub.
///
/// Only the *first* entity entered/exited this frame is surfaced by name, so a
/// script polling it sees one `other` per frame; `colliding` reflects whether
/// any contact is currently active.
#[derive(Component, Clone, Debug, Default, Reflect)]
#[reflect(Component, Default)]
pub struct CollisionReadState {
    /// True while at least one contact is active this frame.
    pub colliding: bool,
    /// True on the frame a new contact began.
    pub entered: bool,
    /// True on the frame a contact ended.
    pub exited: bool,
    /// Name of the first entity that started touching this frame ("" if none).
    pub entered_name: String,
    /// Name of the first entity that stopped touching this frame ("" if none).
    pub exited_name: String,
    /// Last frame's colliding set, used to diff enter/exit. Not reflected.
    #[reflect(ignore)]
    prev: std::collections::HashSet<Entity>,
}

/// Auto-inserts `CollisionReadState`, and the `PhysicsContacts` the backend
/// fills it from, on any entity with `PhysicsBodyData`.
///
/// Each is checked on its own, for the reason [`auto_init_physics_read_state`]
/// gives: `CollisionReadState` is saved with the scene and `PhysicsContacts`
/// is not, so keying both on the first left every body loaded from a saved
/// scene without contacts. Such a body collided, but reported nothing:
/// no `CollisionStarted`, no `colliding`, never `grounded`.
#[allow(clippy::type_complexity)]
pub fn auto_init_collision_read_state(
    mut commands: Commands,
    q: Query<
        (Entity, Has<CollisionReadState>, Has<PhysicsContacts>),
        (With<PhysicsBodyData>, Or<(Without<CollisionReadState>, Without<PhysicsContacts>)>),
    >,
) {
    for (entity, has_state, has_contacts) in &q {
        if !has_state {
            commands.entity(entity).try_insert(CollisionReadState::default());
        }
        if !has_contacts {
            commands.entity(entity).try_insert(PhysicsContacts::default());
        }
    }
}

/// Refreshes `CollisionReadState` by diffing each entity's current contact set
/// against the previous frame's, and triggers [`CollisionStarted`] /
/// [`CollisionEnded`] for every pair that changed. Done here, once, so the
/// events mean the same thing whichever backend wrote the contacts.
///
/// Only entities with something to do are visited: those whose contacts
/// changed (the backend writes a list only when it differs), a newly added
/// state, one whose contacts went away, and one that raised `entered` or
/// `exited` last frame, which must be lowered this frame even if its
/// contacts held. Visiting every body cost a town of 21,000 static slabs
/// 0.38 ms a frame to find nothing to do.
#[allow(clippy::type_complexity)]
pub fn update_collision_read_state(
    mut q: ParamSet<(
        Query<
            (Entity, &mut CollisionReadState, Option<&PhysicsContacts>),
            Or<(Added<CollisionReadState>, Changed<PhysicsContacts>)>,
        >,
        Query<(Entity, &mut CollisionReadState, Option<&PhysicsContacts>)>,
    )>,
    mut lost_contacts: RemovedComponents<PhysicsContacts>,
    names: Query<&Name>,
    mut commands: Commands,
    mut flagged: Local<(Vec<Entity>, bevy::ecs::entity::EntityHashSet)>,
) {
    let (raised, done) = &mut *flagged;
    let again: Vec<Entity> = std::mem::take(raised).into_iter().chain(lost_contacts.read()).collect();
    done.clear();
    for (entity, mut rs, contacts) in &mut q.p0() {
        done.insert(entity);
        refresh_collision_state(entity, &mut rs, contacts, &names, &mut commands);
        if rs.entered || rs.exited {
            raised.push(entity);
        }
    }
    let mut all = q.p1();
    for entity in again {
        if !done.insert(entity) {
            continue;
        }
        let Ok((entity, mut rs, contacts)) = all.get_mut(entity) else { continue };
        refresh_collision_state(entity, &mut rs, contacts, &names, &mut commands);
        if rs.entered || rs.exited {
            raised.push(entity);
        }
    }
}

/// One entity's part of [`update_collision_read_state`].
fn refresh_collision_state(
    entity: Entity,
    rs: &mut Mut<CollisionReadState>,
    contacts: Option<&PhysicsContacts>,
    names: &Query<&Name>,
    commands: &mut Commands,
) {
    let contacts = contacts.map(|c| c.0.as_slice()).unwrap_or_default();
    let mut current = std::collections::HashSet::with_capacity(contacts.len());
    for contact in contacts {
        // A pair can report more than one contact; it starts once.
        if current.insert(contact.entity) && !rs.prev.contains(&contact.entity) {
            commands.trigger(CollisionStarted { entity, other: contact.entity, contact: *contact });
        }
    }
    for &other in rs.prev.difference(&current) {
        commands.trigger(CollisionEnded { entity, other });
    }
    // Same contacts as last frame and no enter/exit to clear: leave it
    // untouched, so a body at rest does not read as changed every frame
    // (see `update_physics_read_state`).
    if current == rs.prev && !rs.entered && !rs.exited {
        return;
    }
    diff_collision_state(rs, current, names);
}

fn diff_collision_state(
    rs: &mut CollisionReadState,
    current: std::collections::HashSet<Entity>,
    names: &Query<&Name>,
) {
    let name_of = |e: Option<&Entity>| {
        e.and_then(|x| names.get(*x).ok())
            .map(|n| n.as_str().to_string())
            .unwrap_or_default()
    };
    let entered: Vec<Entity> = current.difference(&rs.prev).copied().collect();
    let exited: Vec<Entity> = rs.prev.difference(&current).copied().collect();
    rs.colliding = !current.is_empty();
    rs.entered = !entered.is_empty();
    rs.exited = !exited.is_empty();
    rs.entered_name = name_of(entered.first());
    rs.exited_name = name_of(exited.first());
    rs.prev = current;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Resource, Default)]
    struct Changed(Vec<bool>);

    fn record(q: Query<(Ref<PhysicsReadState>, Ref<CollisionReadState>)>, mut seen: ResMut<Changed>) {
        for (rs, cs) in &q {
            seen.0.push(rs.is_changed() || cs.is_changed());
        }
    }

    /// A body at rest with no contacts is refreshed every frame, but must not
    /// read as changed after the first, or the viewport never idles.
    #[test]
    fn a_body_at_rest_is_not_marked_changed_every_frame() {
        let mut app = App::new();
        app.init_resource::<Changed>().add_systems(
            Update,
            (update_physics_read_state, update_collision_read_state, record).chain(),
        );
        app.world_mut()
            .spawn((PhysicsReadState::default(), CollisionReadState::default(), BodyVelocity::default()));
        app.update(); // first frame: freshly added, so changed
        app.update();
        app.update();
        let seen = &app.world().resource::<Changed>().0;
        assert_eq!(seen.len(), 3);
        assert!(!seen[1] && !seen[2], "resting body marked changed: {seen:?}");
    }

    /// `entered` is up for the one frame a contact starts and down the next,
    /// though the contacts did not change again and the state is therefore
    /// visited only because it raised the flag. `exited` likewise when the
    /// contact list is taken away entirely.
    #[test]
    fn entered_and_exited_last_one_frame() {
        use renzora_physics_api::physics::Contact;
        let mut app = App::new();
        app.add_systems(Update, update_collision_read_state);
        let other = app.world_mut().spawn_empty().id();
        let body = app.world_mut().spawn((CollisionReadState::default(), PhysicsContacts::default())).id();
        app.update();
        let state = |app: &App| app.world().get::<CollisionReadState>(body).unwrap().clone();

        let touch = Contact { entity: other, point: Vec3::ZERO, normal: Vec3::Y, impulse: 1.0 };
        app.world_mut().get_mut::<PhysicsContacts>(body).unwrap().0.push(touch);
        app.update();
        assert!(state(&app).entered && state(&app).colliding, "raised the frame it starts");
        app.update();
        assert!(!state(&app).entered && state(&app).colliding, "lowered the next, still touching");

        app.world_mut().entity_mut(body).remove::<PhysicsContacts>();
        app.update();
        assert!(state(&app).exited && !state(&app).colliding, "contacts gone: exited");
        app.update();
        assert!(!state(&app).exited, "and lowered the frame after");
    }
}
