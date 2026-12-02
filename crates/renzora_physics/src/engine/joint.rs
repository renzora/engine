//! Joints: constraints between two bodies, solved in the same soft-step
//! substeps as contacts.
//!
//! Every joint is built from a few kinds of row:
//!
//! - **point**: the two anchors stay together (3 rows, solved as one block);
//! - **angular lock**: the bodies keep their relative turn (3 rows, a block);
//! - **scalar rows**: one direction at a time, for a hinge's two locked
//!   axes, a slider's two locked directions, and every limit and motor.
//!
//! Like contacts they are *soft*: a stiff damped spring at a frequency the
//! substep rate can resolve, so a long chain or a heavy ragdoll converges
//! instead of exploding, and a solve pass with the correction off follows
//! each one (relaxing) so the push that closed a gap does not leave as speed.
//! A joint's `compliance` softens its limits and free directions; the anchors
//! stay pinned whatever it is set to. Limits are speculative, like contacts:
//! one not yet reached lets the bodies close the gap this substep but no
//! further, so a fast swing stops at its limit instead of passing it.
//!
//! Accumulated impulses carry over between steps (warm starting), which is
//! most of what makes a chain hang still.

use glam::{Mat3, Quat, Vec3};

use crate::engine::world::BodyHandle;

/// A motor driving a hinge's turn or a slider's travel toward a speed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motor {
    /// Radians (hinge) or metres (slider) per second.
    pub target_velocity: f32,
    /// Most torque (or force) it may use, in N·m (or N). Zero switches it off.
    pub max_force: f32,
}

/// What a joint allows.
#[derive(Clone, Debug, PartialEq)]
pub enum JointKind {
    /// Welded: no relative motion at all.
    Fixed,
    /// Ball and socket, with an optional cone (`swing_limit`, the half-angle
    /// off `twist_axis`) and twist about that axis.
    Spherical { twist_axis: Vec3, swing_limit: Option<f32>, twist_limit: Option<f32> },
    /// A hinge about `axis` (the same vector in both bodies' frames).
    Revolute { axis: Vec3, limits: Option<(f32, f32)>, motor: Option<Motor> },
    /// A slider along `axis` (in the first body's frame).
    Prismatic { axis: Vec3, limits: Option<(f32, f32)>, motor: Option<Motor> },
    /// A rope (`min < max`) or a rod (`min == max`) between the anchors.
    Distance { min: f32, max: f32 },
}

/// Everything needed to add a joint.
#[derive(Clone, Debug)]
pub struct JointDesc {
    pub a: BodyHandle,
    pub b: BodyHandle,
    /// Attachment points, each in its body's own frame (about its origin).
    pub anchor_a: Vec3,
    pub anchor_b: Vec3,
    pub kind: JointKind,
    /// Inverse stiffness of the limits and free directions; zero is rigid.
    pub compliance: f32,
    /// Whether the two bodies still collide with each other.
    pub collide_connected: bool,
    pub user: u64,
}

impl JointDesc {
    pub fn new(a: BodyHandle, b: BodyHandle, kind: JointKind) -> Self {
        Self { a, b, anchor_a: Vec3::ZERO, anchor_b: Vec3::ZERO, kind, compliance: 0.0, collide_connected: true, user: 0 }
    }
}

/// A joint in a [`crate::engine::World`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct JointHandle {
    pub index: u32,
    pub generation: u32,
}

/// Accumulated impulses, kept between steps for warm starting.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct JointImpulses {
    pub point: Vec3,
    pub angular: Vec3,
    /// Two locked directions (hinge axes or slider directions), the lower
    /// and upper limits, the motor, and the swing cone.
    pub rows: [f32; 6],
}

const PERP1: usize = 0;
const PERP2: usize = 1;
const LOWER: usize = 2;
const UPPER: usize = 3;
const MOTOR: usize = 4;
const SWING: usize = 5;

/// A joint as the world keeps it.
#[derive(Clone, Debug)]
pub struct Joint {
    pub desc: JointDesc,
    /// The bodies' relative turn when the joint was made: what "not turned"
    /// means for a weld, a hinge angle or a twist.
    pub(crate) rest: Quat,
    pub(crate) impulses: JointImpulses,
}

