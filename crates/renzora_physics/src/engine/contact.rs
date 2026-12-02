//! Contact generation: where two shapes touch, and which way to push them.
//!
//! Shapes fall into two kinds. **Round** ones (a sphere, a capsule) are a
//! core (a point or a segment) plus a radius: their contacts come from the
//! closest points of the cores. **Flat** ones (a box, a cylinder's prism, a
//! convex hull, a mesh triangle) are polyhedra: two of them meet along the
//! separating axis with the least overlap, found by testing face normals and
//! edge pairs, and the contact patch is the face of one clipped against the
//! face of the other. That clipping is what gives a box resting on the floor
//! four corners of contact instead of a single rocking point, which is the
//! difference between a stack that stands and one that wanders.
//!
//! Contacts are made a little before shapes touch (`margin`), with a positive
//! separation. The solver lets such a contact close the gap this step but not
//! pull: that is what keeps fast bodies from sinking in before they are seen.

use glam::Vec3;

use crate::engine::gjk::{closest, Convex};
use crate::engine::shape::{Iso, Polyhedron, Shape};
use crate::engine::trimesh::TriMesh;

/// Most points a manifold keeps. Four corners hold any flat face steady.
pub const MAX_POINTS: usize = 4;

/// One point of contact.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContactPoint {
    /// World position, midway between the two surfaces.
    pub point: Vec3,
    /// Gap along the normal: negative when overlapping.
    pub separation: f32,
}

/// Contact points that share one normal.
#[derive(Clone, Debug, PartialEq)]
pub struct Manifold {
    /// Unit normal from shape A toward shape B: the way B is pushed.
    pub normal: Vec3,
    pub points: Vec<ContactPoint>,
}

/// What told two polyhedra apart, or held them together, last time they were
/// tested: a face of either (by index) or a pair of edges, and the
/// separation along it. Kept on the pair between steps (Box3D's
/// `b3SATCache`). Two boxes that last met on a face usually still meet on
/// it, so when that face gives about the same separation again its contact
/// is clipped straight away, skipping the other eleven faces and the
/// hundred-odd edge pairs of a full search; and when it now shows them
/// apart, they are apart.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SatCache {
    /// One of the `SAT_` kinds below; zero (the default) for nothing yet.
    kind: u8,
    /// Byte-sized so the cache costs a pair eight bytes, which keeps a pair
    /// in two cache lines (see `world::pairs`); a hull with more faces or
    /// edges than that simply goes uncached.
    i: u8,
    j: u8,
    /// In tenths of a millimetre (clamped to about three metres either way):
    /// it is only ever asked whether it moved by more than `SAT_SLOP`.
    separation: i16,
}

const SAT_FACE_A: u8 = 1;
const SAT_FACE_B: u8 = 2;
const SAT_EDGE: u8 = 3;
/// How much a cached face's separation may change before the full search
/// runs again. Box3D allows its linear slop, 5 mm; here that let a tumbling
/// box keep resting on a face it was rolling off for long enough that a
/// settling 4000-body heap took 21 s to sleep instead of 12. At 1 mm it
/// sleeps at about 15 s and nearly all of the saving remains.
const SAT_SLOP: f32 = 0.001;

impl SatCache {
    fn set(&mut self, kind: u8, i: usize, j: usize, separation: f32) {
        *self = match (u8::try_from(i), u8::try_from(j)) {
            (Ok(i), Ok(j)) => SatCache { kind, i, j, separation: Self::pack(separation) },
            _ => SatCache::default(),
        };
    }

    fn pack(separation: f32) -> i16 {
        (separation * 10_000.0).round().clamp(i16::MIN as f32, i16::MAX as f32) as i16
    }

    /// Whether `separation` is within `SAT_SLOP` of the cached one, and it
    /// becomes the cached one either way.
    fn steady(&mut self, separation: f32) -> bool {
        let before = self.separation as f32 / 10_000.0;
        self.separation = Self::pack(separation);
        (separation - before).abs() < SAT_SLOP
    }
}

/// A shape placed in the world, in the form the contact code works on.
enum Geom<'a> {
    Round { a: Vec3, b: Vec3, radius: f32 },
    Poly { poly: &'a Polyhedron, iso: Iso },
}

fn geom<'a>(shape: &'a Shape, iso: &Iso) -> Option<Geom<'a>> {
    Some(match shape {
        Shape::Sphere { radius } => Geom::Round { a: iso.pos, b: iso.pos, radius: *radius },
        Shape::Capsule { radius, half_height } => {
            let axis = iso.rot * Vec3::Y * *half_height;
            Geom::Round { a: iso.pos - axis, b: iso.pos + axis, radius: *radius }
        }
        Shape::Cuboid { hull, .. } | Shape::Cylinder { hull, .. } | Shape::Cone { hull, .. } => {
            Geom::Poly { poly: hull, iso: *iso }
        }
        Shape::Convex(p) => Geom::Poly { poly: p, iso: *iso },
        Shape::TriMesh(_) | Shape::HalfSpace => return None,
    })
}

