//! The solver: soft constraints with substepping and relaxation, for
//! contacts and joints alike.
//!
//! This follows the "soft step" of Box2D v3. A step is cut into substeps;
//! each substep integrates velocities, warm starts with the impulses already
//! found, solves joints then contacts with a *soft* position correction, moves
//! the bodies, then solves again with the correction switched off (relaxing)
//! so the push that fixed an overlap does not leave as a bounce. Restitution
//! is applied once at the end, from the speed the contact had before solving.
//!
//! Soft means a constraint behaves like a stiff damped spring of a set
//! frequency instead of an infinitely stiff one: errors are removed over a
//! few substeps rather than in one jump, which is what keeps tall stacks,
//! heavy-on-light piles and long chains from exploding. The frequency is
//! capped to a quarter of the substep rate so the spring is always resolved.
//!
//! ## Threads
//!
//! A large step is solved on several threads. Contacts are *coloured* first:
//! no two contacts of one colour touch the same moving body, so every
//! contact of a colour can be solved at once, on any thread, without two
//! threads ever writing one body. Threads run the substeps in lock-step,
//! meeting at a spin barrier after each colour. Joints, far fewer, are solved
//! by one thread while the others wait.
//!
//! Colours are kept between steps (on the pair, see `Pair::color`): a
//! contact keeps the colour it had for as long as neither of its bodies has
//! given that colour to another contact, and only new contacts look for one.
//! The contacts are laid out colour by colour, so a colour is one run of the
//! array, and since each pair knows where its run starts, building the
//! constraints before the substeps and writing the impulses back after them
//! both run on every thread, a pair per task. Those two passes used to run on
//! one thread and took 3 of a 4000-body heap's 12 ms.
//!
//! Every step is laid out in colours, threaded or not, and within a colour
//! the order cannot matter, so a step gives the same result on one core or
//! sixteen, and whether it was big enough to share out changes nothing.

use std::cell::UnsafeCell;
use std::f32::consts::PI;
use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering};

use glam::{Mat3, Quat, Vec3};

use crate::engine::contact::MAX_POINTS;
use crate::engine::inline::Inline;
use crate::engine::joint::{self, Side, Soft, Step};
use crate::engine::world::{BodyKind, CachedManifold, World, NO_COLOR, TOUCHING};

mod wide;

/// Speeds (metres per second) under which a contact does not bounce:
/// without it a resting body jitters on a bouncy floor forever.
const RESTITUTION_THRESHOLD: f32 = 1.0;
/// Most a body turns in one substep, in radians. Past this the rotation
/// integrator is inaccurate enough to tunnel.
const MAX_ROTATION: f32 = 0.25 * PI;
/// Colours the colouring may use; a contact that fits none is solved by one
/// thread after the others.
const MAX_COLORS: usize = 24;
/// A job's colour when it fits none: solved last, on one thread.
const OVERFLOW: u8 = MAX_COLORS as u8;
/// Contact points below which a step stays on one thread: enough for two
/// threads' worth (`POINTS_PER_THREAD`). It was 2048, from before the
/// threads shared a cache (see `affinity`), and a 1000-body heap hovers
/// around that many: more than half its steps ran their substeps on one
/// thread, 1.3 ms against 0.4 shared. At 800 the heap stepped in 1.03 ms
/// rather than 1.30, a 500-body one in 0.65 rather than 0.73, and going lower
/// changed nothing.
const PARALLEL_POINTS: usize = 2 * POINTS_PER_THREAD;
/// The radius (metres) of the patch a lone contact point is taken to press,
/// for twist friction: about what a hard ball flattens on a hard floor.
const TWIST_PATCH: f32 = 0.01;
/// Contact points each solver thread takes. Past about this few, a colour's
/// share per thread is so small the barriers cost more than the work. It was
/// a thousand, which held a collapsing 1000-body pile (about 2500 points) to
/// two threads; at 400 it gets six and its substeps took a fifth less time
/// (1.07 ms to 0.85), and a 4000-body pile's went from 1.68 ms to 1.45.
const POINTS_PER_THREAD: usize = 400;
/// Moving bodies below which their solver state is built on one thread. At
/// 1024 a 1000-body pile built its 1000 on one thread, 0.15 ms a step; at 256
/// the pool takes them for 0.07.
const PARALLEL_BODIES: usize = 256;
/// Contact manifolds below which constraints are built and stored on one
/// thread: each is a few hundred nanoseconds of work.
const PARALLEL_MANIFOLDS: usize = 512;

/// A body's state during the step. Static colliders have none: they read as
/// zero velocity and infinite mass.
///
/// Laid out by hand, hottest first: the contact passes read and write only
/// `dq`, `v`, `w` and `dp` (plus `dynamic`), and every one of those reads is a
/// jump to a body somewhere else in the array. Left to the compiler, which
/// orders fields by alignment, they were spread over the whole struct (about
/// 300 bytes) and each body touched cost several cache lines; here they fill
/// exactly the first one, and the masses the one-at-a-time solve also needs
/// sit in the next.
#[derive(Clone, Copy, Debug)]
#[repr(C, align(64))]
pub(crate) struct SolverBody {
    /// The rotation since the step began.
    dq: Quat,
    v: Vec3,
    w: Vec3,
    /// How far the centre of mass has moved since the step began.
    dp: Vec3,
    index: u32,
    dynamic: bool,
    inv_m: Vec3,
    inv_i: Mat3,
    inv_i_local: Mat3,
    /// Inertia in the body's own frame, for the gyroscopic term. Zero where it
    /// is skipped: a body that cannot turn freely about every axis (a locked
    /// or planar one, or one with no inertia to speak of).
    i_local: Mat3,
    q: Quat,
    q0: Quat,
    com0: Vec3,
    gravity: Vec3,
    force: Vec3,
    torque: Vec3,
    linear_damping: f32,
    angular_damping: f32,
    lock_angular: Mat3,
    /// Some axis is locked, so `lock_angular` is not the identity.
    locked: bool,
    max_v: f32,
    max_w: f32,
    dominance: i8,
}

#[derive(Clone, Copy, Debug, Default)]
struct Point {
    ra: Vec3,
    rb: Vec3,
    /// Separation less the anchors' offset along the normal at the start.
    adjusted: f32,
    normal_mass: f32,
    normal_impulse: f32,
    rolling_impulse: Vec3,
    max_normal_impulse: f32,
    relative_velocity: f32,
}

#[derive(Clone, Debug)]
struct Constraint {
    a: Option<usize>,
    b: Option<usize>,
    /// The sides the contact pushes: `a` and `b`, less the one that
    /// dominates the other (see `BodyDesc::dominance`). Its velocity still
    /// counts, so the weaker body is shoved out of its way.
    push_a: Option<usize>,
    push_b: Option<usize>,
    normal: Vec3,
    tangents: [Vec3; 2],
    friction: f32,
    restitution: f32,
    rolling_resistance: f32,
    /// The surface's own speed along each tangent (a conveyor belt).
    tangent_speed: [f32; 2],
    soft: Soft,
    points: Inline<Point, MAX_POINTS>,
    /// Friction, held once for the whole manifold at the centre of its
    /// points (see `solve_contact`): the anchor from each centre of mass,
    /// the effective mass along each tangent and about the normal, and the
    /// impulses found so far.
    friction_ra: Vec3,
    friction_rb: Vec3,
    tangent_mass: [f32; 2],
    tangent_impulse: [f32; 2],
    twist_mass: f32,
    twist_impulse: f32,
    /// The lever twist friction acts through: how far the contact patch
    /// reaches from its centre.
    twist_radius: f32,
}

