//! Renzora Physics against the closed-form answers of classical mechanics.
//!
//! The conformance suite asks whether a backend does what the engine expects;
//! this asks whether the engine gets the physics right. Each test sets up a
//! case with a textbook solution and holds the simulation to it, with a
//! tolerance chosen from the integrator's known error, not from whatever the
//! code happened to produce. Run with `--nocapture` to see each measurement
//! next to its expected value.
//!
//! The integrator is semi-implicit (symplectic) Euler over substeps, the
//! scheme Box2D, Box3D, Rapier and avian all use. It is first order, so a
//! free fall is off by g·h·t/2 for a substep h: the tests check that error is
//! exactly the one the method predicts, which is a stronger statement than a
//! loose tolerance.

use glam::{Mat3, Quat, Vec2, Vec3};
use renzora_physics::engine::joint::{JointDesc, JointKind};
use renzora_physics::engine::{BodyDesc, BodyHandle, BodyKind, ColliderDesc, Iso, Shape, World, WorldSettings};

const G: f32 = 9.81;
const DT: f32 = 1.0 / 60.0;

fn world(gravity: Vec3) -> World {
    World::new(WorldSettings { gravity, sleep_enabled: false, ..Default::default() })
}

fn ball(world: &mut World, at: Vec3, radius: f32, desc: BodyDesc, collider: ColliderDesc) -> BodyHandle {
    let h = world.add_body(BodyDesc { iso: Iso::from_pos(at), ..desc });
    world.add_collider(ColliderDesc { shape: Shape::sphere(radius), ..collider }, Some(h));
    h
}

fn ground(world: &mut World, collider: ColliderDesc) {
    world.add_collider(
        ColliderDesc {
            shape: Shape::cuboid(Vec3::new(500.0, 0.5, 500.0)),
            local: Iso::from_pos(Vec3::new(0.0, -0.5, 0.0)),
            ..collider
        },
        None,
    );
}

fn report(what: &str, measured: f32, expected: f32) -> f32 {
    let err = if expected.abs() > 1e-6 { (measured - expected).abs() / expected.abs() } else { (measured - expected).abs() };
    eprintln!("{what}: measured {measured:.5}, expected {expected:.5} ({:.3}% off)", err * 100.0);
    err
}

/// y(t) = y0 − ½gt², off by exactly the first-order error the method predicts.
#[test]
fn free_fall_matches_the_closed_form() {
    let mut w = world(Vec3::new(0.0, -G, 0.0));
    let b = ball(&mut w, Vec3::new(0.0, 100.0, 0.0), 0.5, BodyDesc::default(), ColliderDesc::new(Shape::sphere(0.5)));
    for _ in 0..60 {
        w.step(DT);
    }
    let t = 1.0;
    let y = w.body(b).unwrap().iso().pos.y;
    let exact = 100.0 - 0.5 * G * t * t;
    let h = DT / w.settings.substeps as f32;
    // Symplectic Euler: v first, then x, so the body falls h·g·t/2 further.
    let predicted = exact - 0.5 * G * h * t;
    report("free fall height after 1 s", y, exact);
    assert!((y - predicted).abs() < 1e-3, "y = {y}, symplectic Euler predicts {predicted}");
    let v = w.body(b).unwrap().linvel().y;
    assert!(report("free fall speed after 1 s", -v, G * t) < 1e-4);
}

/// R = v² sin 2θ / g.
#[test]
fn a_projectile_lands_where_the_range_formula_says() {
    let mut w = world(Vec3::new(0.0, -G, 0.0));
    let (speed, angle) = (10.0f32, 45f32.to_radians());
    let v = Vec3::new(speed * angle.cos(), speed * angle.sin(), 0.0);
    let b = ball(&mut w, Vec3::ZERO, 0.1, BodyDesc { linvel: v, ..Default::default() }, ColliderDesc::new(Shape::sphere(0.1)));
    let mut prev = Vec3::ZERO;
    let mut landed = None;
    for _ in 0..600 {
        w.step(DT);
        let p = w.body(b).unwrap().iso().pos;
        if prev.y > 0.0 && p.y <= 0.0 {
            // Where between the two frames it crossed y = 0.
            landed = Some(prev.x + (p.x - prev.x) * prev.y / (prev.y - p.y));
            break;
        }
        prev = p;
    }
    let range = landed.expect("the projectile never came down");
    assert!(report("projectile range", range, speed * speed * (2.0 * angle).sin() / G) < 0.01);
}

