//! Collision shapes, their bounds and their mass.
//!
//! Every shape the engine can hand a backend maps onto one of these. A box and
//! a cylinder are also kept as a [`Polyhedron`], because the contact code
//! treats every flat-sided convex shape the same way (separating axes and face
//! clipping), and a cylinder that collides as a many-sided prism rests on its
//! cap with a full ring of contact points instead of one wobbling point.

use std::f32::consts::PI;
use std::sync::Arc;

use glam::{Mat3, Quat, Vec2, Vec3};

use crate::engine::trimesh::TriMesh;

/// A rigid placement: rotate, then move.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Iso {
    pub pos: Vec3,
    pub rot: Quat,
}

impl Iso {
    pub const IDENTITY: Self = Self { pos: Vec3::ZERO, rot: Quat::IDENTITY };

    pub const fn new(pos: Vec3, rot: Quat) -> Self {
        Self { pos, rot }
    }

    pub fn from_pos(pos: Vec3) -> Self {
        Self { pos, rot: Quat::IDENTITY }
    }

    pub fn transform_point(&self, p: Vec3) -> Vec3 {
        self.pos + self.rot * p
    }

    pub fn inverse_transform_point(&self, p: Vec3) -> Vec3 {
        self.rot.inverse() * (p - self.pos)
    }

    pub fn inverse(&self) -> Self {
        let inv = self.rot.inverse();
        Self { pos: inv * -self.pos, rot: inv }
    }

    /// `self` applied after `local`: a child placed at `local` inside `self`.
    pub fn mul(&self, local: &Iso) -> Iso {
        Iso { pos: self.transform_point(local.pos), rot: (self.rot * local.rot).normalize() }
    }
}

/// An axis-aligned box in world space.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
}

impl Aabb {
    pub const EMPTY: Self = Self { min: Vec3::splat(f32::MAX), max: Vec3::splat(f32::MIN) };

    pub fn new(min: Vec3, max: Vec3) -> Self {
        Self { min, max }
    }

    pub fn from_points(points: impl IntoIterator<Item = Vec3>) -> Self {
        let mut a = Self::EMPTY;
        for p in points {
            a.min = a.min.min(p);
            a.max = a.max.max(p);
        }
        a
    }

    pub fn overlaps(&self, other: &Aabb) -> bool {
        self.min.cmple(other.max).all() && other.min.cmple(self.max).all()
    }

    pub fn union(&self, other: &Aabb) -> Aabb {
        Aabb { min: self.min.min(other.min), max: self.max.max(other.max) }
    }

    pub fn grown(&self, margin: f32) -> Aabb {
        Aabb { min: self.min - Vec3::splat(margin), max: self.max + Vec3::splat(margin) }
    }

    pub fn center(&self) -> Vec3 {
        (self.min + self.max) * 0.5
    }

    pub fn half_extents(&self) -> Vec3 {
        (self.max - self.min) * 0.5
    }

    pub fn is_valid(&self) -> bool {
        self.min.cmple(self.max).all()
    }

    /// The box swept along `delta`, for a cast.
    pub fn swept(&self, delta: Vec3) -> Aabb {
        let moved = Aabb { min: self.min + delta, max: self.max + delta };
        self.union(&moved)
    }

    /// Where a ray from `origin` along `dir` enters the box, within `max`.
    /// `Some(0.0)` when it starts inside.
    pub fn ray(&self, origin: Vec3, dir: Vec3, max: f32) -> Option<f32> {
        let mut tmin = 0.0f32;
        let mut tmax = max;
        for i in 0..3 {
            let (o, d, lo, hi) = (origin[i], dir[i], self.min[i], self.max[i]);
            if d.abs() < 1e-12 {
                if o < lo || o > hi {
                    return None;
                }
                continue;
            }
            let inv = 1.0 / d;
            let (mut t1, mut t2) = ((lo - o) * inv, (hi - o) * inv);
            if t1 > t2 {
                std::mem::swap(&mut t1, &mut t2);
            }
            tmin = tmin.max(t1);
            tmax = tmax.min(t2);
            if tmin > tmax {
                return None;
            }
        }
        Some(tmin)
    }
}

