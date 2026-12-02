//! Scene queries: what a ray hits, where a moving shape first touches, and
//! what a shape held still overlaps.
//!
//! Rays are solved exactly per shape (a cylinder is hit as a true cylinder,
//! not as the prism it collides as). A shape cast advances the shape along
//! its path in safe steps, each the gap GJK measures divided by how fast the
//! path closes it, which can never step past the first touch for convex
//! shapes. A mesh is cast against triangle by triangle, only near the path.

use std::borrow::Cow;

use glam::Vec3;

use crate::engine::gjk::{closest, Convex};
use crate::engine::shape::{Aabb, Iso, Polyhedron, Shape};
use crate::engine::world::{Collider, ColliderHandle, World};

/// What a query hit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QueryHit {
    pub collider: ColliderHandle,
    /// Along the query's direction, from its origin.
    pub distance: f32,
    /// The point on the hit collider's surface.
    pub point: Vec3,
    /// The hit surface's outward normal there.
    pub normal: Vec3,
}

enum RayResult {
    Miss,
    /// The ray starts inside the shape.
    Inside,
    Hit(f32, Vec3),
}

/// A ray against a shape, in the shape's own frame.
fn ray_local(shape: &Shape, o: Vec3, d: Vec3, max: f32) -> RayResult {
    match shape {
        Shape::Sphere { radius } => ray_sphere(o, d, Vec3::ZERO, *radius, max),
        Shape::Capsule { radius, half_height } => {
            let (a, b) = (Vec3::new(0.0, -half_height, 0.0), Vec3::new(0.0, *half_height, 0.0));
            let along = o.y.clamp(-half_height, *half_height);
            if (o - Vec3::new(0.0, along, 0.0)).length_squared() <= radius * radius {
                return RayResult::Inside;
            }
            let mut best = RayResult::Miss;
            let mut keep = |r: RayResult| {
                if let RayResult::Hit(t, n) = r {
                    if !matches!(best, RayResult::Hit(bt, _) if bt <= t) {
                        best = RayResult::Hit(t, n);
                    }
                }
            };
            keep(ray_sphere(o, d, a, *radius, max));
            keep(ray_sphere(o, d, b, *radius, max));
            keep(ray_cylinder_side(o, d, *radius, *half_height, max));
            best
        }
        Shape::Cylinder { radius, half_height, .. } => {
            let inside_xz = o.x * o.x + o.z * o.z <= radius * radius;
            if inside_xz && o.y.abs() <= *half_height {
                return RayResult::Inside;
            }
            let mut best = ray_cylinder_side(o, d, *radius, *half_height, max);
            for (y, n) in [(*half_height, Vec3::Y), (-half_height, Vec3::NEG_Y)] {
                if d.y.abs() < 1e-12 || n.dot(d) >= 0.0 {
                    continue;
                }
                let t = (y - o.y) / d.y;
                if t < 0.0 || t > max {
                    continue;
                }
                let p = o + d * t;
                if p.x * p.x + p.z * p.z <= radius * radius && !matches!(best, RayResult::Hit(bt, _) if bt <= t) {
                    best = RayResult::Hit(t, n);
                }
            }
            best
        }
        Shape::Cuboid { half_extents: h, .. } => {
            if o.abs().cmple(*h).all() {
                return RayResult::Inside;
            }
            let mut tmin = 0.0f32;
            let mut tmax = max;
            let mut normal = Vec3::ZERO;
            for i in 0..3 {
                if d[i].abs() < 1e-12 {
                    if o[i].abs() > h[i] {
                        return RayResult::Miss;
                    }
                    continue;
                }
                let inv = 1.0 / d[i];
                let (mut t1, mut t2) = ((-h[i] - o[i]) * inv, (h[i] - o[i]) * inv);
                let mut sign = -1.0;
                if t1 > t2 {
                    std::mem::swap(&mut t1, &mut t2);
                    sign = 1.0;
                }
                if t1 > tmin {
                    tmin = t1;
                    normal = Vec3::ZERO;
                    normal[i] = sign;
                }
                tmax = tmax.min(t2);
                if tmin > tmax {
                    return RayResult::Miss;
                }
            }
            RayResult::Hit(tmin, normal)
        }
        Shape::Convex(p) | Shape::Cone { hull: p, .. } => ray_polyhedron(p, o, d, max),
        Shape::TriMesh(m) => match m.ray(o, d, max, false) {
            Some((t, n, _)) => RayResult::Hit(t, n),
            None => RayResult::Miss,
        },
        Shape::HalfSpace => {
            if o.y <= 0.0 {
                RayResult::Inside
            } else if d.y >= -1e-12 {
                RayResult::Miss
            } else {
                let t = -o.y / d.y;
                if t <= max {
                    RayResult::Hit(t, Vec3::Y)
                } else {
                    RayResult::Miss
                }
            }
        }
    }
}

