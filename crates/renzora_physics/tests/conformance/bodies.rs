//! What a body and its colliders can say about how they move: dominance,
//! speed limits, density and the mass overrides, forces at a point, the
//! friction and restitution combine rules, and sleep. Each case runs a body
//! with the setting beside one without it, so a case cannot pass because the
//! setting did nothing and the scene happened to fit.

use bevy::prelude::*;
use renzora_physics::auto_fit::SkipAutoFit;
use renzora_physics::{CollisionShapeData, PhysicsBodyData, PhysicsBodyType};
use renzora_physics_api::physics::{
    BodyAsleep, BodyVelocity, Caps, CoefficientCombine, PhysicsCommand, PhysicsCommands, PhysicsDim,
};

use crate::{physics_app, step, supports, Install};

fn d3(app: &App, caps: Caps) -> bool {
    supports(app, PhysicsDim::D3, caps)
}

fn push(app: &mut App, command: PhysicsCommand) {
    app.world_mut().resource_mut::<PhysicsCommands>().push(command);
}

fn velocity(app: &App, entity: Entity) -> BodyVelocity {
    *app.world().get::<BodyVelocity>(entity).unwrap()
}

fn pos(app: &App, entity: Entity) -> Vec3 {
    app.world().get::<Transform>(entity).unwrap().translation
}

fn asleep(app: &App, entity: Entity) -> bool {
    app.world().get::<BodyAsleep>(entity).is_some()
}

/// A static 20×1×20 slab whose top face is at y = 0.
fn floor(app: &mut App) {
    app.world_mut().spawn((
        SkipAutoFit,
        PhysicsBodyData::static_body(),
        CollisionShapeData::cuboid(Vec3::new(10.0, 0.5, 10.0)),
        Transform::from_xyz(0.0, -0.5, 0.0),
    ));
}

/// A unit ball, floating, that nothing slows but contacts.
fn body(app: &mut App, at: Vec3, data: PhysicsBodyData) -> Entity {
    app.world_mut()
        .spawn((
            SkipAutoFit,
            PhysicsBodyData { gravity_scale: 0.0, angular_damping: 0.0, ..data },
            CollisionShapeData::sphere(0.5),
            Transform::from_translation(at),
        ))
        .id()
}

/// A ball at dominance 1 rolling into one at 0 carries on at its own speed
/// and shoves the other ahead; at equal dominance the same hit shares the
/// speed out.
pub fn a_dominant_body_is_not_pushed(install: Install) {
    let run = |dominance: i8| {
        let mut app = physics_app(install);
        if !d3(&app, Caps::DOMINANCE) {
            return None;
        }
        let a = body(&mut app, Vec3::new(-2.0, 1.0, 0.0), PhysicsBodyData { dominance, ..Default::default() });
        let b = body(&mut app, Vec3::new(0.0, 1.0, 0.0), PhysicsBodyData::default());
        step(&mut app, 2);
        push(&mut app, PhysicsCommand::SetLinearVelocity { entity: a, velocity: Vec3::new(2.0, 0.0, 0.0) });
        step(&mut app, 90);
        Some((velocity(&app, a).linear.x, velocity(&app, b).linear.x))
    };
    let Some((a, b)) = run(1) else { return };
    assert!(a > 1.9, "the dominant ball keeps its speed, got {a}");
    assert!(b > 1.8, "and shoves the other ahead of it, got {b}");
    let (a, _) = run(0).unwrap();
    assert!(a < 1.5, "at equal dominance the hit slows it, got {a}");
}

