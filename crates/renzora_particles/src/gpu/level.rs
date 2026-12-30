//! The level, for a fluid's Collide Scene: the colliders near the liquid as
//! triangles in a grid the solver's kernels search.
//!
//! An ordinary particle asks the physics engine (`crate::scene`), a ray each. A
//! fluid cannot: it needs every wall within reach of every particle several
//! times a step, on the GPU. So the colliders themselves go there. Physics
//! engines keep theirs in ways of their own, but all of them build from the
//! contract's `ResolvedCollider`, so that is what is read here, and no engine
//! is linked.
//!
//! Every shape becomes triangles, so one kind of test does for all of them
//! (`fluid_level.wgsl`), a wall of no thickness included. The grid is hashed:
//! only cells near a surface take room, so a droplet that falls out of the world
//! costs nothing. It is built on a worker thread, again when a collider there
//! changes or when the liquid nears the edge of what was gathered. Until the
//! first is ready the emitter waits, or its first second would fall through the
//! floor.
//!
//! What moves (a body that is not static) is left out: its triangles would have
//! to be gathered every frame.

use std::sync::Arc;

use bevy::camera::visibility::RenderLayers;
use bevy::ecs::system::SystemParam;
use bevy::math::Affine3A;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::render_resource::binding_types::storage_buffer_read_only_sized;
use bevy::render::render_resource::{BindGroupLayoutDescriptor, BindGroupLayoutEntries, ShaderStages};
use bevy::tasks::{block_on, poll_once, AsyncComputeTaskPool, Task};
use renzora_physics_api::physics::{PhysicsBodyData, PhysicsBodyType, ResolvedCollider, ResolvedShape, RuntimePhysics2d};

use super::codegen::fnv1a;
use super::runtime::GpuEmitterLink;
use crate::asset::SimulationSpace;
use crate::fluid::GpuFluidParams;
use crate::scene::FlatGround;
use crate::systems::ParticleRuntime;

type Triangle = [Vec3; 3];

/// Words before the grid's buckets; `LEVEL_HEAD` in `fluid_level.wgsl`.
const HEAD: usize = 8;
/// The most triangles one bucket lists, the largest first. Reading more from
/// every particle would hang the GPU on a dense mesh.
const BUCKET_CAP: u32 = 256;
/// Entries past which the cells are made larger instead.
const MOST_ENTRIES: usize = 3 << 20;
/// How far the grid reaches past a particle, in smoothing radii. A wall counts
/// within one; the rest tells a particle how long it need not look again.
const LOOK_AHEAD: f32 = 1.5;
/// How far from its emitter a liquid meets the level, on each axis, in metres.
pub const LEVEL_REACH: f32 = 48.0;
/// Metres gathered round the liquid beyond where it is, at least.
const MARGIN: f32 = 8.0;

/// The most steps such a fluid runs in one frame: a sixth of a second of it.
/// Where the liquid is comes back from the GPU a few frames late, and a queue
/// worked off faster (after a slow compile, or a replay) had it past the edge of
/// what was gathered, and through the floor there, before anyone knew.
pub(super) fn steps_per_frame(substeps: u32) -> usize {
    (substeps.max(1) * 10) as usize
}

/// What a fluid emitter knows of the level.
#[derive(Clone, Debug, Default)]
pub enum Level {
    /// It has no Collide Scene.
    #[default]
    Unused,
    /// It is still being gathered; the emitter does not step.
    Waiting,
    /// The words of `fluid_level.wgsl`'s `level`.
    Ready(Arc<Vec<u32>>),
}

/// On the render child of a fluid that collides with the scene.
#[derive(Component, Default)]
pub struct LevelWatch {
    /// The region the level was last gathered in, and what was found there.
    built: Option<(Region, u64)>,
    /// The colliders' revision `built` was checked against.
    revision: u64,
    task: Option<Task<Vec<u32>>>,
}

/// A box in the world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Region {
    min: Vec3,
    max: Vec3,
}

impl Region {
    fn around(points: impl IntoIterator<Item = Vec3>) -> Option<Self> {
        let r = points.into_iter().fold(Self { min: Vec3::MAX, max: Vec3::MIN }, |r, p| Self {
            min: r.min.min(p),
            max: r.max.max(p),
        });
        (r.min.is_finite() && r.max.is_finite() && r.min.cmple(r.max).all()).then_some(r)
    }

    fn grown(self, by: f32) -> Self {
        Self { min: self.min - by, max: self.max + by }
    }