/// A sphere (centre `c`, radius `r`) against a box of `half` extents at
/// `iso`, by the closest point on the box. The normal points from the
/// sphere toward the box.
fn sphere_box(c: Vec3, r: f32, half: Vec3, iso: &Iso, margin: f32) -> Option<Manifold> {
    let local = iso.inverse_transform_point(c);
    let clamped = local.clamp(-half, half);
    let d = local - clamped;
    let dist = d.length();
    let (out_local, surface_local, sep) = if dist > 1e-6 {
        (d / dist, clamped, dist - r)
    } else {
        // The centre is inside: out through the nearest face.
        let depth = half - local.abs();
        let axis = if depth.x <= depth.y && depth.x <= depth.z {
            0
        } else if depth.y <= depth.z {
            1
        } else {
            2
        };
        let mut n = Vec3::ZERO;
        n[axis] = if local[axis] >= 0.0 { 1.0 } else { -1.0 };
        let mut s = local;
        s[axis] = n[axis] * half[axis];
        (n, s, -depth[axis] - r)
    };
    if sep > margin {
        return None;
    }
    // `out` runs from the box toward the sphere.
    let out = iso.rot * out_local;
    let surface = iso.transform_point(surface_local);
    Some(Manifold { normal: -out, points: vec![ContactPoint { point: surface + out * (sep * 0.5), separation: sep }] })
}

/// A shape against the half-space at `plane` (normal its +Y), the normal
/// pointing out of the half-space toward the shape.
fn halfspace_vs(plane: &Iso, shape: &Shape, iso: &Iso, margin: f32) -> Option<Manifold> {
    let n = plane.rot * Vec3::Y;
    let d = n.dot(plane.pos);
    let mut points = Vec::new();
    match geom(shape, iso)? {
        Geom::Round { a, b, radius } => {
            let ends: &[Vec3] = if a == b { &[a] } else { &[a, b] };
            for &p in ends {
                let s = n.dot(p) - d - radius;
                if s <= margin {
                    points.push(ContactPoint { point: p - n * (radius + s * 0.5), separation: s });
                }
            }
        }
        Geom::Poly { poly, iso } => {
            for v in &poly.vertices {
                let p = iso.transform_point(*v);
                let s = n.dot(p) - d;
                if s <= margin {
                    points.push(ContactPoint { point: p - n * (s * 0.5), separation: s });
                }
            }
            reduce(&mut points, n);
        }
    }
    (!points.is_empty()).then_some(Manifold { normal: n, points })
}

/// Every manifold between shape `a` at `iso_a` and shape `b` at `iso_b` with
/// a gap under `margin`. A mesh can give several, one per distinct normal.
pub fn collide(a: &Shape, iso_a: &Iso, b: &Shape, iso_b: &Iso, margin: f32, out: &mut Vec<Manifold>) {
    collide_cached(a, iso_a, b, iso_b, margin, out, &mut SatCache::default());
}

/// [`collide`], with what the pair learned last time it was tested (see
/// [`SatCache`]), kept up to date for next time.
pub fn collide_cached(
    a: &Shape,
    iso_a: &Iso,
    b: &Shape,
    iso_b: &Iso,
    margin: f32,
    out: &mut Vec<Manifold>,
    cache: &mut SatCache,
) {
    out.clear();
    match (a, b) {
        (Shape::HalfSpace, Shape::HalfSpace) | (Shape::HalfSpace, Shape::TriMesh(_)) | (Shape::TriMesh(_), Shape::HalfSpace) => {}
        (Shape::HalfSpace, _) => out.extend(halfspace_vs(iso_a, b, iso_b, margin)),
        (_, Shape::HalfSpace) => out.extend(halfspace_vs(iso_b, a, iso_a, margin).map(flip)),
        // The commonest pair in a pile, solved exactly and without GJK.
        (Shape::Sphere { radius }, Shape::Cuboid { half_extents, .. }) => {
            out.extend(sphere_box(iso_a.pos, *radius, *half_extents, iso_b, margin));
        }
        (Shape::Cuboid { half_extents, .. }, Shape::Sphere { radius }) => {
            out.extend(sphere_box(iso_b.pos, *radius, *half_extents, iso_a, margin).map(flip));
        }
        (Shape::TriMesh(_), Shape::TriMesh(_)) => {}
        (Shape::TriMesh(m), _) => mesh_vs(m, iso_a, b, iso_b, margin, out),
        (_, Shape::TriMesh(m)) => {
            mesh_vs(m, iso_b, a, iso_a, margin, out);
            for m in out.iter_mut() {
                m.normal = -m.normal;
            }
        }
        _ => {
            let (Some(ga), Some(gb)) = (geom(a, iso_a), geom(b, iso_b)) else { return };
            if let Some(m) = collide_geoms(&ga, &gb, margin, cache) {
                out.push(m);
            }
        }
    }
}

