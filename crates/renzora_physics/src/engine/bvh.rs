//! A dynamic bounding-volume tree: the broad phase, and what queries search.
//!
//! Every collider is a leaf holding a *fat* box, its real box grown by a
//! margin. A collider that moves within its fat box costs nothing. Finding
//! new pairs then means asking the tree only about the leaves that moved, so
//! a level of ten thousand static colliders costs nothing per step, and a ray
//! visits a handful of nodes instead of every collider.
//!
//! Insertion picks the sibling that grows the tree's total surface least,
//! and every insertion and removal rebalances on the way up (AVL rotations),
//! so the tree stays shallow whatever order colliders arrive in. This is the
//! classic dynamic tree of Box2D and Bullet. A step's moving leaves are not
//! taken out and put back, though: each grows in place with its ancestors,
//! and the grown part is rebuilt once at the end of the broad phase, as
//! Box3D does (see [`Bvh::enlarge`]).

use glam::Vec3;

use crate::engine::shape::Aabb;

const NULL: u32 = u32::MAX;

#[derive(Clone, Debug)]
struct Node {
    aabb: Aabb,
    parent: u32,
    child1: u32,
    child2: u32,
    /// Leaf: 0. Free: -1.
    height: i32,
    /// The collider index a leaf stands for.
    item: u32,
    /// Grown in place for a leaf below it (see [`Bvh::enlarge`]): its box
    /// still holds everything under it, but the split it makes is stale,
    /// so [`Bvh::rebuild`] builds it again.
    enlarged: bool,
}

impl Node {
    fn is_leaf(&self) -> bool {
        self.child1 == NULL
    }
}

/// The tree. Leaves are addressed by the proxy id [`Bvh::insert`] returns.
#[derive(Clone, Debug, Default)]
pub struct Bvh {
    nodes: Vec<Node>,
    root: u32,
    free: Vec<u32>,
    initialized: bool,
}

fn area(a: &Aabb) -> f32 {
    let d = a.max - a.min;
    2.0 * (d.x * d.y + d.y * d.z + d.z * d.x)
}

/// Where a ray (with its direction's reciprocal precomputed) enters a box,
/// within `max`. An axis the ray runs along gives infinities that the
/// min/max below resolve correctly, without a branch.
#[inline]
fn slab(b: &Aabb, origin: Vec3, inv: Vec3, max: f32) -> Option<f32> {
    let t1 = (b.min - origin) * inv;
    let t2 = (b.max - origin) * inv;
    let near = t1.min(t2).max_element().max(0.0);
    let far = t1.max(t2).min_element().min(max);
    // NaN (origin on a face of a flat axis) falls through as "no hit" only
    // when it should: `near <= far` is false for NaN.
    (near <= far).then_some(near)
}

fn contains(outer: &Aabb, inner: &Aabb) -> bool {
    outer.min.cmple(inner.min).all() && inner.max.cmple(outer.max).all()
}

/// A query's stack of nodes still to visit: 64 on the stack, then the heap.
struct Stack {
    fixed: [u32; 64],
    len: usize,
    spill: Vec<u32>,
}

impl Stack {
    fn new() -> Self {
        Self { fixed: [0; 64], len: 0, spill: Vec::new() }
    }

    #[inline]
    fn push(&mut self, v: u32) {
        if self.len < self.fixed.len() {
            self.fixed[self.len] = v;
            self.len += 1;
        } else {
            self.spill.push(v);
        }
    }

    #[inline]
    fn pop(&mut self) -> Option<u32> {
        if let Some(v) = self.spill.pop() {
            return Some(v);
        }
        if self.len == 0 {
            return None;
        }
        self.len -= 1;
        Some(self.fixed[self.len])
    }
}

impl Bvh {
    pub fn new() -> Self {
        Self { nodes: Vec::new(), root: NULL, free: Vec::new(), initialized: true }
    }

    fn root(&self) -> u32 {
        if self.initialized {
            self.root
        } else {
            NULL
        }
    }

    fn alloc(&mut self) -> u32 {
        if !self.initialized {
            self.root = NULL;
            self.initialized = true;
        }
        let node =
            Node { aabb: Aabb::EMPTY, parent: NULL, child1: NULL, child2: NULL, height: 0, item: NULL, enlarged: false };
        if let Some(i) = self.free.pop() {
            self.nodes[i as usize] = node;
            i
        } else {
            self.nodes.push(node);
            (self.nodes.len() - 1) as u32
        }
    }