    fn clamped(self, to: Self) -> Self {
        Self { min: self.min.clamp(to.min, to.max), max: self.max.clamp(to.min, to.max) }
    }

    fn contains(&self, other: &Self) -> bool {
        self.min.cmple(other.min).all() && self.max.cmpge(other.max).all()
    }

    fn touches(&self, other: &Self) -> bool {
        self.min.cmple(other.max).all() && self.max.cmpge(other.min).all()
    }

    /// The box round this one once moved by `by`.
    fn moved(&self, by: &Affine3A) -> Option<Self> {
        Self::around((0..8).map(|k| {
            by.transform_point3(Vec3::new(
                if k & 1 == 0 { self.min.x } else { self.max.x },
                if k & 2 == 0 { self.min.y } else { self.max.y },
                if k & 4 == 0 { self.min.z } else { self.max.z },
            ))
        }))
    }
}

/// World units to a simulation unit: how far the solver's distances reach. The
/// kernels work the same out from the step's transform (`level_scale`).
fn world_scale(space: SimulationSpace, transform: &Affine3A) -> f32 {
    match space {
        SimulationSpace::World => 1.0,
        SimulationSpace::Local => {
            let m = transform.matrix3;
            m.x_axis.length().max(m.y_axis.length()).max(m.z_axis.length())
        }
    }
}

/// The level's colliders and what changes them.
#[derive(SystemParam)]
#[allow(clippy::type_complexity)]
pub struct LevelColliders<'w, 's> {
    shapes: Query<'w, 's, (Entity, &'static ResolvedCollider, &'static GlobalTransform), Without<RuntimePhysics2d>>,
    changed: Query<
        'w,
        's,
        (Entity, Ref<'static, ResolvedCollider>),
        (Without<RuntimePhysics2d>, Or<(Changed<ResolvedCollider>, Changed<GlobalTransform>)>),
    >,
    removed: RemovedComponents<'w, 's, ResolvedCollider>,
    bodies: Query<'w, 's, &'static PhysicsBodyData>,
    parents: Query<'w, 's, &'static ChildOf>,
}

impl LevelColliders<'_, '_> {
    /// Whether the body `entity`'s collider belongs to can move.
    fn moves(&self, entity: Entity) -> bool {
        std::iter::once(entity)
            .chain(self.parents.iter_ancestors(entity))
            .find_map(|e| self.bodies.get(e).ok())
            .is_some_and(|b| b.body_type != PhysicsBodyType::StaticBody)
    }

