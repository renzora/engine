//! Four contacts solved at once.
//!
//! Within a colour no two contacts share a moving body (see `solver::color`),
//! so four of them can be solved side by side: each of their numbers sits in
//! one lane of a four-wide value, and every step of the solve (separation,
//! normal impulse, friction, twist, rolling) is done for all four lanes in
//! one instruction. This is Box3D's layout. The scalar solve spent most of
//! its time on a contact at a time: branching on which sides exist, chasing
//! each body, rotating each anchor; here a lane with no body just holds
//! zeros, and the branches become lane selects.
//!
//! The four-wide values are plain `[f32; 4]` arrays with lane-by-lane
//! arithmetic, which the compiler turns into SSE (or NEON, or WebAssembly
//! SIMD) without any platform code, so the web build solves the same way.
//!
//! A contact's masses are fixed at the start of the step, as Box3D does:
//! each lane keeps the inverse mass and world inverse inertia its bodies had
//! then, instead of re-reading the bodies' (turned) inertia every substep.
//! The effective masses were already the step-start ones.

use std::ops::{Add, Mul, Neg, Sub};

use glam::{Mat3, Quat, Vec3};

use super::{constraint, Bodies, Job, SolverBody};
use crate::engine::contact::MAX_POINTS;
use crate::engine::world::{Pair, World};

/// Contacts in one wide constraint.
pub(super) const LANES: usize = 4;
/// A lane with no body, or no contact.
pub(super) const NONE: u32 = u32::MAX;

/// Whether contacts are solved four at a time on this machine. Written as
/// lane-by-lane loops the arithmetic stayed scalar (the compiler did not
/// turn it into vector instructions at this optimisation level, and the
/// four-wide solve then ran half as fast as the scalar one), so it is done
/// with SSE explicitly, which every x86-64 processor has. Elsewhere the
/// solver keeps solving a contact at a time.
pub(super) const ENABLED: bool = cfg!(target_arch = "x86_64");

#[cfg(target_arch = "x86_64")]
mod raw {
    //! SSE, through the four-float array `F4` keeps (16-byte aligned, so
    //! the conversions are plain moves the compiler removes).
    use std::arch::x86_64::*;

    pub type R = __m128;

    #[inline(always)]
    pub fn load(a: [f32; 4]) -> R {
        // SAFETY: `__m128` and `[f32; 4]` are the same 16 bytes.
        unsafe { std::mem::transmute::<[f32; 4], R>(a) }
    }
    #[inline(always)]
    pub fn store(r: R) -> [f32; 4] {
        // SAFETY: as for `load`.
        unsafe { std::mem::transmute::<R, [f32; 4]>(r) }
    }
    // SAFETY (every `unsafe` below): these SSE instructions are part of the
    // x86-64 baseline, so every processor this code is built for has them.
    #[inline(always)]
    pub fn add(a: R, b: R) -> R {
        unsafe { _mm_add_ps(a, b) }
    }
    #[inline(always)]
    pub fn sub(a: R, b: R) -> R {
        unsafe { _mm_sub_ps(a, b) }
    }
    #[inline(always)]
    pub fn mul(a: R, b: R) -> R {
        unsafe { _mm_mul_ps(a, b) }
    }
    #[inline(always)]
    pub fn div(a: R, b: R) -> R {
        unsafe { _mm_div_ps(a, b) }
    }
    #[inline(always)]
    pub fn min(a: R, b: R) -> R {
        unsafe { _mm_min_ps(a, b) }
    }
    #[inline(always)]
    pub fn max(a: R, b: R) -> R {
        unsafe { _mm_max_ps(a, b) }
    }
    #[inline(always)]
    pub fn sqrt(a: R) -> R {
        unsafe { _mm_sqrt_ps(a) }
    }
    /// All ones in each lane where `a > b`.
    #[inline(always)]
    pub fn gt(a: R, b: R) -> R {
        unsafe { _mm_cmpgt_ps(a, b) }
    }
    #[inline(always)]
    pub fn and(a: R, b: R) -> R {
        unsafe { _mm_and_ps(a, b) }
    }
    /// `a` where `m` is set, else `b`.
    #[inline(always)]
    pub fn select(m: R, a: R, b: R) -> R {
        unsafe { _mm_or_ps(_mm_and_ps(m, a), _mm_andnot_ps(m, b)) }
    }
}