/// The speed limits hold a body to them however hard it is pushed.
pub fn speed_limits_cap_a_body(install: Install) {
    let mut app = physics_app(install);
    if !d3(&app, Caps::SPEED_LIMITS) {
        return;
    }
    let limited = PhysicsBodyData { max_linear_speed: 3.0, max_angular_speed: 2.0, ..Default::default() };
    let capped = body(&mut app, Vec3::new(0.0, 1.0, 0.0), limited);
    let free = body(&mut app, Vec3::new(0.0, 1.0, 5.0), PhysicsBodyData::default());
    step(&mut app, 2);
    for entity in [capped, free] {
        push(&mut app, PhysicsCommand::AddImpulse { entity, impulse: Vec3::new(10.0, 0.0, 0.0) });
        push(&mut app, PhysicsCommand::SetAngularVelocity { entity, velocity: Vec3::new(0.0, 10.0, 0.0) });
    }
    step(&mut app, 10);
    let v = velocity(&app, capped);
    assert!(v.linear.length() <= 3.01, "linear speed held to 3, got {}", v.linear);
    assert!(v.angular.length() <= 2.01, "turn held to 2 rad/s, got {}", v.angular);
    let v = velocity(&app, free);
    assert!(v.linear.x > 9.0 && v.angular.y > 9.0, "an unlimited body takes the push, got {v:?}");
}

/// With no mass of its own a body weighs its colliders' volume times their
/// density: a 0.5 m ball at density 2 is 2 × 4/3 π 0.5³ ≈ 1.047 kg.
pub fn density_weighs_a_body_with_no_mass_of_its_own(install: Install) {
    let mut app = physics_app(install);
    if !d3(&app, Caps::MASS_PROPERTIES) {
        return;
    }
    let ball = app
        .world_mut()
        .spawn((
            SkipAutoFit,
            PhysicsBodyData { mass: 0.0, gravity_scale: 0.0, ..Default::default() },
            CollisionShapeData { density: 2.0, ..CollisionShapeData::sphere(0.5) },
            Transform::from_xyz(0.0, 1.0, 0.0),
        ))
        .id();
    step(&mut app, 2);
    push(&mut app, PhysicsCommand::AddImpulse { entity: ball, impulse: Vec3::new(1.0, 0.0, 0.0) });
    step(&mut app, 2);
    let mass = 2.0 * 4.0 / 3.0 * std::f32::consts::PI * 0.125;
    let v = velocity(&app, ball).linear.x;
    assert!((v - 1.0 / mass).abs() < 0.02, "1 N·s on {mass} kg is {} m/s, got {v}", 1.0 / mass);
}

/// A blow through an overridden centre of mass moves a ball without turning
/// it, and the same blow through the ball's middle (now off-centre) spins it,
/// the right way round. Forces at a point turn a body the same way.
pub fn a_moved_center_of_mass_is_where_blows_and_forces_turn_about(install: Install) {
    let mut app = physics_app(install);
    if !d3(&app, Caps::MASS_PROPERTIES) {
        return;
    }
    let com = Vec3::new(0.0, 0.5, 0.0);
    let data = PhysicsBodyData { center_of_mass: Some(com), ..Default::default() };
    let at = [Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 1.0, 5.0), Vec3::new(0.0, 1.0, -5.0)];
    let through = body(&mut app, at[0], data.clone());
    let beside = body(&mut app, at[1], data);
    let pushed = body(&mut app, at[2], PhysicsBodyData::default());
    step(&mut app, 2);
    let blow = Vec3::new(1.0, 0.0, 0.0);
    push(&mut app, PhysicsCommand::AddImpulseAtPoint { entity: through, impulse: blow, point: at[0] + com });
    push(&mut app, PhysicsCommand::AddImpulseAtPoint { entity: beside, impulse: blow, point: at[1] });
    for _ in 0..10 {
        // Above the middle: r = (0, 0.5, 0), so r × f turns it about -Z.
        let point = pos(&app, pushed) + Vec3::Y * 0.5;
        push(&mut app, PhysicsCommand::AddForceAtPoint { entity: pushed, force: blow, point });
        step(&mut app, 1);
    }
    let w = velocity(&app, through).angular;
    assert!(w.length() < 0.01, "a blow through the centre of mass does not turn it, got {w}");
    let w = velocity(&app, beside).angular;
    assert!(w.z > 0.1, "below the centre it turns it about +Z, got {w}");
    let w = velocity(&app, pushed).angular;
    assert!(w.z < -0.05, "a force above the centre turns it about -Z, got {w}");
}