    /// The colliders reaching into `region`, and a number that differs when any
    /// of them does.
    fn within(&self, region: &Region, bounds: &mut HashMap<Entity, Option<Region>>) -> (Vec<(ResolvedShape, Affine3A)>, u64) {
        let mut found = Vec::new();
        let mut words: Vec<u8> = Vec::new();
        for (entity, collider, global) in &self.shapes {
            if collider.sensor {
                continue;
            }
            // Remembered, because a mesh's is a walk over all of its vertices.
            let local = *bounds.entry(entity).or_insert_with(|| {
                let (min, max) = collider.local_aabb();
                Region::around([min, max])
            });
            let transform = global.affine();
            if !local.and_then(|l| l.moved(&transform)).is_some_and(|b| b.touches(region)) || self.moves(entity) {
                continue;
            }
            let transform = transform * Affine3A::from_rotation_translation(collider.rotation, collider.offset);
            words.extend(entity.to_bits().to_le_bytes());
            words.extend(transform.to_cols_array().iter().flat_map(|v| v.to_le_bytes()));
            words.extend(shape_key(&collider.shape).iter().flat_map(|v| v.to_le_bytes()));
            found.push((collider.shape.clone(), transform));
        }
        (found, fnv1a(&words))
    }
}

/// What tells one shape from another. A mesh is replaced and never edited, so
/// where it is held is enough.
fn shape_key(shape: &ResolvedShape) -> [u64; 4] {
    let f = |v: f32| u64::from(v.to_bits());
    match shape {
        ResolvedShape::Cuboid { half_extents: h } => [0, f(h.x), f(h.y), f(h.z)],
        ResolvedShape::Sphere { radius } => [1, f(*radius), 0, 0],
        ResolvedShape::Capsule { radius, half_height } => [2, f(*radius), f(*half_height), 0],
        ResolvedShape::Cylinder { radius, half_height } => [3, f(*radius), f(*half_height), 0],
        ResolvedShape::TriMesh(m) => [4, Arc::as_ptr(m) as usize as u64, m.indices.len() as u64, 0],
        ResolvedShape::Heightfield(h) => [5, Arc::as_ptr(h) as usize as u64, h.heights.len() as u64, 0],
        _ => [6, 0, 0, 0],
    }
}

/// Keep each such emitter's level gathered round where its liquid is.
#[allow(clippy::type_complexity)]
pub fn follow_level(
    mut level: LevelColliders,
    effects: Query<(&ParticleRuntime, &GlobalTransform, Option<&RenderLayers>, Has<FlatGround>)>,
    mut links: Query<(&mut GpuEmitterLink, &mut LevelWatch)>,
    mut bounds: Local<HashMap<Entity, Option<Region>>>,
    mut revision: Local<u64>,
) {
    let mut moved = false;
    for (entity, collider) in &level.changed {
        if collider.is_changed() {
            bounds.remove(&entity);
        }
        moved |= !level.moves(entity);
    }
    for entity in level.removed.read() {
        bounds.remove(&entity);
        moved = true;
    }
    if moved {
        *revision += 1;
    }

    for (runtime, global, layers, flat) in &effects {
        for (slot, e) in runtime.sim.emitters.iter().enumerate() {
            let Some(Some(renderer)) = runtime.renderers.get(slot) else { continue };
            let Ok((mut link, mut watch)) = links.get_mut(*renderer) else { continue };
            let Some(fluid) = link.fluid else { continue };
            if let Some(task) = watch.task.as_mut() {
                // One at a time: what changed meanwhile is seen when it is done.
                let Some(words) = block_on(poll_once(task)) else { continue };
                watch.task = None;
                link.level = Level::Ready(Arc::new(words));
            }

            let transform = global.affine();
            let origin = global.translation();
            if !origin.is_finite() {
                continue;
            }
            let to_world = match e.space {
                SimulationSpace::World => Affine3A::IDENTITY,
                SimulationSpace::Local => transform,
            };
            let scale = world_scale(e.space, &transform);
            let limits = Region { min: origin - LEVEL_REACH, max: origin + LEVEL_REACH };
            let (mut liquid, mut speed) = (Region { min: origin, max: origin }, 0.0);
            if let Some((lo, hi, _, fastest)) = e.gpu.as_ref().and_then(|g| g.readout.bounds) {
                if let Some(b) = (Region { min: lo, max: hi }).moved(&to_world) {
                    liquid = Region { min: b.min.min(origin), max: b.max.max(origin) };
                }
                speed = (fastest * scale).min(LEVEL_REACH);
            }
            let near = liquid.grown((speed * 0.5).max(2.0)).clamped(limits);
            let reached = watch.built.is_some_and(|(region, _)| region.contains(&near));
            if reached && watch.revision == *revision {
                continue;
            }
            watch.revision = *revision;
            // Round where it was gathered before, if that will still do, so what
            // changed elsewhere is not mistaken for a change here.
            let region = match watch.built {
                Some((region, _)) if reached => region,
                _ => liquid.grown((speed * 1.5).max(MARGIN)).clamped(limits),
            };
            let reach = GpuFluidParams::new(&fluid, link.capacity).scale.x * scale * LOOK_AHEAD;
            // An effect off the scene's layer is not in the scene.
            let in_scene = layers.is_none_or(|l| l.intersects(&RenderLayers::default()));
            let (shapes, found) = match (flat, in_scene) {
                (true, _) => (vec![ground(origin)], 1),
                (false, true) => level.within(&region, &mut bounds),
                (false, false) => (Vec::new(), 0),
            };
            if watch.built == Some((region, found)) {
                continue;
            }
            watch.built = Some((region, found));
            watch.task = Some(AsyncComputeTaskPool::get().spawn(async move {
                let mut triangles = Vec::new();
                for (shape, transform) in &shapes {
                    add_triangles(shape, transform, &region, reach, &mut triangles);
                }
                pack(triangles, &region, reach)
            }));
        }
    }
}

/// [`FlatGround`]'s floor, under `at`.
fn ground(at: Vec3) -> (ResolvedShape, Affine3A) {
    let half_extents = Vec3::new(LEVEL_REACH, 0.5, LEVEL_REACH);
    (ResolvedShape::Cuboid { half_extents }, Affine3A::from_translation(Vec3::new(at.x, -0.5, at.z)))
}

/// `shape` as the triangles of its surface that come near `region`. Round ones
/// get 16 sides, which is finer than the liquid's particles can tell on
/// anything a player could hold.
fn add_triangles(shape: &ResolvedShape, transform: &Affine3A, region: &Region, reach: f32, out: &mut Vec<Triangle>) {
    let region = region.grown(reach);
    let mut add = |a: Vec3, b: Vec3, c: Vec3| {
        let t = [a, b, c].map(|p| transform.transform_point3(p));
        let flat = (t[1] - t[0]).cross(t[2] - t[0]).length_squared();
        if flat > 0.0 && flat.is_finite() && Region::around(t).is_some_and(|b| b.touches(&region)) {
            out.push(t);
        }
    };
    match shape {
        ResolvedShape::Cuboid { half_extents: h } => {
            for axis in 0..3 {
                let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                for side in [-1.0, 1.0] {
                    let corner = |a: f32, b: f32| {
                        let mut p = Vec3::ZERO;
                        p[axis] = side * h[axis];
                        p[u] = a * h[u];
                        p[v] = b * h[v];
                        p
                    };
                    add(corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0));
                    add(corner(-1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0));
                }
            }
        }
        ResolvedShape::Sphere { radius } => turned(&dome(*radius, 0.0), &mut add),
        ResolvedShape::Capsule { radius, half_height } => turned(&dome(*radius, *half_height), &mut add),
        ResolvedShape::Cylinder { radius: r, half_height: h } => {
            turned(&[Vec2::new(0.0, -h), Vec2::new(*r, -h), Vec2::new(*r, *h), Vec2::new(0.0, *h)], &mut add);
        }
        ResolvedShape::TriMesh(mesh) => {
            for t in &mesh.indices {
                let corner = |k: usize| mesh.vertices.get(t[k] as usize).copied();
                if let (Some(a), Some(b), Some(c)) = (corner(0), corner(1), corner(2)) {
                    add(a, b, c);
                }
            }
        }
        ResolvedShape::Heightfield(field) if field.heights.len() >= field.columns * field.rows => {
            let mesh = field.triangles();
            for [a, b, c] in &mesh.indices {
                add(mesh.vertices[*a as usize], mesh.vertices[*b as usize], mesh.vertices[*c as usize]);
            }
        }
        // The flat shapes belong to the 2D world.
        _ => {}
    }
}