#[cfg(not(target_arch = "x86_64"))]
mod raw {
    //! Lane by lane, where `ENABLED` is off; kept so the module builds
    //! everywhere.
    pub type R = [f32; 4];

    #[inline(always)]
    fn zip(a: R, b: R, f: impl Fn(f32, f32) -> f32) -> R {
        std::array::from_fn(|i| f(a[i], b[i]))
    }
    pub fn load(a: [f32; 4]) -> R {
        a
    }
    pub fn store(r: R) -> [f32; 4] {
        r
    }
    pub fn add(a: R, b: R) -> R {
        zip(a, b, |x, y| x + y)
    }
    pub fn sub(a: R, b: R) -> R {
        zip(a, b, |x, y| x - y)
    }
    pub fn mul(a: R, b: R) -> R {
        zip(a, b, |x, y| x * y)
    }
    pub fn div(a: R, b: R) -> R {
        zip(a, b, |x, y| x / y)
    }
    pub fn min(a: R, b: R) -> R {
        zip(a, b, f32::min)
    }
    pub fn max(a: R, b: R) -> R {
        zip(a, b, f32::max)
    }
    pub fn sqrt(a: R) -> R {
        a.map(f32::sqrt)
    }
    pub fn gt(a: R, b: R) -> R {
        zip(a, b, |x, y| f32::from_bits(if x > y { u32::MAX } else { 0 }))
    }
    pub fn and(a: R, b: R) -> R {
        zip(a, b, |x, y| f32::from_bits(x.to_bits() & y.to_bits()))
    }
    pub fn select(m: R, a: R, b: R) -> R {
        std::array::from_fn(|i| if m[i].to_bits() != 0 { a[i] } else { b[i] })
    }
}

/// Four `f32`s, one per lane.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C, align(16))]
pub(super) struct F4([f32; LANES]);

/// A lane mask from a comparison: all bits set where it held.
#[derive(Clone, Copy)]
struct Mask(raw::R);

impl Mask {
    #[inline(always)]
    fn and(self, o: Mask) -> Mask {
        Mask(raw::and(self.0, o.0))
    }

    /// `a` in the lanes the mask holds, `b` in the rest.
    #[inline(always)]
    fn select(self, a: F4, b: F4) -> F4 {
        F4::from_raw(raw::select(self.0, a.raw(), b.raw()))
    }
}

impl F4 {
    const ZERO: F4 = F4([0.0; LANES]);
    const ONE: F4 = F4([1.0; LANES]);

    #[inline(always)]
    fn raw(self) -> raw::R {
        raw::load(self.0)
    }

    #[inline(always)]
    fn from_raw(r: raw::R) -> F4 {
        F4(raw::store(r))
    }

    #[inline(always)]
    fn splat(v: f32) -> F4 {
        F4([v; LANES])
    }

    #[inline(always)]
    fn max(self, o: F4) -> F4 {
        F4::from_raw(raw::max(self.raw(), o.raw()))
    }

    #[inline(always)]
    fn min(self, o: F4) -> F4 {
        F4::from_raw(raw::min(self.raw(), o.raw()))
    }

    #[inline(always)]
    fn sqrt(self) -> F4 {
        F4::from_raw(raw::sqrt(self.raw()))
    }

    #[inline(always)]
    fn div(self, o: F4) -> F4 {
        F4::from_raw(raw::div(self.raw(), o.raw()))
    }

    #[inline(always)]
    fn gt(self, o: F4) -> Mask {
        Mask(raw::gt(self.raw(), o.raw()))
    }
}

macro_rules! lanewise {
    ($trait:ident, $f:ident) => {
        impl $trait for F4 {
            type Output = F4;
            #[inline(always)]
            fn $f(self, o: F4) -> F4 {
                F4::from_raw(raw::$f(self.raw(), o.raw()))
            }
        }
    };
}
lanewise!(Add, add);
lanewise!(Sub, sub);
lanewise!(Mul, mul);