/// One face of a [`Polyhedron`]: its outward normal, its plane offset
/// (`dot(normal, p) == offset` on the face), and its corners counter-clockwise
/// seen from outside.
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub normal: Vec3,
    pub offset: f32,
    pub vertices: Vec<u32>,
}

/// An edge of a [`Polyhedron`] and the two faces that meet at it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edge {
    pub a: u32,
    pub b: u32,
    pub face_a: u32,
    pub face_b: u32,
}

/// A convex solid with flat faces, in its own local space.
#[derive(Clone, Debug, PartialEq)]
pub struct Polyhedron {
    pub vertices: Vec<Vec3>,
    pub faces: Vec<Face>,
    pub edges: Vec<Edge>,
    pub centroid: Vec3,
}

impl Polyhedron {
    /// Build from corner positions and faces given as corner loops. Each loop
    /// is turned to face outward (away from the centroid), so a caller need
    /// not get the winding right.
    pub fn new(vertices: Vec<Vec3>, loops: Vec<Vec<u32>>) -> Self {
        let centroid = vertices.iter().copied().sum::<Vec3>() / vertices.len().max(1) as f32;
        let mut faces = Vec::with_capacity(loops.len());
        for mut l in loops {
            let mut n = newell(&vertices, &l);
            let first = vertices[l[0] as usize];
            if n.dot(first - centroid) < 0.0 {
                l.reverse();
                n = -n;
            }
            let normal = n.normalize_or_zero();
            faces.push(Face { normal, offset: normal.dot(first), vertices: l });
        }
        let edges = edges_of(&faces);
        Self { vertices, faces, edges, centroid }
    }

    /// A box of `half_extents` centred on the origin.
    pub fn cuboid(half_extents: Vec3) -> Self {
        let h = half_extents;
        let v = |x: f32, y: f32, z: f32| Vec3::new(x * h.x, y * h.y, z * h.z);
        let vertices = vec![
            v(-1.0, -1.0, -1.0),
            v(1.0, -1.0, -1.0),
            v(1.0, 1.0, -1.0),
            v(-1.0, 1.0, -1.0),
            v(-1.0, -1.0, 1.0),
            v(1.0, -1.0, 1.0),
            v(1.0, 1.0, 1.0),
            v(-1.0, 1.0, 1.0),
        ];
        let loops = vec![
            vec![0, 3, 2, 1],
            vec![4, 5, 6, 7],
            vec![0, 1, 5, 4],
            vec![3, 7, 6, 2],
            vec![0, 4, 7, 3],
            vec![1, 2, 6, 5],
        ];
        Self::new(vertices, loops)
    }

    /// A convex polygon in the XY plane, extruded `half_depth` either way
    /// along Z: what a 2D shape becomes in the planar world.
    pub fn prism_z(points: &[Vec2], half_depth: f32) -> Self {
        let n = points.len() as u32;
        let mut vertices = Vec::with_capacity(points.len() * 2);
        for p in points {
            vertices.push(p.extend(-half_depth));
        }
        for p in points {
            vertices.push(p.extend(half_depth));
        }
        let mut loops = vec![(0..n).collect::<Vec<_>>(), (n..2 * n).collect::<Vec<_>>()];
        for i in 0..n {
            let j = (i + 1) % n;
            loops.push(vec![i, j, j + n, i + n]);
        }
        Self::new(vertices, loops)
    }

    /// A cylinder along Y as a `sides`-sided prism.
    pub fn cylinder(radius: f32, half_height: f32, sides: u32) -> Self {
        let mut vertices = Vec::with_capacity(sides as usize * 2);
        for y in [-half_height, half_height] {
            for i in 0..sides {
                let a = i as f32 / sides as f32 * 2.0 * PI;
                vertices.push(Vec3::new(a.cos() * radius, y, a.sin() * radius));
            }
        }
        let mut loops = vec![(0..sides).collect::<Vec<_>>(), (sides..2 * sides).collect::<Vec<_>>()];
        for i in 0..sides {
            let j = (i + 1) % sides;
            loops.push(vec![i, j, j + sides, i + sides]);
        }
        Self::new(vertices, loops)
    }

