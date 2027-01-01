//! Which meshes cast shadows, and which of them are standing still.
//!
//! A flat list rather than a component on each mesh: the planner walks all of
//! them several times a frame, and a component we wrote to would also look like
//! a scene edit to the editor's "redraw only on change" viewport.

use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::ecs::entity::{EntityHashMap, EntityHashSet};
use bevy::light::NotShadowCaster;
use bevy::math::Affine3A;
use bevy::mesh::morph::MorphWeights;
use bevy::mesh::skinning::SkinnedMesh;
use bevy::platform::collections::HashSet;
use bevy::prelude::*;

/// How long a caster must hold still before it may be baked, in seconds. Long
/// enough that a guard who pauses, or a door between swings, is not baked in
/// and out again.
pub(super) const SETTLE_SECONDS: f32 = 3.0;

pub(super) struct Caster {
    pub entity: Entity,
    mesh: AssetId<Mesh>,
    transform: Affine3A,
    /// World-space bounding sphere. Infinite while the bounds are unknown, so
    /// a mesh still loading is drawn rather than missed.
    pub center: Vec3,
    pub radius: f32,
    /// Shown, and allowed to cast.
    pub casts: bool,
    /// Skinned or morphed: its shape changes with no sign on its transform.
    pub posed: bool,
    /// Marked `NoFrustumCulling`: its bounds say nothing about where it is.
    pub everywhere: bool,
    /// When it last moved, changed or appeared.
    pub changed_at: f32,
    /// The bakes it is in, one bit each. See `cells::Cell::bit`.
    pub baked: u64,
}

impl Caster {
    pub fn settled(&self, now: f32) -> bool {
        self.casts && !self.posed && self.radius.is_finite() && now - self.changed_at >= SETTLE_SECONDS
    }
}

#[derive(Resource, Default)]
pub(super) struct Casters {
    pub list: Vec<Caster>,
    index: EntityHashMap<usize>,
    /// Bakes that show something as it no longer is.
    pub outdated: u64,
    /// When a texture last arrived. A masked leaf bakes as a solid card until
    /// its texture is there.
    pub texture_at: f32,
    /// Whether the list holds the scene. False until the first run, and after
    /// the feature was off: removals were not being watched then.
    primed: bool,
}

impl Casters {
    #[cfg(test)]
    pub fn get(&self, entity: Entity) -> Option<&Caster> {
        self.index.get(&entity).map(|&i| &self.list[i])
    }

    pub fn get_mut(&mut self, entity: Entity) -> Option<&mut Caster> {
        self.index.get(&entity).map(|&i| &mut self.list[i])
    }

    /// Drop a bake's bit from every caster, so it can be handed out again.
    pub fn release(&mut self, bit: u64) {
        for caster in &mut self.list {
            caster.baked &= !bit;
        }
        self.outdated &= !bit;
    }

    fn touch(&mut self, i: usize, now: f32) {
        let caster = &mut self.list[i];
        caster.changed_at = now;
        // From here on it is drawn live. Its old shadow stays in the bake for
        // the few frames it takes to draw a new one.
        self.outdated |= caster.baked;
        caster.baked = 0;
    }

    pub fn update(&mut self, now: f32, seen: Caster) {
        let Some(&i) = self.index.get(&seen.entity) else {
            self.index.insert(seen.entity, self.list.len());
            self.list.push(Caster { changed_at: now, baked: 0, ..seen });
            return;
        };
        // Compared by value: a component can be flagged as changed by a write
        // that changed nothing, and that must not count as moving.
        let old = &mut self.list[i];
        if old.transform == seen.transform
            && old.radius == seen.radius
            && old.mesh == seen.mesh
            && old.casts == seen.casts
            && old.posed == seen.posed
            && old.everywhere == seen.everywhere
        {
            return;
        }
        self.touch(i, now);
        let old = &mut self.list[i];
        *old = Caster { changed_at: old.changed_at, baked: old.baked, ..seen };
    }

    pub fn remove(&mut self, entity: Entity) {
        let Some(i) = self.index.remove(&entity) else {
            return;
        };
        let gone = self.list.swap_remove(i);
        self.outdated |= gone.baked;
        if let Some(moved) = self.list.get(i) {
            self.index.insert(moved.entity, i);
        }
    }
}

type CasterData = (
    Entity,
    &'static Mesh3d,
    &'static GlobalTransform,
    &'static InheritedVisibility,
    Option<&'static Aabb>,
    Has<NotShadowCaster>,
    Has<SkinnedMesh>,
    Has<MorphWeights>,
    Has<NoFrustumCulling>,
);

