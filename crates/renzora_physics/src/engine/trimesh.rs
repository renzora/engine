//! Triangle meshes and the tree that finds their triangles quickly.
//!
//! A mesh collider can be a whole level, and a terrain chunk is tens of
//! thousands of triangles, so neither contacts nor rays may visit every
//! triangle. A bounding-volume tree built once, top down, over the triangles'
//! centres answers "which triangles are near this box" and "which triangle
//! does this ray hit first" in logarithmic time.

use glam::Vec3;

use crate::engine::shape::Aabb;

/// Triangles per leaf. Small enough that a leaf costs little to test, large
/// enough that the tree stays shallow.
const LEAF_SIZE: usize = 4;

#[derive(Clone, Debug)]
struct Node {
    aabb: Aabb,
    /// For a leaf, the first triangle in `order`; for an inner node, the
    /// index of the right child (the left child is the next node).
    first_or_right: u32,
    /// Triangles in a leaf; zero for an inner node.
    count: u32,
}

/// A triangle soup with its tree, in the mesh's local space.
#[derive(Clone, Debug)]
pub struct TriMesh {
    pub vertices: Vec<Vec3>,
    pub indices: Vec<[u32; 3]>,
    nodes: Vec<Node>,
    /// Triangle indices, in tree order: a leaf's triangles are contiguous.
    order: Vec<u32>,
    /// Per triangle, per edge (`v0v1`, `v1v2`, `v2v0`): whether the surface
    /// folds away (convex) across it. A shape sliding over a flat or concave
    /// edge must never be pushed by it, only by the faces: see
    /// [`TriMesh::edge_convex`].
    convex_edges: Vec<[bool; 3]>,
}

impl TriMesh {
    pub fn new(vertices: Vec<Vec3>, indices: Vec<[u32; 3]>) -> Self {
        // Indices past the end, and triangles with no area, would only make
        // NaN normals: drop them here so nothing downstream checks.
        let indices: Vec<[u32; 3]> = indices
            .into_iter()
            .filter(|t| t.iter().all(|&i| (i as usize) < vertices.len()))
            .filter(|t| {
                let (a, b, c) = (vertices[t[0] as usize], vertices[t[1] as usize], vertices[t[2] as usize]);
                (b - a).cross(c - a).length_squared() > 1e-14
            })
            .collect();
        let mut mesh = Self { vertices, indices, nodes: Vec::new(), order: Vec::new(), convex_edges: Vec::new() };
        mesh.build();
        mesh.find_convex_edges();
        mesh
    }

    /// Mark each edge convex or not from the triangle across it. An edge with
    /// no neighbour is an open border, which a shape can catch on, so convex.
    fn find_convex_edges(&mut self) {
        use std::collections::HashMap;
        let mut by_edge: HashMap<(u32, u32), Vec<(u32, usize)>> = HashMap::new();
        for (t, tri) in self.indices.iter().enumerate() {
            for e in 0..3 {
                let (a, b) = (tri[e], tri[(e + 1) % 3]);
                by_edge.entry((a.min(b), a.max(b))).or_default().push((t as u32, e));
            }
        }
        self.convex_edges = vec![[true; 3]; self.indices.len()];
        for list in by_edge.values() {
            if list.len() != 2 {
                continue;
            }
            for (i, &(t, e)) in list.iter().enumerate() {
                let (u, _) = list[1 - i];
                let [a, b, c] = self.triangle(t);
                let normal = (b - a).cross(c - a).normalize_or_zero();
                // The neighbour's vertex not on the shared edge.
                let shared = [self.indices[t as usize][e], self.indices[t as usize][(e + 1) % 3]];
                let far = self.indices[u as usize].iter().copied().find(|v| !shared.contains(v)).unwrap_or(shared[0]);
                let rise = normal.dot(self.vertices[far as usize] - a);
                // On or above this triangle's plane: flat or a valley.
                let edge_len = (self.vertices[shared[0] as usize] - self.vertices[shared[1] as usize]).length();
                self.convex_edges[t as usize][e] = rise < -1e-4 * edge_len.max(1e-3);
            }
        }
    }

    /// Whether edge `edge` (0: `v0v1`, 1: `v1v2`, 2: `v2v0`) of triangle `t`
    /// is convex.
    pub fn edge_convex(&self, t: u32, edge: usize) -> bool {
        self.convex_edges.get(t as usize).is_none_or(|e| e[edge])
    }

    pub fn triangle(&self, i: u32) -> [Vec3; 3] {
        let t = self.indices[i as usize];
        [self.vertices[t[0] as usize], self.vertices[t[1] as usize], self.vertices[t[2] as usize]]
    }

    pub fn aabb(&self) -> Aabb {
        self.nodes.first().map_or(Aabb::new(Vec3::ZERO, Vec3::ZERO), |n| n.aabb)
    }

    fn build(&mut self) {
        let n = self.indices.len();
        self.order = (0..n as u32).collect();
        if n == 0 {
            return;
        }
        let boxes: Vec<Aabb> = (0..n as u32).map(|i| Aabb::from_points(self.triangle(i))).collect();
        let centers: Vec<Vec3> = boxes.iter().map(Aabb::center).collect();
        self.nodes.reserve(2 * n / LEAF_SIZE + 1);
        let mut order = std::mem::take(&mut self.order);
        self.build_node(&mut order, 0, n, &boxes, &centers);
        self.order = order;
    }