/// One pair's contacts as the solver schedules them: its manifolds become
/// `len` constraints from `at` on, all of one colour and solved one after
/// another by one thread, since they share both bodies.
#[derive(Clone, Copy, Debug)]
struct Job {
    /// The pair's slot in the store, which holds still until the step ends.
    pair: u32,
    a: Option<usize>,
    b: Option<usize>,
    push_a: Option<usize>,
    push_b: Option<usize>,
    soft: Soft,
    color: u8,
    /// Its first constraint in the constraint array; for a job solved
    /// four-wide (see `wide`), which has none there, its group times four
    /// plus its lane.
    at: u32,
    len: u32,
    /// Contact points over all its constraints, counted as they are built.
    points: u32,
    /// Solved four at a time with others of its colour: one manifold, on a
    /// machine with the four-wide solve, and not in the overflow.
    wide: bool,
}

impl Job {
    fn constraints(&self) -> Range<usize> {
        self.at as usize..(self.at + self.len) as usize
    }
}

/// The solver's working arrays, kept between steps. Built fresh each step,
/// the contacts alone grew to megabytes through several reallocations, and
/// every fresh page cost a fault as the system handed it over zeroed: a
/// large part of a big heap's setup time. Cleared and refilled, they reach
/// their size once.
///
/// Scratch only, so a snapshot (`World::clone`) does not copy it.
#[derive(Default)]
pub(crate) struct Scratch {
    constraints: Vec<Constraint>,
    bodies: Vec<SolverBody>,
    slot: Vec<usize>,
    /// The bodies the solver moves this step, by body index, in slot order.
    order: Vec<u32>,
    /// Jobs in pair order, then the same jobs in colour order.
    jobs: Vec<Job>,
    by_color: Vec<Job>,
    /// The colours each solver body has given out this step, one bit each.
    used: Vec<u32>,
    /// Which constraints each wide group holds, the jobs solved one at a
    /// time, and the wide groups themselves (see `wide`).
    plan: Vec<[u32; wide::LANES]>,
    scalar: Vec<u32>,
    wides: Vec<wide::Wide>,
}

impl Clone for Scratch {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl std::fmt::Debug for Scratch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Scratch")
    }
}

/// Shared mutable access to a slice from several threads. Every use below
/// keeps to one rule: within a stage, no element is touched by two threads.
/// Colouring guarantees it for contacts and their bodies; integration splits
/// bodies into disjoint ranges; joints run on one thread while the others
/// wait at a barrier.
struct Cells<'a, T> {
    items: &'a [UnsafeCell<T>],
}

// SAFETY: see the type's rule; the barriers between stages order every
// write before every later read.
unsafe impl<T: Send> Sync for Cells<'_, T> {}

impl<'a, T> Cells<'a, T> {
    fn new(slice: &'a mut [T]) -> Self {
        // SAFETY: `UnsafeCell<T>` has the same layout as `T`, and the
        // exclusive borrow is held for `'a`.
        let items = unsafe { &*(slice as *mut [T] as *const [UnsafeCell<T>]) };
        Self { items }
    }

    fn len(&self) -> usize {
        self.items.len()
    }

    /// The element at `i`, to read or write.
    ///
    /// SAFETY (for the caller): no other thread may touch element `i` until
    /// the next barrier.
    #[allow(clippy::mut_from_ref)]
    unsafe fn at(&self, i: usize) -> &mut T {
        unsafe { &mut *self.items[i].get() }
    }
}

/// The bodies, as the hot loops read and write them.
type Bodies<'a> = Cells<'a, SolverBody>;

#[inline]
fn vel(bodies: &Bodies, i: Option<usize>, r: Vec3) -> Vec3 {
    match i {
        // SAFETY: the caller's stage owns this body.
        Some(i) => unsafe {
            let b = bodies.at(i);
            b.v + b.w.cross(r)
        },
        None => Vec3::ZERO,
    }
}

#[inline]
fn spin(bodies: &Bodies, i: Option<usize>) -> Vec3 {
    // SAFETY: as for `vel`.
    i.map_or(Vec3::ZERO, |i| unsafe { bodies.at(i).w })
}

fn apply(bodies: &Bodies, a: Option<usize>, b: Option<usize>, ra: Vec3, rb: Vec3, p: Vec3) {
    // SAFETY: as for `vel`.
    unsafe {
        if let Some(i) = a {
            let s = bodies.at(i);
            if s.dynamic {
                s.v -= s.inv_m * p;
                s.w -= s.inv_i * ra.cross(p);
            }
        }
        if let Some(i) = b {
            let s = bodies.at(i);
            if s.dynamic {
                s.v += s.inv_m * p;
                s.w += s.inv_i * rb.cross(p);
            }
        }
    }
}

fn apply_angular(bodies: &Bodies, a: Option<usize>, b: Option<usize>, l: Vec3) {
    // SAFETY: as for `vel`.
    unsafe {
        if let Some(i) = a {
            let s = bodies.at(i);
            if s.dynamic {
                s.w -= s.inv_i * l;
            }
        }
        if let Some(i) = b {
            let s = bodies.at(i);
            if s.dynamic {
                s.w += s.inv_i * l;
            }
        }
    }
}

/// A point's separation now, from how far its bodies have moved and turned
/// since the step began.
#[inline]
fn separation(bodies: &Bodies, a: Option<usize>, b: Option<usize>, normal: Vec3, p: &Point) -> f32 {
    // SAFETY: as for `vel`.
    separation_of(|i| unsafe { &*bodies.at(i) }, a, b, normal, p)
}

/// `separation`, reading the bodies through `body`: the write-back reads
/// them from every thread once they have stopped changing.
#[inline]
fn separation_of<'s>(body: impl Fn(usize) -> &'s SolverBody, a: Option<usize>, b: Option<usize>, normal: Vec3, p: &Point) -> f32 {
    let moved = |i: Option<usize>, r: Vec3| {
        i.map_or(Vec3::ZERO, |i| {
            let s = body(i);
            s.dp + s.dq * r - r
        })
    };
    (moved(b, p.rb) - moved(a, p.ra) + p.rb - p.ra).dot(normal) + p.adjusted
}

fn effective_mass(a: Option<&SolverBody>, b: Option<&SolverBody>, ra: Vec3, rb: Vec3, axis: Vec3) -> f32 {
    let part = |s: &SolverBody, r: Vec3| {
        let rn = r.cross(axis);
        axis.dot(s.inv_m * axis) + rn.dot(s.inv_i * rn)
    };
    let k = a.map_or(0.0, |s| part(s, ra)) + b.map_or(0.0, |s| part(s, rb));
    if k > 1e-12 {
        1.0 / k
    } else {
        0.0
    }
}

/// A joint between two solver slots (or fixed frames).
struct JointWork {
    index: u32,
    a: Side,
    b: Side,
}

/// Settings for one step.
#[derive(Clone, Copy)]
struct Params {
    substeps: u32,
    h: f32,
    inv_h: f32,
    max_push: f32,
    joint_soft: Soft,
    restitution_threshold: f32,
}

