//! Which backend simulates each world, and moving a live world from one to
//! another.
//!
//! The choice lives in `project.toml` (`[physics] backend_3d / backend_2d`) and
//! [`follow_project_backends`] keeps the running world in line with it, so the
//! editor's Project Settings, a hand-edited file and the play-mode game process
//! (which reads the same file at boot) all agree. A backend named there that is
//! not installed is reported once and the world stays on the default, which is
//! better than a game with no physics at all.

use bevy::prelude::*;
use renzora_physics_api::physics::{
    PhysicsBackends, PhysicsDim, PhysicsJoint, PhysicsSettings, ResolvedCollider, RuntimePhysics,
    RuntimePhysics2d,
};
use renzora_project_api::CurrentProject;

use crate::resolve::PendingMeshCollider;

/// Move `dim` onto the backend called `name`.
///
/// The old backend is detached first (its bodies and colliders thrown away),
/// then every entity of that world loses its wiring markers, so the next
/// frame's routing hands each one to the new backend exactly as a freshly
/// loaded scene would. The settings are marked changed so the new backend
/// picks up gravity, time scale and, above all, whether the editor has the
/// simulation paused.
///
/// Returns false, changing nothing, when no registered backend by that name
/// simulates `dim`. Selecting the backend already in charge is a no-op.
pub fn switch_backend(world: &mut World, dim: PhysicsDim, name: &str) -> bool {
    let Some(backends) = world.get_resource::<PhysicsBackends>() else {
        return false;
    };
    if backends.is_selected(name, dim) {
        return true;
    }
    if !backends.for_dim(dim).any(|b| b.name() == name) {
        return false;
    }
    let old = backends.selected(dim).cloned();

    if let Some(old) = &old {
        old.detach(world, dim);
        strip_runtime_components(world, old.runtime_type_prefixes());
    }
    world.resource_mut::<PhysicsBackends>().select(name, dim);

    let mut rewire = world.query_filtered::<(Entity, Has<RuntimePhysics2d>), With<RuntimePhysics>>();
    let entities: Vec<Entity> = rewire
        .iter(world)
        .filter(|(_, is_2d)| *is_2d == (dim == PhysicsDim::D2))
        .map(|(e, _)| e)
        .collect();
    for entity in &entities {
        world.entity_mut(*entity).remove::<(
            RuntimePhysics,
            RuntimePhysics2d,
            ResolvedCollider,
            PendingMeshCollider,
        )>();
    }
    // Joints are not re-wired by routing; the new backend builds one when it
    // sees it change. Every joint is touched, not only this world's: a joint
    // rebuilt by a backend that already had it is the same joint.
    let mut joints = world.query::<&mut PhysicsJoint>();
    for mut joint in joints.iter_mut(world) {
        joint.set_changed();
    }
    world.get_resource_or_insert_with(PhysicsSettings::default).set_changed();

    let from = old.map(|b| b.name().to_string()).unwrap_or_else(|| "none".into());
    let label = match dim {
        PhysicsDim::D3 => "3D",
        PhysicsDim::D2 => "2D",
    };
    info!("[Physics] {label} world moved from `{from}` to `{name}` ({} entities)", entities.len());
    renzora_log_api::console_info(
        "Physics",
        format!("{label} physics now runs on {name} (was {from})"),
    );
    true
}

/// Remove every component whose type path starts with one of `prefixes` from
/// every entity that has one.
///
/// A backend's `detach` removes what it inserted, but avian's bodies and
/// colliders pull in a dozen required components of their own (`Position`,
/// `ComputedMass`, `ColliderAabb`, ...) that outlive the bundle. Left behind
/// they cost nothing at runtime yet fill the inspector with stale numbers from
/// an engine that is no longer running, which reads as though it still is.
/// The prefixes are the ones the backend already declares so its components
/// never reach a saved scene, so this needs nothing new from a backend.
///
/// The path comes from the type registry, and from the component's own name
/// for the few avian components that are not reflected; that name exists only
/// in a build with Bevy's `debug` feature, and without it those few stay.
fn strip_runtime_components(world: &mut World, prefixes: &[&str]) {
    if prefixes.is_empty() {
        return;
    }
    let registry = world.get_resource::<AppTypeRegistry>().map(|r| r.0.clone());
    let ids: Vec<bevy::ecs::component::ComponentId> = {
        let registry = registry.as_ref().map(|r| r.read());
        world
            .components()
            .iter_registered()
            .filter(|(_, info)| {
                let reflected = info
                    .type_id()
                    .and_then(|id| registry.as_ref()?.get(id))
                    .map(|r| r.type_info().type_path().to_string());
                let path = reflected.or_else(|| {
                    bevy::utils::DebugName::ENABLED.then(|| info.name().to_string())
                });
                path.is_some_and(|p| prefixes.iter().any(|prefix| p.starts_with(prefix)))
            })
            .map(|(id, _)| id)
            .collect()
    };
    if ids.is_empty() {
        return;
    }
    // Resources are entities too, and avian's (`PhysicsTransformConfig`,
    // its solver settings) carry the same prefix. They belong to the plugin,
    // not to a body, and avian's systems fail without them, so resource
    // entities are left alone.
    let resource_marker = bevy::ecs::component::IS_RESOURCE;
    let entities: Vec<Entity> = world
        .archetypes()
        .iter()
        .filter(|a| !a.contains(resource_marker) && ids.iter().any(|id| a.contains(*id)))
        .flat_map(|a| a.entities().iter().map(|e| e.id()))
        .collect();
    for entity in entities {
        if let Ok(mut e) = world.get_entity_mut(entity) {
            e.remove_by_ids(&ids);
        }
    }
}

