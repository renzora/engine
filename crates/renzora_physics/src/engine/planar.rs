//! 2D shapes, for a planar world.
//!
//! The 2D world is the 3D one with every body locked to the XY plane
//! ([`crate::engine::WorldSettings::planar`]), so a 2D shape is a 3D shape whose
//! cross-section in that plane is the 2D one: a rectangle is a box, a
//! polygon is a prism. A circle is a capsule lying along Z, whose
//! cross-section is an exact circle, so a ball rolls smoothly instead of
//! bumping over the corners a many-sided prism would have.
//!
//! The depth of each solid only has to be large next to how far shapes
//! overlap, so each takes one comparable to its own size; it never shows,
//! because nothing moves along Z.

use glam::{Quat, Vec2, Vec3};

use crate::engine::shape::{Iso, Polyhedron, Shape};

/// Sides on each round end of a 2D capsule's prism.
const CAPSULE_ARC_SIDES: u32 = 8;

/// A 2D shape as its solid and that solid's placement in the collider.
pub type PlanarPart = (Shape, Iso);

fn half_depth(extent: f32) -> f32 {
    extent.max(1e-3)
}

pub fn rectangle(half: Vec2) -> PlanarPart {
    let h = half.abs().max(Vec2::splat(1e-4));
    (Shape::cuboid(h.extend(half_depth(h.max_element()))), Iso::IDENTITY)
}

pub fn circle(radius: f32) -> PlanarPart {
    let r = radius.abs().max(1e-4);
    // A capsule's axis is its Y; turn it onto Z.
    (Shape::capsule(r, half_depth(r)), Iso::new(Vec3::ZERO, Quat::from_rotation_x(std::f32::consts::FRAC_PI_2)))
}

/// A capsule standing along Y: `half_height` is its straight part.
pub fn capsule(radius: f32, half_height: f32) -> PlanarPart {
    let r = radius.abs().max(1e-4);
    let hh = half_height.abs();
    let mut points = Vec::with_capacity(2 * (CAPSULE_ARC_SIDES as usize + 1));
    for (cy, start) in [(hh, 0.0f32), (-hh, std::f32::consts::PI)] {
        for i in 0..=CAPSULE_ARC_SIDES {
            let a = start + i as f32 / CAPSULE_ARC_SIDES as f32 * std::f32::consts::PI;
            points.push(Vec2::new(a.cos() * r, cy + a.sin() * r));
        }
    }
    (Shape::convex(Polyhedron::prism_z(&points, half_depth(r + hh))), Iso::IDENTITY)
}

/// A polygon as one prism if it is convex, or as one per triangle of an
/// ear-clipped split if it is not (a prism of a concave outline would not
/// be convex, and every contact routine here needs convex pieces).
pub fn polygon(points: &[Vec2]) -> Vec<PlanarPart> {
    let mut pts: Vec<Vec2> = Vec::with_capacity(points.len());
    for p in points {
        if pts.last().is_none_or(|q: &Vec2| q.distance_squared(*p) > 1e-10) {
            pts.push(*p);
        }
    }
    while pts.len() > 1 && pts[0].distance_squared(pts[pts.len() - 1]) <= 1e-10 {
        pts.pop();
    }
    if pts.len() < 3 {
        return Vec::new();
    }
    if signed_area(&pts) < 0.0 {
        pts.reverse();
    }
    let extent = pts.iter().fold(0.0f32, |m, p| m.max(p.abs().max_element()));
    let depth = half_depth(extent);
    if is_convex(&pts) {
        return vec![(Shape::convex(Polyhedron::prism_z(&pts, depth)), Iso::IDENTITY)];
    }
    ear_clip(&pts)
        .into_iter()
        .map(|t| (Shape::convex(Polyhedron::prism_z(&t, depth)), Iso::IDENTITY))
        .collect()
}

/// A straight edge from `a` to `b`: ground drawn as a line, the side of a
/// level. Collides as a thin bar `half_thickness` either side of the line.
pub fn segment(a: Vec2, b: Vec2, half_thickness: f32) -> Option<PlanarPart> {
    let d = b - a;
    let len = d.length();
    if len < 1e-6 {
        return None;
    }
    let half = Vec2::new(len * 0.5, half_thickness.max(1e-4));
    let (shape, _) = rectangle(half);
    let mid = (a + b) * 0.5;
    Some((shape, Iso::new(mid.extend(0.0), Quat::from_rotation_z(d.y.atan2(d.x)))))
}