fn collide_geoms(a: &Geom, b: &Geom, margin: f32, cache: &mut SatCache) -> Option<Manifold> {
    match (a, b) {
        (Geom::Round { a: a0, b: a1, radius: ra }, Geom::Round { a: b0, b: b1, radius: rb }) => {
            round_round(*a0, *a1, *ra, *b0, *b1, *rb, margin)
        }
        (Geom::Round { a: a0, b: a1, radius }, Geom::Poly { poly, iso }) => {
            round_poly(*a0, *a1, *radius, poly, iso, margin)
        }
        (Geom::Poly { poly, iso }, Geom::Round { a: b0, b: b1, radius }) => {
            round_poly(*b0, *b1, *radius, poly, iso, margin).map(flip)
        }
        (Geom::Poly { poly: pa, iso: ia }, Geom::Poly { poly: pb, iso: ib }) => poly_poly(pa, ia, pb, ib, margin, cache),
    }
}

fn flip(mut m: Manifold) -> Manifold {
    m.normal = -m.normal;
    m
}

/// The other shape against each triangle of a mesh near it. Manifolds that
/// share a normal (a box across two triangles of one flat floor) are merged
/// so the floor holds it with one patch, not a pile of overlapping ones.
/// Normals point from the mesh toward the other shape.
fn mesh_vs(mesh: &TriMesh, mesh_iso: &Iso, other: &Shape, other_iso: &Iso, margin: f32, out: &mut Vec<Manifold>) {
    let Some(g) = geom(other, other_iso) else { return };
    let world = other.aabb(other_iso).grown(margin);
    // The other shape's box in the mesh's own space.
    let inv = mesh_iso.inverse();
    let corners = [
        Vec3::new(world.min.x, world.min.y, world.min.z),
        Vec3::new(world.max.x, world.min.y, world.min.z),
        Vec3::new(world.min.x, world.max.y, world.min.z),
        Vec3::new(world.max.x, world.max.y, world.min.z),
        Vec3::new(world.min.x, world.min.y, world.max.z),
        Vec3::new(world.max.x, world.min.y, world.max.z),
        Vec3::new(world.min.x, world.max.y, world.max.z),
        Vec3::new(world.max.x, world.max.y, world.max.z),
    ];
    let local = crate::engine::shape::Aabb::from_points(corners.iter().map(|c| inv.transform_point(*c)));
    let mut tris = Vec::new();
    mesh.query_aabb(&local, &mut tris);
    // Triangle order decides which manifold a normal merges into; sorted, it
    // is the same on every run.
    tris.sort_unstable();
    for t in tris {
        let [p0, p1, p2] = mesh.triangle(t);
        let tri = Polyhedron::triangle(mesh_iso.transform_point(p0), mesh_iso.transform_point(p1), mesh_iso.transform_point(p2));
        let tg = Geom::Poly { poly: &tri, iso: Iso::IDENTITY };
        // A pair keeps one cache, and a mesh pair meets many triangles.
        let Some(mut m) = collide_geoms(&tg, &g, margin, &mut SatCache::default()) else { continue };
        if m.points.is_empty() {
            continue;
        }
        correct_internal_edge(mesh, t, &tri, &mut m);
        match out.iter_mut().find(|e| e.normal.dot(m.normal) > 0.995) {
            Some(existing) => {
                existing.points.extend(m.points);
                reduce(&mut existing.points, existing.normal);
            }
            None => out.push(m),
        }
    }
}

/// A shape sliding across a mesh floor touches each triangle's edges as it
/// crosses them, and an edge contact's normal tilts toward the edge: the shape
/// is kicked up and sideways at every seam, a ghost bump in a surface that is
/// flat. Across an edge that is flat or a valley the true surface has no
/// such kink, so the normal is put back on the face. Only a convex edge (a
/// real corner the shape can catch on) keeps its tilted normal.
fn correct_internal_edge(mesh: &TriMesh, t: u32, tri: &Polyhedron, m: &mut Manifold) {
    let face = tri.faces[0].normal;
    if m.normal.dot(face) > 0.9999 {
        return;
    }
    let deepest = m.points.iter().min_by(|a, b| a.separation.total_cmp(&b.separation)).map(|p| p.point);
    let Some(p) = deepest else { return };
    let v = &tri.vertices;
    let mut nearest = (0usize, f32::MAX);
    for e in 0..3 {
        let (a, b) = (v[e], v[(e + 1) % 3]);
        let ab = b - a;
        let s = ((p - a).dot(ab) / ab.length_squared().max(1e-12)).clamp(0.0, 1.0);
        let d = (a + ab * s - p).length_squared();
        if d < nearest.1 {
            nearest = (e, d);
        }
    }
    if !mesh.edge_convex(t, nearest.0) {
        let cos = m.normal.dot(face).max(0.1);
        m.normal = face;
        for q in m.points.iter_mut() {
            q.separation *= cos;
        }
    }
}

