//! Turns each [`CollisionShapeData`] into the [`ResolvedCollider`] a backend
//! builds from.
//!
//! What a shape *means* is decided here, once, rather than by every backend:
//! a cylinder in the 2D world is a circle of the same radius, a 2D mesh
//! collider is its fitted box, and a 3D mesh collider is a trimesh read out of
//! the entity's `Mesh3d` once the asset has loaded.

use std::collections::HashMap;
use std::sync::Arc;

use bevy::camera::visibility::VisibilityRange;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use renzora_physics_api::physics::{
    HeightfieldSource, PhysicsDim, ResolvedCollider, ResolvedShape, RuntimePhysics, RuntimePhysics2d, TriMeshData,
};

use crate::data::{CollisionShapeData, CollisionShapeType};

/// Marker: this entity has `CollisionShapeData { shape_type: Mesh }` but its
/// `Mesh3d` has not loaded yet, so there is no geometry to resolve.
#[derive(Component)]
pub struct PendingMeshCollider;

/// Half the size of the box around a polygon outline, centred on the shape's
/// offset (the outline is relative to it), with a thin depth.
fn polygon_half_extents(shape: &CollisionShapeData) -> Vec3 {
    let half = shape
        .points
        .iter()
        .fold(Vec2::ZERO, |h, p| h.max(p.abs()));
    if half == Vec2::ZERO {
        shape.half_extents
    } else {
        half.extend(0.05)
    }
}

/// The collider for `shape` in `dim`, or `None` for a 3D mesh collider, whose
/// geometry has to wait for its asset (see [`resolve_mesh_colliders`]).
pub fn resolve(shape: &CollisionShapeData, dim: PhysicsDim) -> Option<ResolvedCollider> {
    let resolved = match dim {
        PhysicsDim::D3 => match shape.shape_type {
            CollisionShapeType::Box => ResolvedShape::Cuboid { half_extents: shape.half_extents },
            CollisionShapeType::Sphere => ResolvedShape::Sphere { radius: shape.radius },
            CollisionShapeType::Capsule => ResolvedShape::Capsule {
                radius: shape.radius,
                half_height: shape.half_height,
            },
            CollisionShapeType::Cylinder => ResolvedShape::Cylinder {
                radius: shape.radius,
                half_height: shape.half_height,
            },
            CollisionShapeType::Mesh => return None,
            // A flat outline has no depth; in 3D it is a thin box around it.
            CollisionShapeType::Polygon => ResolvedShape::Cuboid { half_extents: polygon_half_extents(shape) },
        },
        PhysicsDim::D2 => match shape.shape_type {
            CollisionShapeType::Box => ResolvedShape::Rectangle {
                half_extents: shape.half_extents.truncate(),
            },
            CollisionShapeType::Sphere => ResolvedShape::Circle { radius: shape.radius },
            CollisionShapeType::Capsule => ResolvedShape::Capsule2d {
                radius: shape.radius,
                half_height: shape.half_height,
            },
            // No cylinder in a plane; its silhouette is a circle of the same radius.
            CollisionShapeType::Cylinder => ResolvedShape::Circle { radius: shape.radius },
            // Trimesh-from-Mesh3d has no 2D source geometry; use the fitted box.
            CollisionShapeType::Mesh => ResolvedShape::Rectangle {
                half_extents: shape.half_extents.truncate(),
            },
            // Fewer than three points outline nothing: fall back to the box
            // the shape had, rather than a collider that cannot exist.
            CollisionShapeType::Polygon if shape.points.len() >= 3 => {
                ResolvedShape::Polygon2d(std::sync::Arc::new(shape.points.clone()))
            }
            CollisionShapeType::Polygon => ResolvedShape::Rectangle {
                half_extents: shape.half_extents.truncate(),
            },
        },
    };
    Some(collider(shape, resolved, shape.offset))
}

fn collider(shape: &CollisionShapeData, resolved: ResolvedShape, offset: Vec3) -> ResolvedCollider {
    ResolvedCollider {
        shape: resolved,
        offset,
        rotation: shape.rotation,
        friction: shape.friction,
        restitution: shape.restitution,
        sensor: shape.is_sensor,
        layers: shape.layers(),
        rolling_resistance: shape.rolling_resistance,
        density: shape.density,
        friction_combine: shape.friction_combine,
        restitution_combine: shape.restitution_combine,
    }
}

