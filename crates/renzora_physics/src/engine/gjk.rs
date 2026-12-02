//! Closest points between two convex shapes: the GJK algorithm.
//!
//! Every convex shape here is described by its support function, the point
//! furthest along a direction. GJK walks a simplex of the shapes' Minkowski
//! difference toward the origin; the closest point of that difference to the
//! origin is the pair of closest points of the shapes. Spheres and capsules
//! enter as their core (a point or a segment), so their radius is added after:
//! that keeps GJK in its well-conditioned case, two shapes apart, almost
//! always.

use glam::Vec3;

use crate::engine::shape::{Iso, Polyhedron};

/// A convex shape GJK can query, in world space.
#[derive(Clone, Copy, Debug)]
pub enum Convex<'a> {
    Point(Vec3),
    Segment(Vec3, Vec3),
    Poly(&'a Polyhedron, Iso),
}

impl Convex<'_> {
    pub fn support(&self, d: Vec3) -> Vec3 {
        match *self {
            Convex::Point(p) => p,
            Convex::Segment(a, b) => {
                if a.dot(d) >= b.dot(d) {
                    a
                } else {
                    b
                }
            }
            Convex::Poly(p, iso) => iso.transform_point(p.support(iso.rot.inverse() * d)),
        }
    }

    /// Any point inside the shape, to start the search from.
    fn center(&self) -> Vec3 {
        match *self {
            Convex::Point(p) => p,
            Convex::Segment(a, b) => (a + b) * 0.5,
            Convex::Poly(p, iso) => iso.transform_point(p.centroid),
        }
    }
}

/// The result of [`closest`]: the gap between the shapes and the point on
/// each that bounds it. `distance == 0` means they overlap, and the points
/// are then only approximate.
#[derive(Clone, Copy, Debug)]
pub struct ClosestPoints {
    pub distance: f32,
    pub a: Vec3,
    pub b: Vec3,
}

#[derive(Clone, Copy, Debug)]
struct Vertex {
    /// `a - b`, a point of the Minkowski difference.
    w: Vec3,
    a: Vec3,
    b: Vec3,
}

fn support(a: &Convex, b: &Convex, d: Vec3) -> Vertex {
    let pa = a.support(d);
    let pb = b.support(-d);
    Vertex { w: pa - pb, a: pa, b: pb }
}

/// Up to four simplex vertices, on the stack: GJK runs for nearly every
/// round-shape contact every step, and a heap simplex per iteration was most
/// of its cost.
#[derive(Clone, Copy, Debug)]
struct Simplex {
    v: [Vertex; 4],
    len: usize,
}

impl Simplex {
    fn of(vs: &[Vertex]) -> Self {
        let zero = Vertex { w: Vec3::ZERO, a: Vec3::ZERO, b: Vec3::ZERO };
        let mut v = [zero; 4];
        v[..vs.len()].copy_from_slice(vs);
        Self { v, len: vs.len() }
    }

    fn as_slice(&self) -> &[Vertex] {
        &self.v[..self.len]
    }
}

/// The closest points between `a` and `b`.
pub fn closest(a: &Convex, b: &Convex) -> ClosestPoints {
    let mut dir = a.center() - b.center();
    if dir.length_squared() < 1e-12 {
        dir = Vec3::X;
    }
    let first = support(a, b, -dir);
    let mut simplex = Simplex::of(&[first]);
    let mut best = first;
    for _ in 0..64 {
        let (v, reduced) = closest_on_simplex(simplex.as_slice());
        simplex = reduced;
        best = v;
        let vv = v.w.length_squared();
        if vv < 1e-14 || simplex.len == 4 {
            return ClosestPoints { distance: 0.0, a: v.a, b: v.b };
        }
        let w = support(a, b, -v.w);
        // No further progress toward the origin: `v` is the answer.
        if vv - v.w.dot(w.w) <= 1e-6 * vv.max(1e-12) {
            break;
        }
        if simplex.as_slice().iter().any(|s| (s.w - w.w).length_squared() < 1e-12) {
            break;
        }
        simplex.v[simplex.len] = w;
        simplex.len += 1;
    }
    ClosestPoints { distance: best.w.length(), a: best.a, b: best.b }
}

/// The point of the simplex closest to the origin, as a blended vertex
/// (carrying the matching points on each shape), and the simplex cut down to
/// the vertices that point depends on. A full tetrahedron is returned only
/// when it encloses the origin.
fn closest_on_simplex(s: &[Vertex]) -> (Vertex, Simplex) {
    match s.len() {
        1 => (s[0], Simplex::of(s)),
        2 => closest_on_segment(s[0], s[1]),
        3 => closest_on_triangle(s[0], s[1], s[2]),
        _ => closest_on_tetrahedron(s[0], s[1], s[2], s[3]),
    }
}

fn blend(vs: &[(Vertex, f32)]) -> Vertex {
    let mut out = Vertex { w: Vec3::ZERO, a: Vec3::ZERO, b: Vec3::ZERO };
    for (v, t) in vs {
        out.w += v.w * *t;
        out.a += v.a * *t;
        out.b += v.b * *t;
    }
    out
}

fn closest_on_segment(p: Vertex, q: Vertex) -> (Vertex, Simplex) {
    let d = q.w - p.w;
    let dd = d.length_squared();
    if dd < 1e-14 {
        return (p, Simplex::of(&[p]));
    }
    let t = -p.w.dot(d) / dd;
    if t <= 0.0 {
        (p, Simplex::of(&[p]))
    } else if t >= 1.0 {
        (q, Simplex::of(&[q]))
    } else {
        (blend(&[(p, 1.0 - t), (q, t)]), Simplex::of(&[p, q]))
    }
}

