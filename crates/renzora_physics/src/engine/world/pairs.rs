//! The contact store: every pair of colliders close enough to be tracked,
//! and the narrow phase that keeps their contact points up to date.
//!
//! Pairs live in one dense array, with a key-to-slot map used only to find a
//! pair by its colliders (when the broad phase meets a pair it may already
//! have). Every per-step pass walks the array in order. They used to live in
//! a hash map, walked through its buckets: in a 4000-body heap the broad
//! phase's pass over 35 000 pairs, the merge of new contact points into old
//! ones and the solver's write-back (a hash lookup per contact) together
//! took about 6 of a step's 14 ms.
//!
//! The narrow phase now updates each pair in place, on every physics thread
//! at once: build the contact points, carry the old impulses over to the new
//! points (warm starting), write the result back into the pair's own lists.
//! It used to build every pair's points on threads and then merge them all
//! on one thread, allocating fresh lists for every pair every step.
//!
//! **Contact recycling.** A pair whose two colliders have barely moved
//! relative to each other since its points were last built keeps those points:
//! each one's surface anchors ride along with their colliders and only its
//! separation is measured again. In a settling heap most pairs barely move,
//! so most of the narrow phase is skipped. The test is Box2D v3's and Box3D's
//! (Erin Catto's "contact recycling", which their authors ask be credited):
//! the relative placement moved less than a few centimetres, neither collider
//! turned more than about 10 degrees, and the turn of the relative placement
//! cannot have swept a surface point further than what is left of that
//! distance. Turned off with `WorldSettings::recycle_contacts`.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use glam::{Quat, Vec3};

use super::{
    one_way_up, CombineRule, Collider, ContactEdit, ContactHook, PairCol, PairMap, Slots, MATCH_DISTANCE, SPECULATIVE,
    TOUCHING,
};
use crate::engine::contact::{collide, collide_cached, Manifold, SatCache, MAX_POINTS};
use crate::engine::inline::Inline;
use crate::engine::shape::Iso;

/// How far (metres) two colliders' relative placement may drift before a
/// pair's points are built again: ten of Box3D's linear slops.
const RECYCLE_DISTANCE: f32 = 0.05;
/// The least `cos²(θ/2)` of either collider's turn since the points were
/// built: about 10 degrees of turn, as Box3D uses.
const RECYCLE_ANGULAR: f32 = 0.992_403_9;
/// `Pair::color` for a pair with no solver colour yet.
pub(crate) const NO_COLOR: u8 = u8::MAX;

/// A contact point carried between steps so its impulse can warm-start.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CachedPoint {
    /// World position, midway between the two surfaces.
    pub point: Vec3,
    /// The point on collider A's surface, in A's own frame. Matched against
    /// next step's points for warm starting, and carried along with A when
    /// the pair is recycled.
    pub local_a: Vec3,
    /// The point on collider B's surface, in B's own frame.
    pub local_b: Vec3,
    pub separation: f32,
    pub normal_impulse: f32,
    pub rolling_impulse: Vec3,
    pub max_normal_impulse: f32,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CachedManifold {
    /// From A toward B, in the world.
    pub normal: Vec3,
    /// The same normal in A's own frame, so a recycled pair turns it with A.
    pub local_normal: Vec3,
    pub points: Inline<CachedPoint, MAX_POINTS>,
    pub friction: f32,
    pub restitution: f32,
    pub rolling_resistance: f32,
    /// Surface speed (a conveyor belt), along the contact plane.
    pub tangent_velocity: Vec3,
    /// Friction is held once per manifold, at the centre of its points (see
    /// `solver::solve_contact`), so its impulses are the manifold's, not a
    /// point's: along each tangent, and the twist about the normal.
    pub tangent_impulse: [f32; 2],
    pub twist_impulse: f32,
}

/// What the narrow phase does with a pair this step.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Task {
    /// Nothing: asleep, already cleared, or just confirmed.
    #[default]
    None,
    /// Build (or recycle) its contact points, out to `margin` apart.
    Collide { margin: f32, sensor: bool },
}

/// Where the two colliders were when the pair's points were last built.
///
/// Kept as plain arrays rather than glam's `Quat`s: those are 16-byte
/// aligned, which padded this to 80 bytes and the pair past two cache lines.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Built {
    /// B relative to A: position, then turn.
    rel_pos: [f32; 3],
    rel_rot: [f32; 4],
    rot_a: [f32; 4],
    rot_b: [f32; 4],
}