/// Closest points between segments `p1..q1` and `p2..q2` (Ericson), as the
/// points on each.
pub fn closest_segments(p1: Vec3, q1: Vec3, p2: Vec3, q2: Vec3) -> (Vec3, Vec3) {
    let d1 = q1 - p1;
    let d2 = q2 - p2;
    let r = p1 - p2;
    let a = d1.dot(d1);
    let e = d2.dot(d2);
    let f = d2.dot(r);
    let (s, t);
    if a <= 1e-12 && e <= 1e-12 {
        return (p1, p2);
    }
    if a <= 1e-12 {
        s = 0.0;
        t = (f / e).clamp(0.0, 1.0);
    } else {
        let c = d1.dot(r);
        if e <= 1e-12 {
            t = 0.0;
            s = (-c / a).clamp(0.0, 1.0);
        } else {
            let b = d1.dot(d2);
            let denom = a * e - b * b;
            let mut s0 = if denom > 1e-12 { ((b * f - c * e) / denom).clamp(0.0, 1.0) } else { 0.0 };
            let mut t0 = (b * s0 + f) / e;
            if t0 < 0.0 {
                t0 = 0.0;
                s0 = (-c / a).clamp(0.0, 1.0);
            } else if t0 > 1.0 {
                t0 = 1.0;
                s0 = ((b - c) / a).clamp(0.0, 1.0);
            }
            s = s0;
            t = t0;
        }
    }
    (p1 + d1 * s, p2 + d2 * t)
}

/// Any unit vector square to `n`.
pub fn perpendicular(n: Vec3) -> Vec3 {
    if n.x.abs() < 0.57 {
        Vec3::new(0.0, n.z, -n.y).normalize()
    } else {
        Vec3::new(n.y, -n.x, 0.0).normalize()
    }
}

fn round_round(a0: Vec3, a1: Vec3, ra: f32, b0: Vec3, b1: Vec3, rb: f32, margin: f32) -> Option<Manifold> {
    let (pa, pb) = closest_segments(a0, a1, b0, b1);
    let d = pb - pa;
    let dist = d.length();
    let sep = dist - ra - rb;
    if sep > margin {
        return None;
    }
    let normal = if dist > 1e-6 {
        d / dist
    } else {
        // Cores crossing: push apart square to A's segment, or up.
        let axis = a1 - a0;
        if axis.length_squared() > 1e-10 {
            perpendicular(axis.normalize())
        } else {
            Vec3::Y
        }
    };
    let mut points = Vec::with_capacity(2);
    // Two capsules lying side by side touch along a line: hold them at both
    // ends of where their segments overlap, or the top one rolls.
    let (da, db) = (a1 - a0, b1 - b0);
    if da.length_squared() > 1e-8 && db.length_squared() > 1e-8 {
        let (ua, ub) = (da.normalize(), db.normalize());
        if ua.cross(ub).length() < 0.05 {
            let len = da.length();
            let t0 = (b0 - a0).dot(ua).clamp(0.0, len);
            let t1 = (b1 - a0).dot(ua).clamp(0.0, len);
            let (lo, hi) = (t0.min(t1), t0.max(t1));
            if hi - lo > 1e-3 {
                for t in [lo, hi] {
                    let qa = a0 + ua * t;
                    let qb = b0 + ub * (qa - b0).dot(ub).clamp(0.0, db.length());
                    let s = (qb - qa).dot(normal) - ra - rb;
                    points.push(ContactPoint { point: qa + normal * (ra + s * 0.5), separation: s });
                }
                return Some(Manifold { normal, points });
            }
        }
    }
    points.push(ContactPoint { point: pa + normal * (ra + sep * 0.5), separation: sep });
    Some(Manifold { normal, points })
}

/// A polyhedron's faces in world space: normal and plane offset.
fn world_faces(poly: &Polyhedron, iso: &Iso) -> Vec<(Vec3, f32)> {
    poly.faces
        .iter()
        .map(|f| {
            let n = iso.rot * f.normal;
            (n, f.offset + n.dot(iso.pos))
        })
        .collect()
}

/// A round shape (core `a0..a1`, radius `r`) against a polyhedron. The
/// normal points from the round shape toward the polyhedron.
fn round_poly(a0: Vec3, a1: Vec3, r: f32, poly: &Polyhedron, iso: &Iso, margin: f32) -> Option<Manifold> {
    let faces = world_faces(poly, iso);
    let core = if (a1 - a0).length_squared() < 1e-12 { Convex::Point(a0) } else { Convex::Segment(a0, a1) };
    // A triangle is solid from its front only.
    if poly.is_flat() {
        let (n, o) = faces[0];
        let mid = (a0 + a1) * 0.5;
        if n.dot(mid) - o < -r * 0.5 {
            return None;
        }
    }
    let c = closest(&core, &Convex::Poly(poly, *iso));
    let segment = !matches!(core, Convex::Point(_));
    if c.distance > 1e-5 {
        let sep = c.distance - r;
        if sep > margin {
            return None;
        }
        let normal = (c.b - c.a) / c.distance;
        // A capsule lying on a face: hold it at both ends.
        if segment {
            if let Some(m) = clip_segment_to_face(a0, a1, r, poly, iso, &faces, -normal, margin) {
                return Some(m);
            }
        }
        return Some(Manifold {
            normal,
            points: vec![ContactPoint { point: c.a + normal * (r + sep * 0.5), separation: sep }],
        });
    }
    // The core is inside: push out through the face it is least deep behind.
    let core_points: &[Vec3] = if segment { &[a0, a1] } else { &[a0] };
    let mut best: Option<(usize, f32)> = None;
    for (i, (n, o)) in faces.iter().enumerate() {
        let s = core_points.iter().map(|p| n.dot(*p) - o).fold(f32::MAX, f32::min) - r;
        if best.is_none_or(|(_, bs)| s > bs) {
            best = Some((i, s));
        }
    }
    let (fi, _) = best?;
    let face_normal = faces[fi].0;
    if segment {
        if let Some(m) = clip_segment_to_face(a0, a1, r, poly, iso, &faces, face_normal, margin) {
            return Some(m);
        }
    }
    let (n, o) = faces[fi];
    let deepest = core_points.iter().copied().min_by(|p, q| (n.dot(*p)).total_cmp(&n.dot(*q)))?;
    let s = n.dot(deepest) - o - r;
    Some(Manifold { normal: -n, points: vec![ContactPoint { point: deepest - n * (r + s * 0.5), separation: s }] })
}