impl Joint {
    pub fn kind(&self) -> &JointKind {
        &self.desc.kind
    }
}

/// One side of a joint during a solve: a solver body or a fixed frame (a
/// static body, a sleeping one, or one missing).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Side {
    pub slot: Option<usize>,
    pub q: Quat,
    pub c: Vec3,
    pub v: Vec3,
    pub w: Vec3,
    pub im: Vec3,
    pub ii: Mat3,
    /// The anchor relative to the centre of mass, in the body's frame.
    pub local_r: Vec3,
}

impl Side {
    fn r(&self) -> Vec3 {
        self.q * self.local_r
    }

    fn point(&self) -> Vec3 {
        self.c + self.r()
    }
}

/// How hard a row pushes back: see `solver::Softness`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Soft {
    pub bias_rate: f32,
    pub mass_scale: f32,
    pub impulse_scale: f32,
}

impl Soft {
    pub const RIGID: Soft = Soft { bias_rate: 0.0, mass_scale: 1.0, impulse_scale: 0.0 };

    pub fn new(hertz: f32, zeta: f32, h: f32) -> Self {
        if hertz <= 0.0 {
            return Self::RIGID;
        }
        let omega = 2.0 * std::f32::consts::PI * hertz;
        let a1 = 2.0 * zeta + h * omega;
        let a2 = h * omega * a1;
        let a3 = 1.0 / (1.0 + a2);
        Self { bias_rate: omega / a1, mass_scale: a2 * a3, impulse_scale: a3 }
    }
}

fn skew(r: Vec3) -> Mat3 {
    Mat3::from_cols(Vec3::new(0.0, r.z, -r.y), Vec3::new(-r.z, 0.0, r.x), Vec3::new(r.y, -r.x, 0.0))
}

/// Invert a 3x3 block whose rows may be empty (a locked axis, a planar
/// body's Z): those rows are solved as nothing rather than dividing by zero.
fn solve_block(k: Mat3, rhs: Vec3) -> Vec3 {
    let mut k = k;
    let mut rhs = rhs;
    for i in 0..3 {
        if k.col(i)[i].abs() < 1e-9 {
            for j in 0..3 {
                k.col_mut(i)[j] = 0.0;
                k.col_mut(j)[i] = 0.0;
            }
            k.col_mut(i)[i] = 1.0;
            rhs[i] = 0.0;
        }
    }
    let det = k.determinant();
    if det.abs() < 1e-12 {
        return Vec3::ZERO;
    }
    k.inverse() * rhs
}

/// The rotation of `q` about `axis` (unit, in `q`'s frame), in (-π, π].
pub(crate) fn twist_angle(q: Quat, axis: Vec3) -> f32 {
    let along = axis * q.xyz().dot(axis);
    let t = Quat::from_xyzw(along.x, along.y, along.z, q.w);
    if t.length_squared() < 1e-12 {
        return 0.0;
    }
    let t = t.normalize();
    let mut angle = 2.0 * (t.xyz().dot(axis)).atan2(t.w);
    if angle > std::f32::consts::PI {
        angle -= 2.0 * std::f32::consts::PI;
    } else if angle < -std::f32::consts::PI {
        angle += 2.0 * std::f32::consts::PI;
    }
    angle
}

/// A linear-and-angular row: `Cdot = jb_lin·vb + jb_ang·wb - (ja_lin·va + ja_ang·wa)`.
#[derive(Clone, Copy)]
struct Row {
    ja_lin: Vec3,
    ja_ang: Vec3,
    jb_lin: Vec3,
    jb_ang: Vec3,
}

impl Row {
    fn angular(axis: Vec3) -> Row {
        Row { ja_lin: Vec3::ZERO, ja_ang: axis, jb_lin: Vec3::ZERO, jb_ang: axis }
    }

    /// Along `dir`, with each body's lever arm.
    fn linear(dir: Vec3, ra: Vec3, rb: Vec3) -> Row {
        Row { ja_lin: dir, ja_ang: ra.cross(dir), jb_lin: dir, jb_ang: rb.cross(dir) }
    }