    /// A cone along Y as a `sides`-sided pyramid, base at `-half_height`.
    pub fn cone(radius: f32, half_height: f32, sides: u32) -> Self {
        let mut vertices = Vec::with_capacity(sides as usize + 1);
        for i in 0..sides {
            let a = i as f32 / sides as f32 * 2.0 * PI;
            vertices.push(Vec3::new(a.cos() * radius, -half_height, a.sin() * radius));
        }
        vertices.push(Vec3::new(0.0, half_height, 0.0));
        let tip = sides;
        let mut loops = vec![(0..sides).collect::<Vec<_>>()];
        for i in 0..sides {
            loops.push(vec![i, (i + 1) % sides, tip]);
        }
        Self::new(vertices, loops)
    }

    /// One triangle, as a flat solid with a front face only. A trimesh is
    /// solid from its front: what reaches a triangle from behind passes.
    pub fn triangle(a: Vec3, b: Vec3, c: Vec3) -> Self {
        let n = (b - a).cross(c - a).normalize_or_zero();
        let faces = vec![Face { normal: n, offset: n.dot(a), vertices: vec![0, 1, 2] }];
        let edges = vec![
            Edge { a: 0, b: 1, face_a: 0, face_b: 0 },
            Edge { a: 1, b: 2, face_a: 0, face_b: 0 },
            Edge { a: 2, b: 0, face_a: 0, face_b: 0 },
        ];
        Self { vertices: vec![a, b, c], faces, edges, centroid: (a + b + c) / 3.0 }
    }

    /// True for a one-sided triangle, which separating-axis tests treat
    /// differently (its edges have no second face to bound their Gauss map).
    pub fn is_flat(&self) -> bool {
        self.faces.len() == 1
    }

    /// The corner furthest along `dir`, in local space.
    pub fn support(&self, dir: Vec3) -> Vec3 {
        let mut best = self.vertices[0];
        let mut best_d = best.dot(dir);
        for v in &self.vertices[1..] {
            let d = v.dot(dir);
            if d > best_d {
                best_d = d;
                best = *v;
            }
        }
        best
    }

    /// Volume, centre of mass and inertia tensor about that centre, at unit
    /// density, by splitting the solid into tetrahedra from its centroid.
    pub fn mass_properties(&self) -> (f32, Vec3, Mat3) {
        let o = self.centroid;
        let mut volume = 0.0;
        let mut center = Vec3::ZERO;
        let mut tets = Vec::new();
        for f in &self.faces {
            let v0 = self.vertices[f.vertices[0] as usize];
            for i in 1..f.vertices.len().saturating_sub(1) {
                let v1 = self.vertices[f.vertices[i] as usize];
                let v2 = self.vertices[f.vertices[i + 1] as usize];
                let vol = (v0 - o).dot((v1 - o).cross(v2 - o)) / 6.0;
                volume += vol;
                center += vol * (o + v0 + v1 + v2) / 4.0;
                tets.push((v0, v1, v2, vol));
            }
        }
        if volume <= 1e-9 {
            return (0.0, o, Mat3::ZERO);
        }
        center /= volume;
        // Each tetrahedron's covariance about `center`, summed, then turned
        // into an inertia tensor.
        let mut cov = Mat3::ZERO;
        for (v0, v1, v2, vol) in tets {
            let p = [o - center, v0 - center, v1 - center, v2 - center];
            let s: Vec3 = p.iter().copied().sum();
            let mut c = Mat3::ZERO;
            for col in 0..3 {
                for row in 0..3 {
                    let mut sum = 0.0;
                    for q in &p {
                        sum += q[row] * q[col];
                    }
                    let v = (sum + s[row] * s[col]) * vol / 20.0;
                    c.col_mut(col)[row] = v;
                }
            }
            cov += c;
        }
        let trace = cov.x_axis.x + cov.y_axis.y + cov.z_axis.z;
        let inertia = Mat3::from_diagonal(Vec3::splat(trace)) - cov;
        (volume, center, inertia)
    }
}