/// Run every substep of one world step.
pub(crate) fn solve(world: &mut World, dt: f32) {
    let started = std::time::Instant::now();
    let substeps = world.settings.substeps.max(1);
    let h = dt / substeps as f32;
    let inv_h = 1.0 / h;
    let unit = world.settings.length_unit;
    let gravity = world.settings.gravity;
    let hertz = world.settings.contact_hertz.min(0.25 * inv_h);
    let zeta = world.settings.contact_damping_ratio;
    let soft = Soft::new(hertz, zeta, h);
    let soft_static = Soft::new((2.0 * hertz).min(0.25 * inv_h), zeta, h);
    let params = Params {
        substeps,
        h,
        inv_h,
        max_push: world.settings.push_out_speed * unit,
        joint_soft: Soft::new(world.settings.joint_hertz.min(0.25 * inv_h), world.settings.joint_damping_ratio, h),
        restitution_threshold: RESTITUTION_THRESHOLD * unit,
    };

    // Solver bodies: every awake body that moves, plus the kinematic ones.
    let mut scratch = std::mem::take(&mut world.scratch);
    let mut slot = std::mem::take(&mut scratch.slot);
    slot.clear();
    slot.resize(world.bodies.capacity(), usize::MAX);
    // Which bodies those are, in body order, then each one's state built in
    // its place, on every thread when there are enough of them.
    let mut order = std::mem::take(&mut scratch.order);
    order.clear();
    // From the movable list, in the same index order as a walk of every body.
    for (h, b) in world.moving_bodies() {
        let i = h.index;
        if b.kind == BodyKind::Static || b.sleeping {
            continue;
        }
        slot[i as usize] = order.len();
        order.push(i);
    }
    let pool = super::pool::get();
    let mut bodies = std::mem::take(&mut scratch.bodies);
    bodies.clear();
    bodies.reserve(order.len());
    {
        let spare = Cells::new(&mut bodies.spare_capacity_mut()[..order.len()]);
        let world: &World = world;
        let order = &order;
        let build = |s: usize| {
            let i = order[s];
            // Never empty: `order` was read from the store just above. A
            // panic here, not a slot left unwritten for `set_len` below.
            let Some(b) = world.bodies.at(i) else { unreachable!("solver body {i} vanished") };
            // SAFETY: each body has its own slot.
            unsafe { spare.at(s) }.write(solver_body(world, i, b, gravity));
        };
        match pool.filter(|_| world.settings.parallel_threshold > 0 && order.len() >= PARALLEL_BODIES) {
            Some(pool) => pool.for_each_index(order.len(), build),
            None => (0..order.len()).for_each(build),
        }
    }
    // SAFETY: every slot up to `order.len()` was written above.
    unsafe { bodies.set_len(order.len()) };
    // A pair records its colliders' bodies (see `Pair::bodies`), so finding
    // its solver slots reads no collider.
    let lookup = |body: u32| slot.get(body as usize).copied().filter(|&s| s != usize::MAX);

    // A job for every pair with something to solve, in pair order. On one
    // thread: shared out with `Pool::collect`, its many small lists and
    // their joining cost more than the scan (setup went from 1.0 ms to 1.3
    // on the 4000-body pile).
    let pair_list = world.pairs.list();
    let make_job = |slot_index: usize, out: &mut Vec<Job>| {
        let pair = &pair_list[slot_index];
        // A dormant pair has nothing on either side the solver moves.
        if pair.dormant || pair.sensor || pair.passing || pair.manifolds.is_empty() {
            return;
        }
        let (a, b) = (lookup(pair.bodies.0), lookup(pair.bodies.1));
        let dyn_a = a.is_some_and(|i| bodies[i].dynamic);
        let dyn_b = b.is_some_and(|i| bodies[i].dynamic);
        if !dyn_a && !dyn_b {
            return;
        }
        // A dominant body takes the contact like a static one would: it is
        // not pushed, and the contact is as stiff as one against the ground.
        let (mut push_a, mut push_b) = (a, b);
        if dyn_a && dyn_b {
            let (da, db) = (a.map_or(0, |i| bodies[i].dominance), b.map_or(0, |i| bodies[i].dominance));
            if da > db {
                push_a = None;
            } else if db > da {
                push_b = None;
            }
        }
        let pushed_both = push_a.is_some_and(|i| bodies[i].dynamic) && push_b.is_some_and(|i| bodies[i].dynamic);
        out.push(Job {
            pair: slot_index as u32,
            a,
            b,
            push_a,
            push_b,
            soft: if pushed_both { soft } else { soft_static },
            color: pair.color,
            at: 0,
            len: pair.manifolds.len() as u32,
            points: pair.manifolds.iter().map(|m| m.points.len() as u32).sum(),
            wide: wide::ENABLED && pair.manifolds.len() == 1,
        });
    };
    let mut jobs = std::mem::take(&mut scratch.jobs);
    jobs.clear();
    (0..pair_list.len()).for_each(|i| make_job(i, &mut jobs));
    let manifold_count: usize = jobs.iter().map(|j| j.len as usize).sum();

    // Joints with at least one moving side.
    let side = |world: &World, h: crate::engine::world::BodyHandle, anchor: Vec3| -> Option<Side> {
        let body = world.body(h)?;
        let local_r = anchor - body.local_com;
        let s = slot.get(h.index as usize).copied().filter(|&s| s != usize::MAX);
        Some(match s {
            Some(i) => {
                let sb = &bodies[i];
                Side { slot: Some(i), q: sb.q, c: sb.com0, v: sb.v, w: sb.w, im: sb.inv_m, ii: sb.inv_i, local_r }
            }
            None => Side {
                slot: None,
                q: body.iso.rot,
                c: body.center_of_mass(),
                v: Vec3::ZERO,
                w: Vec3::ZERO,
                im: Vec3::ZERO,
                ii: Mat3::ZERO,
                local_r,
            },
        })
    };
    let mut joints = Vec::new();
    for (i, j) in world.joints.iter() {
        let (Some(a), Some(b)) = (side(world, j.desc.a, j.desc.anchor_a), side(world, j.desc.b, j.desc.anchor_b)) else {
            continue;
        };
        let moving = |s: &Side| s.slot.is_some_and(|i| bodies[i].dynamic);
        if moving(&a) || moving(&b) {
            joints.push(JointWork { index: i, a, b });
        }
    }

    // Building and storing constraints shares out from a few hundred.
    let pool = pool.filter(|_| world.settings.parallel_threshold > 0 && manifold_count >= PARALLEL_MANIFOLDS);

    // Colour the jobs and lay their constraints out colour by colour.
    let mut by_color = std::mem::take(&mut scratch.by_color);
    let mut used = std::mem::take(&mut scratch.used);
    let (schedule, total) = color(&mut jobs, &mut by_color, &bodies, &mut used);

    // Build every constraint into its place: each job writes only its own
    // run of the array, so the jobs can run on any thread in any order.
    let mut constraints = std::mem::take(&mut scratch.constraints);
    constraints.clear();
    constraints.reserve(total);
    {
        let spare = Cells::new(&mut constraints.spare_capacity_mut()[..total]);
        let world: &World = world;
        let bodies: &[SolverBody] = &bodies;
        let build = |job: &Job| {
            let pair = &world.pairs.list()[job.pair as usize];
            for (mi, m) in pair.manifolds.iter().enumerate() {
                // SAFETY: `color` gave each job its own run of `total` slots.
                unsafe { spare.at(job.at as usize + mi) }.write(constraint(world, bodies, job, m));
            }
        };
        // Only the jobs solved one at a time have a place here (a four-wide
        // one is built straight into its group below), and in a heap of
        // single-manifold contacts they are a handful: handing so few to the
        // pool cost more than building them (0.05 ms a step on a 1000-body
        // pile, nearly all of it the hand-off).
        match pool.filter(|_| total >= PARALLEL_MANIFOLDS) {
            Some(pool) => pool.for_each_mut(&mut by_color, || (), |_, job| if !job.wide { build(job) }),
            None => by_color.iter().filter(|j| !j.wide).for_each(build),
        }
    }
    // SAFETY: the jobs' runs cover `0..total` exactly once, and every slot
    // of them was written above.
    unsafe { constraints.set_len(total) };

    // Group each colour's contacts four at a time (see `wide`), then build
    // the groups, each into its own place.
    let mut plan = std::mem::take(&mut scratch.plan);
    let mut scalar = std::mem::take(&mut scratch.scalar);
    let stages = stages(&schedule, &mut by_color, &mut plan, &mut scalar);
    let mut wides = std::mem::take(&mut scratch.wides);
    wides.clear();
    wides.reserve(plan.len());
    {
        let spare = Cells::new(&mut wides.spare_capacity_mut()[..plan.len()]);
        let world: &World = world;
        let (plan, jobs, bodies): (&[[u32; wide::LANES]], &[Job], &[SolverBody]) = (&plan, &by_color, &bodies);
        let build = |i: usize| {
            // SAFETY: each group has its own slot.
            unsafe { spare.at(i) }.write(wide::build(plan[i], jobs, world, bodies));
        };
        match pool {
            Some(pool) => pool.for_each_index(plan.len(), build),
            None => (0..plan.len()).for_each(build),
        }
    }
    // SAFETY: every slot up to `plan.len()` was written above.
    unsafe { wides.set_len(plan.len()) };

    // Run the substeps on several threads when the step is big enough, a
    // thread per `POINTS_PER_THREAD` points.
    let point_count: usize = by_color.iter().map(|j| j.points as usize).sum();
    let threads = (point_count / POINTS_PER_THREAD).clamp(1, pool.map_or(1, |p| p.threads()));
    let substep_pool = pool.filter(|_| point_count >= PARALLEL_POINTS);
    let bounce = constraints.iter().any(|c| c.restitution > 0.0) || wides.iter().any(wide::bounces);
    let setup_done = std::time::Instant::now();

    {
        let body_cells = Cells::new(&mut bodies);
        let constraint_cells = Cells::new(&mut constraints);
        let joint_world = WorldCell(UnsafeCell::new((world as *mut World, &mut joints as *mut Vec<JointWork>)));
        let work = Work {
            tail: !schedule.overflow.is_empty() || stages.iter().any(|s| s.serial),
            joints: !joints.is_empty(),
            bounce,
            stages: &stages,
            overflow: schedule.overflow.clone(),
            scalar: &scalar,
            jobs: &by_color,
            wides: Cells::new(&mut wides),
        };
        if let (true, Some(pool)) = (threads > 1, substep_pool) {
            let barrier = SpinBarrier::new(threads);
            // Every participant must run at once (they meet at the barrier),
            // so the pool is held for the whole stage; see `pool`.
            let _held = pool.exclusive();
            pool.broadcast(|t| {
                if t < threads {
                    run(t, threads, &body_cells, &constraint_cells, &joint_world, &work, &params, Some(&barrier));
                }
            });
        } else {
            run(0, 1, &body_cells, &constraint_cells, &joint_world, &work, &params, None);
        }
    }
    let iterate_done = std::time::Instant::now();

    // Write the impulses back for warm starting and contact reports, and the
    // separation as it is after the step: the narrow phase measured it
    // before the bodies moved, and a body that landed this step would
    // otherwise read as not yet touching until the next one. A job per
    // pair, so each task writes only its own pair. Its colour goes back too,
    // for the next step to keep.
    let touching = TOUCHING * unit;
    {
        let pairs = Cells::new(world.pairs.list_mut());
        let (constraints, solved, wides): (&[Constraint], &[SolverBody], &[wide::Wide]) = (&constraints, &bodies, &wides);
        let store = |job: &Job| {
            // SAFETY: every job is a different pair.
            let pair = unsafe { pairs.at(job.pair as usize) };
            pair.color = if job.color == OVERFLOW { NO_COLOR } else { job.color };
            if job.wide {
                let (group, lane) = (job.at as usize / wide::LANES, job.at as usize % wide::LANES);
                wide::store(&wides[group], lane, pair, solved, touching);
                return;
            }
            for (m, c) in pair.manifolds.iter_mut().zip(&constraints[job.constraints()]) {
                m.tangent_impulse = c.tangent_impulse;
                m.twist_impulse = c.twist_impulse;
                for (cached, p) in m.points.iter_mut().zip(&c.points) {
                    cached.normal_impulse = p.normal_impulse;
                    cached.rolling_impulse = p.rolling_impulse;
                    cached.max_normal_impulse = p.max_normal_impulse;
                    cached.separation = separation_of(|i| &solved[i], c.a, c.b, c.normal, p);
                }
            }
            pair.touching = pair.manifolds.iter().any(|m| m.points.iter().any(|p| p.separation <= touching));
        };
        match pool {
            Some(pool) => pool.for_each_mut(&mut by_color, || (), |_, job| store(job)),
            None => by_color.iter().for_each(store),
        }
    }
    // Write the bodies back, each to its own slot.
    {
        let slots = Cells::new(world.bodies.slots_mut());
        let write = |s: &mut SolverBody| {
            if s.dynamic {
                clamp_speed(s);
            }
            // SAFETY: every solver body is a different world body.
            let Some(b) = (unsafe { slots.at(s.index as usize) }).as_mut() else { return };
            let q = s.q.normalize();
            let com = s.com0 + s.dp;
            b.iso.rot = q;
            b.iso.pos = com - q * b.local_com;
            b.angvel = s.w;
            // Stored as the velocity of the body's origin, which is what its
            // owner sets and reads.
            b.linvel = s.v - s.w.cross(q * b.local_com);
        };
        match pool {
            Some(pool) => pool.for_each_mut(&mut bodies, || (), |_, s| write(s)),
            None => bodies.iter_mut().for_each(write),
        }
    }
    world.scratch = Scratch { constraints, bodies, slot, order, jobs, by_color, used, plan, scalar, wides };
    let ms = |d: std::time::Duration| d.as_secs_f32() * 1000.0;
    world.timings.solve_setup = ms(setup_done - started);
    world.timings.solve_iterate = ms(iterate_done - setup_done);
    world.timings.solve_store = ms(iterate_done.elapsed());
}