/// How far a part reaches below a plane (`n`, offset `d`): its lowest
/// point and that point's height above the plane.
fn lowest_under(part: &Part, n: Vec3, d: f32, offset: Vec3) -> (Vec3, f32) {
    let p = part.convex(offset).support(-n) - n * part.radius;
    (p, n.dot(p) - d)
}

fn ray_sphere(o: Vec3, d: Vec3, c: Vec3, r: f32, max: f32) -> RayResult {
    let m = o - c;
    let cc = m.length_squared() - r * r;
    if cc <= 0.0 {
        return RayResult::Inside;
    }
    let b = m.dot(d);
    let dd = d.length_squared();
    let disc = b * b - dd * cc;
    if b > 0.0 || disc < 0.0 {
        return RayResult::Miss;
    }
    let t = (-b - disc.sqrt()) / dd;
    if t > max {
        return RayResult::Miss;
    }
    RayResult::Hit(t, (m + d * t).normalize_or_zero())
}

/// The curved side of a cylinder along Y, between `-hh` and `hh`.
fn ray_cylinder_side(o: Vec3, d: Vec3, r: f32, hh: f32, max: f32) -> RayResult {
    let a = d.x * d.x + d.z * d.z;
    if a < 1e-12 {
        return RayResult::Miss;
    }
    let b = o.x * d.x + o.z * d.z;
    let c = o.x * o.x + o.z * o.z - r * r;
    let disc = b * b - a * c;
    if disc < 0.0 {
        return RayResult::Miss;
    }
    let t = (-b - disc.sqrt()) / a;
    if t < 0.0 || t > max {
        return RayResult::Miss;
    }
    let p = o + d * t;
    if p.y.abs() > hh {
        return RayResult::Miss;
    }
    RayResult::Hit(t, Vec3::new(p.x, 0.0, p.z).normalize_or_zero())
}

/// A ray against a convex polyhedron, clipped face plane by face plane.
fn ray_polyhedron(p: &Polyhedron, o: Vec3, d: Vec3, max: f32) -> RayResult {
    let mut enter = 0.0f32;
    let mut exit = max;
    let mut normal: Option<Vec3> = None;
    for f in &p.faces {
        let denom = f.normal.dot(d);
        let dist = f.offset - f.normal.dot(o);
        if denom.abs() < 1e-12 {
            if dist < 0.0 {
                return RayResult::Miss;
            }
            continue;
        }
        let t = dist / denom;
        if denom < 0.0 {
            // Entering through this plane. A positive time means the origin
            // is outside it; if no plane has one, the ray starts inside.
            if t > enter {
                enter = t;
                normal = Some(f.normal);
            }
        } else {
            exit = exit.min(t);
        }
        if enter > exit {
            return RayResult::Miss;
        }
    }
    match normal {
        Some(n) => RayResult::Hit(enter, n),
        None => RayResult::Inside,
    }
}

/// A convex piece of a shape, placed in the world, with a rounding radius.
#[derive(Clone, Debug)]
struct Part<'a> {
    core: Core<'a>,
    radius: f32,
}

#[derive(Clone, Debug)]
enum Core<'a> {
    Point(Vec3),
    Segment(Vec3, Vec3),
    Poly(Cow<'a, Polyhedron>, Iso),
}