impl Built {
    fn new(rel: Iso, rot_a: Quat, rot_b: Quat) -> Self {
        Self { rel_pos: rel.pos.to_array(), rel_rot: rel.rot.to_array(), rot_a: rot_a.to_array(), rot_b: rot_b.to_array() }
    }
}

/// Two colliders whose boxes are close.
#[derive(Clone, Debug, Default)]
pub(crate) struct Pair {
    /// The two colliders' slots, lower first.
    pub key: (u32, u32),
    pub manifolds: Vec<CachedManifold>,
    /// Actually in contact (or, for a sensor, overlapping), not just near.
    pub touching: bool,
    pub sensor: bool,
    /// A one-way platform letting this body through until it is clear.
    pub passing: bool,
    /// The step this pair was last confirmed close, to drop stale ones: the
    /// step count's low 32 bits, compared only for equality with this step's.
    pub(crate) stamp: u32,
    pub(crate) task: Task,
    /// Neither side can move this step: both asleep, or one asleep and the
    /// other fixed. Every pass that only cares about moving things (the
    /// solver, island waking and sleeping) skips it after reading this one
    /// flag, so a sleeping part of the world costs next to nothing. Set by
    /// the broad phase each step; a pair whose sleeper is woken mid-step is
    /// cleared by the waking.
    pub(crate) dormant: bool,
    /// The two colliders' bodies, by slot (`u32::MAX` for none), as of the
    /// last broad phase. For island passes that would otherwise look each
    /// collider up.
    pub(crate) bodies: (u32, u32),
    /// The solver colour its contacts had last step (`NO_COLOR` for none),
    /// which they keep for as long as neither body has taken it for another
    /// contact. A contact that keeps its colour keeps its place in the
    /// solver's arrays, so a resting heap is not recoloured from scratch
    /// every step. See `solver::color`.
    pub(crate) color: u8,
    /// What separated or joined its two shapes the last time they were
    /// tested, for the next test to start from (see `contact::SatCache`).
    pub(crate) sat: SatCache,
    /// Where its points were built, for recycling; `None` when it has none
    /// worth carrying (a sensor, a platform letting a body through, a
    /// cleared pair).
    pub(crate) built: Option<Built>,
}

impl Pair {
    pub(crate) fn new(key: (u32, u32)) -> Self {
        Self { key, bodies: (u32::MAX, u32::MAX), color: NO_COLOR, ..Default::default() }
    }

    /// Forget its contact points: the pair is near, not touching.
    pub(crate) fn clear(&mut self) {
        self.manifolds.clear();
        self.touching = false;
        self.built = None;
    }
}

/// Every tracked pair, in one array.
#[derive(Clone, Debug, Default)]
pub(crate) struct PairStore {
    list: Vec<Pair>,
    /// A pair's slot in `list`, by key.
    slots: PairMap<u32>,
}

impl PairStore {
    pub(crate) fn len(&self) -> usize {
        self.list.len()
    }

    pub(crate) fn iter(&self) -> std::slice::Iter<'_, Pair> {
        self.list.iter()
    }

    /// Every pair, by slot: slots stay put from the narrow phase to the end
    /// of the step, so the solver reads and writes back by slot, not by key.
    pub(crate) fn list(&self) -> &[Pair] {
        &self.list
    }

    pub(crate) fn list_mut(&mut self) -> &mut [Pair] {
        &mut self.list
    }

    pub(crate) fn contains(&self, key: &(u32, u32)) -> bool {
        self.slots.contains_key(key)
    }

    /// Add a pair not already in the store.
    pub(crate) fn insert(&mut self, pair: Pair) {
        debug_assert!(!self.slots.contains_key(&pair.key));
        self.slots.insert(pair.key, self.list.len() as u32);
        self.list.push(pair);
    }

    /// Keep only the pairs `keep` says to. A dropped pair's slot is taken by
    /// the last pair, so only that one's slot changes. Walked from the end,
    /// so the order the store ends in is the same every run.
    pub(crate) fn retain(&mut self, mut keep: impl FnMut(&Pair) -> bool) {
        let mut i = self.list.len();
        while i > 0 {
            i -= 1;
            if keep(&self.list[i]) {
                continue;
            }
            let gone = self.list.swap_remove(i);
            self.slots.remove(&gone.key);
            if let Some(moved) = self.list.get(i) {
                self.slots.insert(moved.key, i as u32);
            }
        }
    }
}