/// The outline of a ball cut in two and pulled apart by `half`, bottom to top.
fn dome(radius: f32, half: f32) -> Vec<Vec2> {
    (0..=9)
        .map(|k| {
            // The middle comes twice, once for each half.
            let (step, y) = if k < 5 { (k, -half) } else { (k - 1, half) };
            let angle = (step as f32 / 8.0 - 0.5) * std::f32::consts::PI;
            Vec2::new(radius * angle.cos(), y + radius * angle.sin())
        })
        .collect()
}

/// An outline turned about Y.
fn turned(outline: &[Vec2], add: &mut impl FnMut(Vec3, Vec3, Vec3)) {
    const SIDES: u32 = 16;
    let at = |p: Vec2, k: u32| {
        let (sin, cos) = ((k % SIDES) as f32 / SIDES as f32 * std::f32::consts::TAU).sin_cos();
        Vec3::new(p.x * cos, p.y, p.x * sin)
    };
    for pair in outline.windows(2) {
        for k in 0..SIDES {
            let (a, b, c, d) = (at(pair[0], k), at(pair[0], k + 1), at(pair[1], k + 1), at(pair[1], k));
            add(a, b, c);
            add(a, c, d);
        }
    }
}

/// `level_run`'s bucket for a cell.
fn bucket(cell: IVec3, mask: u32) -> u32 {
    let c = cell.as_uvec3();
    (c.x.wrapping_mul(73_856_093) ^ c.y.wrapping_mul(19_349_663) ^ c.z.wrapping_mul(83_492_791)) & mask
}

/// How many triangles a particle at `p` reads at a time.
#[cfg(test)]
pub(super) fn listed(words: &[u32], p: Vec3) -> u32 {
    let b = HEAD + bucket((p * f32::from_bits(words[1])).floor().as_ivec3(), words[0]) as usize;
    words[b + 1] - words[b]
}