/// The world and the joint list, reached only by thread 0 while the others
/// wait at a barrier.
struct WorldCell(UnsafeCell<(*mut World, *mut Vec<JointWork>)>);

// SAFETY: only thread 0 dereferences it, between barriers.
unsafe impl Sync for WorldCell {}

/// Which jobs each stage solves, as runs of the colour-ordered job list:
/// colour groups that may run at once, then the overflow that runs on one
/// thread.
struct Schedule {
    colors: Vec<Range<usize>>,
    overflow: Range<usize>,
}

/// One colour as the substeps run it: the wide groups its one-manifold jobs
/// make, and the jobs left to solve one at a time (a pair with several
/// manifolds, whose constraints share their bodies).
struct Stage {
    wides: Range<usize>,
    scalar: Range<usize>,
    /// Too few contacts to be worth a barrier: run on one thread after the
    /// shared colours. The last colours of a dense step hold a handful of
    /// contacts each, and every one cost every thread a barrier in every
    /// pass of every substep. A colour's contacts are independent and the
    /// colours still run in order, so this changes no result, and the
    /// threshold is fixed so a step is laid out the same on any machine.
    serial: bool,
}

/// Jobs below which a colour runs on one thread; see `Stage::serial`.
const SERIAL_COLOR: usize = 64;