/// The capsule core `a0..a1` held against the polyhedron face whose normal
/// is nearest `face_dir`, when the core lies along that face. Its two ends,
/// cut to the face's edges, become the contact points.
#[allow(clippy::too_many_arguments)]
fn clip_segment_to_face(
    a0: Vec3,
    a1: Vec3,
    r: f32,
    poly: &Polyhedron,
    iso: &Iso,
    faces: &[(Vec3, f32)],
    face_dir: Vec3,
    margin: f32,
) -> Option<Manifold> {
    let (fi, &(n, o)) = faces.iter().enumerate().max_by(|x, y| x.1 .0.dot(face_dir).total_cmp(&y.1 .0.dot(face_dir)))?;
    if n.dot(face_dir) < 0.98 {
        return None;
    }
    let dir = a1 - a0;
    let len = dir.length();
    if len < 1e-6 || (dir / len).dot(n).abs() > 0.1 {
        return None;
    }
    let verts: Vec<Vec3> = poly.faces[fi].vertices.iter().map(|&v| iso.transform_point(poly.vertices[v as usize])).collect();
    let (mut p, mut q) = (a0, a1);
    for i in 0..verts.len() {
        let e0 = verts[i];
        let e1 = verts[(i + 1) % verts.len()];
        let side = (e1 - e0).cross(n);
        if side.length_squared() < 1e-12 {
            continue;
        }
        let (dp, dq) = ((p - e0).dot(side), (q - e0).dot(side));
        if dp > 0.0 && dq > 0.0 {
            return None;
        }
        if dp > 0.0 {
            p = p + (q - p) * (dp / (dp - dq));
        } else if dq > 0.0 {
            q = q + (p - q) * (dq / (dq - dp));
        }
    }
    let mut points = Vec::with_capacity(2);
    for x in [p, q] {
        let s = n.dot(x) - o - r;
        if s <= margin {
            points.push(ContactPoint { point: x - n * (r + s * 0.5), separation: s });
        }
    }
    if points.is_empty() {
        return None;
    }
    Some(Manifold { normal: -n, points })
}

/// Gauss-map test (Gregorius): do edges with face normals `a, b` (on one
/// shape) and `-c, -d` (on the other) form a face of the Minkowski
/// difference? Only such edge pairs can be the separating axis.
fn is_minkowski_face(a: Vec3, b: Vec3, c: Vec3, d: Vec3) -> bool {
    let bxa = b.cross(a);
    let dxc = d.cross(c);
    let cba = c.dot(bxa);
    let dba = d.dot(bxa);
    let adc = a.dot(dxc);
    let bdc = b.dot(dxc);
    cba * dba < 0.0 && adc * bdc < 0.0 && cba * bdc > 0.0
}

fn project(verts: &[Vec3], axis: Vec3) -> (f32, f32) {
    verts.iter().fold((f32::MAX, f32::MIN), |(lo, hi), v| {
        let d = v.dot(axis);
        (lo.min(d), hi.max(d))
    })
}

/// The world-space corners and faces of both shapes of a pair, kept per
/// thread and reused: building them fresh for every pair every step was a
/// third of the narrow phase's time, all of it in the allocator.
#[derive(Default)]
struct Scratch {
    va: Vec<Vec3>,
    vb: Vec<Vec3>,
    fa: Vec<(Vec3, f32)>,
    fb: Vec<(Vec3, f32)>,
    /// The two buffers face clipping swaps between.
    clip: (Vec<Vec3>, Vec<Vec3>),
}

thread_local! {
    static SCRATCH: std::cell::RefCell<Scratch> = std::cell::RefCell::new(Scratch::default());
}

fn fill(poly: &Polyhedron, iso: &Iso, verts: &mut Vec<Vec3>, faces: &mut Vec<(Vec3, f32)>) {
    verts.clear();
    verts.extend(poly.vertices.iter().map(|v| iso.transform_point(*v)));
    faces.clear();
    faces.extend(poly.faces.iter().map(|f| {
        let n = iso.rot * f.normal;
        (n, f.offset + n.dot(iso.pos))
    }));
}