/// What the narrow phase reads while it updates pairs on several threads.
pub(crate) struct Narrow<'a> {
    pub colliders: &'a Slots<Collider>,
    pub view: &'a [PairCol],
    pub hook: Option<&'a Arc<dyn ContactHook>>,
    pub unit: f32,
    pub recycle: bool,
    /// How many pairs were recycled rather than built, for the timings.
    pub recycled: &'a AtomicU32,
}

/// One thread's working lists, reused for every pair it updates.
#[derive(Default)]
pub(crate) struct Scratch {
    out: Vec<Manifold>,
    old: Vec<CachedManifold>,
}

/// Bring one pair's contact points up to date, if this step asks for it.
pub(crate) fn update(pair: &mut Pair, ctx: &Narrow, scratch: &mut Scratch) {
    let Task::Collide { margin, sensor } = std::mem::take(&mut pair.task) else { return };
    let (ia, ib) = pair.key;
    let (Some(ca), Some(cb)) = (ctx.colliders.at(ia), ctx.colliders.at(ib)) else { return };
    pair.sensor = sensor;
    if sensor {
        collide(&ca.shape, &ca.iso, &cb.shape, &cb.iso, margin, &mut scratch.out);
        pair.touching = scratch.out.iter().any(|m| m.points.iter().any(|p| p.separation <= 0.0));
        pair.manifolds.clear();
        pair.built = None;
        return;
    }
    let one_way = one_way_up(ca, cb);
    // A hook sees every manifold it is given each step, and a one-way
    // platform decides each step whether a body passes: neither recycles.
    if ctx.recycle && ctx.hook.is_none() && one_way.is_none() && recycle(pair, ca, cb, ctx) {
        ctx.recycled.fetch_add(1, Ordering::Relaxed);
        return;
    }
    collide_cached(&ca.shape, &ca.iso, &cb.shape, &cb.iso, margin, &mut scratch.out, &mut pair.sat);

    // One-way platforms: hold only what comes down on the top face.
    if let Some((up, flip)) = one_way {
        let overlapping = scratch.out.iter().any(|m| m.points.iter().any(|p| p.separation < 0.0));
        if pair.passing && !overlapping {
            pair.passing = false;
        }
        let from_above = scratch.out.iter().all(|m| {
            let n = if flip { -m.normal } else { m.normal };
            n.dot(up) >= 0.5
        });
        if !pair.passing && !from_above {
            pair.passing = true;
        }
        if pair.passing {
            pair.clear();
            return;
        }
    }

    let unit = ctx.unit;
    let match2 = (MATCH_DISTANCE * unit).powi(2);
    let (inv_a, inv_b) = (ca.iso.inverse(), cb.iso.inverse());
    let friction = CombineRule::combine(ca.friction_combine, ca.friction, cb.friction_combine, cb.friction);
    let restitution = CombineRule::combine(ca.restitution_combine, ca.restitution, cb.restitution_combine, cb.restitution);
    let rolling = ca.rolling_resistance.max(cb.rolling_resistance);
    let handle = |i: u32| super::ColliderHandle { index: i, generation: ctx.colliders.generation(i) };
    // Last step's lists into the scratch, so the pair's own keep their
    // capacity and nothing is allocated once a pile has settled into shape.
    scratch.old.clear();
    scratch.old.append(&mut pair.manifolds);
    for m in scratch.out.iter_mut() {
        let mut edit = ContactEdit {
            a: handle(ia),
            b: handle(ib),
            user_a: ca.user,
            user_b: cb.user,
            normal: m.normal,
            points: &mut m.points,
            friction,
            restitution,
            rolling_resistance: rolling,
            tangent_velocity: Vec3::ZERO,
        };
        if let Some(h) = ctx.hook {
            if !h.modify(&mut edit) {
                continue;
            }
        }
        let (friction, restitution, rolling, tangent_velocity) =
            (edit.friction, edit.restitution, edit.rolling_resistance, edit.tangent_velocity);
        let prev = scratch.old.iter().find(|o| o.normal.dot(m.normal) > 0.95);
        let mut points = Inline::new();
        for p in m.points.iter() {
            let half = m.normal * (0.5 * p.separation);
            let local_a = inv_a.transform_point(p.point - half);
            let carried = prev.and_then(|o| o.points.iter().find(|q| (q.local_a - local_a).length_squared() < match2));
            points.push(CachedPoint {
                point: p.point,
                local_a,
                local_b: inv_b.transform_point(p.point + half),
                separation: p.separation,
                normal_impulse: carried.map_or(0.0, |q| q.normal_impulse),
                rolling_impulse: carried.map_or(Vec3::ZERO, |q| q.rolling_impulse),
                max_normal_impulse: 0.0,
            });
        }
        pair.manifolds.push(CachedManifold {
            normal: m.normal,
            local_normal: inv_a.rot * m.normal,
            points,
            friction,
            restitution,
            rolling_resistance: rolling,
            tangent_velocity,
            tangent_impulse: prev.map_or([0.0; 2], |o| o.tangent_impulse),
            twist_impulse: prev.map_or(0.0, |o| o.twist_impulse),
        });
    }
    pair.touching = pair.manifolds.iter().any(|m| m.points.iter().any(|p| p.separation <= TOUCHING * unit));
    pair.built = Some(Built::new(inv_a.mul(&cb.iso), ca.iso.rot, cb.iso.rot));
}