/// Plan the stages: each colour's one-manifold jobs in groups of four with
/// the same number of points, so a group of single-point contacts (a heap's
/// balls) does one point's work rather than four; the last group of each
/// size is padded with empty lanes. A colour's contacts are independent, so
/// regrouping them changes no result.
fn stages(schedule: &Schedule, jobs: &mut [Job], plan: &mut Vec<[u32; wide::LANES]>, scalar: &mut Vec<u32>) -> Vec<Stage> {
    plan.clear();
    scalar.clear();
    let mut out = Vec::with_capacity(schedule.colors.len());
    for range in &schedule.colors {
        let (wides_from, scalar_from) = (plan.len(), scalar.len());
        let mut lanes = [[wide::NONE; wide::LANES]; MAX_POINTS];
        let mut filled = [0usize; MAX_POINTS];
        // Each size's group fills in turn; a group is numbered when it is
        // pushed, so a lane remembers its group through `Job::at` only once
        // the group's place is known.
        let mut pending = [[0usize; wide::LANES]; MAX_POINTS];
        for i in range.clone() {
            if !jobs[i].wide {
                scalar.push(i as u32);
                continue;
            }
            let size = (jobs[i].points as usize).clamp(1, MAX_POINTS) - 1;
            lanes[size][filled[size]] = i as u32;
            pending[size][filled[size]] = i;
            filled[size] += 1;
            if filled[size] == wide::LANES {
                for (lane, &j) in pending[size].iter().enumerate() {
                    jobs[j].at = (plan.len() * wide::LANES + lane) as u32;
                }
                plan.push(lanes[size]);
                lanes[size] = [wide::NONE; wide::LANES];
                filled[size] = 0;
            }
        }
        for (size, &n) in filled.iter().enumerate() {
            if n > 0 {
                for (lane, &j) in pending[size][..n].iter().enumerate() {
                    jobs[j].at = (plan.len() * wide::LANES + lane) as u32;
                }
                plan.push(lanes[size]);
            }
        }
        out.push(Stage {
            wides: wides_from..plan.len(),
            scalar: scalar_from..scalar.len(),
            serial: range.len() < SERIAL_COLOR,
        });
    }
    out
}

/// Everything the substeps solve, shared by the threads.
struct Work<'a> {
    stages: &'a [Stage],
    /// Jobs that fit no colour, solved one at a time on one thread.
    overflow: Range<usize>,
    scalar: &'a [u32],
    jobs: &'a [Job],
    wides: Cells<'a, wide::Wide>,
    /// Whether a contact pass has work on thread 0 after the shared colours
    /// (small colours or the overflow), and whether there are joints.
    tail: bool,
    joints: bool,
    /// Some contact this step has restitution.
    bounce: bool,
}

/// Colour the jobs, keeping the colours they had, and lay them out colour
/// by colour in `by_color`, each with its run of the constraint array.
/// Returns the stages and how many constraints there are.
///
/// Two passes, both in pair order so the result is the same every run.
/// First every job that has a colour keeps it, unless one of its bodies has
/// already given it out this step (a body that woke, or a contact that came
/// back). Then every job without one takes the first colour neither of its
/// bodies has given out. Static and kinematic sides are never written, so
/// they never conflict.
///
/// Box3D colours incrementally, adding a contact's colour to its bodies when
/// it begins and taking it off when it ends. Here the bodies' colours are
/// counted again each step from what the pairs kept, one pass over the jobs,
/// which costs about as little and cannot drift from what the pairs say.
fn color(jobs: &mut [Job], by_color: &mut Vec<Job>, bodies: &[SolverBody], used: &mut Vec<u32>) -> (Schedule, usize) {
    used.clear();
    used.resize(bodies.len(), 0);
    let moving = |s: Option<usize>| s.filter(|&s| bodies[s].dynamic);
    for job in jobs.iter_mut() {
        if job.color as usize >= MAX_COLORS {
            job.color = NO_COLOR;
            continue;
        }
        let bit = 1u32 << job.color;
        let (a, b) = (moving(job.a), moving(job.b));
        if [a, b].into_iter().flatten().any(|s| used[s] & bit != 0) {
            job.color = NO_COLOR;
            continue;
        }
        for s in [a, b].into_iter().flatten() {
            used[s] |= bit;
        }
    }
    for job in jobs.iter_mut().filter(|j| j.color == NO_COLOR) {
        let (a, b) = (moving(job.a), moving(job.b));
        let taken = a.map_or(0, |a| used[a]) | b.map_or(0, |b| used[b]);
        let free = (!taken).trailing_zeros() as usize;
        if free < MAX_COLORS {
            job.color = free as u8;
            for s in [a, b].into_iter().flatten() {
                used[s] |= 1 << free;
            }
        } else {
            // The overflow is solved a job at a time, through the array.
            job.color = OVERFLOW;
            job.wide = false;
        }
    }

    // Count each colour's jobs and constraints, then deal the jobs out in
    // pair order into their colour's run. A four-wide job takes no place in
    // the constraint array; `stages` gives it a lane instead.
    let slots = |job: &Job| if job.wide { 0 } else { job.len as usize };
    let mut job_count = [0usize; MAX_COLORS + 1];
    let mut constraint_count = [0usize; MAX_COLORS + 1];
    for job in jobs.iter() {
        job_count[job.color as usize] += 1;
        constraint_count[job.color as usize] += slots(job);
    }
    let (mut job_at, mut constraint_at) = ([0usize; MAX_COLORS + 1], [0usize; MAX_COLORS + 1]);
    let (mut j, mut c) = (0, 0);
    for k in 0..=MAX_COLORS {
        (job_at[k], constraint_at[k]) = (j, c);
        j += job_count[k];
        c += constraint_count[k];
    }
    let mut stages: Vec<Range<usize>> =
        (0..MAX_COLORS).map(|k| job_at[k]..job_at[k] + job_count[k]).filter(|r| !r.is_empty()).collect();
    let overflow = job_at[MAX_COLORS]..job_at[MAX_COLORS] + job_count[MAX_COLORS];
    by_color.clear();
    if let Some(&first) = jobs.first() {
        by_color.resize(jobs.len(), first);
    }
    for job in jobs.iter() {
        let k = job.color as usize;
        by_color[job_at[k]] = Job { at: constraint_at[k] as u32, ..*job };
        job_at[k] += 1;
        constraint_at[k] += slots(job);
    }
    stages.shrink_to_fit();
    (Schedule { colors: stages, overflow }, c)
}

/// A moving body's state for the step.
fn solver_body(world: &World, i: u32, b: &crate::engine::world::Body, gravity: Vec3) -> SolverBody {
    let dynamic = b.kind == BodyKind::Dynamic;
    SolverBody {
        index: i,
        dynamic,
        v: b.linvel + b.angvel.cross(b.iso.rot * b.local_com),
        w: b.angvel,
        inv_m: if dynamic { b.inv_mass_vec() } else { Vec3::ZERO },
        inv_i: if dynamic { b.world_inv_inertia(b.iso.rot) } else { Mat3::ZERO },
        inv_i_local: b.inv_inertia,
        i_local: if dynamic && !b.lock_angular.any() && !world.settings.planar && b.inv_inertia.determinant() > 1e-12 {
            b.inv_inertia.inverse()
        } else {
            Mat3::ZERO
        },
        dp: Vec3::ZERO,
        q: b.iso.rot,
        q0: b.iso.rot,
        dq: Quat::IDENTITY,
        com0: b.center_of_mass(),
        gravity: if dynamic { gravity * b.gravity_scale } else { Vec3::ZERO },
        force: b.force,
        torque: b.torque,
        linear_damping: b.linear_damping,
        angular_damping: b.angular_damping,
        lock_angular: Mat3::from_diagonal(Vec3::select(b.lock_angular, Vec3::ZERO, Vec3::ONE)),
        locked: b.lock_angular.any(),
        max_v: b.max_linear_speed,
        max_w: b.max_angular_speed,
        dominance: b.dominance,
    }
}