    fn cdot(&self, a: &Side, b: &Side) -> f32 {
        self.jb_lin.dot(b.v) + self.jb_ang.dot(b.w) - self.ja_lin.dot(a.v) - self.ja_ang.dot(a.w)
    }

    fn mass(&self, a: &Side, b: &Side) -> f32 {
        let k = self.ja_lin.dot(a.im * self.ja_lin)
            + self.ja_ang.dot(a.ii * self.ja_ang)
            + self.jb_lin.dot(b.im * self.jb_lin)
            + self.jb_ang.dot(b.ii * self.jb_ang);
        if k > 1e-10 {
            1.0 / k
        } else {
            0.0
        }
    }

    fn apply(&self, a: &mut Side, b: &mut Side, lambda: f32) {
        a.v -= a.im * self.ja_lin * lambda;
        a.w -= a.ii * self.ja_ang * lambda;
        b.v += b.im * self.jb_lin * lambda;
        b.w += b.ii * self.jb_ang * lambda;
    }
}

/// Solver settings for one substep.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Step {
    pub h: f32,
    pub inv_h: f32,
    pub soft: Soft,
    pub use_bias: bool,
}

/// One-sided row: `C >= 0` must hold. Returns the impulse applied.
fn solve_limit(row: &Row, a: &mut Side, b: &mut Side, c: f32, accum: &mut f32, step: &Step, soft: Soft) {
    let m = row.mass(a, b);
    if m == 0.0 {
        return;
    }
    let (mut bias, mut ms, mut is) = (0.0, 1.0, 0.0);
    if c > 0.0 {
        bias = c * step.inv_h;
    } else if step.use_bias {
        bias = soft.bias_rate * c;
        ms = soft.mass_scale;
        is = soft.impulse_scale;
    }
    let cdot = row.cdot(a, b);
    let impulse = -m * ms * (cdot + bias) - is * *accum;
    let new = (*accum + impulse).max(0.0);
    let delta = new - *accum;
    *accum = new;
    row.apply(a, b, delta);
}

/// Two-sided row (`C == 0`).
fn solve_equal(row: &Row, a: &mut Side, b: &mut Side, c: f32, accum: &mut f32, step: &Step, soft: Soft) {
    let m = row.mass(a, b);
    if m == 0.0 {
        return;
    }
    let (bias, ms, is) = if step.use_bias { (soft.bias_rate * c, soft.mass_scale, soft.impulse_scale) } else { (0.0, 1.0, 0.0) };
    let impulse = -m * ms * (row.cdot(a, b) + bias) - is * *accum;
    *accum += impulse;
    row.apply(a, b, impulse);
}

/// The softness of a row of compliance `c` and effective mass `m`.
fn compliant(c: f32, m: f32, step: &Step) -> Soft {
    if c <= 0.0 || m <= 0.0 {
        return step.soft;
    }
    let omega = (1.0 / (c * m)).sqrt();
    let hertz = (omega / (2.0 * std::f32::consts::PI)).min(0.25 * step.inv_h);
    Soft::new(hertz, 1.0, step.h)
}

/// Lock the anchors together: three rows as one block.
fn solve_point(a: &mut Side, b: &mut Side, accum: &mut Vec3, step: &Step) {
    let (ra, rb) = (a.r(), b.r());
    let c = b.point() - a.point();
    let cdot = b.v + b.w.cross(rb) - a.v - a.w.cross(ra);
    let (sa, sb) = (skew(ra), skew(rb));
    let k = Mat3::from_diagonal(a.im + b.im) + sa * a.ii * sa.transpose() + sb * b.ii * sb.transpose();
    let (bias, ms, is) = if step.use_bias {
        (c * step.soft.bias_rate, step.soft.mass_scale, step.soft.impulse_scale)
    } else {
        (Vec3::ZERO, 1.0, 0.0)
    };
    let impulse = -solve_block(k, cdot + bias) * ms - *accum * is;
    *accum += impulse;
    a.v -= a.im * impulse;
    a.w -= a.ii * ra.cross(impulse);
    b.v += b.im * impulse;
    b.w += b.ii * rb.cross(impulse);
}