/// An inertia override is what an angular impulse divides by: 1 N·m·s about Y
/// on a moment of 4 is 0.25 rad/s, where the ball's own (0.4 m r² = 0.1)
/// would make it 10.
pub fn an_inertia_override_is_what_spin_divides_by(install: Install) {
    let mut app = physics_app(install);
    if !d3(&app, Caps::MASS_PROPERTIES) {
        return;
    }
    let heavy = body(
        &mut app,
        Vec3::new(0.0, 1.0, 0.0),
        PhysicsBodyData { inertia: Some(Vec3::new(0.0, 4.0, 0.0)), ..Default::default() },
    );
    let plain = body(&mut app, Vec3::new(0.0, 1.0, 5.0), PhysicsBodyData::default());
    step(&mut app, 2);
    for entity in [heavy, plain] {
        push(&mut app, PhysicsCommand::AddAngularImpulse { entity, impulse: Vec3::Y });
    }
    step(&mut app, 2);
    let w = velocity(&app, heavy).angular.y;
    assert!((w - 0.25).abs() < 0.01, "a moment of 4 gives 0.25 rad/s, got {w}");
    let w = velocity(&app, plain).angular.y;
    assert!((w - 10.0).abs() < 0.2, "the ball's own moment of 0.1 gives 10 rad/s, got {w}");
}

/// A box with no friction set to `Min` slides on a floor of friction 0.5 as
/// if on ice; at `Average` the pair's friction is 0.25 and it stops.
pub fn friction_combine_min_makes_ice(install: Install) {
    let run = |combine: CoefficientCombine| {
        let mut app = physics_app(install);
        if !d3(&app, Caps::COMBINE_RULES) {
            return None;
        }
        floor(&mut app);
        let crate_ = app
            .world_mut()
            .spawn((
                SkipAutoFit,
                PhysicsBodyData::default(),
                CollisionShapeData {
                    friction: 0.0,
                    friction_combine: combine,
                    ..CollisionShapeData::cuboid(Vec3::splat(0.5))
                },
                Transform::from_xyz(0.0, 0.5, 0.0),
            ))
            .id();
        step(&mut app, 30);
        push(&mut app, PhysicsCommand::SetLinearVelocity { entity: crate_, velocity: Vec3::new(3.0, 0.0, 0.0) });
        step(&mut app, 60);
        Some(velocity(&app, crate_).linear.x)
    };
    let Some(ice) = run(CoefficientCombine::Min) else { return };
    assert!(ice > 2.9, "Min of 0 and 0.5 is frictionless, got {ice} m/s after a second");
    let rug = run(CoefficientCombine::Average).unwrap();
    assert!(rug < 1.5, "the average, 0.25, slows it, got {rug} m/s");
}

/// A ball of restitution 1 set to `Max` bounces off a dead floor almost to
/// where it fell from; at `Average` the pair's restitution is 0.5 and it
/// rises to about a quarter of the drop.
pub fn restitution_combine_max_makes_a_trampoline(install: Install) {
    let run = |combine: CoefficientCombine| {
        let mut app = physics_app(install);
        if !d3(&app, Caps::COMBINE_RULES) {
            return None;
        }
        floor(&mut app);
        let ball = app
            .world_mut()
            .spawn((
                SkipAutoFit,
                PhysicsBodyData { angular_damping: 0.0, ..Default::default() },
                CollisionShapeData { restitution: 1.0, restitution_combine: combine, ..CollisionShapeData::sphere(0.5) },
                Transform::from_xyz(0.0, 3.0, 0.0),
            ))
            .id();
        // Down (0.71 s), then the peak of the bounce, well before a second fall.
        step(&mut app, 50);
        let mut peak = f32::MIN;
        for _ in 0..60 {
            step(&mut app, 1);
            peak = peak.max(pos(&app, ball).y);
        }
        Some(peak)
    };
    let Some(bouncy) = run(CoefficientCombine::Max) else { return };
    assert!(bouncy > 2.3, "dropped from 3, Max bounces back near it, peak {bouncy}");
    let dull = run(CoefficientCombine::Average).unwrap();
    assert!(dull < 1.6, "at 0.5 it rises about a quarter of the drop, peak {dull}");
}