/// One manifold of a job's pair as a constraint, measured from where the
/// bodies are at the start of the step.
fn constraint(world: &World, bodies: &[SolverBody], job: &Job, m: &CachedManifold) -> Constraint {
    let (a, b) = (job.a, job.b);
    let tangents = world.tangents(m.normal);
    let com = |i: Option<usize>| i.map_or(Vec3::ZERO, |i| bodies[i].com0);
    let (ba, bb) = (a.map(|i| &bodies[i]), b.map(|i| &bodies[i]));
    let (pa, pb) = (job.push_a.map(|i| &bodies[i]), job.push_b.map(|i| &bodies[i]));
    let at = |s: Option<&SolverBody>, r: Vec3| s.map_or(Vec3::ZERO, |s| s.v + s.w.cross(r));
    let points: Inline<Point, MAX_POINTS> = m
        .points
        .iter()
        .map(|p| {
            // A body-less collider's anchor is measured from the world origin; it never moves.
            let ra = p.point - com(a);
            let rb = p.point - com(b);
            let dv = at(bb, rb) - at(ba, ra);
            Point {
                ra,
                rb,
                adjusted: p.separation - (rb - ra).dot(m.normal),
                normal_mass: effective_mass(pa, pb, ra, rb, m.normal),
                normal_impulse: p.normal_impulse,
                rolling_impulse: p.rolling_impulse,
                max_normal_impulse: 0.0,
                relative_velocity: dv.dot(m.normal),
            }
        })
        .collect();

    // Friction at the centre of the points, and the patch's reach about it
    // for twist. Two thirds of the mean reach is the lever of a uniformly
    // loaded disc; a lone point (a ball, a corner) still presses a small
    // patch, `TWIST_PATCH`, or a ball spun about the normal would turn
    // forever.
    let n = m.points.len().max(1) as f32;
    let centre = m.points.iter().map(|p| p.point).sum::<Vec3>() / n;
    let reach = m.points.iter().map(|p| (p.point - centre).reject_from_normalized(m.normal).length()).sum::<f32>() / n;
    let twist_radius = (2.0 / 3.0 * reach).max(TWIST_PATCH * world.settings.length_unit);
    let (friction_ra, friction_rb) = (centre - com(a), centre - com(b));
    let turn = |s: Option<&SolverBody>| s.map_or(0.0, |s| m.normal.dot(s.inv_i * m.normal));
    let twist_k = turn(pa) + turn(pb);
    Constraint {
        a,
        b,
        push_a: job.push_a,
        push_b: job.push_b,
        normal: m.normal,
        tangents,
        friction: m.friction,
        restitution: m.restitution,
        rolling_resistance: m.rolling_resistance,
        tangent_speed: [m.tangent_velocity.dot(tangents[0]), m.tangent_velocity.dot(tangents[1])],
        soft: job.soft,
        points,
        friction_ra,
        friction_rb,
        tangent_mass: [
            effective_mass(pa, pb, friction_ra, friction_rb, tangents[0]),
            effective_mass(pa, pb, friction_ra, friction_rb, tangents[1]),
        ],
        tangent_impulse: m.tangent_impulse,
        twist_mass: if twist_k > 1e-12 { 1.0 / twist_k } else { 0.0 },
        twist_impulse: m.twist_impulse,
        twist_radius,
    }
}

/// Threads meeting between stages, spinning rather than sleeping: a stage
/// lasts microseconds, and waking a sleeping thread takes longer than that.
///
/// The arrival count and the generation the waiters spin on are on cache
/// lines of their own (128 bytes apart, past the pair of lines a core
/// prefetches together). Sharing one line, every arrival took the line from
/// every thread already spinning on it, and each took it back to read; a
/// step meets at a barrier over a hundred times. Apart, a 1000-body heap
/// stepped 1 to 2% faster.
struct SpinBarrier {
    count: Line<AtomicUsize>,
    generation: Line<AtomicUsize>,
    n: usize,
}

/// A value alone on its cache line(s).
#[repr(align(128))]
struct Line<T>(T);

impl SpinBarrier {
    fn new(n: usize) -> Self {
        Self { count: Line(AtomicUsize::new(0)), generation: Line(AtomicUsize::new(0)), n }
    }

    fn wait(&self) {
        let generation = self.generation.0.load(Ordering::Acquire);
        if self.count.0.fetch_add(1, Ordering::AcqRel) + 1 == self.n {
            self.count.0.store(0, Ordering::Relaxed);
            self.generation.0.fetch_add(1, Ordering::Release);
            return;
        }
        let mut spins = 0u32;
        while self.generation.0.load(Ordering::Acquire) == generation {
            spins += 1;
            if spins < 2000 {
                std::hint::spin_loop();
            } else {
                // A machine with fewer free cores than threads: let the
                // thread we are waiting on run.
                std::thread::yield_now();
            }
        }
    }
}

/// The share of `0..n` thread `t` of `threads` takes.
fn share(t: usize, threads: usize, n: usize) -> std::ops::Range<usize> {
    let chunk = n.div_ceil(threads.max(1));
    (t * chunk).min(n)..((t + 1) * chunk).min(n)
}