/// Lock the relative turn to `rest`: three rows as one block.
fn solve_angular_lock(a: &mut Side, b: &mut Side, rest: Quat, accum: &mut Vec3, step: &Step, soft: Soft) {
    let mut err = b.q * rest.inverse() * a.q.inverse();
    if err.w < 0.0 {
        err = -err;
    }
    let c = err.xyz() * 2.0;
    let cdot = b.w - a.w;
    let k = a.ii + b.ii;
    let (bias, ms, is) = if step.use_bias { (c * soft.bias_rate, soft.mass_scale, soft.impulse_scale) } else { (Vec3::ZERO, 1.0, 0.0) };
    let impulse = -solve_block(k, cdot + bias) * ms - *accum * is;
    *accum += impulse;
    a.w -= a.ii * impulse;
    b.w += b.ii * impulse;
}

/// Two unit vectors square to `n` and to each other.
fn basis(n: Vec3) -> [Vec3; 2] {
    let t = crate::engine::contact::perpendicular(n);
    [t, n.cross(t)]
}

fn solve_motor(row: &Row, a: &mut Side, b: &mut Side, motor: Motor, accum: &mut f32, step: &Step) {
    let m = row.mass(a, b);
    if m == 0.0 || motor.max_force <= 0.0 {
        return;
    }
    let impulse = -m * (row.cdot(a, b) - motor.target_velocity);
    let max = motor.max_force * step.h;
    let new = (*accum + impulse).clamp(-max, max);
    let delta = new - *accum;
    *accum = new;
    row.apply(a, b, delta);
}

/// The lower and upper limit rows on a value `x` along `row`.
#[allow(clippy::too_many_arguments)]
fn solve_limits(row: &Row, a: &mut Side, b: &mut Side, x: f32, limits: (f32, f32), imp: &mut JointImpulses, step: &Step, compliance: f32) {
    let soft = compliant(compliance, row.mass(a, b), step);
    solve_limit(row, a, b, x - limits.0, &mut imp.rows[LOWER], step, soft);
    let flipped = Row { ja_lin: -row.ja_lin, ja_ang: -row.ja_ang, jb_lin: -row.jb_lin, jb_ang: -row.jb_ang };
    solve_limit(&flipped, a, b, limits.1 - x, &mut imp.rows[UPPER], step, soft);
}