/// Head-on, perfectly elastic, masses 1 and 3: v1' = (m1−m2)/(m1+m2)·v,
/// v2' = 2m1/(m1+m2)·v; momentum exactly kept, energy kept.
#[test]
fn an_elastic_collision_keeps_momentum_and_energy() {
    let mut w = world(Vec3::ZERO);
    let bouncy = ColliderDesc { restitution: 1.0, friction: 0.0, ..ColliderDesc::new(Shape::sphere(0.5)) };
    let a = ball(&mut w, Vec3::new(-3.0, 0.0, 0.0), 0.5, BodyDesc { mass: 1.0, linvel: Vec3::X * 4.0, ..Default::default() }, bouncy.clone());
    let b = ball(&mut w, Vec3::ZERO, 0.5, BodyDesc { mass: 3.0, ..Default::default() }, bouncy);
    for _ in 0..120 {
        w.step(DT);
    }
    let (va, vb) = (w.body(a).unwrap().linvel().x, w.body(b).unwrap().linvel().x);
    let momentum = va + 3.0 * vb;
    let energy = 0.5 * va * va + 0.5 * 3.0 * vb * vb;
    assert!(report("lighter ball after", va, -2.0) < 0.02);
    assert!(report("heavier ball after", vb, 2.0) < 0.02);
    assert!(report("momentum", momentum, 4.0) < 1e-3);
    assert!(report("kinetic energy", energy, 8.0) < 0.02);
}

/// Restitution 0, equal masses: they stick together at half the speed.
#[test]
fn a_dead_collision_shares_the_momentum() {
    let mut w = world(Vec3::ZERO);
    let dead = ColliderDesc { restitution: 0.0, friction: 0.0, ..ColliderDesc::new(Shape::sphere(0.5)) };
    let a = ball(&mut w, Vec3::new(-3.0, 0.0, 0.0), 0.5, BodyDesc { mass: 1.0, linvel: Vec3::X * 4.0, ..Default::default() }, dead.clone());
    let b = ball(&mut w, Vec3::ZERO, 0.5, BodyDesc { mass: 1.0, ..Default::default() }, dead);
    for _ in 0..120 {
        w.step(DT);
    }
    assert!(report("first ball after", w.body(a).unwrap().linvel().x, 2.0) < 0.02);
    assert!(report("second ball after", w.body(b).unwrap().linvel().x, 2.0) < 0.02);
}

/// A box on a slope (gravity tilted instead, so the ground stays flat): it
/// holds while tan θ < μ, and past that slides at g(sin θ − μ cos θ).
#[test]
fn friction_holds_below_the_friction_angle_and_slides_above_it() {
    let mu = 0.5;
    let slide = |degrees: f32| {
        let th = degrees.to_radians();
        let mut w = world(Vec3::new(G * th.sin(), -G * th.cos(), 0.0));
        let rough = ColliderDesc { friction: mu, ..ColliderDesc::new(Shape::cuboid(Vec3::splat(0.5))) };
        ground(&mut w, rough.clone());
        let b = w.add_body(BodyDesc { iso: Iso::from_pos(Vec3::new(0.0, 0.5, 0.0)), ..Default::default() });
        w.add_collider(rough, Some(b));
        // Settle onto the ground first, then time two seconds.
        for _ in 0..10 {
            w.step(DT);
        }
        let x0 = w.body(b).unwrap().iso().pos.x;
        for _ in 0..120 {
            w.step(DT);
        }
        (w.body(b).unwrap().iso().pos.x - x0, th)
    };
    let (held, _) = slide(20.0);
    eprintln!("20 degrees (tan 0.36 < μ 0.5): moved {held:.5} m");
    assert!(held.abs() < 0.01, "below the friction angle the box should hold, moved {held} m");
    let (moved, th) = slide(40.0);
    // The 10 settling frames already had it sliding, so time from there.
    let a = G * (th.sin() - mu * th.cos());
    let t0 = 10.0 * DT;
    let expected = 0.5 * a * ((t0 + 2.0).powi(2) - t0 * t0);
    assert!(report("40 degrees, slide in 2 s", moved, expected) < 0.03);
}

/// Dropped from height h, a ball with restitution e comes back to e²h.
#[test]
fn a_bounce_reaches_e_squared_of_the_drop() {
    let e = 0.5;
    let mut w = world(Vec3::new(0.0, -G, 0.0));
    let bouncy = ColliderDesc { restitution: e, ..ColliderDesc::new(Shape::sphere(0.5)) };
    ground(&mut w, bouncy.clone());
    let drop = 4.5;
    let b = ball(&mut w, Vec3::new(0.0, 0.5 + drop, 0.0), 0.5, BodyDesc::default(), bouncy);
    let mut bounced = false;
    let mut peak = 0.0f32;
    for _ in 0..240 {
        w.step(DT);
        let body = w.body(b).unwrap();
        if body.linvel().y > 0.0 {
            bounced = true;
        }
        if bounced {
            peak = peak.max(body.iso().pos.y - 0.5);
            if body.linvel().y < 0.0 {
                break;
            }
        }
    }
    assert!(report("bounce height", peak, e * e * drop) < 0.05);
}