/// Two polyhedra, by separating axes then face clipping.
fn poly_poly(pa: &Polyhedron, ia: &Iso, pb: &Polyhedron, ib: &Iso, margin: f32, cache: &mut SatCache) -> Option<Manifold> {
    SCRATCH.with(|s| {
        let s = &mut *s.borrow_mut();
        let Scratch { va, vb, fa, fb, clip } = s;
        fill(pa, ia, va, fa);
        fill(pb, ib, vb, fb);
        poly_poly_in(pa, ia, va, fa, pb, ib, vb, fb, margin, cache, clip)
    })
}

#[allow(clippy::too_many_arguments)]
fn poly_poly_in(
    pa: &Polyhedron,
    ia: &Iso,
    va: &[Vec3],
    fa: &[(Vec3, f32)],
    pb: &Polyhedron,
    ib: &Iso,
    vb: &[Vec3],
    fb: &[(Vec3, f32)],
    margin: f32,
    cache: &mut SatCache,
    clip: &mut (Vec<Vec3>, Vec<Vec3>),
) -> Option<Manifold> {
    let ca = ia.transform_point(pa.centroid);
    let cb = ib.transform_point(pb.centroid);

    // A one-sided triangle meets only what is in front of it.
    if pa.is_flat() && fa[0].0.dot(cb) - fa[0].1 < 0.0 {
        return None;
    }
    if pb.is_flat() && fb[0].0.dot(ca) - fb[0].1 < 0.0 {
        return None;
    }

    // Last time's answer first (see `SatCache`). A face that now shows the
    // shapes apart ends the test; one whose separation barely changed is
    // clipped again without searching the rest.
    let cached_face = |faces: &[(Vec3, f32)], verts: &[Vec3], i: u8| {
        faces.get(i as usize).map(|(n, o)| project(verts, *n).0 - o)
    };
    match cache.kind {
        SAT_FACE_A => {
            if let Some(s) = cached_face(fa, vb, cache.i) {
                let stable = cache.steady(s);
                if s > margin {
                    return None;
                }
                if stable {
                    return clip_faces(pa, va, fa, cache.i as usize, pb, vb, fb, margin, clip);
                }
            }
        }
        SAT_FACE_B => {
            if let Some(s) = cached_face(fb, va, cache.i) {
                let stable = cache.steady(s);
                if s > margin {
                    return None;
                }
                if stable {
                    return clip_faces(pb, vb, fb, cache.i as usize, pa, va, fa, margin, clip).map(flip);
                }
            }
        }
        _ => {}
    }

    // Faces of A: B's deepest point behind each.
    let mut face_a = (usize::MAX, f32::MIN);
    for (i, (n, o)) in fa.iter().enumerate() {
        let s = project(vb, *n).0 - o;
        if s > margin {
            cache.set(SAT_FACE_A, i, 0, s);
            return None;
        }
        if s > face_a.1 {
            face_a = (i, s);
        }
    }
    let mut face_b = (usize::MAX, f32::MIN);
    for (i, (n, o)) in fb.iter().enumerate() {
        let s = project(va, *n).0 - o;
        if s > margin {
            cache.set(SAT_FACE_B, i, 0, s);
            return None;
        }
        if s > face_b.1 {
            face_b = (i, s);
        }
    }
    // Edge pairs.
    let mut edge = (usize::MAX, usize::MAX, f32::MIN, Vec3::ZERO);
    let flat = pa.is_flat() || pb.is_flat();
    for (i, ea) in pa.edges.iter().enumerate() {
        let (a0, a1) = (va[ea.a as usize], va[ea.b as usize]);
        let (na1, na2) = (fa[ea.face_a as usize].0, fa[ea.face_b as usize].0);
        for (j, eb) in pb.edges.iter().enumerate() {
            let (b0, b1) = (vb[eb.a as usize], vb[eb.b as usize]);
            if !flat {
                let (nb1, nb2) = (fb[eb.face_a as usize].0, fb[eb.face_b as usize].0);
                if !is_minkowski_face(na1, na2, -nb1, -nb2) {
                    continue;
                }
            }
            let axis = (a1 - a0).cross(b1 - b0);
            let len = axis.length();
            if len < 1e-6 * (a1 - a0).length() * (b1 - b0).length() + 1e-12 {
                continue;
            }
            let mut axis = axis / len;
            if axis.dot(cb - ca) < 0.0 {
                axis = -axis;
            }
            let s = project(vb, axis).0 - project(va, axis).1;
            if s > margin {
                cache.set(SAT_EDGE, i, j, s);
                return None;
            }
            if s > edge.2 {
                edge = (i, j, s, axis);
            }
        }
    }

    // Prefer a face to an edge, and A's face to B's, unless the other is
    // clearly better: flipping between near-equal choices from one step to
    // the next is what makes resting contacts jitter.
    const REL: f32 = 0.98;
    const ABS: f32 = 0.005;
    let face_best = face_a.1.max(face_b.1);
    if edge.0 != usize::MAX && edge.2 > REL * face_best + ABS {
        // Edge contacts are not taken from the cache: they change with any
        // turn, so the next test searches again.
        cache.set(SAT_EDGE, edge.0, edge.1, edge.2);
        let ea = pa.edges[edge.0];
        let eb = pb.edges[edge.1];
        let (p, q) = closest_segments(va[ea.a as usize], va[ea.b as usize], vb[eb.a as usize], vb[eb.b as usize]);
        let s = edge.2;
        return Some(Manifold { normal: edge.3, points: vec![ContactPoint { point: (p + q) * 0.5, separation: s }] });
    }
    if face_b.1 > REL * face_a.1 + ABS {
        cache.set(SAT_FACE_B, face_b.0, 0, face_b.1);
        clip_faces(pb, vb, fb, face_b.0, pa, va, fa, margin, clip).map(flip)
    } else {
        cache.set(SAT_FACE_A, face_a.0, 0, face_a.1);
        clip_faces(pa, va, fa, face_a.0, pb, vb, fb, margin, clip)
    }
}