    fn release(&mut self, i: u32) {
        self.nodes[i as usize].height = -1;
        self.free.push(i);
    }

    /// The fat box a leaf holds.
    pub fn fat_aabb(&self, proxy: u32) -> Aabb {
        self.nodes[proxy as usize].aabb
    }

    pub fn item(&self, proxy: u32) -> u32 {
        self.nodes[proxy as usize].item
    }

    /// Add a leaf for `item` with box `fat`.
    pub fn insert(&mut self, item: u32, fat: Aabb) -> u32 {
        let leaf = self.alloc();
        self.nodes[leaf as usize].aabb = fat;
        self.nodes[leaf as usize].item = item;
        self.insert_leaf(leaf);
        leaf
    }

    pub fn remove(&mut self, proxy: u32) {
        self.remove_leaf(proxy);
        self.release(proxy);
    }

    /// Re-place a leaf whose collider left its fat box. Returns whether it
    /// moved, which is what makes it look for new pairs.
    pub fn update(&mut self, proxy: u32, tight: Aabb, margin: f32) -> bool {
        if contains(&self.nodes[proxy as usize].aabb, &tight) {
            return false;
        }
        self.remove_leaf(proxy);
        self.nodes[proxy as usize].aabb = tight.grown(margin);
        self.insert_leaf(proxy);
        true
    }

    /// [`Bvh::update`] for the every-step case: a leaf that left its fat box
    /// gets its new one in place, and each ancestor grows to hold it and is
    /// marked for [`Bvh::rebuild`]. Box3D's `b3DynamicTree_EnlargeProxy`.
    /// Taking a leaf out and putting it back, with a rotation at every level
    /// on the way up, cost a collapsing 4000-body heap 0.25 to 0.7 ms a step
    /// on one thread; this is a walk up the parents. The tree stays correct
    /// (every box holds what is under it) and only its shape suffers, until
    /// the rebuild.
    pub fn enlarge(&mut self, proxy: u32, tight: Aabb, margin: f32) -> bool {
        if contains(&self.nodes[proxy as usize].aabb, &tight) {
            return false;
        }
        let fat = tight.grown(margin);
        self.nodes[proxy as usize].aabb = fat;
        let mut p = self.nodes[proxy as usize].parent;
        while p != NULL {
            let n = &mut self.nodes[p as usize];
            // Marked and already holding it: so is everything above.
            if n.enlarged && contains(&n.aabb, &fat) {
                break;
            }
            n.aabb = n.aabb.union(&fat);
            n.enlarged = true;
            p = n.parent;
        }
        true
    }

    /// Build the marked part of the tree again. Every subtree with an
    /// unmarked root is kept whole, as one item; the marked nodes above them
    /// are freed and the items split again, at the median along their
    /// centres' longest spread, top down. Box3D's partial
    /// `b3DynamicTree_Rebuild`. Costs nothing when nothing was enlarged.
    pub fn rebuild(&mut self) {
        let root = self.root();
        if root == NULL || !self.nodes[root as usize].enlarged {
            return;
        }
        let mut items = Vec::new();
        let mut stack = vec![root];
        while let Some(i) = stack.pop() {
            let n = &self.nodes[i as usize];
            if n.is_leaf() || !n.enlarged {
                items.push(i);
            } else {
                stack.push(n.child1);
                stack.push(n.child2);
                self.release(i);
            }
        }
        self.root = self.build(&mut items);
        self.nodes[self.root as usize].parent = NULL;
    }

    /// A subtree over `items` (node ids), returning its root.
    fn build(&mut self, items: &mut [u32]) -> u32 {
        if items.len() == 1 {
            return items[0];
        }
        let centre = |b: &Aabb| (b.min + b.max) * 0.5;
        let mut lo = Vec3::splat(f32::MAX);
        let mut hi = Vec3::splat(f32::MIN);
        for &i in items.iter() {
            let c = centre(&self.nodes[i as usize].aabb);
            lo = lo.min(c);
            hi = hi.max(c);
        }
        let spread = hi - lo;
        let axis = if spread.x >= spread.y && spread.x >= spread.z {
            0
        } else if spread.y >= spread.z {
            1
        } else {
            2
        };
        let mid = items.len() / 2;
        let nodes = &self.nodes;
        items.select_nth_unstable_by(mid, |a, b| {
            let (ca, cb) = (centre(&nodes[*a as usize].aabb)[axis], centre(&nodes[*b as usize].aabb)[axis]);
            ca.total_cmp(&cb)
        });
        let (left, right) = items.split_at_mut(mid);
        let (c1, c2) = (self.build(left), self.build(right));
        let node = self.alloc();
        let (a1, a2) = (&self.nodes[c1 as usize], &self.nodes[c2 as usize]);
        let (aabb, height) = (a1.aabb.union(&a2.aabb), 1 + a1.height.max(a2.height));
        let n = &mut self.nodes[node as usize];
        n.child1 = c1;
        n.child2 = c2;
        n.aabb = aabb;
        n.height = height;
        self.nodes[c1 as usize].parent = node;
        self.nodes[c2 as usize].parent = node;
        node
    }