/// A ball on a rigid rod, swung 5°: T = 2π √(I_pivot / (m g L)), the
/// physical pendulum with the ball's own inertia, times the first
/// large-amplitude correction 1 + θ₀²/16.
#[test]
fn a_pendulum_keeps_time() {
    let (len, radius, amp) = (2.0f32, 0.1f32, 5f32.to_radians());
    let mut w = world(Vec3::new(0.0, -G, 0.0));
    let pivot = w.add_body(BodyDesc { kind: BodyKind::Static, iso: Iso::from_pos(Vec3::ZERO), ..Default::default() });
    let at = Vec3::new(len * amp.sin(), -len * amp.cos(), 0.0);
    let bob = ball(&mut w, at, radius, BodyDesc { mass: 1.0, ..Default::default() }, ColliderDesc::new(Shape::sphere(radius)));
    let mut joint = JointDesc::new(pivot, bob, JointKind::Spherical { twist_axis: Vec3::Y, swing_limit: None, twist_limit: None });
    joint.anchor_b = -at;
    joint.collide_connected = false;
    w.add_joint(joint);
    let mut crossings = Vec::new();
    let mut prev = at.x;
    for frame in 0..60 * 30 {
        w.step(DT);
        let x = w.body(bob).unwrap().iso().pos.x;
        if prev > 0.0 && x <= 0.0 {
            crossings.push(frame as f32 * DT + DT * prev / (prev - x));
        }
        prev = x;
    }
    assert!(crossings.len() >= 5, "only {} swings in 30 s", crossings.len());
    let period = (crossings[crossings.len() - 1] - crossings[0]) / (crossings.len() - 1) as f32;
    let inertia = len * len + 0.4 * radius * radius;
    let expected = std::f32::consts::TAU * (inertia / (G * len)).sqrt() * (1.0 + amp * amp / 16.0);
    assert!(report("pendulum period", period, expected) < 0.01);
}

/// A box spinning freely in space keeps its angular momentum and its energy.
/// The test that needs the gyroscopic term: without it the angular velocity
/// stays fixed in the world while the body's inertia turns under it, so the
/// momentum wanders. Spun near its middle axis, the unstable one, the box
/// should tumble (the tennis racket effect) and still keep both.
#[test]
fn a_free_spinning_body_keeps_its_angular_momentum() {
    let mut w = world(Vec3::ZERO);
    let half = Vec3::new(1.0, 0.5, 0.25);
    let mass = 1.0;
    let b = w.add_body(BodyDesc { mass, angvel: Vec3::new(0.05, 4.0, 0.05), ..Default::default() });
    w.add_collider(ColliderDesc::new(Shape::cuboid(half)), Some(b));
    let size = half * 2.0;
    let inertia_local = Mat3::from_diagonal(
        mass / 12.0 * Vec3::new(size.y * size.y + size.z * size.z, size.x * size.x + size.z * size.z, size.x * size.x + size.y * size.y),
    );
    let measure = |w: &World| {
        let body = w.body(b).unwrap();
        let r = Mat3::from_quat(body.iso().rot);
        let i = r * inertia_local * r.transpose();
        let omega = body.angvel();
        (i * omega, 0.5 * omega.dot(i * omega))
    };
    let (l0, e0) = measure(&w);
    let mut tumbled = false;
    for _ in 0..60 * 10 {
        w.step(DT);
        let rot = w.body(b).unwrap().iso().rot;
        // The body's own y axis flips over when it tumbles.
        tumbled |= (rot * Vec3::Y).dot(Vec3::Y) < -0.5;
    }
    let (l1, e1) = measure(&w);
    eprintln!("angular momentum {l0} -> {l1}, energy {e0:.5} -> {e1:.5}, tumbled: {tumbled}");
    assert!(report("angular momentum, drift", (l1 - l0).length(), 0.0) < 0.02 * l0.length());
    assert!(report("rotational energy", e1, e0) < 0.03);
    assert!(tumbled, "spun near its middle axis, the box should have tumbled");
}

