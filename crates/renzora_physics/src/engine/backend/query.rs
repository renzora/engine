//! Casts and overlaps against the core worlds.

use bevy::prelude::*;
use renzora_physics_api::physics::{CastBatch, CastHit, CastShape, OverlapBatch, PhysicsDim};
use crate::engine::{Collider, ColliderHandle, Iso, QueryHit};

use super::shapes::{flatten, query_parts, Part};
use super::{RenzoraPhysics, Sim};

/// Whether a query may hit `collider`: not excluded (by its own entity or its
/// body's), solid unless sensors are asked for, and on a layer the query
/// collides with.
fn admits(sim: &Sim, collider: &Collider, exclude: &[Entity], include_sensors: bool, collides_with: u32) -> bool {
    if collider.sensor && !include_sensors {
        return false;
    }
    if collider.memberships & collides_with == 0 {
        return false;
    }
    if exclude.is_empty() {
        return true;
    }
    let entity = Entity::from_bits(collider.user);
    if exclude.contains(&entity) {
        return false;
    }
    !sim.owner_of(collider).is_some_and(|o| exclude.contains(&o))
}

fn entity_of(sim: &Sim, h: ColliderHandle) -> Option<Entity> {
    sim.world.collider(h).map(|c| Entity::from_bits(c.user))
}

pub(crate) fn cast(physics: &RenzoraPhysics, batch: &mut CastBatch) {
    let CastBatch { casts, hits } = batch;
    for (cast, slot) in casts.iter().zip(hits.iter_mut()) {
        let sim = physics.sim(cast.dim);
        let planar = cast.dim == PhysicsDim::D2;
        let mut dir = cast.direction;
        let mut origin = cast.origin;
        if planar {
            dir = dir.truncate().extend(0.0);
            origin = origin.truncate().extend(0.0);
        }
        let Some(dir) = dir.try_normalize() else { continue };
        let filter = |_: ColliderHandle, c: &Collider| {
            admits(sim, c, &cast.exclude, cast.include_sensors, cast.collides_with)
        };
        let hit: Option<QueryHit> = match &cast.shape {
            CastShape::Ray => sim.world.cast_ray(origin, dir, cast.max_distance, cast.ignore_origin_penetration, filter),
            CastShape::Shape(shape) => {
                let parts = query_parts(shape, planar);
                cast_parts(sim, &parts, origin, cast.rotation, planar, dir, cast.max_distance, cast.ignore_origin_penetration, &filter)
            }
            CastShape::Collider(entity) => match sim.colliders.get(entity) {
                Some(entry) => cast_parts(
                    sim,
                    &entry.parts,
                    origin,
                    cast.rotation,
                    planar,
                    dir,
                    cast.max_distance,
                    cast.ignore_origin_penetration,
                    &filter,
                ),
                None => None,
            },
        };
        let Some(hit) = hit else { continue };
        let Some(entity) = entity_of(sim, hit.collider) else { continue };
        let mut point = hit.point;
        if planar {
            point.z = cast.origin.z;
        }
        *slot = Some(CastHit { distance: hit.distance, point, normal: hit.normal, entity });
    }
}

/// The nearest hit of any of `parts`, placed at `origin`/`rotation`.
#[allow(clippy::too_many_arguments)]
fn cast_parts(
    sim: &Sim,
    parts: &[Part],
    origin: Vec3,
    rotation: Quat,
    planar: bool,
    dir: Vec3,
    max: f32,
    ignore_inside: bool,
    filter: &impl Fn(ColliderHandle, &Collider) -> bool,
) -> Option<QueryHit> {
    let base = place(origin, rotation, planar);
    let mut best: Option<QueryHit> = None;
    for (shape, local) in parts {
        let limit = best.map_or(max, |b| b.distance);
        if let Some(h) = sim.world.cast_shape(shape, base.mul(local), dir, limit, ignore_inside, filter) {
            if best.is_none_or(|b| h.distance < b.distance) {
                best = Some(h);
            }
        }
    }
    best
}

fn place(origin: Vec3, rotation: Quat, planar: bool) -> Iso {
    let iso = Iso::new(origin, rotation);
    if planar {
        flatten(iso)
    } else {
        iso
    }
}

pub(crate) fn overlap(physics: &RenzoraPhysics, batch: &mut OverlapBatch) {
    let OverlapBatch { queries, hits } = batch;
    for (query, found) in queries.iter().zip(hits.iter_mut()) {
        let sim = physics.sim(query.dim);
        let planar = query.dim == PhysicsDim::D2;
        let base = place(query.position, query.rotation, planar);
        let filter = |_: ColliderHandle, c: &Collider| {
            admits(sim, c, &query.exclude, query.include_sensors, query.collides_with)
        };
        for (shape, local) in query_parts(&query.shape, planar) {
            for h in sim.world.overlap(&shape, base.mul(&local), filter) {
                if let Some(e) = entity_of(sim, h) {
                    if !found.contains(&e) {
                        found.push(e);
                    }
                }
            }
        }
    }
}