/// A face normal by Newell's method: robust for slightly non-planar loops.
fn newell(vertices: &[Vec3], l: &[u32]) -> Vec3 {
    let mut n = Vec3::ZERO;
    for i in 0..l.len() {
        let a = vertices[l[i] as usize];
        let b = vertices[l[(i + 1) % l.len()] as usize];
        n.x += (a.y - b.y) * (a.z + b.z);
        n.y += (a.z - b.z) * (a.x + b.x);
        n.z += (a.x - b.x) * (a.y + b.y);
    }
    n
}

/// Pair every directed face edge with its twin to list each edge once, with
/// both faces it borders.
fn edges_of(faces: &[Face]) -> Vec<Edge> {
    let mut directed = std::collections::HashMap::new();
    for (fi, f) in faces.iter().enumerate() {
        for i in 0..f.vertices.len() {
            let a = f.vertices[i];
            let b = f.vertices[(i + 1) % f.vertices.len()];
            directed.insert((a, b), fi as u32);
        }
    }
    let mut edges = Vec::new();
    for (&(a, b), &fa) in &directed {
        if a < b {
            let fb = directed.get(&(b, a)).copied().unwrap_or(fa);
            edges.push(Edge { a, b, face_a: fa, face_b: fb });
        }
    }
    edges.sort_by_key(|e| (e.a, e.b));
    edges
}

/// What a collider collides as.
#[derive(Clone, Debug)]
pub enum Shape {
    Sphere { radius: f32 },
    /// Along local Y; `half_height` is the straight part, not counting the caps.
    Capsule { radius: f32, half_height: f32 },
    Cuboid { half_extents: Vec3, hull: Arc<Polyhedron> },
    /// Along local Y. Collides as a many-sided prism; casts hit the true cylinder.
    Cylinder { radius: f32, half_height: f32, hull: Arc<Polyhedron> },
    Convex(Arc<Polyhedron>),
    TriMesh(Arc<TriMesh>),
    /// Along local Y, base at `-half_height`, tip at `+half_height`.
    /// Collides as a many-sided pyramid.
    Cone { radius: f32, half_height: f32, hull: Arc<Polyhedron> },
    /// Everything below the plane through the local origin with normal
    /// local +Y: an endless floor. Static only; it has no bounds and no mass.
    HalfSpace,
}

/// How many sides a cylinder's collision prism has.
const CYLINDER_SIDES: u32 = 20;

impl Shape {
    pub fn sphere(radius: f32) -> Self {
        Self::Sphere { radius: radius.max(1e-4) }
    }

    pub fn capsule(radius: f32, half_height: f32) -> Self {
        Self::Capsule { radius: radius.max(1e-4), half_height: half_height.max(0.0) }
    }

    pub fn cuboid(half_extents: Vec3) -> Self {
        let h = half_extents.max(Vec3::splat(1e-4));
        Self::Cuboid { half_extents: h, hull: Arc::new(Polyhedron::cuboid(h)) }
    }

    pub fn cylinder(radius: f32, half_height: f32) -> Self {
        let (r, h) = (radius.max(1e-4), half_height.max(1e-4));
        Self::Cylinder { radius: r, half_height: h, hull: Arc::new(Polyhedron::cylinder(r, h, CYLINDER_SIDES)) }
    }

    pub fn cone(radius: f32, half_height: f32) -> Self {
        let (r, h) = (radius.max(1e-4), half_height.max(1e-4));
        Self::Cone { radius: r, half_height: h, hull: Arc::new(Polyhedron::cone(r, h, CYLINDER_SIDES)) }
    }

    /// True for a shape with no bounds, kept out of the broad phase's tree.
    pub fn is_unbounded(&self) -> bool {
        matches!(self, Shape::HalfSpace)
    }

    pub fn convex(poly: Polyhedron) -> Self {
        Self::Convex(Arc::new(poly))
    }

    pub fn trimesh(vertices: Vec<Vec3>, indices: Vec<[u32; 3]>) -> Self {
        Self::TriMesh(Arc::new(TriMesh::new(vertices, indices)))
    }