/// One solve pass over one joint.
pub(crate) fn solve(joint: &mut Joint, a: &mut Side, b: &mut Side, step: &Step) {
    let compliance = joint.desc.compliance;
    let rest = joint.rest;
    let imp = &mut joint.impulses;
    match joint.desc.kind.clone() {
        JointKind::Fixed => {
            let soft = if compliance > 0.0 { compliant(compliance, 1.0 / (a.ii + b.ii).determinant().abs().cbrt().max(1e-6), step) } else { step.soft };
            solve_angular_lock(a, b, rest, &mut imp.angular, step, soft);
            solve_point(a, b, &mut imp.point, step);
        }
        JointKind::Spherical { twist_axis, swing_limit, twist_limit } => {
            let axis_local = twist_axis.try_normalize().unwrap_or(Vec3::Y);
            let axis_a = a.q * axis_local;
            if let Some(limit) = swing_limit {
                let axis_b = (b.q * rest.inverse()) * axis_local;
                let swing = axis_a.dot(axis_b).clamp(-1.0, 1.0).acos();
                let turn = axis_a.cross(axis_b);
                if turn.length_squared() > 1e-10 {
                    // Rotating B about `turn` opens the cone further.
                    let row = Row::angular(-turn.normalize());
                    let soft = compliant(compliance, row.mass(a, b), step);
                    solve_limit(&row, a, b, limit - swing, &mut imp.rows[SWING], step, soft);
                }
            }
            if let Some(limit) = twist_limit {
                let twist = twist_angle(a.q.inverse() * b.q * rest.inverse(), axis_local);
                solve_limits(&Row::angular(axis_a), a, b, twist, (-limit, limit), imp, step, compliance);
            }
            solve_point(a, b, &mut imp.point, step);
        }
        JointKind::Revolute { axis, limits, motor } => {
            let axis_local = axis.try_normalize().unwrap_or(Vec3::Y);
            let axis_a = a.q * axis_local;
            let axis_b = b.q * axis_local;
            let row = Row::angular(axis_a);
            if let Some(motor) = motor {
                solve_motor(&row, a, b, motor, &mut imp.rows[MOTOR], step);
            }
            if let Some(limits) = limits {
                let angle = twist_angle(a.q.inverse() * b.q * rest.inverse(), axis_local);
                solve_limits(&row, a, b, angle, limits, imp, step, compliance);
            }
            // Keep the two hinge axes lined up: the turn square to them.
            let err = axis_a.cross(axis_b);
            for (i, t) in basis(axis_a).into_iter().enumerate() {
                let row = Row::angular(t);
                let slot = if i == 0 { PERP1 } else { PERP2 };
                solve_equal(&row, a, b, t.dot(err), &mut imp.rows[slot], step, step.soft);
            }
            solve_point(a, b, &mut imp.point, step);
        }
        JointKind::Prismatic { axis, limits, motor } => {
            let axis_local = axis.try_normalize().unwrap_or(Vec3::X);
            let axis_w = a.q * axis_local;
            let (ra, rb) = (a.r(), b.r());
            let d = b.point() - a.point();
            let row = Row::linear(axis_w, ra + d, rb);
            if let Some(motor) = motor {
                solve_motor(&row, a, b, motor, &mut imp.rows[MOTOR], step);
            }
            if let Some(limits) = limits {
                solve_limits(&row, a, b, axis_w.dot(d), limits, imp, step, compliance);
            }
            for (i, t) in basis(axis_w).into_iter().enumerate() {
                let row = Row::linear(t, ra + d, rb);
                let slot = if i == 0 { PERP1 } else { PERP2 };
                solve_equal(&row, a, b, t.dot(d), &mut imp.rows[slot], step, step.soft);
            }
            solve_angular_lock(a, b, rest, &mut imp.angular, step, step.soft);
        }
        JointKind::Distance { min, max } => {
            let (ra, rb) = (a.r(), b.r());
            let d = b.point() - a.point();
            let len = d.length();
            let n = if len > 1e-6 { d / len } else { Vec3::Y };
            let row = Row::linear(n, ra, rb);
            if (max - min).abs() < 1e-6 {
                let soft = compliant(compliance, row.mass(a, b), step);
                solve_equal(&row, a, b, len - min, &mut imp.rows[LOWER], step, soft);
            } else {
                solve_limits(&row, a, b, len, (min, max), imp, step, compliance);
            }
        }
    }
}

/// A position correction for one side: how far its centre of mass moves and
/// how far it turns (a rotation vector).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Shift {
    pub dp: Vec3,
    pub dtheta: Vec3,
}

/// Pull a joint's pinned anchors back together by moving the bodies
/// directly, not through their velocity (Box2D 2.x's position projection,
/// the step XPBD is built on). The soft velocity solve removes only part of
/// an anchor gap per substep, and down a long chain under a hard swing those
/// parts add up to a visible stretch; this takes the rest out. Only the
/// pinned point is projected: limits and free directions stay soft, as the
/// joint's compliance asks.
pub(crate) fn project(joint: &Joint, a: &Side, b: &Side) -> Option<(Shift, Shift)> {
    let pinned = matches!(
        joint.desc.kind,
        JointKind::Fixed | JointKind::Spherical { .. } | JointKind::Revolute { .. }
    );
    let (ra, rb) = (a.r(), b.r());
    let c = if pinned {
        b.point() - a.point()
    } else if let JointKind::Distance { min, max } = joint.desc.kind {
        // A rod or rope past its length is pulled back to it.
        let d = b.point() - a.point();
        let len = d.length();
        if len < 1e-6 {
            return None;
        }
        let target = len.clamp(min, max);
        d / len * (len - target)
    } else {
        return None;
    };
    if c.length_squared() < 1e-12 {
        return None;
    }
    let (sa, sb) = (skew(ra), skew(rb));
    let k = Mat3::from_diagonal(a.im + b.im) + sa * a.ii * sa.transpose() + sb * b.ii * sb.transpose();
    let p = -solve_block(k, c);
    Some((
        Shift { dp: -(a.im * p), dtheta: -(a.ii * ra.cross(p)) },
        Shift { dp: b.im * p, dtheta: b.ii * rb.cross(p) },
    ))
}