/// One thread's run of a whole step. Thread 0 also solves the joints and the
/// overflow contacts.
#[allow(clippy::too_many_arguments)]
fn run(
    t: usize,
    threads: usize,
    bodies: &Bodies,
    constraints: &Cells<Constraint>,
    world: &WorldCell,
    work: &Work,
    params: &Params,
    barrier: Option<&SpinBarrier>,
) {
    let sync = || {
        if let Some(b) = barrier {
            b.wait();
        }
    };
    // Thread `t`'s part of a run of indices.
    let part = |r: &Range<usize>, t: usize, n: usize| {
        let s = share(t, n, r.len());
        r.start + s.start..r.start + s.end
    };
    let job = |j: &Job, f: &dyn Fn(&mut Constraint)| {
        for i in j.constraints() {
            // SAFETY: colouring gives each job of a colour its own bodies,
            // and each job goes to one thread (or runs on thread 0 alone).
            f(unsafe { constraints.at(i) });
        }
    };
    // Every contact pass: the shared colours one after another across
    // threads, meeting after each, then the small colours and the overflow
    // on thread 0. Threads share a colour out by wide group and by job,
    // never splitting a job, since its constraints share their bodies.
    let stage = |s: &Stage, t: usize, n: usize, fw: &dyn Fn(&mut wide::Wide), fs: &dyn Fn(&mut Constraint)| {
        for i in part(&s.wides, t, n) {
            // SAFETY: each group goes to one thread, and its lanes' bodies
            // are its own (see `wide`).
            fw(unsafe { work.wides.at(i) });
        }
        for &j in &work.scalar[part(&s.scalar, t, n)] {
            job(&work.jobs[j as usize], fs);
        }
    };
    // Fixed equal shares per thread, not blocks claimed from a counter
    // (Box3D's scheme): claiming halved the time threads spent waiting at
    // the barriers, but the counter cost as much again, and a dense
    // 4000-body step came out a few percent slower. Shares weighted by each
    // group's points (a box contact's group visits four, a ball's one) were
    // tried too and measured the same as equal counts on mixed heaps.
    let each_contact = |fw: &dyn Fn(&mut wide::Wide), fs: &dyn Fn(&mut Constraint)| {
        for s in work.stages.iter().filter(|s| !s.serial) {
            stage(s, t, threads, fw, fs);
            sync();
        }
        // The tail on thread 0, and the barrier after it, only when there is
        // a tail: without one the last colour's barrier already orders this
        // pass before the next. Every thread sees the same answer.
        if work.tail {
            if t == 0 {
                for s in work.stages.iter().filter(|s| s.serial) {
                    stage(s, 0, 1, fw, fs);
                }
                for j in &work.jobs[work.overflow.clone()] {
                    job(j, fs);
                }
            }
            sync();
        }
    };
    let joints = |pass: JointPass| {
        // No joints, nothing to wait for: two barriers a substep fewer.
        if !work.joints {
            return;
        }
        if t == 0 {
            // SAFETY: only thread 0 reaches the world, between barriers.
            let (world, joints) = unsafe { *world.0.get() };
            let (world, joints) = unsafe { (&mut *world, &mut *joints) };
            let step = Step { h: params.h, inv_h: params.inv_h, soft: params.joint_soft, use_bias: pass == JointPass::Solve };
            match pass {
                JointPass::Solve => solve_joints(world, bodies, joints, &step, true),
                JointPass::Relax => {
                    project_joints(world, bodies, joints);
                    solve_joints(world, bodies, joints, &step, false);
                }
            }
        }
        sync();
    };
    let body_range = share(t, threads, bodies.len());

    for _ in 0..params.substeps {
        integrate_velocities(bodies, body_range.clone(), params.h);
        sync();
        each_contact(&|w| wide::warm_start(bodies, w), &|c| warm_start(bodies, c));
        joints(JointPass::Solve);
        each_contact(
            &|w| wide::solve(bodies, w, params.inv_h, params.max_push, true),
            &|c| solve_contact(bodies, c, params.inv_h, params.max_push, true),
        );
        integrate_positions(bodies, body_range.clone(), params.h);
        sync();
        joints(JointPass::Relax);
        each_contact(
            &|w| wide::solve(bodies, w, params.inv_h, params.max_push, false),
            &|c| solve_contact(bodies, c, params.inv_h, params.max_push, false),
        );
    }
    // Nothing in the step can bounce: no pass, and none of its barriers.
    if work.bounce {
        each_contact(
            &|w| wide::restitution(bodies, w, params.restitution_threshold),
            &|c| apply_restitution(bodies, c, params.restitution_threshold),
        );
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum JointPass {
    Solve,
    Relax,
}

/// Load a joint side's current state from its solver body.
fn load(side: &mut Side, bodies: &Bodies) {
    if let Some(i) = side.slot {
        // SAFETY: joints run on one thread while the others wait.
        let s = unsafe { bodies.at(i) };
        side.q = s.q;
        side.c = s.com0 + s.dp;
        side.v = s.v;
        side.w = s.w;
        side.ii = if s.dynamic { s.inv_i } else { Mat3::ZERO };
        side.im = if s.dynamic { s.inv_m } else { Vec3::ZERO };
    }
}

fn store(side: &Side, bodies: &Bodies) {
    if let Some(i) = side.slot {
        // SAFETY: as for `load`.
        let s = unsafe { bodies.at(i) };
        if s.dynamic {
            s.v = side.v;
            s.w = side.w;
        }
    }
}

/// One pass over every joint. The first pass of a substep warm starts too.
fn solve_joints(world: &mut World, bodies: &Bodies, joints: &mut [JointWork], step: &Step, warm: bool) {
    for jw in joints.iter_mut() {
        let Some(joint) = world.joints.at_mut(jw.index) else { continue };
        load(&mut jw.a, bodies);
        load(&mut jw.b, bodies);
        if warm {
            joint::warm_start(joint, &mut jw.a, &mut jw.b);
        }
        joint::solve(joint, &mut jw.a, &mut jw.b, step);
        store(&jw.a, bodies);
        store(&jw.b, bodies);
    }
}

/// Position projection for every joint (see `joint::project`), once per
/// substep after the bodies move.
fn project_joints(world: &World, bodies: &Bodies, joints: &mut [JointWork]) {
    for jw in joints.iter_mut() {
        let Some(joint) = world.joints.at(jw.index) else { continue };
        load(&mut jw.a, bodies);
        load(&mut jw.b, bodies);
        let Some((sa, sb)) = joint::project(joint, &jw.a, &jw.b) else { continue };
        for (side, shift) in [(jw.a.slot, sa), (jw.b.slot, sb)] {
            let Some(i) = side else { continue };
            // SAFETY: as for `load`.
            let s = unsafe { bodies.at(i) };
            if !s.dynamic {
                continue;
            }
            s.dp += shift.dp;
            let t = shift.dtheta;
            let turn = Quat::from_xyzw(t.x, t.y, t.z, 0.0) * s.q;
            s.q = Quat::from_xyzw(s.q.x + 0.5 * turn.x, s.q.y + 0.5 * turn.y, s.q.z + 0.5 * turn.z, s.q.w + 0.5 * turn.w)
                .normalize();
            s.dq = (s.q * s.q0.inverse()).normalize();
            s.inv_i = turned_inv_inertia(s);
        }
    }
}

/// The gyroscopic term of Euler's rotation equations, I·dω/dt = −ω × Iω,
/// taken as one implicit (backward Euler) Newton step in the body's frame.
///
/// Without it a free body's angular velocity stays fixed in the world while
/// its inertia turns underneath, so angular momentum is not conserved: a
/// thrown box never wobbles, a spinning plate never precesses, and nothing
/// shows the tennis racket flip. The explicit form of the term gains energy
/// and blows up at speed; the implicit step is unconditionally stable and only
/// bleeds a little energy. This is the formulation in Erin Catto's "Numerical
/// Methods" (GDC 2015), the one Bullet ships as
/// `computeGyroscopicImpulseImplicit_Body`:
///
/// ```text
/// f = h · ω × Iω
/// J = I + h · ([ω]× I − [Iω]×)
/// ω ← ω − J⁻¹ f
/// ```
fn gyroscopic(q: Quat, inertia: Mat3, w: Vec3, h: f32) -> Vec3 {
    let wb = q.inverse() * w;
    let iw = inertia * wb;
    let f = h * wb.cross(iw);
    let j = inertia + h * (skew(wb) * inertia - skew(iw));
    if j.determinant().abs() < 1e-12 {
        return w;
    }
    q * (wb - j.inverse() * f)
}

/// The matrix of `v × _`.
fn skew(v: Vec3) -> Mat3 {
    Mat3::from_cols(Vec3::new(0.0, v.z, -v.y), Vec3::new(-v.z, 0.0, v.x), Vec3::new(v.y, -v.x, 0.0))
}

fn integrate_velocities(bodies: &Bodies, range: std::ops::Range<usize>, h: f32) {
    for i in range {
        // SAFETY: each thread integrates its own range of bodies.
        let b = unsafe { bodies.at(i) };
        if !b.dynamic {
            continue;
        }
        let lin_mask = Vec3::select(b.inv_m.cmpgt(Vec3::ZERO), Vec3::ONE, Vec3::ZERO);
        let v = b.v + h * (b.gravity * lin_mask + b.inv_m * b.force);
        let mut w = b.w + h * (b.inv_i * b.torque);
        if b.i_local != Mat3::ZERO {
            w = gyroscopic(b.q, b.i_local, w, h);
        }
        b.v = v / (1.0 + h * b.linear_damping);
        b.w = w / (1.0 + h * b.angular_damping);
    }
}

fn integrate_positions(bodies: &Bodies, range: std::ops::Range<usize>, h: f32) {
    for i in range {
        // SAFETY: as for `integrate_velocities`.
        let b = unsafe { bodies.at(i) };
        if b.dynamic {
            clamp_speed(b);
        }
        // Clamp the turn per substep: past a quarter turn the update below
        // stops tracking the real rotation.
        let turn = b.w.length() * h;
        if turn > MAX_ROTATION {
            b.w *= MAX_ROTATION / turn;
        }
        b.dp += b.v * h;
        let w = b.w;
        let spin = Quat::from_xyzw(w.x, w.y, w.z, 0.0) * b.q;
        b.q = Quat::from_xyzw(
            b.q.x + 0.5 * h * spin.x,
            b.q.y + 0.5 * h * spin.y,
            b.q.z + 0.5 * h * spin.z,
            b.q.w + 0.5 * h * spin.w,
        )
        .normalize();
        b.dq = (b.q * b.q0.inverse()).normalize();
        if b.dynamic {
            b.inv_i = turned_inv_inertia(b);
        }
    }
}

/// A body's world inverse inertia at its current turn, with its locked axes
/// zeroed. Done for every body every substep, so the two products with the
/// lock matrix are skipped when nothing is locked, which is nearly always:
/// they were half of the matrix work there.
#[inline]
fn turned_inv_inertia(b: &SolverBody) -> Mat3 {
    let r = Mat3::from_quat(b.q);
    let i = r * b.inv_i_local * r.transpose();
    if b.locked {
        b.lock_angular * i * b.lock_angular
    } else {
        i
    }
}

/// Hold a body to its speed limits. Applied where velocity becomes motion
/// (each substep's position update) and once more on the way out, so neither
/// what it moves by nor what its owner reads ever exceeds them.
fn clamp_speed(b: &mut SolverBody) {
    let v = b.v.length();
    if v > b.max_v {
        b.v *= b.max_v / v;
    }
    let w = b.w.length();
    if w > b.max_w {
        b.w *= b.max_w / w;
    }
}

fn warm_start(bodies: &Bodies, c: &mut Constraint) {
    for p in &c.points {
        apply(bodies, c.push_a, c.push_b, p.ra, p.rb, c.normal * p.normal_impulse);
        apply_angular(bodies, c.push_a, c.push_b, p.rolling_impulse);
    }
    let friction = c.tangents[0] * c.tangent_impulse[0] + c.tangents[1] * c.tangent_impulse[1];
    apply(bodies, c.push_a, c.push_b, c.friction_ra, c.friction_rb, friction);
    apply_angular(bodies, c.push_a, c.push_b, c.normal * c.twist_impulse);
}

fn solve_contact(bodies: &Bodies, c: &mut Constraint, inv_h: f32, max_push: f32, use_bias: bool) {
    let (a, b) = (c.a, c.b);
    let (pa, pb) = (c.push_a, c.push_b);
    let mut total_normal = 0.0;
    // Points are solved one after another, so the first gets the most say;
    // in the same order every pass, that bias becomes a steady small torque a
    // tall stack slowly turns into a lean. The relax pass goes the other way
    // round (symmetric Gauss-Seidel), which cuts that drift by well over an
    // order of magnitude in a frictionless ten-box stack.
    let n = c.points.len();
    for i in 0..n {
        let p = &mut c.points[if use_bias { i } else { n - 1 - i }];
        let s = separation(bodies, a, b, c.normal, p);
        let (mut bias, mut mass_scale, mut impulse_scale) = (0.0, 1.0, 0.0);
        if s > 0.0 {
            // Not yet touching: allow closing the gap, no more.
            bias = s * inv_h;
        } else if use_bias {
            bias = (c.soft.bias_rate * s).max(-max_push);
            mass_scale = c.soft.mass_scale;
            impulse_scale = c.soft.impulse_scale;
        }
        let vn = (vel(bodies, b, p.rb) - vel(bodies, a, p.ra)).dot(c.normal);
        let impulse = -p.normal_mass * mass_scale * (vn + bias) - impulse_scale * p.normal_impulse;
        let new = (p.normal_impulse + impulse).max(0.0);
        let delta = new - p.normal_impulse;
        p.normal_impulse = new;
        p.max_normal_impulse = p.max_normal_impulse.max(delta);
        total_normal += new;
        apply(bodies, pa, pb, p.ra, p.rb, c.normal * delta);
    }
    // Friction, once for the whole manifold at the centre of its points, held
    // within a circle of the whole manifold's normal impulse, then the twist
    // about the normal within that load times the patch's reach. Box3D's
    // scheme: per point, friction cost two rows a point (eight on a box face)
    // where this is three, and a box spinning flat on the floor was slowed
    // only by the sideways pull at its corners. The tangent rows are solved
    // one after the other and the pair clamped together, so the friction
    // cone is round instead of the square two separate clamps make.
    let limit = c.friction * total_normal;
    let dv = vel(bodies, b, c.friction_rb) - vel(bodies, a, c.friction_ra);
    let old = c.tangent_impulse;
    let mut next = [0.0; 2];
    for k in 0..2 {
        let vt = dv.dot(c.tangents[k]) - c.tangent_speed[k];
        next[k] = old[k] - c.tangent_mass[k] * vt;
    }
    let len = (next[0] * next[0] + next[1] * next[1]).sqrt();
    if len > limit {
        let scale = if len > 0.0 { limit / len } else { 0.0 };
        next = [next[0] * scale, next[1] * scale];
    }
    c.tangent_impulse = next;
    let delta = c.tangents[0] * (next[0] - old[0]) + c.tangents[1] * (next[1] - old[1]);
    apply(bodies, pa, pb, c.friction_ra, c.friction_rb, delta);

    let twist_limit = c.friction * c.twist_radius * total_normal;
    let wn = (spin(bodies, b) - spin(bodies, a)).dot(c.normal);
    let next = (c.twist_impulse - c.twist_mass * wn).clamp(-twist_limit, twist_limit);
    let delta = next - c.twist_impulse;
    c.twist_impulse = next;
    apply_angular(bodies, pa, pb, c.normal * delta);
    // Rolling resistance: oppose the relative turn at the contact, up to a
    // share of the normal force. Kept on the first point, which carries the
    // whole manifold's.
    //
    // The whole relative turn, twist about the normal included, not only the
    // roll square to it. A ball spinning in place on its contact point
    // (pivoting, the way a spun coin or top does) was otherwise slowed by
    // nothing but angular damping: in a settled heap of balls and boxes about
    // 150 balls kept twisting at a few tenths of a radian a second for well
    // over half a minute, and every one held the whole heap awake. Bullet
    // ("spinning friction"), PhysX (torsional friction) and MuJoCo all damp
    // the twist for the same reason; here it shares the one coefficient.
    if c.rolling_resistance > 0.0 && !c.points.is_empty() {
        let roll = spin(bodies, b) - spin(bodies, a);
        let len = roll.length();
        if len > 1e-9 {
            let dir = roll / len;
            // SAFETY: as for `vel`.
            let inertia = |i: Option<usize>| i.map_or(0.0, |i| unsafe { dir.dot(bodies.at(i).inv_i * dir) });
            let k = inertia(pa) + inertia(pb);
            if k > 1e-12 {
                let p = &mut c.points[0];
                // A rolling resistance torque is coefficient × load × lever,
                // the lever being how far the contact is from the centre of
                // whatever rolls on it (a ball's radius). Without it the same
                // coefficient braked a small ball harder than a big one, and
                // the setting meant a different thing on every shape. The
                // shorter lever of the moving bodies is the one that rolls.
                let lever = [a.map(|_| p.ra.length()), b.map(|_| p.rb.length())]
                    .into_iter()
                    .flatten()
                    .fold(f32::MAX, f32::min);
                let max = c.rolling_resistance * total_normal * if lever == f32::MAX { 0.0 } else { lever };
                let next = p.rolling_impulse - dir * (len / k);
                let next = if next.length() > max { next.normalize_or_zero() * max } else { next };
                let delta = next - p.rolling_impulse;
                p.rolling_impulse = next;
                apply_angular(bodies, pa, pb, delta);
            }
        }
    }
}

fn apply_restitution(bodies: &Bodies, c: &mut Constraint, threshold: f32) {
    if c.restitution <= 0.0 {
        return;
    }
    for p in c.points.iter_mut() {
        if p.relative_velocity > -threshold || p.max_normal_impulse <= 0.0 {
            continue;
        }
        let vn = (vel(bodies, c.b, p.rb) - vel(bodies, c.a, p.ra)).dot(c.normal);
        let impulse = -p.normal_mass * (vn + c.restitution * p.relative_velocity);
        let new = (p.normal_impulse + impulse).max(0.0);
        let delta = new - p.normal_impulse;
        p.normal_impulse = new;
        p.max_normal_impulse = p.max_normal_impulse.max(delta);
        apply(bodies, c.push_a, c.push_b, p.ra, p.rb, c.normal * delta);
    }
}