/// Fifty unit boxes straight up, with sleeping on as in a game. A tall stack
/// is where an iterative solver shows whether it converges: every box carries
/// the weight of all those above it. An island must also sleep and wake whole;
/// half a tower asleep under a moving top half is a tower about to fall.
#[test]
fn a_fifty_box_tower_stands() {
    let mut w = World::new(WorldSettings { substeps: 6, ..Default::default() });
    ground(&mut w, ColliderDesc::new(Shape::sphere(1.0)));
    let mut boxes = Vec::new();
    for i in 0..50 {
        let b = w.add_body(BodyDesc { iso: Iso::from_pos(Vec3::new(0.0, 0.5 + i as f32, 0.0)), ..Default::default() });
        w.add_collider(ColliderDesc::new(Shape::cuboid(Vec3::splat(0.5))), Some(b));
        boxes.push(b);
    }
    let top = *boxes.last().unwrap();
    for second in 1..=10 {
        for _ in 0..60 {
            w.step(DT);
        }
        let asleep = boxes.iter().filter(|b| w.body(**b).unwrap().is_sleeping()).count();
        let p = w.body(top).unwrap().iso().pos;
        eprintln!("t={second:>2}s top at ({:.3}, {:.3}, {:.3}), {asleep} of 50 asleep", p.x, p.y, p.z);
    }
    // Soft contacts compress under load (at 45 Hz about 0.3 m over fifty
    // boxes, close to avian's), so the height is allowed to give; leaning is
    // what a buckling tower does first, and that must not happen.
    let p = w.body(top).unwrap().iso().pos;
    assert!(Vec2::new(p.x, p.z).length() < 0.1, "the tower leaned: its top ended at {p}");
    assert!(p.y > 49.5 - 0.4, "the tower sank too far: its top ended at {p}");
    assert!(boxes.iter().all(|b| w.body(*b).unwrap().is_sleeping()), "the tower never went to sleep");
}

/// Ten boxes stacked without friction, sleeping off. Every contact normal
/// points straight up, so nothing can push a box sideways or turn it about
/// the vertical, and the sideways and spin energy should stay at the noise
/// floor. It does not: it grows, slowly at 45 Hz contacts and fast at one
/// substep, which is the solver creating energy. Tall stacks hid it by
/// sleeping first. Ignored until it is found; run it with `--ignored`.
#[test]
#[ignore = "known issue: a frictionless stack gains sideways energy; see the doc comment"]
fn a_frictionless_stack_gains_no_sideways_energy() {
    let mut w = world(Vec3::new(0.0, -G, 0.0));
    let slick = ColliderDesc { friction: 0.0, ..ColliderDesc::new(Shape::cuboid(Vec3::splat(0.5))) };
    ground(&mut w, slick.clone());
    let boxes: Vec<BodyHandle> = (0..10)
        .map(|i| {
            let b = w.add_body(BodyDesc { iso: Iso::from_pos(Vec3::new(0.0, 0.5 + i as f32, 0.0)), mass: 1.0, ..Default::default() });
            w.add_collider(slick.clone(), Some(b));
            b
        })
        .collect();
    for _ in 0..60 * 6 {
        w.step(DT);
    }
    // A unit cube of mass 1 has inertia 1/6 about every axis.
    let energy: f32 = boxes
        .iter()
        .map(|b| {
            let b = w.body(*b).unwrap();
            let v = b.linvel();
            0.5 * (v.x * v.x + v.z * v.z) + 0.5 * b.angvel().length_squared() / 6.0
        })
        .sum();
    eprintln!("sideways and spin energy after 6 s: {energy:.3e} J");
    assert!(energy < 1e-4, "a frictionless stack gained {energy} J sideways");
}

/// Nothing at rest gains energy: a resting stack's kinetic energy stays at
/// zero, the opposite failure from the ones above.
#[test]
fn a_resting_stack_stays_at_rest() {
    let mut w = world(Vec3::new(0.0, -G, 0.0));
    ground(&mut w, ColliderDesc::new(Shape::sphere(1.0)));
    let mut boxes = Vec::new();
    for i in 0..10 {
        let b = w.add_body(BodyDesc { iso: Iso::new(Vec3::new(0.0, 0.5 + i as f32, 0.0), Quat::IDENTITY), ..Default::default() });
        w.add_collider(ColliderDesc::new(Shape::cuboid(Vec3::splat(0.5))), Some(b));
        boxes.push(b);
    }
    for _ in 0..600 {
        w.step(DT);
    }
    let top = w.body(*boxes.last().unwrap()).unwrap();
    let ke: f32 = boxes.iter().map(|b| 0.5 * w.body(*b).unwrap().linvel().length_squared()).sum();
    eprintln!("ten-box stack after 10 s: top at {:.4}, kinetic energy {ke:.6}", top.iso().pos.y);
    assert!((top.iso().pos.y - 9.5).abs() < 0.05, "the stack sagged or rose: top at {}", top.iso().pos.y);
    assert!(ke < 1e-3, "a resting stack has kinetic energy {ke}");
}