/// Clip the incident face of `inc` against the side planes of reference face
/// `rf` of `refp`. The normal points from the reference shape to the other.
#[allow(clippy::too_many_arguments)]
fn clip_faces(
    refp: &Polyhedron,
    rv: &[Vec3],
    rfaces: &[(Vec3, f32)],
    rf: usize,
    inc: &Polyhedron,
    iv: &[Vec3],
    ifaces: &[(Vec3, f32)],
    margin: f32,
    (poly, spare): &mut (Vec<Vec3>, Vec<Vec3>),
) -> Option<Manifold> {
    let (n, o) = rfaces[rf];
    // The incident face: the one facing most against the reference normal.
    let (inc_face, _) = ifaces.iter().enumerate().min_by(|x, y| x.1 .0.dot(n).total_cmp(&y.1 .0.dot(n)))?;
    // Clipped back and forth between two buffers, the thread's own, kept
    // from pair to pair, instead of a new one per edge of the reference face.
    poly.clear();
    poly.extend(inc.faces[inc_face].vertices.iter().map(|&v| iv[v as usize]));
    let ring = &refp.faces[rf].vertices;
    for i in 0..ring.len() {
        let e0 = rv[ring[i] as usize];
        let e1 = rv[ring[(i + 1) % ring.len()] as usize];
        let side = (e1 - e0).cross(n);
        if side.length_squared() < 1e-14 {
            continue;
        }
        let side = side.normalize();
        clip_polygon(poly, side, side.dot(e0), spare);
        std::mem::swap(poly, spare);
        if poly.is_empty() {
            break;
        }
    }
    let mut points: Vec<ContactPoint> = poly
        .iter()
        .filter_map(|&p| {
            let s = n.dot(p) - o;
            (s <= margin).then_some(ContactPoint { point: p - n * (s * 0.5), separation: s })
        })
        .collect();
    if points.is_empty() {
        return None;
    }
    reduce(&mut points, n);
    Some(Manifold { normal: n, points })
}

/// Keep the part of polygon `poly` on the inner side of the plane
/// `dot(normal, p) <= offset` (Sutherland-Hodgman).
fn clip_polygon(poly: &[Vec3], normal: Vec3, offset: f32, out: &mut Vec<Vec3>) {
    out.clear();
    if poly.is_empty() {
        return;
    }
    let mut prev = poly[poly.len() - 1];
    let mut dprev = normal.dot(prev) - offset;
    for &cur in poly {
        let dcur = normal.dot(cur) - offset;
        if dcur <= 0.0 {
            if dprev > 0.0 {
                out.push(prev + (cur - prev) * (dprev / (dprev - dcur)));
            }
            out.push(cur);
        } else if dprev <= 0.0 {
            out.push(prev + (cur - prev) * (dprev / (dprev - dcur)));
        }
        prev = cur;
        dprev = dcur;
    }
}