    fn build_node(&mut self, order: &mut [u32], start: usize, end: usize, boxes: &[Aabb], centers: &[Vec3]) -> u32 {
        let index = self.nodes.len() as u32;
        let aabb = order[start..end].iter().fold(Aabb::EMPTY, |a, &t| a.union(&boxes[t as usize]));
        self.nodes.push(Node { aabb, first_or_right: start as u32, count: (end - start) as u32 });
        if end - start <= LEAF_SIZE {
            return index;
        }
        // Split at the median along the axis the centres spread furthest.
        let spread = order[start..end]
            .iter()
            .fold(Aabb::EMPTY, |a, &t| Aabb { min: a.min.min(centers[t as usize]), max: a.max.max(centers[t as usize]) });
        let ext = spread.max - spread.min;
        let axis = if ext.x >= ext.y && ext.x >= ext.z { 0 } else if ext.y >= ext.z { 1 } else { 2 };
        let mid = (start + end) / 2;
        order[start..end].select_nth_unstable_by(mid - start, |&a, &b| {
            centers[a as usize][axis].total_cmp(&centers[b as usize][axis])
        });
        self.build_node(order, start, mid, boxes, centers);
        let right = self.build_node(order, mid, end, boxes, centers);
        let node = &mut self.nodes[index as usize];
        node.first_or_right = right;
        node.count = 0;
        index
    }

    /// Every triangle whose bounds overlap `aabb` (local space).
    pub fn query_aabb(&self, aabb: &Aabb, out: &mut Vec<u32>) {
        if self.nodes.is_empty() {
            return;
        }
        let mut stack = vec![0u32];
        while let Some(i) = stack.pop() {
            let node = &self.nodes[i as usize];
            if !node.aabb.overlaps(aabb) {
                continue;
            }
            if node.count > 0 {
                let s = node.first_or_right as usize;
                for &t in &self.order[s..s + node.count as usize] {
                    if Aabb::from_points(self.triangle(t)).overlaps(aabb) {
                        out.push(t);
                    }
                }
            } else {
                stack.push(node.first_or_right);
                stack.push(i + 1);
            }
        }
    }

    /// The nearest triangle a ray (local space) hits within `max`, as
    /// `(distance, normal, triangle)`. `front_only` skips triangles hit from
    /// behind, the way a mesh is solid only from its front.
    pub fn ray(&self, origin: Vec3, dir: Vec3, max: f32, front_only: bool) -> Option<(f32, Vec3, u32)> {
        if self.nodes.is_empty() {
            return None;
        }
        let mut best: Option<(f32, Vec3, u32)> = None;
        let mut limit = max;
        let mut stack = vec![0u32];
        while let Some(i) = stack.pop() {
            let node = &self.nodes[i as usize];
            if node.aabb.ray(origin, dir, limit).is_none() {
                continue;
            }
            if node.count > 0 {
                let s = node.first_or_right as usize;
                for &t in &self.order[s..s + node.count as usize] {
                    let [a, b, c] = self.triangle(t);
                    if let Some((d, n)) = ray_triangle(origin, dir, a, b, c, front_only) {
                        if d <= limit {
                            limit = d;
                            best = Some((d, n, t));
                        }
                    }
                }
            } else {
                stack.push(node.first_or_right);
                stack.push(i + 1);
            }
        }
        best
    }
}

/// A ray against one triangle (Möller-Trumbore), as `(distance, normal)`
/// with the normal facing the ray's origin.
pub fn ray_triangle(origin: Vec3, dir: Vec3, a: Vec3, b: Vec3, c: Vec3, front_only: bool) -> Option<(f32, Vec3)> {
    let e1 = b - a;
    let e2 = c - a;
    let p = dir.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-12 {
        return None;
    }
    // det = -dot(dir, e1 x e2): positive when the ray meets the face from
    // the side its counter-clockwise normal points to, its front.
    if front_only && det < 0.0 {
        return None;
    }
    let inv = 1.0 / det;
    let s = origin - a;
    let u = s.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = dir.dot(q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = e2.dot(q) * inv;
    if t < 0.0 {
        return None;
    }
    let mut n = e1.cross(e2).normalize_or_zero();
    if n.dot(dir) > 0.0 {
        n = -n;
    }
    Some((t, n))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(n: u32) -> TriMesh {
        let mut vertices = Vec::new();
        for z in 0..=n {
            for x in 0..=n {
                vertices.push(Vec3::new(x as f32, 0.0, z as f32));
            }
        }
        let mut indices = Vec::new();
        let w = n + 1;
        for z in 0..n {
            for x in 0..n {
                let tl = z * w + x;
                indices.push([tl, tl + w, tl + 1]);
                indices.push([tl + 1, tl + w, tl + w + 1]);
            }
        }
        TriMesh::new(vertices, indices)
    }

    #[test]
    fn a_ray_down_hits_the_grid_from_above_only() {
        let m = grid(20);
        let hit = m.ray(Vec3::new(7.3, 5.0, 11.6), Vec3::NEG_Y, 100.0, true).expect("hits");
        assert!((hit.0 - 5.0).abs() < 1e-5);
        assert!(hit.1.y > 0.99);
        assert!(m.ray(Vec3::new(7.3, -5.0, 11.6), Vec3::Y, 100.0, true).is_none(), "the back face is open");
    }

    #[test]
    fn an_aabb_query_finds_only_nearby_triangles() {
        let m = grid(20);
        let mut out = Vec::new();
        m.query_aabb(&Aabb::new(Vec3::new(3.2, -1.0, 3.2), Vec3::new(3.8, 1.0, 3.8)), &mut out);
        assert!(!out.is_empty() && out.len() <= 8, "{}", out.len());
    }
}