/// Insert `entity`'s resolved collider, or mark it pending until its mesh loads.
pub fn insert_resolved(
    commands: &mut Commands,
    entity: Entity,
    shape: &CollisionShapeData,
    dim: PhysicsDim,
) {
    match resolve(shape, dim) {
        Some(resolved) => {
            commands
                .entity(entity)
                .try_insert(resolved)
                .try_remove::<PendingMeshCollider>();
        }
        None => {
            commands
                .entity(entity)
                .try_remove::<ResolvedCollider>()
                .try_insert(PendingMeshCollider);
        }
    }
}

/// Build the trimesh for every pending mesh collider whose `Mesh3d` has loaded.
/// Runs every frame; removes the marker on success.
///
/// An entity that hands over its own heights ([`HeightfieldSource`], a terrain
/// chunk) gets a heightfield from them instead, and needs no loaded mesh at
/// all.
///
/// The offset and rotation are left at zero: a trimesh's vertices are already in
/// the entity's local space, and the fitted offset auto-fit writes describes the
/// mesh's box, not a displacement of it.
#[allow(clippy::type_complexity)]
pub fn resolve_mesh_colliders(
    mut commands: Commands,
    meshes: Option<Res<Assets<Mesh>>>,
    pending: Query<(Entity, &Mesh3d, &CollisionShapeData), (With<PendingMeshCollider>, Without<HeightfieldSource>)>,
    fields: Query<(Entity, &CollisionShapeData, &HeightfieldSource), With<PendingMeshCollider>>,
) {
    let Some(meshes) = meshes else { return };
    for (entity, shape, source) in &fields {
        let resolved = ResolvedCollider {
            rotation: Quat::IDENTITY,
            ..collider(shape, ResolvedShape::Heightfield(source.0.clone()), Vec3::ZERO)
        };
        commands
            .entity(entity)
            .try_insert(resolved)
            .try_remove::<PendingMeshCollider>();
    }
    for (entity, mesh_ref, shape) in &pending {
        let Some(trimesh) = meshes.get(&mesh_ref.0).and_then(trimesh_from_mesh) else {
            continue;
        };
        insert_trimesh(&mut commands, entity, shape, trimesh);
    }
}

fn insert_trimesh(commands: &mut Commands, entity: Entity, shape: &CollisionShapeData, trimesh: TriMeshData) {
    let resolved = ResolvedCollider {
        rotation: Quat::IDENTITY,
        ..collider(shape, ResolvedShape::TriMesh(Arc::new(trimesh)), Vec3::ZERO)
    };
    commands
        .entity(entity)
        .try_insert(resolved)
        .try_remove::<PendingMeshCollider>();
}

/// Frames a model's mesh tally must hold still before its collider is built.
const SETTLE_FRAMES: u32 = 2;
/// Frames after which a model collider that has built nothing says why.
const STALL_FRAMES: u32 = 600;

/// Where a model-wide collider stands: what its meshes added up to last frame,
/// how long that has held, and what the collider in place was built from.
#[derive(Default)]
pub struct ModelColliderState {
    tally: (usize, usize),
    held: u32,
    built: Option<(usize, usize)>,
    waited: u32,
    warned: bool,
}

type ModelRoot = (
    Entity,
    &'static CollisionShapeData,
    Has<PendingMeshCollider>,
    Has<ResolvedCollider>,
);
/// Not an entity that hands over its own heights: a terrain chunk streamed out
/// has no `Mesh3d` and looks like a model root, and was being given a trimesh
/// merged from its stand-in and detail meshes, which put back exactly the
/// collider streaming had dropped.
pub(crate) type ModelRootFilter = (Without<Mesh3d>, With<RuntimePhysics>, Without<RuntimePhysics2d>, Without<HeightfieldSource>);