impl Neg for F4 {
    type Output = F4;
    #[inline(always)]
    fn neg(self) -> F4 {
        F4::ZERO - self
    }
}

/// Four vectors, one per lane, held as a lane array per axis.
#[derive(Clone, Copy, Debug, Default)]
struct V3 {
    x: F4,
    y: F4,
    z: F4,
}

impl V3 {
    #[inline(always)]
    fn dot(self, o: V3) -> F4 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    #[inline(always)]
    fn cross(self, o: V3) -> V3 {
        V3 { x: self.y * o.z - self.z * o.y, y: self.z * o.x - self.x * o.z, z: self.x * o.y - self.y * o.x }
    }

    #[inline(always)]
    fn scale(self, s: F4) -> V3 {
        V3 { x: self.x * s, y: self.y * s, z: self.z * s }
    }

    /// Axis by axis, for a per-axis inverse mass.
    #[inline(always)]
    fn mul(self, o: V3) -> V3 {
        V3 { x: self.x * o.x, y: self.y * o.y, z: self.z * o.z }
    }

    fn set(&mut self, lane: usize, v: Vec3) {
        (self.x.0[lane], self.y.0[lane], self.z.0[lane]) = (v.x, v.y, v.z);
    }

    fn get(&self, lane: usize) -> Vec3 {
        Vec3::new(self.x.0[lane], self.y.0[lane], self.z.0[lane])
    }
}

impl Add for V3 {
    type Output = V3;
    #[inline(always)]
    fn add(self, o: V3) -> V3 {
        V3 { x: self.x + o.x, y: self.y + o.y, z: self.z + o.z }
    }
}

impl Sub for V3 {
    type Output = V3;
    #[inline(always)]
    fn sub(self, o: V3) -> V3 {
        V3 { x: self.x - o.x, y: self.y - o.y, z: self.z - o.z }
    }
}

/// Four 3×3 matrices, by rows.
#[derive(Clone, Copy, Debug, Default)]
struct M3 {
    rows: [V3; 3],
}

impl M3 {
    #[inline(always)]
    fn mul(&self, v: V3) -> V3 {
        V3 { x: self.rows[0].dot(v), y: self.rows[1].dot(v), z: self.rows[2].dot(v) }
    }

    fn set(&mut self, lane: usize, m: Mat3) {
        for (k, row) in self.rows.iter_mut().enumerate() {
            row.set(lane, m.row(k));
        }
    }
}

/// Four rotations.
#[derive(Clone, Copy, Debug)]
struct Q4 {
    v: V3,
    w: F4,
}

impl Default for Q4 {
    fn default() -> Self {
        Q4 { v: V3::default(), w: F4::ONE }
    }
}

impl Q4 {
    #[inline(always)]
    fn rotate(self, r: V3) -> V3 {
        let t = self.v.cross(r).scale(F4::splat(2.0));
        r + t.scale(self.w) + self.v.cross(t)
    }

    fn set(&mut self, lane: usize, q: Quat) {
        self.v.set(lane, Vec3::new(q.x, q.y, q.z));
        self.w.0[lane] = q.w;
    }
}

/// One side of four contacts: which body each lane reads, whether the
/// contact pushes it, and the masses it pushes with (zero where it does not).
#[derive(Clone, Copy, Debug)]
struct Side {
    slot: [u32; LANES],
    write: [bool; LANES],
    inv_m: V3,
    inv_i: M3,
}

impl Default for Side {
    fn default() -> Self {
        Side { slot: [NONE; LANES], write: [false; LANES], inv_m: V3::default(), inv_i: M3::default() }
    }
}

/// The bodies' motion as one side of a wide constraint sees it.
#[derive(Clone, Copy, Default)]
struct State {
    v: V3,
    w: V3,
    dp: V3,
    dq: Q4,
}