/// Ericson's closest point on a triangle to a point (here the origin), by
/// Voronoi region.
fn closest_on_triangle(a: Vertex, b: Vertex, c: Vertex) -> (Vertex, Simplex) {
    let ab = b.w - a.w;
    let ac = c.w - a.w;
    let ap = -a.w;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return (a, Simplex::of(&[a]));
    }
    let bp = -b.w;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return (b, Simplex::of(&[b]));
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let t = d1 / (d1 - d3);
        return (blend(&[(a, 1.0 - t), (b, t)]), Simplex::of(&[a, b]));
    }
    let cp = -c.w;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return (c, Simplex::of(&[c]));
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let t = d2 / (d2 - d6);
        return (blend(&[(a, 1.0 - t), (c, t)]), Simplex::of(&[a, c]));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let t = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return (blend(&[(b, 1.0 - t), (c, t)]), Simplex::of(&[b, c]));
    }
    let sum = va + vb + vc;
    if sum.abs() < 1e-20 {
        return closest_on_segment(a, b);
    }
    let denom = 1.0 / sum;
    let v = vb * denom;
    let w = vc * denom;
    (blend(&[(a, 1.0 - v - w), (b, v), (c, w)]), Simplex::of(&[a, b, c]))
}

fn closest_on_tetrahedron(a: Vertex, b: Vertex, c: Vertex, d: Vertex) -> (Vertex, Simplex) {
    let faces = [(a, b, c, d), (a, c, d, b), (a, d, b, c), (b, d, c, a)];
    // A flat tetrahedron (all four points on one plane, as they are when
    // a shape lies along a flat face) encloses nothing. Its sign tests below
    // read zero and would claim the origin is inside, reporting two shapes a
    // millimetre apart as overlapping: a sweep then ignores the floor it is
    // sliding along and falls through. Take its nearest face instead.
    let volume = (b.w - a.w).dot((c.w - a.w).cross(d.w - a.w));
    let scale = [b.w - a.w, c.w - a.w, d.w - a.w].iter().map(|e| e.length()).fold(0.0f32, f32::max);
    if volume.abs() <= 1e-6 * scale.powi(3).max(1e-12) {
        return faces
            .iter()
            .map(|&(p, q, r, _)| closest_on_triangle(p, q, r))
            .min_by(|x, y| x.0.w.length_squared().total_cmp(&y.0.w.length_squared()))
            .unwrap_or_else(|| (a, Simplex::of(&[a])));
    }
    // The origin is outside a face when it is on the other side of that face
    // from the fourth vertex.
    let outside = |p: Vec3, q: Vec3, r: Vec3, s: Vec3| {
        let n = (q - p).cross(r - p);
        let sign_o = (-p).dot(n);
        let sign_s = (s - p).dot(n);
        sign_o * sign_s < 0.0
    };
    let mut best: Option<(Vertex, Simplex, f32)> = None;
    let mut any_outside = false;
    for (p, q, r, s) in faces {
        if outside(p.w, q.w, r.w, s.w) {
            any_outside = true;
            let (v, set) = closest_on_triangle(p, q, r);
            let d2 = v.w.length_squared();
            if best.as_ref().is_none_or(|b| d2 < b.2) {
                best = Some((v, set, d2));
            }
        }
    }
    match best {
        Some((v, set, _)) if any_outside => (v, set),
        // Inside every face: the origin is enclosed and the shapes overlap.
        _ => (blend(&[(a, 0.25), (b, 0.25), (c, 0.25), (d, 0.25)]), Simplex::of(&[a, b, c, d])),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Quat;

    #[test]
    fn two_boxes_apart_are_the_gap_between_their_faces() {
        let p = Polyhedron::cuboid(Vec3::splat(0.5));
        let a = Convex::Poly(&p, Iso::from_pos(Vec3::ZERO));
        let b = Convex::Poly(&p, Iso::from_pos(Vec3::new(3.0, 0.2, 0.0)));
        let c = closest(&a, &b);
        assert!((c.distance - 2.0).abs() < 1e-4, "{c:?}");
        assert!((c.a.x - 0.5).abs() < 1e-4 && (c.b.x - 2.5).abs() < 1e-4);
    }

    #[test]
    fn a_point_inside_a_box_overlaps_it() {
        let p = Polyhedron::cuboid(Vec3::splat(1.0));
        let c = closest(&Convex::Point(Vec3::new(0.3, -0.2, 0.1)), &Convex::Poly(&p, Iso::IDENTITY));
        assert_eq!(c.distance, 0.0);
    }

    #[test]
    fn a_segment_beside_a_turned_box() {
        let p = Polyhedron::cuboid(Vec3::splat(1.0));
        let iso = Iso::new(Vec3::ZERO, Quat::from_rotation_y(std::f32::consts::FRAC_PI_4));
        let seg = Convex::Segment(Vec3::new(3.0, -1.0, 0.0), Vec3::new(3.0, 1.0, 0.0));
        let c = closest(&seg, &Convex::Poly(&p, iso));
        // The box's corner reaches sqrt(2) along X.
        assert!((c.distance - (3.0 - 2.0f32.sqrt())).abs() < 1e-3, "{c:?}");
    }

    #[test]
    fn point_to_segment_distance() {
        let c = closest(&Convex::Point(Vec3::new(0.0, 2.0, 0.0)), &Convex::Segment(Vec3::new(-1.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0)));
        assert!((c.distance - 2.0).abs() < 1e-5);
        assert!(c.b.length() < 1e-5);
    }
}