/// Apply last step's impulses again at the start of a substep.
pub(crate) fn warm_start(joint: &Joint, a: &mut Side, b: &mut Side) {
    let imp = &joint.impulses;
    let (ra, rb) = (a.r(), b.r());
    // Point and angular blocks.
    a.v -= a.im * imp.point;
    a.w -= a.ii * (ra.cross(imp.point) + imp.angular);
    b.v += b.im * imp.point;
    b.w += b.ii * (rb.cross(imp.point) + imp.angular);
    // Scalar rows, rebuilt with today's geometry.
    let rows = scalar_rows(joint, a, b);
    for (row, slot) in rows {
        let lambda = match slot {
            UPPER => -imp.rows[UPPER],
            s => imp.rows[s],
        };
        if lambda != 0.0 {
            row.apply(a, b, lambda);
        }
    }
}

/// The scalar rows of a joint and which accumulator each one uses, for warm
/// starting. Upper limits are applied negated (their row is flipped).
fn scalar_rows(joint: &Joint, a: &Side, b: &Side) -> Vec<(Row, usize)> {
    let mut rows = Vec::new();
    match &joint.desc.kind {
        JointKind::Fixed => {}
        JointKind::Spherical { twist_axis, swing_limit, twist_limit } => {
            let axis_local = twist_axis.try_normalize().unwrap_or(Vec3::Y);
            let axis_a = a.q * axis_local;
            if swing_limit.is_some() {
                let axis_b = (b.q * joint.rest.inverse()) * axis_local;
                let turn = axis_a.cross(axis_b);
                if turn.length_squared() > 1e-10 {
                    rows.push((Row::angular(-turn.normalize()), SWING));
                }
            }
            if twist_limit.is_some() {
                rows.push((Row::angular(axis_a), LOWER));
                rows.push((Row::angular(axis_a), UPPER));
            }
        }
        JointKind::Revolute { axis, .. } => {
            let axis_a = a.q * axis.try_normalize().unwrap_or(Vec3::Y);
            for slot in [LOWER, UPPER, MOTOR] {
                rows.push((Row::angular(axis_a), slot));
            }
            let [t1, t2] = basis(axis_a);
            rows.push((Row::angular(t1), PERP1));
            rows.push((Row::angular(t2), PERP2));
        }
        JointKind::Prismatic { axis, .. } => {
            let axis_w = a.q * axis.try_normalize().unwrap_or(Vec3::X);
            let (ra, rb) = (a.r(), b.r());
            let d = b.point() - a.point();
            for slot in [LOWER, UPPER, MOTOR] {
                rows.push((Row::linear(axis_w, ra + d, rb), slot));
            }
            let [t1, t2] = basis(axis_w);
            rows.push((Row::linear(t1, ra + d, rb), PERP1));
            rows.push((Row::linear(t2, ra + d, rb), PERP2));
        }
        JointKind::Distance { .. } => {
            let (ra, rb) = (a.r(), b.r());
            let d = b.point() - a.point();
            let n = d.try_normalize().unwrap_or(Vec3::Y);
            rows.push((Row::linear(n, ra, rb), LOWER));
            rows.push((Row::linear(n, ra, rb), UPPER));
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn twist_reads_the_turn_about_its_axis_only() {
        let q = Quat::from_rotation_y(0.7) * Quat::from_rotation_x(0.0);
        assert!((twist_angle(q, Vec3::Y) - 0.7).abs() < 1e-5);
        assert!(twist_angle(Quat::from_rotation_x(0.9), Vec3::Y).abs() < 1e-5);
        assert!((twist_angle(Quat::from_rotation_z(-2.5), Vec3::Z) + 2.5).abs() < 1e-4);
    }
}