impl Part<'_> {
    fn convex(&self, offset: Vec3) -> Convex<'_> {
        match &self.core {
            Core::Point(p) => Convex::Point(*p + offset),
            Core::Segment(a, b) => Convex::Segment(*a + offset, *b + offset),
            Core::Poly(p, iso) => Convex::Poly(p, Iso::new(iso.pos + offset, iso.rot)),
        }
    }
}

/// The convex pieces of `shape` at `iso`. A mesh gives the triangles that
/// fall inside `near` (world space).
fn parts<'a>(shape: &'a Shape, iso: &Iso, near: &Aabb) -> Vec<Part<'a>> {
    match shape {
        Shape::Sphere { radius } => vec![Part { core: Core::Point(iso.pos), radius: *radius }],
        Shape::Capsule { radius, half_height } => {
            let axis = iso.rot * Vec3::Y * *half_height;
            vec![Part { core: Core::Segment(iso.pos - axis, iso.pos + axis), radius: *radius }]
        }
        Shape::Cuboid { hull, .. } | Shape::Cylinder { hull, .. } | Shape::Cone { hull, .. } => {
            vec![Part { core: Core::Poly(Cow::Borrowed(hull.as_ref()), *iso), radius: 0.0 }]
        }
        // Handled on its own by each query: it has no convex core.
        Shape::HalfSpace => Vec::new(),
        Shape::Convex(p) => vec![Part { core: Core::Poly(Cow::Borrowed(p.as_ref()), *iso), radius: 0.0 }],
        Shape::TriMesh(m) => {
            let inv = iso.inverse();
            let corners = [
                near.min,
                Vec3::new(near.max.x, near.min.y, near.min.z),
                Vec3::new(near.min.x, near.max.y, near.min.z),
                Vec3::new(near.max.x, near.max.y, near.min.z),
                Vec3::new(near.min.x, near.min.y, near.max.z),
                Vec3::new(near.max.x, near.min.y, near.max.z),
                Vec3::new(near.min.x, near.max.y, near.max.z),
                near.max,
            ];
            let local = Aabb::from_points(corners.iter().map(|c| inv.transform_point(*c)));
            let mut tris = Vec::new();
            m.query_aabb(&local, &mut tris);
            tris.into_iter()
                .map(|t| {
                    let [a, b, c] = m.triangle(t);
                    let tri = Polyhedron::triangle(iso.transform_point(a), iso.transform_point(b), iso.transform_point(c));
                    Part { core: Core::Poly(Cow::Owned(tri), Iso::IDENTITY), radius: 0.0 }
                })
                .collect()
        }
    }
}

enum CastResult {
    Miss,
    /// Already touching at the start.
    Start(Vec3),
    Hit { t: f32, point: Vec3, normal: Vec3 },
}

/// Sweep `mover` along `dir` for up to `max` against `target`, by
/// conservative advancement.
fn cast_part(mover: &Part, dir: Vec3, max: f32, target: &Part, tol: f32) -> CastResult {
    let radii = mover.radius + target.radius;
    let mut t = 0.0f32;
    let mut normal: Option<Vec3> = None;
    for _ in 0..64 {
        let c = closest(&mover.convex(dir * t), &target.convex(Vec3::ZERO));
        let gap = c.distance - radii;
        if c.distance > 1e-6 {
            normal = Some((c.a - c.b) / c.distance);
        }
        let overlapping = c.distance <= 1e-6 || gap < 0.0;
        // Only real overlap at the start counts as starting inside. A shape
        // merely touching (a character a skin's width off a wall) is a hit at
        // distance zero: were it ignored, a slide that stops just short of
        // a wall at a shallow angle would pass through it on the next sweep.
        if overlapping && t == 0.0 {
            return CastResult::Start(c.b);
        }
        let n = normal.unwrap_or(-dir);
        let closing = -dir.dot(n);
        // Touching only stops a move that pushes into the surface. Moving
        // away from it, or along it, is free: a character resting a hair from
        // one triangle of a level mesh was blocked in every direction, up
        // included, by that one triangle's contact.
        if !overlapping && gap <= tol && closing <= 1e-6 {
            return CastResult::Miss;
        }
        if overlapping || gap <= tol {
            return CastResult::Hit { t, point: c.b + n * target.radius, normal: n };
        }
        if closing <= 1e-6 {
            return CastResult::Miss;
        }
        t += (gap - tol * 0.5) / closing;
        if t > max {
            return CastResult::Miss;
        }
    }
    CastResult::Miss
}