/// A chain of edges through `points`, closed back to the first when
/// `closed`: terrain outlines, the walls of a cave.
pub fn polyline(points: &[Vec2], closed: bool, half_thickness: f32) -> Vec<PlanarPart> {
    let n = points.len();
    let count = if closed { n } else { n.saturating_sub(1) };
    (0..count).filter_map(|i| segment(points[i], points[(i + 1) % n], half_thickness)).collect()
}

fn signed_area(p: &[Vec2]) -> f32 {
    let mut a = 0.0;
    for i in 0..p.len() {
        a += p[i].perp_dot(p[(i + 1) % p.len()]);
    }
    a * 0.5
}

fn is_convex(p: &[Vec2]) -> bool {
    let n = p.len();
    (0..n).all(|i| {
        let (a, b, c) = (p[i], p[(i + 1) % n], p[(i + 2) % n]);
        (b - a).perp_dot(c - b) >= -1e-9
    })
}

/// Triangles of a counter-clockwise simple polygon.
fn ear_clip(p: &[Vec2]) -> Vec<[Vec2; 3]> {
    let mut idx: Vec<usize> = (0..p.len()).collect();
    let mut out = Vec::with_capacity(p.len() - 2);
    let mut guard = 0;
    while idx.len() > 3 && guard < p.len() * p.len() {
        guard += 1;
        let n = idx.len();
        let mut clipped = false;
        for i in 0..n {
            let (ia, ib, ic) = (idx[(i + n - 1) % n], idx[i], idx[(i + 1) % n]);
            let (a, b, c) = (p[ia], p[ib], p[ic]);
            if (b - a).perp_dot(c - b) <= 1e-12 {
                continue;
            }
            let inside = idx.iter().any(|&j| j != ia && j != ib && j != ic && in_triangle(p[j], a, b, c));
            if inside {
                continue;
            }
            out.push([a, b, c]);
            idx.remove(i);
            clipped = true;
            break;
        }
        if !clipped {
            break;
        }
    }
    if idx.len() == 3 {
        out.push([p[idx[0]], p[idx[1]], p[idx[2]]]);
    }
    out
}

fn in_triangle(p: Vec2, a: Vec2, b: Vec2, c: Vec2) -> bool {
    let d1 = (b - a).perp_dot(p - a);
    let d2 = (c - b).perp_dot(p - b);
    let d3 = (a - c).perp_dot(p - c);
    d1 >= 0.0 && d2 >= 0.0 && d3 >= 0.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::world::{BodyDesc, ColliderDesc, World, WorldSettings};

    #[test]
    fn a_concave_l_splits_into_triangles() {
        let l = [
            Vec2::new(0.0, 0.0),
            Vec2::new(2.0, 0.0),
            Vec2::new(2.0, 1.0),
            Vec2::new(1.0, 1.0),
            Vec2::new(1.0, 2.0),
            Vec2::new(0.0, 2.0),
        ];
        let parts = polygon(&l);
        assert_eq!(parts.len(), 4);
        let square = [Vec2::ZERO, Vec2::X, Vec2::ONE, Vec2::Y];
        assert_eq!(polygon(&square).len(), 1);
    }

    #[test]
    fn a_2d_ball_rolls_down_a_slope() {
        let mut w = World::new(WorldSettings { planar: true, ..Default::default() });
        let (slope, _) = rectangle(Vec2::new(10.0, 0.5));
        w.add_collider(ColliderDesc { local: Iso::new(Vec3::ZERO, Quat::from_rotation_z(-0.3)), ..ColliderDesc::new(slope) }, None);
        let b = w.add_body(BodyDesc { iso: Iso::from_pos(Vec3::new(-3.0, 2.5, 0.0)), mass: 1.0, ..Default::default() });
        let (ball, local) = circle(0.5);
        w.add_collider(ColliderDesc { local, ..ColliderDesc::new(ball) }, Some(b));
        for _ in 0..120 {
            w.step(1.0 / 60.0);
        }
        let body = w.body(b).unwrap();
        assert!(body.iso().pos.x > -1.0, "rolled downhill: {:?}", body.iso().pos);
        assert!(body.angvel().z < -0.5, "and turned as it rolled: {:?}", body.angvel());
        assert_eq!(body.iso().pos.z, 0.0);
    }
}