    fn insert_leaf(&mut self, leaf: u32) {
        if self.root() == NULL {
            self.root = leaf;
            self.nodes[leaf as usize].parent = NULL;
            return;
        }
        // Descend to the sibling that costs least to pair with.
        let leaf_box = self.nodes[leaf as usize].aabb;
        let mut index = self.root;
        while !self.nodes[index as usize].is_leaf() {
            let node = &self.nodes[index as usize];
            let (c1, c2) = (node.child1, node.child2);
            let here = area(&node.aabb);
            let combined = area(&node.aabb.union(&leaf_box));
            let cost = 2.0 * combined;
            let inherit = 2.0 * (combined - here);
            let child_cost = |c: u32| {
                let n = &self.nodes[c as usize];
                let joined = area(&n.aabb.union(&leaf_box));
                if n.is_leaf() {
                    joined + inherit
                } else {
                    joined - area(&n.aabb) + inherit
                }
            };
            let (cost1, cost2) = (child_cost(c1), child_cost(c2));
            if cost < cost1 && cost < cost2 {
                break;
            }
            index = if cost1 < cost2 { c1 } else { c2 };
        }
        let sibling = index;
        let old_parent = self.nodes[sibling as usize].parent;
        let new_parent = self.alloc();
        let sib_box = self.nodes[sibling as usize].aabb;
        let sib_height = self.nodes[sibling as usize].height;
        {
            let p = &mut self.nodes[new_parent as usize];
            p.parent = old_parent;
            p.aabb = leaf_box.union(&sib_box);
            p.height = sib_height + 1;
            p.child1 = sibling;
            p.child2 = leaf;
        }
        if old_parent != NULL {
            let op = &mut self.nodes[old_parent as usize];
            if op.child1 == sibling {
                op.child1 = new_parent;
            } else {
                op.child2 = new_parent;
            }
        } else {
            self.root = new_parent;
        }
        self.nodes[sibling as usize].parent = new_parent;
        self.nodes[leaf as usize].parent = new_parent;
        self.refit_from(new_parent);
    }

    fn remove_leaf(&mut self, leaf: u32) {
        if leaf == self.root {
            self.root = NULL;
            return;
        }
        let parent = self.nodes[leaf as usize].parent;
        let grand = self.nodes[parent as usize].parent;
        let sibling = if self.nodes[parent as usize].child1 == leaf {
            self.nodes[parent as usize].child2
        } else {
            self.nodes[parent as usize].child1
        };
        if grand != NULL {
            let g = &mut self.nodes[grand as usize];
            if g.child1 == parent {
                g.child1 = sibling;
            } else {
                g.child2 = sibling;
            }
            self.nodes[sibling as usize].parent = grand;
            self.release(parent);
            self.refit_from(grand);
        } else {
            self.root = sibling;
            self.nodes[sibling as usize].parent = NULL;
            self.release(parent);
        }
    }

    /// Walk to the root, rebalancing and refitting each node.
    fn refit_from(&mut self, mut index: u32) {
        while index != NULL {
            index = self.balance(index);
            let (c1, c2) = (self.nodes[index as usize].child1, self.nodes[index as usize].child2);
            let h = 1 + self.nodes[c1 as usize].height.max(self.nodes[c2 as usize].height);
            let b = self.nodes[c1 as usize].aabb.union(&self.nodes[c2 as usize].aabb);
            let n = &mut self.nodes[index as usize];
            n.height = h;
            n.aabb = b;
            index = n.parent;
        }
    }

    /// One AVL rotation at `a` if its children's heights differ by more than
    /// one. Returns the node now in `a`'s place.
    fn balance(&mut self, a: u32) -> u32 {
        let an = &self.nodes[a as usize];
        if an.is_leaf() || an.height < 2 {
            return a;
        }
        let (b, c) = (an.child1, an.child2);
        let diff = self.nodes[c as usize].height - self.nodes[b as usize].height;
        if diff > 1 {
            self.rotate(a, c, b, true)
        } else if diff < -1 {
            self.rotate(a, b, c, false)
        } else {
            a
        }
    }