    /// The same shape `scale` times larger on each axis. Round shapes cannot
    /// stretch unevenly, so they take the largest scale of the axes that
    /// define them.
    pub fn scaled(&self, scale: Vec3) -> Shape {
        let s = scale.abs();
        if (s - Vec3::ONE).abs().max_element() < 1e-6 {
            return self.clone();
        }
        match self {
            Shape::Sphere { radius } => Shape::sphere(radius * s.max_element()),
            Shape::Capsule { radius, half_height } => Shape::capsule(radius * s.x.max(s.z), half_height * s.y),
            Shape::Cuboid { half_extents, .. } => Shape::cuboid(*half_extents * s),
            Shape::Cylinder { radius, half_height, .. } => Shape::cylinder(radius * s.x.max(s.z), half_height * s.y),
            Shape::Convex(p) => {
                let vertices: Vec<Vec3> = p.vertices.iter().map(|v| *v * s).collect();
                let loops = p.faces.iter().map(|f| f.vertices.clone()).collect();
                Shape::convex(Polyhedron::new(vertices, loops))
            }
            Shape::TriMesh(m) => Shape::trimesh(m.vertices.iter().map(|v| *v * s).collect(), m.indices.clone()),
            Shape::Cone { radius, half_height, .. } => Shape::cone(radius * s.x.max(s.z), half_height * s.y),
            Shape::HalfSpace => Shape::HalfSpace,
        }
    }

    /// The bounds of the shape placed at `iso`.
    pub fn aabb(&self, iso: &Iso) -> Aabb {
        match self {
            Shape::Sphere { radius } => Aabb::new(iso.pos - Vec3::splat(*radius), iso.pos + Vec3::splat(*radius)),
            Shape::Capsule { radius, half_height } => {
                let axis = iso.rot * Vec3::Y * *half_height;
                let (a, b) = (iso.pos - axis, iso.pos + axis);
                Aabb::new(a.min(b) - Vec3::splat(*radius), a.max(b) + Vec3::splat(*radius))
            }
            Shape::Cuboid { half_extents, .. } => {
                let h = Mat3::from_quat(iso.rot).abs() * *half_extents;
                Aabb::new(iso.pos - h, iso.pos + h)
            }
            Shape::Cylinder { radius, half_height, .. } => {
                // The box round the two cap discs.
                let axis = iso.rot * Vec3::Y;
                let ext = Vec3::new(
                    (1.0 - axis.x * axis.x).max(0.0).sqrt(),
                    (1.0 - axis.y * axis.y).max(0.0).sqrt(),
                    (1.0 - axis.z * axis.z).max(0.0).sqrt(),
                ) * *radius
                    + (axis * *half_height).abs();
                Aabb::new(iso.pos - ext, iso.pos + ext)
            }
            Shape::Convex(p) | Shape::Cone { hull: p, .. } => {
                Aabb::from_points(p.vertices.iter().map(|v| iso.transform_point(*v)))
            }
            Shape::HalfSpace => Aabb::new(Vec3::splat(-1e30), Vec3::splat(1e30)),
            Shape::TriMesh(m) => {
                let l = m.aabb();
                let c = iso.transform_point(l.center());
                let h = Mat3::from_quat(iso.rot).abs() * l.half_extents();
                Aabb::new(c - h, c + h)
            }
        }
    }