/// Keep a pair's points if its colliders have barely moved relative to each
/// other since they were built, measuring only their separations again.
fn recycle(pair: &mut Pair, ca: &Collider, cb: &Collider, ctx: &Narrow) -> bool {
    let Some(built) = pair.built else { return false };
    let (qa, qb) = (ca.iso.rot, cb.iso.rot);
    let (da, db) = (qa.dot(Quat::from_array(built.rot_a)), qb.dot(Quat::from_array(built.rot_b)));
    let built_rel = Iso { pos: Vec3::from_array(built.rel_pos), rot: Quat::from_array(built.rel_rot) };
    if (da * da).min(db * db) <= RECYCLE_ANGULAR {
        return false;
    }
    // A pair not touching recycles only within the speculative distance: it
    // was built with at least that much margin, so whatever it might have
    // missed is still apart.
    let full = RECYCLE_DISTANCE * ctx.unit;
    let tolerance = if pair.touching { full } else { full.min(SPECULATIVE * ctx.unit) };
    let rel = ca.iso.inverse().mul(&cb.iso);
    let moved2 = rel.pos.distance_squared(built_rel.pos);
    if moved2 >= tolerance * tolerance {
        return false;
    }
    let slack = tolerance - moved2.sqrt();
    // How far the relative turn can have swept a surface point: twice the
    // sine of half the angle, times the reach of whichever collider turns.
    // Fixed scenery reaches nothing, so a box on the floor is judged by the
    // box alone.
    let turn = built_rel.rot.inverse() * rel.rot;
    let extent = ctx.view[pair.key.0 as usize].extent.max(ctx.view[pair.key.1 as usize].extent);
    let arc = 2.0 * Vec3::new(turn.x, turn.y, turn.z).length() * extent;
    if arc >= slack {
        return false;
    }
    for m in pair.manifolds.iter_mut() {
        let normal = (qa * m.local_normal).normalize_or_zero();
        for p in m.points.iter_mut() {
            let on_a = ca.iso.transform_point(p.local_a);
            let on_b = cb.iso.transform_point(p.local_b);
            p.separation = (on_b - on_a).dot(normal);
            p.point = 0.5 * (on_a + on_b);
        }
        m.normal = normal;
    }
    pair.touching = pair.manifolds.iter().any(|m| m.points.iter().any(|p| p.separation <= TOUCHING * ctx.unit));
    true
}

#[cfg(test)]
mod tests {
    /// Every per-step pass walks the pair array, and a pair that spills onto
    /// a third cache line made all of them slower on a 4000-body pile (the
    /// whole step went from 8.5 ms to 12). Keep it within two lines.
    #[test]
    fn a_pair_fits_two_cache_lines() {
        assert!(std::mem::size_of::<super::Pair>() <= 128, "Pair is {} bytes", std::mem::size_of::<super::Pair>());
    }
}