/// Read a side's bodies into lanes; a lane with none reads as still and
/// unmoved. `moved` also reads how far each has moved this step.
#[inline(always)]
fn gather(bodies: &Bodies, side: &Side, moved: bool) -> State {
    let mut s = State::default();
    for (lane, &slot) in side.slot.iter().enumerate() {
        if slot == NONE {
            continue;
        }
        // SAFETY: colouring gives this wide constraint's bodies to this
        // thread for the stage (see `solver::color`); a side it does not
        // push is only read.
        let b = unsafe { &*bodies.at(slot as usize) };
        s.v.set(lane, b.v);
        s.w.set(lane, b.w);
        if moved {
            s.dp.set(lane, b.dp);
            s.dq.set(lane, b.dq);
        }
    }
    s
}

/// Write back the velocities of the bodies a side pushes.
#[inline(always)]
fn scatter(bodies: &Bodies, side: &Side, s: &State) {
    for lane in 0..LANES {
        if side.write[lane] {
            // SAFETY: as for `gather`; only a pushed (moving) body is written,
            // and colouring gives it to this lane alone.
            let b = unsafe { bodies.at(side.slot[lane] as usize) };
            b.v = s.v.get(lane);
            b.w = s.w.get(lane);
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct WidePoint {
    ra: V3,
    rb: V3,
    adjusted: F4,
    normal_mass: F4,
    normal_impulse: F4,
    max_normal_impulse: F4,
    /// Approach speed at the start of the step, for restitution.
    relative_velocity: F4,
}

/// Four contact manifolds, lane by lane. A lane with fewer points than
/// `MAX_POINTS` holds zero mass in the rest, which then push nothing.
#[derive(Clone, Copy, Debug)]
pub(super) struct Wide {
    /// The most points any lane has; the rest are never visited.
    count: usize,
    a: Side,
    b: Side,
    normal: V3,
    tangents: [V3; 2],
    friction: F4,
    restitution: F4,
    rolling: F4,
    /// Rolling resistance's lever (see `solver::solve_contact`).
    lever: F4,
    twist_radius: F4,
    tangent_speed: [F4; 2],
    bias_rate: F4,
    mass_scale: F4,
    impulse_scale: F4,
    points: [WidePoint; MAX_POINTS],
    friction_ra: V3,
    friction_rb: V3,
    tangent_mass: [F4; 2],
    tangent_impulse: [F4; 2],
    twist_mass: F4,
    twist_impulse: F4,
    rolling_impulse: V3,
}

/// Lay up to four one-manifold jobs out side by side, straight from their
/// pairs. `lanes` names them by index into `jobs`, `NONE` for an empty lane.
/// Each lane's numbers come from the same `solver::constraint` the scalar
/// solve uses, built on the stack and spread into the lane; a contact
/// solved four-wide never goes through the constraint array at all.
pub(super) fn build(lanes: [u32; LANES], jobs: &[Job], world: &World, bodies: &[SolverBody]) -> Wide {
    let mut w = Wide {
        count: 0,
        a: Side::default(),
        b: Side::default(),
        normal: V3::default(),
        tangents: [V3::default(); 2],
        friction: F4::ZERO,
        restitution: F4::ZERO,
        rolling: F4::ZERO,
        lever: F4::ZERO,
        twist_radius: F4::ZERO,
        tangent_speed: [F4::ZERO; 2],
        bias_rate: F4::ZERO,
        mass_scale: F4::ONE,
        impulse_scale: F4::ZERO,
        points: [WidePoint::default(); MAX_POINTS],
        friction_ra: V3::default(),
        friction_rb: V3::default(),
        tangent_mass: [F4::ZERO; 2],
        tangent_impulse: [F4::ZERO; 2],
        twist_mass: F4::ZERO,
        twist_impulse: F4::ZERO,
        rolling_impulse: V3::default(),
    };
    for (lane, &index) in lanes.iter().enumerate() {
        if index == NONE {
            continue;
        }
        let job = &jobs[index as usize];
        let Some(m) = world.pairs.list()[job.pair as usize].manifolds.first() else { continue };
        let c = &constraint(world, bodies, job, m);
        w.count = w.count.max(c.points.len());
        w.restitution.0[lane] = c.restitution;
        let side = |side: &mut Side, at: Option<usize>, push: Option<usize>| {
            side.slot[lane] = at.map_or(NONE, |i| i as u32);
            if let Some(i) = push.filter(|&i| bodies[i].dynamic) {
                side.write[lane] = true;
                side.inv_m.set(lane, bodies[i].inv_m);
                side.inv_i.set(lane, bodies[i].inv_i);
            }
        };
        side(&mut w.a, c.a, c.push_a);
        side(&mut w.b, c.b, c.push_b);
        w.normal.set(lane, c.normal);
        w.tangents[0].set(lane, c.tangents[0]);
        w.tangents[1].set(lane, c.tangents[1]);
        w.friction.0[lane] = c.friction;
        w.rolling.0[lane] = c.rolling_resistance;
        if let Some(p) = c.points.first() {
            let lever = [c.a.map(|_| p.ra.length()), c.b.map(|_| p.rb.length())].into_iter().flatten().fold(f32::MAX, f32::min);
            w.lever.0[lane] = if lever == f32::MAX { 0.0 } else { lever };
        }
        w.twist_radius.0[lane] = c.twist_radius;
        w.tangent_speed[0].0[lane] = c.tangent_speed[0];
        w.tangent_speed[1].0[lane] = c.tangent_speed[1];
        w.bias_rate.0[lane] = c.soft.bias_rate;
        w.mass_scale.0[lane] = c.soft.mass_scale;
        w.impulse_scale.0[lane] = c.soft.impulse_scale;
        let mut rolling = Vec3::ZERO;
        for (k, p) in c.points.iter().enumerate() {
            let wp = &mut w.points[k];
            wp.ra.set(lane, p.ra);
            wp.rb.set(lane, p.rb);
            wp.adjusted.0[lane] = p.adjusted;
            wp.normal_mass.0[lane] = p.normal_mass;
            wp.normal_impulse.0[lane] = p.normal_impulse;
            wp.max_normal_impulse.0[lane] = p.max_normal_impulse;
            wp.relative_velocity.0[lane] = p.relative_velocity;
            rolling += p.rolling_impulse;
        }
        w.friction_ra.set(lane, c.friction_ra);
        w.friction_rb.set(lane, c.friction_rb);
        w.tangent_mass[0].0[lane] = c.tangent_mass[0];
        w.tangent_mass[1].0[lane] = c.tangent_mass[1];
        w.tangent_impulse[0].0[lane] = c.tangent_impulse[0];
        w.tangent_impulse[1].0[lane] = c.tangent_impulse[1];
        w.twist_mass.0[lane] = c.twist_mass;
        w.twist_impulse.0[lane] = c.twist_impulse;
        // The scalar solve keeps the manifold's rolling impulse on its first
        // point; carried points can hold some too, and warm starting applies
        // them all, so the lane holds their sum.
        w.rolling_impulse.set(lane, rolling);
    }
    w
}

#[inline(always)]
fn apply(w: &Wide, sa: &mut State, sb: &mut State, ra: V3, rb: V3, p: V3) {
    sa.v = sa.v - w.a.inv_m.mul(p);
    sa.w = sa.w - w.a.inv_i.mul(ra.cross(p));
    sb.v = sb.v + w.b.inv_m.mul(p);
    sb.w = sb.w + w.b.inv_i.mul(rb.cross(p));
}

#[inline(always)]
fn apply_angular(w: &Wide, sa: &mut State, sb: &mut State, l: V3) {
    sa.w = sa.w - w.a.inv_i.mul(l);
    sb.w = sb.w + w.b.inv_i.mul(l);
}

/// `solver::warm_start`, four at a time.
pub(super) fn warm_start(bodies: &Bodies, w: &mut Wide) {
    let (mut sa, mut sb) = (gather(bodies, &w.a, false), gather(bodies, &w.b, false));
    for p in &w.points[..w.count] {
        apply(w, &mut sa, &mut sb, p.ra, p.rb, w.normal.scale(p.normal_impulse));
    }
    apply_angular(w, &mut sa, &mut sb, w.rolling_impulse);
    let friction = w.tangents[0].scale(w.tangent_impulse[0]) + w.tangents[1].scale(w.tangent_impulse[1]);
    apply(w, &mut sa, &mut sb, w.friction_ra, w.friction_rb, friction);
    apply_angular(w, &mut sa, &mut sb, w.normal.scale(w.twist_impulse));
    scatter(bodies, &w.a, &sa);
    scatter(bodies, &w.b, &sb);
}

/// `solver::solve_contact`, four at a time; see it for what each part does.
pub(super) fn solve(bodies: &Bodies, w: &mut Wide, inv_h: f32, max_push: f32, use_bias: bool) {
    let (mut sa, mut sb) = (gather(bodies, &w.a, true), gather(bodies, &w.b, true));
    let mut total = F4::ZERO;
    let n = w.count;
    for k in 0..n {
        // The relax pass walks the points the other way round; a lane with
        // fewer points just meets its empty ones first.
        let at = if use_bias { k } else { n - 1 - k };
        let p = w.points[at];
        let moved_a = sa.dp + sa.dq.rotate(p.ra) - p.ra;
        let moved_b = sb.dp + sb.dq.rotate(p.rb) - p.rb;
        let s = (moved_b - moved_a + p.rb - p.ra).dot(w.normal) + p.adjusted;
        // Apart: close the gap, no more. Touching: the soft push, in the
        // solve pass only.
        let apart = s.gt(F4::ZERO);
        let (bias, mass_scale, impulse_scale) = if use_bias {
            (
                apart.select(s * F4::splat(inv_h), (w.bias_rate * s).max(F4::splat(-max_push))),
                apart.select(F4::ONE, w.mass_scale),
                apart.select(F4::ZERO, w.impulse_scale),
            )
        } else {
            (apart.select(s * F4::splat(inv_h), F4::ZERO), F4::ONE, F4::ZERO)
        };
        let dv = (sb.v + sb.w.cross(p.rb)) - (sa.v + sa.w.cross(p.ra));
        let vn = dv.dot(w.normal);
        let impulse = -(p.normal_mass * mass_scale * (vn + bias)) - impulse_scale * p.normal_impulse;
        let new = (p.normal_impulse + impulse).max(F4::ZERO);
        let delta = new - p.normal_impulse;
        let slot = &mut w.points[at];
        slot.normal_impulse = new;
        slot.max_normal_impulse = slot.max_normal_impulse.max(delta);
        total = total + new;
        apply(w, &mut sa, &mut sb, p.ra, p.rb, w.normal.scale(delta));
    }

    // Friction at the centre, in a round cone of the whole load.
    let limit = w.friction * total;
    let dv = (sb.v + sb.w.cross(w.friction_rb)) - (sa.v + sa.w.cross(w.friction_ra));
    let old = w.tangent_impulse;
    let mut next = [F4::ZERO; 2];
    for (k, n) in next.iter_mut().enumerate() {
        *n = old[k] - w.tangent_mass[k] * (dv.dot(w.tangents[k]) - w.tangent_speed[k]);
    }
    let len = (next[0] * next[0] + next[1] * next[1]).sqrt();
    // Past the limit, back onto the cone's edge. The limit is never below
    // zero, so a lane past it has a length above zero to divide by.
    let scale = len.gt(limit).select(limit.div(len), F4::ONE);
    next = [next[0] * scale, next[1] * scale];
    w.tangent_impulse = next;
    let delta = w.tangents[0].scale(next[0] - old[0]) + w.tangents[1].scale(next[1] - old[1]);
    apply(w, &mut sa, &mut sb, w.friction_ra, w.friction_rb, delta);

    // Twist about the normal.
    let twist_limit = w.friction * w.twist_radius * total;
    let wn = (sb.w - sa.w).dot(w.normal);
    let next = (w.twist_impulse - w.twist_mass * wn).max(-twist_limit).min(twist_limit);
    let delta = next - w.twist_impulse;
    w.twist_impulse = next;
    apply_angular(w, &mut sa, &mut sb, w.normal.scale(delta));

    // Rolling resistance, in the lanes that have it and are turning.
    let roll = sb.w - sa.w;
    let len = roll.dot(roll).sqrt();
    let turning = w.rolling.gt(F4::ZERO).and(len.gt(F4::splat(1e-9)));
    let dir = roll.scale(turning.select(F4::ONE.div(len), F4::ZERO));
    let k = dir.dot(w.a.inv_i.mul(dir)) + dir.dot(w.b.inv_i.mul(dir));
    let resist = turning.and(k.gt(F4::splat(1e-12)));
    let step = resist.select(len.div(k), F4::ZERO);
    let max = w.rolling * total * w.lever;
    let next = w.rolling_impulse - dir.scale(step);
    // Held within a ball of `max`; a lane not resisting keeps its impulse.
    let next_len = next.dot(next).sqrt();
    let next = next.scale(next_len.gt(max).select(max.div(next_len), F4::ONE));
    let clamped = V3 {
        x: resist.select(next.x, w.rolling_impulse.x),
        y: resist.select(next.y, w.rolling_impulse.y),
        z: resist.select(next.z, w.rolling_impulse.z),
    };
    let delta = clamped - w.rolling_impulse;
    w.rolling_impulse = clamped;
    apply_angular(w, &mut sa, &mut sb, delta);

    scatter(bodies, &w.a, &sa);
    scatter(bodies, &w.b, &sb);
}

/// Whether any lane can bounce.
pub(super) fn bounces(w: &Wide) -> bool {
    w.restitution != F4::ZERO
}

/// `solver::apply_restitution`, four at a time: once at the end of the step,
/// a bounce for each point that met fast enough and pushed.
pub(super) fn restitution(bodies: &Bodies, w: &mut Wide, threshold: f32) {
    if w.restitution == F4::ZERO {
        return;
    }
    let (mut sa, mut sb) = (gather(bodies, &w.a, false), gather(bodies, &w.b, false));
    let bouncy = w.restitution.gt(F4::ZERO);
    for k in 0..w.count {
        let p = w.points[k];
        let hit = bouncy.and(F4::splat(-threshold).gt(p.relative_velocity)).and(p.max_normal_impulse.gt(F4::ZERO));
        let vn = ((sb.v + sb.w.cross(p.rb)) - (sa.v + sa.w.cross(p.ra))).dot(w.normal);
        let impulse = -(p.normal_mass * (vn + w.restitution * p.relative_velocity));
        let new = hit.select((p.normal_impulse + impulse).max(F4::ZERO), p.normal_impulse);
        let delta = new - p.normal_impulse;
        let slot = &mut w.points[k];
        slot.normal_impulse = new;
        slot.max_normal_impulse = slot.max_normal_impulse.max(delta);
        apply(w, &mut sa, &mut sb, p.ra, p.rb, w.normal.scale(delta));
    }
    scatter(bodies, &w.a, &sa);
    scatter(bodies, &w.b, &sb);
}

/// Write one lane's results back into its pair, as `solver::solve`'s
/// write-back does for a constraint: the impulses for warm starting and
/// contact reports, each point's separation as it is after the step, and
/// whether the pair is touching.
pub(super) fn store(w: &Wide, lane: usize, pair: &mut Pair, solved: &[SolverBody], touching: f32) {
    let Some(m) = pair.manifolds.first_mut() else { return };
    m.tangent_impulse = [w.tangent_impulse[0].0[lane], w.tangent_impulse[1].0[lane]];
    m.twist_impulse = w.twist_impulse.0[lane];
    let normal = w.normal.get(lane);
    let body = |slot: u32| (slot != NONE).then(|| &solved[slot as usize]);
    let (ba, bb) = (body(w.a.slot[lane]), body(w.b.slot[lane]));
    let moved = |s: Option<&SolverBody>, r: Vec3| s.map_or(Vec3::ZERO, |s| s.dp + s.dq * r - r);
    for (k, p) in m.points.iter_mut().enumerate() {
        let wp = &w.points[k];
        p.normal_impulse = wp.normal_impulse.0[lane];
        p.max_normal_impulse = wp.max_normal_impulse.0[lane];
        p.rolling_impulse = if k == 0 { w.rolling_impulse.get(lane) } else { Vec3::ZERO };
        let (ra, rb) = (wp.ra.get(lane), wp.rb.get(lane));
        p.separation = (moved(bb, rb) - moved(ba, ra) + rb - ra).dot(normal) + wp.adjusted.0[lane];
    }
    pair.touching = pair.manifolds.iter().any(|m| m.points.iter().any(|p| p.separation <= touching));
}