impl World {
    /// The first collider a ray (unit `dir`) hits within `max`, of those
    /// `filter` keeps. A ray starting inside a solid hits it at distance zero
    /// unless `ignore_inside`.
    pub fn cast_ray(
        &self,
        origin: Vec3,
        dir: Vec3,
        max: f32,
        ignore_inside: bool,
        filter: impl Fn(ColliderHandle, &Collider) -> bool,
    ) -> Option<QueryHit> {
        let mut best: Option<QueryHit> = None;
        // One collider's test, returning the new search limit.
        let mut test = |index: u32, limit: f32| -> f32 {
            let Some(col) = self.colliders.at(index) else { return limit };
            let h = self.collider_handle(index);
            if !col.shape.is_unbounded() && col.aabb.ray(origin, dir, limit).is_none() || !filter(h, col) {
                return limit;
            }
            let inv = col.iso.inverse();
            let (o, d) = (inv.transform_point(origin), col.iso.rot.inverse() * dir);
            match ray_local(&col.shape, o, d, limit) {
                RayResult::Miss => limit,
                RayResult::Inside if ignore_inside => limit,
                RayResult::Inside => {
                    best = Some(QueryHit { collider: h, distance: 0.0, point: origin, normal: -dir });
                    0.0
                }
                RayResult::Hit(t, n) if t <= limit => {
                    best = Some(QueryHit { collider: h, distance: t, point: origin + dir * t, normal: col.iso.rot * n });
                    t
                }
                RayResult::Hit(..) => limit,
            }
        };
        let mut limit = max;
        for &u in self.unbounded() {
            limit = test(u, limit);
        }
        self.tree().ray(origin, dir, limit, &mut test);
        best
    }

    /// The first collider `shape`, placed at `iso` and moved along unit
    /// `dir`, touches within `max`. Something it already overlaps at the
    /// start is a hit at distance zero, or passed through with `ignore_inside`.
    pub fn cast_shape(
        &self,
        shape: &Shape,
        iso: Iso,
        dir: Vec3,
        max: f32,
        ignore_inside: bool,
        filter: impl Fn(ColliderHandle, &Collider) -> bool,
    ) -> Option<QueryHit> {
        if matches!(shape, Shape::TriMesh(_)) {
            return None;
        }
        let tol = 1e-3 * self.settings.length_unit;
        let start = shape.aabb(&iso);
        let swept = start.swept(dir * max);
        let movers = parts(shape, &iso, &swept);
        let mut best: Option<QueryHit> = None;
        let mut near = Vec::new();
        self.candidates(&swept, &mut near);
        near.sort_unstable();
        near.dedup();
        for index in near {
            let Some(col) = self.colliders.at(index) else { continue };
            let h = self.collider_handle(index);
            if !col.shape.is_unbounded() && !col.aabb.overlaps(&swept) || !filter(h, col) {
                continue;
            }
            let limit = best.map_or(max, |b| b.distance);
            let mut blocked_at_start = false;
            let mut hit: Option<(f32, Vec3, Vec3)> = None;
            if col.shape.is_unbounded() {
                // A half-space: the mover's lowest point against its plane.
                let n = col.iso.rot * Vec3::Y;
                let d = n.dot(col.iso.pos);
                for mover in &movers {
                    let (low, gap) = lowest_under(mover, n, d, Vec3::ZERO);
                    if gap < 0.0 {
                        blocked_at_start = true;
                        hit = Some((0.0, low, -dir));
                        continue;
                    }
                    let closing = -dir.dot(n);
                    if closing <= 1e-9 {
                        continue;
                    }
                    let t = gap / closing;
                    if t <= limit && hit.is_none_or(|(bt, _, _)| t < bt) {
                        hit = Some((t, low + dir * t, n));
                    }
                }
            }
            if blocked_at_start && ignore_inside {
                continue;
            }
            // Starting inside is decided per part, not per collider. A
            // model's merged collider is one trimesh of the whole level, and
            // skipping all of it because the mover touched one triangle let a
            // character resting on a street fall through the entire level,
            // or, without `ignore_inside`, blocked it in every direction.
            // Only the parts it already overlaps are passed through; every
            // other triangle still stops it.
            for target in parts(&col.shape, &col.iso, &swept) {
                let mut inside: Option<Vec3> = None;
                let mut nearest: Option<(f32, Vec3, Vec3)> = None;
                for mover in &movers {
                    match cast_part(mover, dir, limit, &target, tol) {
                        CastResult::Miss => {}
                        CastResult::Start(p) => inside = Some(p),
                        CastResult::Hit { t, point, normal } => {
                            if nearest.is_none_or(|(bt, _, _)| t < bt) {
                                nearest = Some((t, point, normal));
                            }
                        }
                    }
                }
                let found = match inside {
                    Some(_) if ignore_inside => None,
                    Some(p) => Some((0.0, p, -dir)),
                    None => nearest,
                };
                if let Some((t, point, normal)) = found {
                    if hit.is_none_or(|(bt, _, _)| t < bt) {
                        hit = Some((t, point, normal));
                    }
                }
            }
            if let Some((t, point, normal)) = hit {
                if t <= limit {
                    best = Some(QueryHit { collider: h, distance: t, point, normal });
                }
            }
        }
        best
    }