/// A ball spun about the vertical, pivoting on its contact point, is slowed by
/// rolling resistance as a rolling one is: at 0.02 a 5 rad/s twist stops in
/// about five seconds (0.02 × m g × r against I = 0.4 m r²). With none only
/// friction's twist over the ball's small contact patch slows it, far more
/// gently, so after eight seconds it is still turning.
pub fn rolling_resistance_stops_a_ball_twisting_in_place(install: Install) {
    let spin_after = |rolling: f32| {
        let mut app = physics_app(install);
        if !d3(&app, Caps::ROLLING_RESISTANCE) {
            return None;
        }
        // Both sides set: a pair uses the larger of the two, and a new
        // collider's default would otherwise decide it.
        app.world_mut().spawn((
            SkipAutoFit,
            PhysicsBodyData::static_body(),
            CollisionShapeData { rolling_resistance: rolling, ..CollisionShapeData::cuboid(Vec3::new(10.0, 0.5, 10.0)) },
            Transform::from_xyz(0.0, -0.5, 0.0),
        ));
        let ball = app
            .world_mut()
            .spawn((
                SkipAutoFit,
                PhysicsBodyData { angular_damping: 0.0, ..Default::default() },
                CollisionShapeData { rolling_resistance: rolling, ..CollisionShapeData::sphere(0.5) },
                Transform::from_xyz(0.0, 0.5, 0.0),
            ))
            .id();
        step(&mut app, 30);
        push(&mut app, PhysicsCommand::SetAngularVelocity { entity: ball, velocity: Vec3::new(0.0, 5.0, 0.0) });
        step(&mut app, 8 * 60);
        Some(velocity(&app, ball).angular.length())
    };
    let Some(resisted) = spin_after(0.02) else { return };
    assert!(resisted < 0.1, "rolling resistance stops a twisting ball, still {resisted} rad/s after 8 s");
    let free = spin_after(0.0).unwrap();
    assert!(free > 0.5, "with none only twist friction slows it, so it still turns, {free} rad/s after 8 s");
}

/// A box spun flat on the floor stops within a second on friction alone: the
/// whole face rubs as it turns, so friction resists the twist about the
/// contact normal, not only sideways sliding. On a frictionless pair only the
/// floor's default rolling resistance slows it, and it is still turning.
pub fn friction_stops_a_box_spinning_flat(install: Install) {
    let run = |combine: CoefficientCombine| {
        let mut app = physics_app(install);
        if !d3(&app, Caps::COMBINE_RULES) {
            return None;
        }
        floor(&mut app);
        let crate_ = app
            .world_mut()
            .spawn((
                SkipAutoFit,
                PhysicsBodyData { angular_damping: 0.0, ..Default::default() },
                CollisionShapeData {
                    friction: 0.0,
                    friction_combine: combine,
                    ..CollisionShapeData::cuboid(Vec3::splat(0.5))
                },
                Transform::from_xyz(0.0, 0.5, 0.0),
            ))
            .id();
        step(&mut app, 30);
        push(&mut app, PhysicsCommand::SetAngularVelocity { entity: crate_, velocity: Vec3::new(0.0, 5.0, 0.0) });
        step(&mut app, 60);
        Some(velocity(&app, crate_).angular.y)
    };
    let Some(ice) = run(CoefficientCombine::Min) else { return };
    assert!(ice > 3.0, "frictionless, it keeps turning, got {ice} rad/s after a second");
    let rug = run(CoefficientCombine::Average).unwrap();
    assert!(rug.abs() < 0.1, "at friction 0.25 the face's twist stops it, got {rug} rad/s after a second");
}