    /// Volume, local centre of mass and inertia about that centre, at unit
    /// density. A trimesh has no inside, so it weighs as its bounding box.
    pub fn mass_properties(&self) -> (f32, Vec3, Mat3) {
        match self {
            Shape::Sphere { radius } => {
                let v = 4.0 / 3.0 * PI * radius.powi(3);
                (v, Vec3::ZERO, Mat3::from_diagonal(Vec3::splat(0.4 * v * radius * radius)))
            }
            Shape::Capsule { radius: r, half_height: hh } => {
                let h = 2.0 * hh;
                let cyl_m = PI * r * r * h;
                let hemi_m = 2.0 / 3.0 * PI * r.powi(3);
                let v = cyl_m + 2.0 * hemi_m;
                let iy = cyl_m * r * r / 2.0 + 2.0 * hemi_m * 0.4 * r * r;
                let ix = cyl_m * (h * h / 12.0 + r * r / 4.0)
                    + 2.0 * hemi_m * (0.4 * r * r + h * h / 4.0 + 3.0 * h * r / 8.0);
                (v, Vec3::ZERO, Mat3::from_diagonal(Vec3::new(ix, iy, ix)))
            }
            Shape::Cuboid { half_extents: e, .. } => {
                let s = *e * 2.0;
                let v = s.x * s.y * s.z;
                let i = Vec3::new(s.y * s.y + s.z * s.z, s.x * s.x + s.z * s.z, s.x * s.x + s.y * s.y) * v / 12.0;
                (v, Vec3::ZERO, Mat3::from_diagonal(i))
            }
            Shape::Cylinder { radius: r, half_height: hh, .. } => {
                let h = 2.0 * hh;
                let v = PI * r * r * h;
                let ix = v * (3.0 * r * r + h * h) / 12.0;
                (v, Vec3::ZERO, Mat3::from_diagonal(Vec3::new(ix, v * r * r / 2.0, ix)))
            }
            Shape::Convex(p) | Shape::Cone { hull: p, .. } => p.mass_properties(),
            Shape::TriMesh(m) => Shape::cuboid(m.aabb().half_extents()).mass_properties(),
            Shape::HalfSpace => (0.0, Vec3::ZERO, Mat3::ZERO),
        }
    }
}

/// Inertia `inertia` (about a part's own centre) moved to be about a point
/// `offset` away, turned by `rot` first: the parallel-axis theorem.
pub fn shift_inertia(inertia: Mat3, rot: Quat, mass: f32, offset: Vec3) -> Mat3 {
    let r = Mat3::from_quat(rot);
    let turned = r * inertia * r.transpose();
    let d2 = offset.length_squared();
    let outer = Mat3::from_cols(offset * offset.x, offset * offset.y, offset * offset.z);
    turned + (Mat3::from_diagonal(Vec3::splat(d2)) - outer) * mass
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cuboid_hull_has_six_faces_and_twelve_edges() {
        let p = Polyhedron::cuboid(Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(p.faces.len(), 6);
        assert_eq!(p.edges.len(), 12);
        for f in &p.faces {
            assert!((f.normal.length() - 1.0).abs() < 1e-5);
            for &v in &f.vertices {
                assert!((f.normal.dot(p.vertices[v as usize]) - f.offset).abs() < 1e-5);
            }
        }
        // Every face points away from the centre.
        assert!(p.faces.iter().all(|f| f.offset > 0.0));
    }

    #[test]
    fn a_polyhedron_box_weighs_like_the_analytic_one() {
        let e = Vec3::new(0.5, 1.0, 1.5);
        let (v, c, i) = Polyhedron::cuboid(e).mass_properties();
        let (va, _, ia) = Shape::cuboid(e).mass_properties();
        assert!((v - va).abs() < 1e-4, "{v} {va}");
        assert!(c.length() < 1e-5);
        for k in 0..3 {
            assert!((i.col(k)[k] - ia.col(k)[k]).abs() < 1e-3, "{i} {ia}");
        }
    }

    #[test]
    fn a_turned_box_has_a_wider_aabb() {
        let s = Shape::cuboid(Vec3::new(1.0, 0.1, 0.1));
        let a = s.aabb(&Iso::new(Vec3::ZERO, Quat::from_rotation_z(PI / 2.0)));
        assert!((a.max.y - 1.0).abs() < 1e-5 && (a.max.x - 0.1).abs() < 1e-5, "{a:?}");
    }

    #[test]
    fn a_ray_enters_a_box_at_its_face() {
        let a = Aabb::new(Vec3::splat(-1.0), Vec3::splat(1.0));
        assert_eq!(a.ray(Vec3::new(-5.0, 0.0, 0.0), Vec3::X, 10.0), Some(4.0));
        assert_eq!(a.ray(Vec3::new(-5.0, 2.0, 0.0), Vec3::X, 10.0), None);
        assert_eq!(a.ray(Vec3::ZERO, Vec3::X, 10.0), Some(0.0));
    }
}