/// Every (cell, triangle) where the triangle comes within `reach` of the cell
/// and the cell is in `region`; `None` past [`MOST_ENTRIES`].
fn entries(triangles: &[Triangle], region: &Region, reach: f32, cell: f32) -> Option<Vec<(IVec3, u32)>> {
    let mut out = Vec::new();
    let (first, last) = ((region.min / cell).floor(), (region.max / cell).floor());
    let half = cell * 0.5;
    for (i, t) in triangles.iter().enumerate() {
        let lo = ((t[0].min(t[1]).min(t[2]) - reach) / cell).floor().max(first).as_ivec3();
        let hi = ((t[0].max(t[1]).max(t[2]) + reach) / cell).floor().min(last).as_ivec3();
        // The triangle's plane and the three through its edges: a big slanted
        // one would otherwise fill the whole box round it.
        let n = (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero();
        let edge = |a: Vec3, b: Vec3| (a, (b - a).cross(n).normalize_or_zero());
        let edges = [edge(t[0], t[1]), edge(t[1], t[2]), edge(t[2], t[0])];
        let spread = |d: Vec3| reach + half * d.abs().element_sum();
        for x in lo.x..=hi.x {
            for y in lo.y..=hi.y {
                for z in lo.z..=hi.z {
                    let at = IVec3::new(x, y, z);
                    let middle = at.as_vec3() * cell + half;
                    if n.dot(middle - t[0]).abs() > spread(n) || edges.iter().any(|(a, m)| m.dot(middle - *a) > spread(*m)) {
                        continue;
                    }
                    if out.len() == MOST_ENTRIES {
                        return None;
                    }
                    out.push((at, i as u32));
                }
            }
        }
    }
    Some(out)
}

/// The grid as the words `fluid_level.wgsl` reads:
/// a head (bucket mask, cells per metre, reach, where the entries start), where
/// each bucket's entries start and one more for the end, the entries (each the
/// word its triangle starts at), and nine words a triangle.
fn pack(mut triangles: Vec<Triangle>, region: &Region, reach: f32) -> Vec<u32> {
    // The largest first, so what an overfull bucket leaves out is small.
    let area = |t: &Triangle| (t[1] - t[0]).cross(t[2] - t[0]).length_squared();
    triangles.sort_by(|a, b| area(b).total_cmp(&area(a)));
    let mut cell = (reach * 2.0).max(0.01);
    let found = loop {
        match entries(&triangles, region, reach, cell) {
            Some(found) => break found,
            None => cell *= 1.6,
        }
    };
    let buckets = (found.len() as u32).next_power_of_two().clamp(64, 1 << 20);
    let mask = buckets - 1;
    let mut counts = vec![0u32; buckets as usize];
    for (at, _) in &found {
        let n = &mut counts[bucket(*at, mask) as usize];
        *n = (*n + 1).min(BUCKET_CAP);
    }
    let first = HEAD + buckets as usize + 1;
    let kept: usize = counts.iter().map(|n| *n as usize).sum();
    let base = first + kept;
    let mut out = Vec::with_capacity(base + triangles.len() * 9);
    out.extend([mask, (1.0 / cell).to_bits(), reach.to_bits(), first as u32, 0, 0, 0, 0]);
    let mut starts = Vec::with_capacity(buckets as usize);
    let mut run = 0u32;
    for n in &counts {
        starts.push(run);
        out.push(run);
        run += n;
    }
    out.push(run);
    out.resize(base, 0);
    let mut filled = vec![0u32; buckets as usize];
    for (at, triangle) in &found {
        let b = bucket(*at, mask) as usize;
        if filled[b] < counts[b] {
            out[first + (starts[b] + filled[b]) as usize] = base as u32 + triangle * 9;
            filled[b] += 1;
        }
    }
    out.extend(triangles.iter().flatten().flat_map(|p| p.to_array()).map(f32::to_bits));
    out
}

/// Group 2 of the two kernels that collide with the level.
pub(super) fn layout() -> BindGroupLayoutDescriptor {
    BindGroupLayoutDescriptor::new(
        "renzora_particles:fluid:level",
        &BindGroupLayoutEntries::single(ShaderStages::COMPUTE, storage_buffer_read_only_sized(false, std::num::NonZeroU64::new(4))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Region {
        Region { min: Vec3::splat(-20.0), max: Vec3::splat(20.0) }
    }

    /// The triangles `level_run` offers a point.
    fn offered(words: &[u32], p: Vec3) -> Vec<Triangle> {
        let cell = (p * f32::from_bits(words[1])).floor().as_ivec3();
        let b = HEAD + bucket(cell, words[0]) as usize;
        let first = words[3] as usize;
        words[first + words[b] as usize..first + words[b + 1] as usize]
            .iter()
            .map(|at| std::array::from_fn(|k| Vec3::from_array(std::array::from_fn(|l| f32::from_bits(words[*at as usize + k * 3 + l])))))
            .collect()
    }

    #[test]
    fn every_triangle_within_reach_of_a_point_is_in_its_cell() {
        // Points beside a triangle, over its face, edges and corners, at every
        // size from a pebble's to a street's.
        let mut seed = 7u32;
        let mut random = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1u32 << 24) as f32
        };
        let reach = 0.12;
        let mut triangles: Vec<Triangle> = Vec::new();
        for k in 0..200 {
            let size = [0.05, 0.5, 3.0, 15.0][k % 4];
            let middle = Vec3::new(random(), random(), random()) * 16.0 - 8.0;
            triangles.push(std::array::from_fn(|_| middle + (Vec3::new(random(), random(), random()) - 0.5) * size));
        }
        let words = pack(triangles.clone(), &all(), reach);
        for t in &triangles {
            for _ in 0..50 {
                let (mut u, mut v) = (random() * 1.2 - 0.1, random() * 1.2 - 0.1);
                (u, v) = (u.clamp(0.0, 1.0), v.clamp(0.0, 1.0));
                if u + v > 1.0 {
                    (u, v) = (1.0 - u, 1.0 - v);
                }
                let on = t[0] + (t[1] - t[0]) * u + (t[2] - t[0]) * v;
                let off = (Vec3::new(random(), random(), random()) - 0.5).normalize_or_zero() * reach * 0.99 * random();
                assert!(offered(&words, on + off).contains(t), "{t:?} is missed from {}", on + off);
            }
        }
    }

    #[test]
    fn a_shape_is_closed_and_the_size_it_says() {
        let half_extents = Vec3::new(1.0, 2.0, 3.0);
        for (shape, volume, slack) in [
            (ResolvedShape::Cuboid { half_extents }, 48.0, 1e-3),
            (ResolvedShape::Sphere { radius: 2.0 }, 33.5, 0.1),
            (ResolvedShape::Cylinder { radius: 1.0, half_height: 2.0 }, 12.57, 0.05),
            (ResolvedShape::Capsule { radius: 1.0, half_height: 2.0 }, 16.76, 0.1),
        ] {
            let mut t = Vec::new();
            add_triangles(&shape, &Affine3A::IDENTITY, &all(), 0.1, &mut t);
            // Its cones to the middle, whichever way each triangle winds.
            let got: f32 = t.iter().map(|[a, b, c]| a.dot(b.cross(*c)).abs() / 6.0).sum();
            assert!((got / volume - 1.0).abs() <= slack, "{shape:?}: {got} against {volume}");
            let (min, max) = ResolvedCollider::new(shape.clone()).local_aabb();
            let b = Region::around(t.iter().flatten().copied()).unwrap();
            assert!(b.min.abs_diff_eq(min, 1e-3) && b.max.abs_diff_eq(max, 1e-3), "{shape:?}: {b:?}");
        }
    }

    #[test]
    fn a_huge_ground_and_a_dense_mesh_stay_within_bounds() {
        let r = LEVEL_REACH;
        let ground = [Vec3::new(-1e4, 0.0, -1e4), Vec3::new(1e4, 0.0, -1e4), Vec3::new(0.0, 0.0, 2e4)];
        // Five hundred slivers in one cell, which no particle may read in full.
        let sliver = |k: u32| [Vec3::ZERO, Vec3::X * 0.01, Vec3::new(0.0, 0.01, k as f32 * 1e-5)];
        let triangles = std::iter::once(ground).chain((0..500).map(sliver)).collect();
        let words = pack(triangles, &Region { min: Vec3::splat(-r), max: Vec3::splat(r) }, 0.02);
        assert!(words.len() < 8 << 20, "{} words", words.len());
        let near = offered(&words, Vec3::splat(0.001));
        assert!(near.contains(&ground), "the largest is kept");
        assert!(near.len() <= BUCKET_CAP as usize);
        assert!(offered(&words, Vec3::new(30.0, 0.01, 30.0)).contains(&ground));
        assert_eq!(pack(Vec::new(), &all(), 0.1).len(), HEAD + 65, "nothing at all is a grid too");
    }
}
