//! The engine's half of [`PhysicsStats`]: everything that can be counted from
//! entities, so the Physics Stats panel reads the same on every backend and a
//! backend only adds what it alone knows (its step time and its own lines).

use bevy::platform::collections::HashSet;
use bevy::prelude::*;
use renzora_physics_api::physics::{
    BodyAsleep, PhysicsBackends, PhysicsBodyData, PhysicsBodyType, PhysicsContacts, PhysicsDim, PhysicsJoint,
    PhysicsStats, ResolvedCollider, RuntimePhysics, RuntimePhysics2d,
};

/// Run condition for [`count_physics_stats`]: something to count, a backend
/// choice to report, or old counts still to zero. With none of them the
/// recount would write back exactly what is there.
#[allow(clippy::type_complexity)]
pub(crate) fn stats_may_have_changed(
    stats: Res<PhysicsStats>,
    backends: Res<PhysicsBackends>,
    counted: Query<(), Or<(With<RuntimePhysics>, With<PhysicsContacts>, With<PhysicsJoint>)>>,
) -> bool {
    let nonzero = |w: &renzora_physics_api::physics::WorldStats| {
        w.dynamic + w.kinematic + w.fixed + w.asleep + w.colliders + w.joints + w.contacts != 0
    };
    !counted.is_empty() || backends.is_changed() || nonzero(&stats.d3) || nonzero(&stats.d2)
}

/// Recount bodies, colliders, joints and touching pairs for both worlds.
///
/// A plain pass over components, cheaper to get right than tracking every
/// add, remove and sleep change to keep a running count. It still cost 0.4 ms
/// at 21,000 bodies, so it runs only while `PhysicsStatsWanted` is present.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub(crate) fn count_physics_stats(
    mut stats: ResMut<PhysicsStats>,
    backends: Res<PhysicsBackends>,
    bodies: Query<(&PhysicsBodyData, Has<BodyAsleep>, Has<RuntimePhysics2d>), With<RuntimePhysics>>,
    colliders: Query<Has<RuntimePhysics2d>, (With<ResolvedCollider>, With<RuntimePhysics>)>,
    contacts: Query<(Entity, &PhysicsContacts, Has<RuntimePhysics2d>)>,
    joints: Query<&PhysicsJoint>,
    planar: Query<(), With<RuntimePhysics2d>>,
) {
    let stats = &mut *stats;
    for dim in [PhysicsDim::D3, PhysicsDim::D2] {
        let w = stats.world_mut(dim);
        w.backend = backends.selected(dim).map(|b| b.name().to_string()).unwrap_or_default();
        w.dynamic = 0;
        w.kinematic = 0;
        w.fixed = 0;
        w.asleep = 0;
        w.colliders = 0;
        w.joints = 0;
    }
    let dim_of = |is_2d: bool| if is_2d { PhysicsDim::D2 } else { PhysicsDim::D3 };
    for (data, asleep, is_2d) in &bodies {
        let w = stats.world_mut(dim_of(is_2d));
        match data.body_type {
            PhysicsBodyType::RigidBody => {
                w.dynamic += 1;
                w.asleep += usize::from(asleep);
            }
            PhysicsBodyType::KinematicBody => w.kinematic += 1,
            PhysicsBodyType::StaticBody => w.fixed += 1,
        }
    }
    for is_2d in &colliders {
        stats.world_mut(dim_of(is_2d)).colliders += 1;
    }
    // A pair may be listed by both its bodies or by one (a body on static
    // ground: whether the ground lists it too is the backend's business), so
    // each is collected once by its two entities in order. Counting only
    // "from the lower entity" missed every pair whose lower entity was the
    // side that lists nothing, which read zero for a pile on a floor.
    let mut pairs: [HashSet<(Entity, Entity)>; 2] = Default::default();
    for (entity, list, is_2d) in &contacts {
        let set = &mut pairs[usize::from(is_2d)];
        for other in list.entities() {
            set.insert((entity.min(other), entity.max(other)));
        }
    }
    stats.d3.contacts = pairs[0].len();
    stats.d2.contacts = pairs[1].len();
    for joint in &joints {
        stats.world_mut(dim_of(planar.contains(joint.body1))).joints += 1;
    }
}