/// Cut a contact patch down to [`MAX_POINTS`]: the deepest point, the one
/// furthest from it, then the two that span the widest area with them. Those
/// hold the shape as firmly as the whole patch does.
pub fn reduce(points: &mut Vec<ContactPoint>, normal: Vec3) {
    if points.len() <= MAX_POINTS {
        return;
    }
    let mut keep = Vec::with_capacity(MAX_POINTS);
    let deepest = points.iter().enumerate().min_by(|a, b| a.1.separation.total_cmp(&b.1.separation)).map(|(i, _)| i).unwrap_or(0);
    keep.push(points[deepest]);
    let far = points
        .iter()
        .enumerate()
        .max_by(|a, b| (a.1.point - keep[0].point).length_squared().total_cmp(&(b.1.point - keep[0].point).length_squared()))
        .map(|(i, _)| i)
        .unwrap_or(0);
    keep.push(points[far]);
    let (p0, p1) = (keep[0].point, keep[1].point);
    // The point making the largest signed triangle on each side of p0..p1.
    let area = |p: Vec3| (p1 - p0).cross(p - p0).dot(normal);
    let (mut lo, mut hi) = ((None, 0.0f32), (None, 0.0f32));
    for (i, c) in points.iter().enumerate() {
        let a = area(c.point);
        if a < lo.1 {
            lo = (Some(i), a);
        }
        if a > hi.1 {
            hi = (Some(i), a);
        }
    }
    if let (Some(i), _) = lo {
        keep.push(points[i]);
    }
    if let (Some(i), _) = hi {
        keep.push(points[i]);
    }
    *points = keep;
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Quat;

    fn pair(a: Shape, ia: Iso, b: Shape, ib: Iso) -> Vec<Manifold> {
        let mut out = Vec::new();
        collide(&a, &ia, &b, &ib, 0.02, &mut out);
        out
    }

    #[test]
    fn a_box_resting_on_a_box_touches_at_four_corners() {
        let ground = Shape::cuboid(Vec3::new(5.0, 0.5, 5.0));
        let cube = Shape::cuboid(Vec3::splat(0.5));
        let m = pair(ground, Iso::from_pos(Vec3::new(0.0, -0.5, 0.0)), cube, Iso::from_pos(Vec3::new(0.0, 0.49, 0.0)));
        assert_eq!(m.len(), 1);
        let m = &m[0];
        assert!(m.normal.y > 0.999, "{:?}", m.normal);
        assert_eq!(m.points.len(), 4);
        for p in &m.points {
            assert!((p.separation + 0.01).abs() < 1e-4, "{p:?}");
        }
    }

    #[test]
    fn a_sphere_on_a_box_and_apart_from_it() {
        let ground = Shape::cuboid(Vec3::new(5.0, 0.5, 5.0));
        let ball = Shape::sphere(0.5);
        let m = pair(ball.clone(), Iso::from_pos(Vec3::new(1.0, 0.45, 0.0)), ground.clone(), Iso::from_pos(Vec3::new(0.0, -0.5, 0.0)));
        assert_eq!(m.len(), 1);
        assert!(m[0].normal.y < -0.999, "from the ball toward the ground");
        assert!((m[0].points[0].separation + 0.05).abs() < 1e-4);
        assert!(pair(ball, Iso::from_pos(Vec3::new(1.0, 2.0, 0.0)), ground, Iso::from_pos(Vec3::new(0.0, -0.5, 0.0))).is_empty());
    }

    #[test]
    fn a_capsule_lying_on_a_box_touches_at_both_ends() {
        let ground = Shape::cuboid(Vec3::new(5.0, 0.5, 5.0));
        let cap = Shape::capsule(0.25, 0.5);
        let lying = Iso::new(Vec3::new(0.0, 0.24, 0.0), Quat::from_rotation_z(std::f32::consts::FRAC_PI_2));
        let m = pair(ground, Iso::from_pos(Vec3::new(0.0, -0.5, 0.0)), cap, lying);
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].points.len(), 2, "{:?}", m[0]);
        assert!(m[0].normal.y > 0.999);
    }

    #[test]
    fn a_turned_box_meets_edge_on() {
        let a = Shape::cuboid(Vec3::splat(0.5));
        let turned = Quat::from_rotation_z(std::f32::consts::FRAC_PI_4) * Quat::from_rotation_y(std::f32::consts::FRAC_PI_4);
        let m = pair(a.clone(), Iso::IDENTITY, a, Iso::new(Vec3::new(1.1, 0.0, 0.0), turned));
        assert_eq!(m.len(), 1);
        assert!(m[0].normal.x > 0.5, "{:?}", m[0].normal);
    }

    #[test]
    fn spheres_touch_along_the_line_between_them() {
        let m = pair(Shape::sphere(1.0), Iso::IDENTITY, Shape::sphere(1.0), Iso::from_pos(Vec3::new(1.5, 0.0, 0.0)));
        assert!((m[0].normal - Vec3::X).length() < 1e-5);
        assert!((m[0].points[0].separation + 0.5).abs() < 1e-5);
    }

    #[test]
    fn a_box_on_a_mesh_floor_is_held_by_one_patch() {
        let floor = Shape::trimesh(
            vec![Vec3::new(-5.0, 0.0, -5.0), Vec3::new(5.0, 0.0, -5.0), Vec3::new(5.0, 0.0, 5.0), Vec3::new(-5.0, 0.0, 5.0)],
            vec![[0, 2, 1], [0, 3, 2]],
        );
        let cube = Shape::cuboid(Vec3::splat(0.5));
        let m = pair(floor.clone(), Iso::IDENTITY, cube.clone(), Iso::from_pos(Vec3::new(0.1, 0.49, 0.2)));
        assert_eq!(m.len(), 1, "{m:?}");
        assert!(m[0].normal.y > 0.999);
        assert!(m[0].points.len() >= 3);
        // From below, the floor is open.
        assert!(pair(floor, Iso::IDENTITY, cube, Iso::from_pos(Vec3::new(0.0, -0.6, 0.0))).is_empty());
    }
}