/// Keep the list of casters in step with the scene.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub(super) fn track_casters(
    time: Res<Time<Real>>,
    mut casters: ResMut<Casters>,
    all: Query<CasterData, Without<DirectionalLight>>,
    changed: Query<
        CasterData,
        (
            Without<DirectionalLight>,
            Or<(
                Changed<Mesh3d>,
                Changed<GlobalTransform>,
                Changed<InheritedVisibility>,
                Changed<Aabb>,
                Added<NotShadowCaster>,
                Added<SkinnedMesh>,
                Added<MorphWeights>,
                Added<NoFrustumCulling>,
            )>,
        ),
    >,
    mut no_longer_meshes: RemovedComponents<Mesh3d>,
    mut cast_again: RemovedComponents<NotShadowCaster>,
    mut meshes: MessageReader<AssetEvent<Mesh>>,
    mut images: MessageReader<AssetEvent<Image>>,
) {
    let now = time.elapsed_secs();
    let casters = &mut *casters;

    if images.read().any(|e| matches!(e, AssetEvent::Added { .. })) {
        casters.texture_at = now;
    }
    // Cloth and anything else that rewrites its vertices. Only `Modified`: a
    // mesh that has just loaded changes its bounds, which is caught below.
    let reshaped: HashSet<AssetId<Mesh>> = meshes
        .read()
        .filter_map(|e| match e {
            AssetEvent::Modified { id } => Some(*id),
            _ => None,
        })
        .collect();

    if !casters.primed {
        casters.primed = true;
        no_longer_meshes.clear();
        cast_again.clear();
        for item in &all {
            casters.update(now, read(item));
        }
        return;
    }

    let removed: EntityHashSet = no_longer_meshes.read().collect();
    for entity in removed {
        // It may have been given a new mesh in the same frame.
        if !all.contains(entity) {
            casters.remove(entity);
        }
    }
    for item in &changed {
        casters.update(now, read(item));
    }
    for entity in cast_again.read() {
        if let Ok(item) = all.get(entity) {
            casters.update(now, read(item));
        }
    }
    if !reshaped.is_empty() {
        for i in 0..casters.list.len() {
            if reshaped.contains(&casters.list[i].mesh) {
                casters.touch(i, now);
            }
        }
    }
}

fn read(
    (entity, mesh, transform, visible, aabb, never_casts, skinned, morphed, everywhere): (
        Entity,
        &Mesh3d,
        &GlobalTransform,
        &InheritedVisibility,
        Option<&Aabb>,
        bool,
        bool,
        bool,
        bool,
    ),
) -> Caster {
    let transform = transform.affine();
    let (center, radius) = match aabb {
        Some(aabb) => (
            transform.transform_point3a(aabb.center).into(),
            // The scale-only bound: loose for a stretched box, never too small.
            aabb.half_extents.length() * max_scale(&transform),
        ),
        None => (transform.translation.into(), f32::INFINITY),
    };
    Caster {
        entity,
        mesh: mesh.id(),
        transform,
        center,
        radius,
        casts: visible.get() && !never_casts,
        posed: skinned || morphed,
        everywhere,
        changed_at: 0.0,
        baked: 0,
    }
}

fn max_scale(transform: &Affine3A) -> f32 {
    // The Frobenius norm bounds the stretch in any direction, also when a
    // parent's uneven scale has sheared the axes.
    let m = &transform.matrix3;
    (m.x_axis.length_squared() + m.y_axis.length_squared() + m.z_axis.length_squared()).sqrt()
}

#[cfg(test)]
pub(super) fn caster_at(entity: Entity, center: Vec3, radius: f32) -> Caster {
    Caster {
        entity,
        mesh: AssetId::default(),
        transform: Affine3A::from_translation(center),
        center,
        radius,
        casts: true,
        posed: false,
        everywhere: false,
        changed_at: 0.0,
        baked: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entity(i: u32) -> Entity {
        Entity::from_raw_u32(i).unwrap()
    }

    #[test]
    fn a_caster_settles_only_after_holding_still() {
        let mut casters = Casters::default();
        casters.update(10.0, caster_at(entity(1), Vec3::ZERO, 1.0));
        assert!(!casters.list[0].settled(10.0 + SETTLE_SECONDS - 0.1));
        assert!(casters.list[0].settled(10.0 + SETTLE_SECONDS));
        // Flagged as changed, but where it was.
        casters.update(12.0, caster_at(entity(1), Vec3::ZERO, 1.0));
        assert!(casters.list[0].settled(10.0 + SETTLE_SECONDS));
        casters.update(12.0, caster_at(entity(1), Vec3::X, 1.0));
        assert!(!casters.list[0].settled(10.0 + SETTLE_SECONDS));
    }

    #[test]
    fn moving_or_removing_a_baked_caster_outdates_its_bakes() {
        let mut casters = Casters::default();
        for i in 1..=3 {
            casters.update(0.0, caster_at(entity(i), Vec3::ZERO, 1.0));
        }
        casters.get_mut(entity(1)).unwrap().baked = 0b01;
        casters.get_mut(entity(2)).unwrap().baked = 0b10;
        casters.update(1.0, caster_at(entity(1), Vec3::X, 1.0));
        assert_eq!(casters.outdated, 0b01);
        assert_eq!(casters.get(entity(1)).unwrap().baked, 0, "drawn live from now on");
        casters.remove(entity(2));
        assert_eq!(casters.outdated, 0b11);
        // The last one was moved into the hole.
        assert_eq!(casters.get(entity(3)).unwrap().entity, entity(3));
        casters.release(0b01);
        assert_eq!(casters.outdated, 0b10);
    }
}