/// A mesh collider on an entity with no mesh of its own, such as the root of an
/// imported model, collides as every mesh under it merged into one trimesh.
///
/// That is what makes a whole level solid in a way that survives a save: a
/// model's descendants are regenerated from the `.glb` on load and never saved,
/// so colliders put on them are gone the next time the scene opens, which
/// includes every Play, since the game is a child process that loads the file.
///
/// It builds from whatever has loaded once the tally of meshes (found, loaded)
/// has held still for a couple of frames, and builds again whenever the tally
/// moves after that. An earlier version waited for every mesh to load and for
/// the count to settle first, and in a game process it never built at all, so
/// the player fell through the level; a collider with a hole in it is better
/// than none, and the rebuild closes the hole when the rest arrives.
pub fn resolve_model_colliders(
    mut commands: Commands,
    meshes: Option<Res<Assets<Mesh>>>,
    roots: Query<ModelRoot, ModelRootFilter>,
    hierarchy: HierarchyParts,
    mut states: Local<HashMap<Entity, ModelColliderState>>,
    work: Option<ResMut<renzora_platform_api::SceneLoadWork>>,
) {
    let Some(meshes) = meshes else { return };
    states.retain(|entity, _| {
        roots
            .get(*entity)
            .is_ok_and(|(_, shape, ..)| shape.shape_type == CollisionShapeType::Mesh)
    });
    // Colliders still to build, reported so a scene that just loaded is held
    // (physics still) until its ground exists. Counted before this frame's
    // builds, so the count reaches zero a frame after the last one, which is
    // before the hold's own quiet spell ends.
    let mut unbuilt = 0u32;
    for (entity, shape, pending, resolved) in &roots {
        if shape.shape_type != CollisionShapeType::Mesh {
            continue;
        }
        let state = states.entry(entity).or_default();
        // A shape edit swaps the collider back to pending; build afresh.
        if pending || !resolved {
            state.built = None;
        }
        let parts = hierarchy.mesh_parts(entity);
        let loaded: Vec<_> = parts.iter().filter(|(handle, _)| meshes.get(handle).is_some()).cloned().collect();
        let tally = (parts.len(), loaded.len());
        if tally == state.tally {
            state.held = state.held.saturating_add(1);
        } else {
            state.tally = tally;
            state.held = 0;
        }
        if state.built.is_none() {
            state.waited = state.waited.saturating_add(1);
            if state.waited > STALL_FRAMES && !state.warned {
                state.warned = true;
                renzora_log_api::console_warn(
                    "Physics",
                    format!(
                        "The mesh collider for {entity} has built nothing yet: {} meshes found, {} loaded",
                        tally.0, tally.1
                    ),
                );
            }
        }
        // Still to build: nothing built yet, or some of its meshes have not
        // arrived. Given up on with the stall warning, so a model whose meshes
        // never all load cannot hold a scene for ever.
        let incomplete = state.built != Some(tally) || tally.1 < tally.0;
        if incomplete && state.waited <= STALL_FRAMES {
            unbuilt += 1;
            if state.built.is_some() {
                state.waited = state.waited.saturating_add(1);
            }
        }
        if loaded.is_empty() || state.held < SETTLE_FRAMES || state.built == Some(tally) {
            continue;
        }
        state.built = Some(tally);
        let Some(trimesh) = merged_trimesh(&meshes, &loaded) else {
            continue;
        };
        // Said each time it builds, because a whole level's collider takes a
        // visible moment and is the first thing to rule out when something
        // falls through it.
        renzora_log_api::console_info(
            "Physics",
            format!(
                "Built a mesh collider for {entity} from {} of {} meshes ({} triangles)",
                tally.1,
                tally.0,
                trimesh.indices.len()
            ),
        );
        insert_trimesh(&mut commands, entity, shape, trimesh);
    }
    if let Some(mut work) = work {
        if work.get(MODEL_COLLIDER_WORK) != unbuilt {
            work.set(MODEL_COLLIDER_WORK, unbuilt);
        }
    }
}

/// The id model colliders report their unbuilt count under in
/// [`SceneLoadWork`](renzora_platform_api::SceneLoadWork).
pub(crate) const MODEL_COLLIDER_WORK: &str = "model_colliders";

/// Run condition for [`resolve_model_colliders`]: there is a model root to
/// resolve, or a count left over from one that has gone, which the next run
/// clears. Without the second half, deleting the last level mid-load would
/// leave its count behind and hold the next scene's load for ever.
pub(crate) fn model_colliders_may_change(
    roots: Query<(), ModelRootFilter>,
    work: Option<Res<renzora_platform_api::SceneLoadWork>>,
) -> bool {
    !roots.is_empty() || work.is_some_and(|w| w.get(MODEL_COLLIDER_WORK) != 0)
}

/// The hierarchy queries a model-wide mesh collider walks.
#[derive(SystemParam)]
pub struct HierarchyParts<'w, 's> {
    children: Query<'w, 's, &'static Children>,
    parents: Query<'w, 's, &'static ChildOf>,
    transforms: Query<'w, 's, &'static Transform>,
    parts: Query<
        'w,
        's,
        (&'static Mesh3d, Option<&'static VisibilityRange>),
        Without<CollisionShapeData>,
    >,
}