/// `Sleep` puts a moving body to sleep at once and still, `Wake` wakes it, and
/// a body marked never to sleep ignores the first and never drops off by
/// itself, where an ordinary one resting beside it does.
pub fn sleep_and_wake_commands_and_never_sleep(install: Install) {
    let mut app = physics_app(install);
    if !d3(&app, Caps::default()) {
        return;
    }
    floor(&mut app);
    let drifting = body(&mut app, Vec3::new(0.0, 3.0, 0.0), PhysicsBodyData::default());
    let restless = app
        .world_mut()
        .spawn((
            SkipAutoFit,
            PhysicsBodyData { never_sleep: true, ..Default::default() },
            CollisionShapeData::cuboid(Vec3::splat(0.5)),
            Transform::from_xyz(3.0, 0.5, 0.0),
        ))
        .id();
    let resting = app
        .world_mut()
        .spawn((
            SkipAutoFit,
            PhysicsBodyData::default(),
            CollisionShapeData::cuboid(Vec3::splat(0.5)),
            Transform::from_xyz(-3.0, 0.5, 0.0),
        ))
        .id();
    step(&mut app, 2);
    push(&mut app, PhysicsCommand::SetLinearVelocity { entity: drifting, velocity: Vec3::X });
    step(&mut app, 2);
    push(&mut app, PhysicsCommand::Sleep { entity: drifting });
    push(&mut app, PhysicsCommand::Sleep { entity: restless });
    step(&mut app, 2);
    assert!(asleep(&app, drifting), "Sleep puts it to sleep at once");
    assert_eq!(velocity(&app, drifting).linear, Vec3::ZERO, "and still");
    assert!(!asleep(&app, restless), "a never-sleep body ignores Sleep");
    push(&mut app, PhysicsCommand::Wake { entity: drifting });
    step(&mut app, 2);
    assert!(!asleep(&app, drifting), "Wake wakes it");

    step(&mut app, 300);
    assert!(asleep(&app, resting), "a box at rest falls asleep by itself");
    assert!(!asleep(&app, restless), "a never-sleep box at rest stays awake");
}

/// A body made static reports standing still and awake, even though a static
/// body's velocity is no longer copied each frame: the last copy, made the
/// frame it stopped moving, has to be the one that says so.
pub fn a_body_made_static_reports_still_and_awake(install: Install) {
    let mut app = physics_app(install);
    if !d3(&app, Caps::default()) {
        return;
    }
    let moving = body(&mut app, Vec3::new(0.0, 1.0, 0.0), PhysicsBodyData::default());
    let sleeping = body(&mut app, Vec3::new(3.0, 1.0, 0.0), PhysicsBodyData::default());
    step(&mut app, 2);
    push(&mut app, PhysicsCommand::SetLinearVelocity { entity: moving, velocity: Vec3::X });
    push(&mut app, PhysicsCommand::Sleep { entity: sleeping });
    step(&mut app, 2);
    assert!(velocity(&app, moving).linear.x > 0.9, "it moves first, got {:?}", velocity(&app, moving));
    assert!(asleep(&app, sleeping), "and the other sleeps first");

    for entity in [moving, sleeping] {
        app.world_mut().get_mut::<PhysicsBodyData>(entity).unwrap().body_type = PhysicsBodyType::StaticBody;
    }
    step(&mut app, 3);
    assert_eq!(velocity(&app, moving).linear, Vec3::ZERO, "made static, it reports standing still");
    assert!(!asleep(&app, sleeping), "and a static body is never asleep");
}