/// What the project asked for last time we looked, per world, so a missing
/// backend is reported once rather than every frame.
#[derive(Default)]
pub(crate) struct LastRequest {
    d3: Option<Option<String>>,
    d2: Option<Option<String>>,
    /// The backends last announced as running, so the one-line summary is
    /// logged when they change and not every frame.
    announced: Option<(String, String)>,
}

/// Keep each world on the backend `project.toml` names.
///
/// Exclusive because a switch needs the whole world. Cheap when nothing
/// changed: two string comparisons a frame.
pub(crate) fn follow_project_backends(world: &mut World, mut last: Local<LastRequest>) {
    let Some(project) = world.get_resource::<CurrentProject>() else {
        return;
    };
    let wanted = project.config.physics.clone();
    let LastRequest { d3, d2, announced } = &mut *last;
    for (dim, wanted, seen) in [
        (PhysicsDim::D3, wanted.backend_3d, d3),
        (PhysicsDim::D2, wanted.backend_2d, d2),
    ] {
        let first_look = seen.as_ref() != Some(&wanted);
        *seen = Some(wanted.clone());

        // No backend registered at all: nothing to select, but still worth the
        // warning below.
        let Some(backends) = world.get_resource::<PhysicsBackends>() else {
            break;
        };
        let target = match &wanted {
            Some(name) if backends.for_dim(dim).any(|b| b.name() == name) => name.clone(),
            Some(name) => {
                if first_look && name.starts_with("avian") {
                    // A project set up before avian was removed (2026-12-01)
                    // names it. Not a fault to warn about: say where it went.
                    let msg = format!(
                        "this project picked `{name}`, which was removed from the engine; it runs on Renzora Physics instead (Project Settings > Physics)"
                    );
                    info!("[Physics] {msg}");
                    renzora_log_api::console_info("Physics", msg);
                } else if first_look {
                    let msg = format!(
                        "project.toml asks for physics backend `{name}`, which is not installed; using the default"
                    );
                    warn!("[Physics] {msg}");
                    renzora_log_api::console_warn("Physics", msg);
                }
                match backends.default_for(dim) {
                    Some(b) => b.name().to_string(),
                    None => continue,
                }
            }
            None => match backends.default_for(dim) {
                Some(b) => b.name().to_string(),
                None => continue,
            },
        };
        if !backends.is_selected(&target, dim) {
            switch_backend(world, dim, &target);
        }
    }
    announce_running(world, announced);
}

/// One line saying which engine runs each world, logged once the project's
/// choice has been applied and again whenever it changes. The registration
/// lines at boot cannot say this: the project is read a few frames later.
///
/// [`PhysicsPlugin`](crate::PhysicsPlugin) installs Renzora Physics, so "none"
/// means an app that added the plugin's systems some other way. It is said as
/// a warning, because every body and collider still loads and simply never
/// moves, which is easy to miss.
fn announce_running(world: &World, announced: &mut Option<(String, String)>) {
    let backends = world.get_resource::<PhysicsBackends>();
    let name = |dim| {
        backends.and_then(|b| b.selected(dim)).map(|b| b.name().to_string()).unwrap_or_else(|| "none".into())
    };
    let now = (name(PhysicsDim::D3), name(PhysicsDim::D2));
    if announced.as_ref() == Some(&now) {
        return;
    }
    if backends.is_none_or(|b| b.iter().next().is_none()) {
        warn!("[Physics] no physics engine is installed; bodies and colliders will not simulate");
        renzora_log_api::console_warn(
            "Physics",
            "No physics engine is installed, so bodies and colliders will not move or collide.",
        );
    } else {
        info!("[Physics] running 3D on `{}`, 2D on `{}`", now.0, now.1);
        renzora_log_api::console_info("Physics", format!("3D physics: {}, 2D physics: {}", now.0, now.1));
    }
    *announced = Some(now);
}