impl HierarchyParts<'_, '_> {
    /// Every mesh under `root`, with the transform from its space to `root`'s.
    ///
    /// Read from the `Transform` chain rather than `GlobalTransform`, which is
    /// a frame behind for parts spawned this frame and would put them at the
    /// origin. A mesh with a collider of its own is left to it, and so is a
    /// coarser LOD, which starts at a distance and is the same surface again.
    fn mesh_parts(&self, root: Entity) -> Vec<(Handle<Mesh>, Mat4)> {
        let mut out = Vec::new();
        for entity in self.children.iter_descendants(root) {
            let Ok((mesh, range)) = self.parts.get(entity) else {
                continue;
            };
            if range.is_some_and(|r| r.start_margin.end > 0.0) {
                continue;
            }
            let mut to_root = Mat4::IDENTITY;
            let mut at = entity;
            while at != root {
                if let Ok(t) = self.transforms.get(at) {
                    to_root = t.to_matrix() * to_root;
                }
                let Ok(child_of) = self.parents.get(at) else { break };
                at = child_of.parent();
            }
            out.push((mesh.0.clone(), to_root));
        }
        out
    }
}

/// One trimesh out of several meshes, each moved into the root's space.
/// Meshes that are not triangle lists are skipped rather than failing the lot.
fn merged_trimesh(meshes: &Assets<Mesh>, parts: &[(Handle<Mesh>, Mat4)]) -> Option<TriMeshData> {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for (handle, to_root) in parts {
        let Some(part) = meshes.get(handle).and_then(trimesh_from_mesh) else {
            continue;
        };
        let base = vertices.len() as u32;
        vertices.extend(part.vertices.iter().map(|v| to_root.transform_point3(*v)));
        indices.extend(part.indices.iter().map(|[a, b, c]| [a + base, b + base, c + base]));
    }
    (!indices.is_empty()).then_some(TriMeshData { vertices, indices })
}

/// Triangle soup from a Bevy `Mesh` (TriangleList only).
pub fn trimesh_from_mesh(mesh: &Mesh) -> Option<TriMeshData> {
    use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
    if mesh.primitive_topology() != PrimitiveTopology::TriangleList {
        return None;
    }
    let positions = match mesh.attribute(Mesh::ATTRIBUTE_POSITION)? {
        VertexAttributeValues::Float32x3(v) => v,
        _ => return None,
    };
    let vertices: Vec<Vec3> = positions
        .iter()
        .map(|p| Vec3::new(p[0], p[1], p[2]))
        .collect();
    let indices: Vec<[u32; 3]> = match mesh.indices()? {
        Indices::U32(idx) => idx.as_chunks::<3>().0.to_vec(),
        Indices::U16(idx) => idx
            .as_chunks::<3>()
            .0
            .iter()
            .map(|c| [c[0] as u32, c[1] as u32, c[2] as u32])
            .collect(),
    };
    if indices.is_empty() {
        return None;
    }
    Some(TriMeshData { vertices, indices })
}

#[cfg(test)]
mod polygon_tests {
    use super::*;

    fn polygon(points: Vec<Vec2>) -> CollisionShapeData {
        CollisionShapeData { shape_type: CollisionShapeType::Polygon, points, ..Default::default() }
    }

    #[test]
    fn a_polygon_resolves_to_its_outline_in_2d() {
        let l = vec![Vec2::ZERO, Vec2::new(4.0, 0.0), Vec2::new(4.0, 1.0), Vec2::new(1.0, 1.0), Vec2::new(1.0, 3.0), Vec2::new(0.0, 3.0)];
        let resolved = resolve(&polygon(l.clone()), PhysicsDim::D2).unwrap();
        assert_eq!(resolved.shape, ResolvedShape::Polygon2d(Arc::new(l)));
    }

    /// Two points outline nothing; the collider keeps the box it had.
    #[test]
    fn too_few_points_fall_back_to_the_box() {
        let resolved = resolve(&polygon(vec![Vec2::ZERO, Vec2::X]), PhysicsDim::D2).unwrap();
        assert!(matches!(resolved.shape, ResolvedShape::Rectangle { .. }));
    }

    #[test]
    fn in_3d_a_polygon_is_the_box_around_it() {
        let resolved = resolve(&polygon(vec![Vec2::new(-2.0, -1.0), Vec2::new(2.0, -1.0), Vec2::new(0.0, 3.0)]), PhysicsDim::D3).unwrap();
        assert_eq!(resolved.shape, ResolvedShape::Cuboid { half_extents: Vec3::new(2.0, 3.0, 0.05) });
    }

    #[test]
    fn switching_to_polygon_starts_from_the_box() {
        let shape = CollisionShapeData { half_extents: Vec3::new(2.0, 1.0, 0.5), ..Default::default() };
        assert_eq!(shape.box_outline(), vec![Vec2::new(-2.0, -1.0), Vec2::new(2.0, -1.0), Vec2::new(2.0, 1.0), Vec2::new(-2.0, 1.0)]);
    }
}