    /// Every collider `shape` at `iso` overlaps, of those `filter` keeps.
    pub fn overlap(&self, shape: &Shape, iso: Iso, filter: impl Fn(ColliderHandle, &Collider) -> bool) -> Vec<ColliderHandle> {
        let bounds = shape.aabb(&iso);
        let mine = parts(shape, &iso, &bounds);
        let mut out = Vec::new();
        let mut near = Vec::new();
        self.candidates(&bounds, &mut near);
        near.sort_unstable();
        near.dedup();
        for index in near {
            let Some(col) = self.colliders.at(index) else { continue };
            let h = self.collider_handle(index);
            if !col.shape.is_unbounded() && !col.aabb.overlaps(&bounds) || !filter(h, col) {
                continue;
            }
            let touching = if col.shape.is_unbounded() {
                let n = col.iso.rot * Vec3::Y;
                let d = n.dot(col.iso.pos);
                mine.iter().any(|m| lowest_under(m, n, d, Vec3::ZERO).1 <= 0.0)
            } else {
                parts(&col.shape, &col.iso, &bounds).iter().any(|theirs| {
                    mine.iter().any(|m| {
                        let c = closest(&m.convex(Vec3::ZERO), &theirs.convex(Vec3::ZERO));
                        c.distance - m.radius - theirs.radius <= 0.0
                    })
                })
            };
            if touching {
                out.push(h);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::world::{ColliderDesc, WorldSettings};
    use glam::Quat;

    fn world_with(shape: Shape, iso: Iso) -> World {
        let mut w = World::new(WorldSettings::default());
        w.add_collider(ColliderDesc { local: iso, ..ColliderDesc::new(shape) }, None);
        w
    }

    #[test]
    fn rays_hit_each_shape_at_its_surface() {
        for (shape, expect) in [
            (Shape::sphere(1.0), 4.0),
            (Shape::cuboid(Vec3::splat(1.0)), 4.0),
            (Shape::capsule(1.0, 2.0), 4.0),
            (Shape::cylinder(1.0, 2.0), 4.0),
            (Shape::convex(Polyhedron::cuboid(Vec3::splat(1.0))), 4.0),
        ] {
            let w = world_with(shape.clone(), Iso::IDENTITY);
            let hit = w.cast_ray(Vec3::new(-5.0, 0.0, 0.0), Vec3::X, 100.0, false, |_, _| true).expect("hit");
            assert!((hit.distance - expect).abs() < 1e-4, "{shape:?}: {hit:?}");
            assert!((hit.normal - Vec3::NEG_X).length() < 1e-4, "{shape:?}: {hit:?}");
        }
    }

    #[test]
    fn a_ray_down_hits_a_turned_box_on_its_top() {
        let w = world_with(Shape::cuboid(Vec3::new(2.0, 0.5, 2.0)), Iso::new(Vec3::ZERO, Quat::from_rotation_y(0.7)));
        let hit = w.cast_ray(Vec3::new(0.3, 5.0, 0.2), Vec3::NEG_Y, 100.0, false, |_, _| true).unwrap();
        assert!((hit.distance - 4.5).abs() < 1e-4);
        assert!(hit.normal.y > 0.999);
    }

    #[test]
    fn a_ray_inside_hits_at_zero_unless_ignored() {
        let w = world_with(Shape::cuboid(Vec3::splat(1.0)), Iso::IDENTITY);
        assert_eq!(w.cast_ray(Vec3::ZERO, Vec3::X, 10.0, false, |_, _| true).unwrap().distance, 0.0);
        assert!(w.cast_ray(Vec3::ZERO, Vec3::X, 10.0, true, |_, _| true).is_none());
    }

    #[test]
    fn a_sphere_cast_stops_at_the_wall() {
        let w = world_with(Shape::cuboid(Vec3::new(0.5, 5.0, 5.0)), Iso::from_pos(Vec3::new(5.0, 0.0, 0.0)));
        let hit = w.cast_shape(&Shape::sphere(0.5), Iso::IDENTITY, Vec3::X, 20.0, false, |_, _| true).unwrap();
        assert!((hit.distance - 4.0).abs() < 0.01, "{hit:?}");
        assert!((hit.normal - Vec3::NEG_X).length() < 1e-3);
        assert!((hit.point.x - 4.5).abs() < 0.01);
    }

    #[test]
    fn a_level_trimesh_still_blocks_where_the_mover_is_not_already_inside() {
        // One trimesh holding a floor and a wall, as a model's merged collider
        // does: the capsule touches the floor at the start, and must still be
        // stopped by the wall, and still land on the floor when moving down.
        let v = vec![
            Vec3::new(-10.0, 0.0, -10.0),
            Vec3::new(10.0, 0.0, -10.0),
            Vec3::new(10.0, 0.0, 10.0),
            Vec3::new(-10.0, 0.0, 10.0),
            Vec3::new(2.0, 0.0, -10.0),
            Vec3::new(2.0, 0.0, 10.0),
            Vec3::new(2.0, 4.0, 10.0),
            Vec3::new(2.0, 4.0, -10.0),
        ];
        let tris = vec![[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7]];
        let w = world_with(Shape::trimesh(v, tris), Iso::IDENTITY);
        let cap = Shape::capsule(0.3, 0.5);
        // A skin's width above it, as a character controller holds itself.
        let resting = Iso::from_pos(Vec3::new(0.0, 0.802, 0.0));
        let hit = w.cast_shape(&cap, resting, Vec3::X, 5.0, true, |_, _| true).expect("meets the wall");
        assert!((hit.distance - 1.7).abs() < 0.01, "{hit:?}");
        // Slightly sunk into the floor: moving down is ignored (already
        // inside that triangle), moving sideways still finds the wall.
        let sunk = Iso::from_pos(Vec3::new(0.0, 0.79, 0.0));
        let side = w.cast_shape(&cap, sunk, Vec3::X, 5.0, true, |_, _| true).expect("meets the wall");
        assert!((side.distance - 1.7).abs() < 0.01, "{side:?}");
        // Without ignoring the start, the touched floor blocks at zero.
        let solid = w.cast_shape(&cap, sunk, Vec3::X, 5.0, false, |_, _| true).unwrap();
        assert_eq!(solid.distance, 0.0);
        // Exactly touching the floor: up and along are free (along still
        // meets the wall), and only down is stopped at once.
        let touching = Iso::from_pos(Vec3::new(0.0, 0.8, 0.0));
        assert!(w.cast_shape(&cap, touching, Vec3::Y, 2.0, false, |_, _| true).is_none());
        let along = w.cast_shape(&cap, touching, Vec3::X, 5.0, false, |_, _| true).expect("meets the wall");
        assert!((along.distance - 1.7).abs() < 0.01, "{along:?}");
        let down = w.cast_shape(&cap, touching, Vec3::NEG_Y, 1.0, false, |_, _| true).expect("stands on it");
        assert!(down.distance < 1e-3, "{down:?}");
    }

    #[test]
    fn a_box_cast_along_a_floor_it_rests_on_passes_when_ignoring_the_start() {
        let w = world_with(Shape::cuboid(Vec3::new(10.0, 0.5, 10.0)), Iso::from_pos(Vec3::new(0.0, -0.5, 0.0)));
        let cube = Shape::cuboid(Vec3::splat(0.5));
        let resting = Iso::from_pos(Vec3::new(0.0, 0.499, 0.0));
        assert_eq!(w.cast_shape(&cube, resting, Vec3::X, 5.0, false, |_, _| true).unwrap().distance, 0.0);
        assert!(w.cast_shape(&cube, resting, Vec3::X, 5.0, true, |_, _| true).is_none());
    }

    #[test]
    fn a_capsule_cast_along_the_floor_meets_the_wall() {
        let mut w = World::new(WorldSettings::default());
        w.add_collider(
            ColliderDesc { local: Iso::from_pos(Vec3::new(0.0, -0.5, 0.0)), ..ColliderDesc::new(Shape::cuboid(Vec3::new(10.0, 0.5, 10.0))) },
            None,
        );
        w.add_collider(
            ColliderDesc { local: Iso::from_pos(Vec3::new(2.0, 2.0, 0.0)), ..ColliderDesc::new(Shape::cuboid(Vec3::new(0.5, 2.0, 10.0))) },
            None,
        );
        let cap = Shape::capsule(0.3, 0.5);
        // Resting a skin's width above the floor, moving along it into the wall.
        let start = Iso::from_pos(Vec3::new(0.0, 0.802, 0.0));
        let dir = Vec3::new(1.0, 0.0, 0.5).normalize();
        let hit = w.cast_shape(&cap, start, dir, 5.0, true, |_, _| true).expect("meets the wall");
        let reach = (1.5 - 0.3) / dir.x;
        assert!((hit.distance - reach).abs() < 0.01, "{hit:?} want {reach}");
        assert!((hit.normal - Vec3::NEG_X).length() < 1e-3, "{hit:?}");
    }

    /// The sweep that once fell through: a capsule a hair above a wide floor,
    /// moving down and along it. GJK built a flat tetrahedron here and took
    /// it for overlap.
    #[test]
    fn a_capsule_a_hair_above_a_wide_floor_still_hits_it() {
        let mut w = World::new(WorldSettings::default());
        w.add_collider(
            ColliderDesc { local: Iso::from_pos(Vec3::new(0.0, -0.5, 0.0)), ..ColliderDesc::new(Shape::cuboid(Vec3::new(10.0, 0.5, 10.0))) },
            None,
        );
        let cap = Shape::capsule(0.3, 0.5);
        let dir = Vec3::new(0.1, -0.05, 0.05).normalize();
        for x in 0..40 {
            let start = Iso::from_pos(Vec3::new(x as f32 * 0.1 + 0.0384293, 0.80131567, x as f32 * 0.05 + 0.0192147));
            let hit = w.cast_shape(&cap, start, dir, 0.125, true, |_, _| true);
            let hit = hit.unwrap_or_else(|| panic!("fell through at step {x}"));
            assert!(hit.normal.y > 0.99 && hit.distance < 0.01, "{hit:?}");
        }
    }

    #[test]
    fn overlap_finds_what_it_touches() {
        let w = world_with(Shape::sphere(1.0), Iso::from_pos(Vec3::new(1.5, 0.0, 0.0)));
        assert_eq!(w.overlap(&Shape::cuboid(Vec3::splat(0.6)), Iso::IDENTITY, |_, _| true).len(), 1);
        assert!(w.overlap(&Shape::cuboid(Vec3::splat(0.4)), Iso::IDENTITY, |_, _| true).is_empty());
    }
}