    /// Lift `up` (a child of `a`) into `a`'s place; `other` is `a`'s other
    /// child. `up_is_child2` says which slot `up` held.
    fn rotate(&mut self, a: u32, up: u32, other: u32, up_is_child2: bool) -> u32 {
        let (f, g) = (self.nodes[up as usize].child1, self.nodes[up as usize].child2);
        let a_parent = self.nodes[a as usize].parent;
        // `up` takes `a`'s place.
        self.nodes[up as usize].child1 = a;
        self.nodes[up as usize].parent = a_parent;
        self.nodes[a as usize].parent = up;
        if a_parent != NULL {
            let p = &mut self.nodes[a_parent as usize];
            if p.child1 == a {
                p.child1 = up;
            } else {
                p.child2 = up;
            }
        } else {
            self.root = up;
        }
        // The taller grandchild stays under `up`; the shorter goes to `a`.
        let (keep, give) = if self.nodes[f as usize].height > self.nodes[g as usize].height { (f, g) } else { (g, f) };
        self.nodes[up as usize].child2 = keep;
        if up_is_child2 {
            self.nodes[a as usize].child2 = give;
        } else {
            self.nodes[a as usize].child1 = give;
        }
        self.nodes[give as usize].parent = a;
        let _ = other;
        let (a1, a2) = (self.nodes[a as usize].child1, self.nodes[a as usize].child2);
        self.nodes[a as usize].aabb = self.nodes[a1 as usize].aabb.union(&self.nodes[a2 as usize].aabb);
        self.nodes[a as usize].height = 1 + self.nodes[a1 as usize].height.max(self.nodes[a2 as usize].height);
        let ab = self.nodes[a as usize].aabb;
        self.nodes[up as usize].aabb = ab.union(&self.nodes[keep as usize].aabb);
        self.nodes[up as usize].height = 1 + self.nodes[a as usize].height.max(self.nodes[keep as usize].height);
        up
    }

    /// Every leaf whose fat box overlaps `aabb`, as `(proxy, item)`. Return
    /// `false` from `f` to stop.
    pub fn query(&self, aabb: &Aabb, mut f: impl FnMut(u32, u32) -> bool) {
        let root = self.root();
        if root == NULL {
            return;
        }
        // On the stack, not the heap: the broad phase runs hundreds of these
        // a step. A balanced tree of a million leaves is about 40 deep, so
        // the spill to the heap is for a badly shaped tree only.
        let mut stack = Stack::new();
        stack.push(root);
        while let Some(i) = stack.pop() {
            let n = &self.nodes[i as usize];
            if !n.aabb.overlaps(aabb) {
                continue;
            }
            if n.is_leaf() {
                if !f(i, n.item) {
                    return;
                }
            } else {
                stack.push(n.child1);
                stack.push(n.child2);
            }
        }
    }

    /// Leaves a ray could hit, nearest boxes not guaranteed first. `f` gets
    /// `(item, limit)` and returns the new limit (the distance of a hit, or
    /// the old limit), which prunes everything further away.
    pub fn ray(&self, origin: Vec3, dir: Vec3, max: f32, mut f: impl FnMut(u32, f32) -> f32) {
        let root = self.root();
        if root == NULL {
            return;
        }
        let inv = Vec3::new(1.0 / dir.x, 1.0 / dir.y, 1.0 / dir.z);
        let mut limit = max;
        let Some(t0) = slab(&self.nodes[root as usize].aabb, origin, inv, limit) else { return };
        // Each entry carries where the ray enters its box, so a box found to
        // lie past a hit made since it was pushed is dropped unopened.
        let mut stack: Vec<(u32, f32)> = Vec::with_capacity(32);
        stack.push((root, t0));
        while let Some((i, enter)) = stack.pop() {
            if enter > limit {
                continue;
            }
            let n = &self.nodes[i as usize];
            if n.is_leaf() {
                limit = f(n.item, limit).min(limit);
                continue;
            }
            // Nearer child on top of the stack: its hits shrink the limit
            // before the farther child is looked at.
            let t1 = slab(&self.nodes[n.child1 as usize].aabb, origin, inv, limit);
            let t2 = slab(&self.nodes[n.child2 as usize].aabb, origin, inv, limit);
            match (t1, t2) {
                (Some(a), Some(b)) if a <= b => {
                    stack.push((n.child2, b));
                    stack.push((n.child1, a));
                }
                (Some(a), Some(b)) => {
                    stack.push((n.child1, a));
                    stack.push((n.child2, b));
                }
                (Some(a), None) => stack.push((n.child1, a)),
                (None, Some(b)) => stack.push((n.child2, b)),
                (None, None) => {}
            }
        }
    }

    /// The tree's height, for tests.
    pub fn height(&self) -> i32 {
        let r = self.root();
        if r == NULL {
            0
        } else {
            self.nodes[r as usize].height
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit_at(x: f32) -> Aabb {
        Aabb::new(Vec3::new(x, 0.0, 0.0), Vec3::new(x + 1.0, 1.0, 1.0))
    }

    #[test]
    fn a_row_inserted_in_order_stays_balanced_and_queryable() {
        let mut t = Bvh::new();
        let ids: Vec<u32> = (0..1000).map(|i| t.insert(i, unit_at(i as f32 * 2.0))).collect();
        assert!(t.height() < 24, "height {}", t.height());
        let mut found = Vec::new();
        t.query(&Aabb::new(Vec3::new(100.5, 0.2, 0.2), Vec3::new(104.5, 0.8, 0.8)), |_, item| {
            found.push(item);
            true
        });
        found.sort();
        assert_eq!(found, vec![50, 51, 52]);
        for id in ids.iter().step_by(2) {
            t.remove(*id);
        }
        let mut count = 0;
        t.query(&Aabb::new(Vec3::splat(-1e6), Vec3::splat(1e6)), |_, _| {
            count += 1;
            true
        });
        assert_eq!(count, 500);
    }

    /// Leaves grown in place and then rebuilt are found exactly where a
    /// brute-force check finds them, and the rebuilt tree stays shallow;
    /// removing and inserting still work on it afterwards.
    #[test]
    fn grown_leaves_are_found_and_the_rebuild_keeps_the_tree_shallow() {
        let mut t = Bvh::new();
        let mut boxes: Vec<Aabb> = (0..1000).map(|i| unit_at(i as f32 * 2.0)).collect();
        let ids: Vec<u32> = boxes.iter().enumerate().map(|(i, b)| t.insert(i as u32, *b)).collect();
        // Every third leaf jumps far along the row, out of its fat box.
        for round in 0..3 {
            for (i, &id) in ids.iter().enumerate().skip(round).step_by(3) {
                let moved = unit_at(((i * 7 + round * 131) % 1000) as f32 * 2.0 + 0.5);
                boxes[i] = moved.grown(0.1);
                assert!(t.enlarge(id, moved, 0.1));
            }
            let check = |t: &Bvh, boxes: &[Aabb]| {
                let probe = Aabb::new(Vec3::new(300.0, 0.2, 0.2), Vec3::new(340.0, 0.8, 0.8));
                let mut found = Vec::new();
                t.query(&probe, |_, item| {
                    found.push(item);
                    true
                });
                found.sort();
                let expected: Vec<u32> = (0..1000u32).filter(|&i| boxes[i as usize].overlaps(&probe)).collect();
                assert_eq!(found, expected);
            };
            check(&t, &boxes);
            t.rebuild();
            check(&t, &boxes);
            assert!(t.height() < 24, "height {} after rebuild", t.height());
        }
        t.remove(ids[10]);
        t.insert(5000, unit_at(-10.0));
        let mut count = 0;
        t.query(&Aabb::new(Vec3::splat(-1e6), Vec3::splat(1e6)), |_, _| {
            count += 1;
            true
        });
        assert_eq!(count, 1000);
    }

    #[test]
    fn a_ray_prunes_by_the_nearest_hit() {
        let mut t = Bvh::new();
        for i in 0..100 {
            t.insert(i, unit_at(i as f32 * 2.0));
        }
        let mut visited = 0;
        t.ray(Vec3::new(-5.0, 0.5, 0.5), Vec3::X, 1000.0, |item, limit| {
            visited += 1;
            let d = item as f32 * 2.0 + 5.0;
            if d < limit {
                d
            } else {
                limit
            }
        });
        assert!(visited < 20, "visited {visited}");
    }

    #[test]
    fn moving_inside_the_fat_box_is_free() {
        let mut t = Bvh::new();
        let p = t.insert(0, unit_at(0.0).grown(0.1));
        assert!(!t.update(p, Aabb::new(Vec3::splat(0.05), Vec3::splat(1.05)), 0.1));
        assert!(t.update(p, unit_at(3.0), 0.1));
    }
}
