use super::*;
use crate::engine::joint::{JointDesc, JointKind, Motor};

fn ground(world: &mut World) {
    world.add_collider(
        ColliderDesc { local: Iso::from_pos(Vec3::new(0.0, -0.5, 0.0)), ..ColliderDesc::new(Shape::cuboid(Vec3::new(20.0, 0.5, 20.0))) },
        None,
    );
}

fn drop_body(world: &mut World, shape: Shape, pos: Vec3) -> BodyHandle {
    let b = world.add_body(BodyDesc { iso: Iso::from_pos(pos), mass: 1.0, ..Default::default() });
    world.add_collider(ColliderDesc::new(shape), Some(b));
    b
}

fn fixed_point(world: &mut World, pos: Vec3) -> BodyHandle {
    world.add_body(BodyDesc { kind: BodyKind::Static, iso: Iso::from_pos(pos), ..Default::default() })
}

fn run(world: &mut World, seconds: f32) {
    for _ in 0..(seconds * 60.0) as usize {
        world.step(1.0 / 60.0);
    }
}

/// The step visits only bodies that are not static, so a body's kind changing,
/// or a body leaving and its slot being reused, must keep that list right: a
/// body made dynamic falls, one made static stays put, and a reused slot moves
/// only if its new body can.
#[test]
fn the_step_follows_bodies_changing_kind() {
    let mut w = World::new(WorldSettings::default());
    let a = fixed_point(&mut w, Vec3::new(0.0, 10.0, 0.0));
    w.add_collider(ColliderDesc::new(Shape::cuboid(Vec3::splat(0.5))), Some(a));
    run(&mut w, 0.5);
    assert_eq!(w.body(a).unwrap().iso.pos.y, 10.0, "a static body moved");

    w.set_body_kind(a, BodyKind::Dynamic);
    run(&mut w, 0.5);
    let fallen = w.body(a).unwrap().iso.pos.y;
    assert!(fallen < 9.0, "a body made dynamic did not fall: {fallen}");

    w.set_body_kind(a, BodyKind::Static);
    run(&mut w, 0.5);
    assert_eq!(w.body(a).unwrap().iso.pos.y, fallen, "a body made static kept moving");

    let k = w.add_body(BodyDesc { kind: BodyKind::Kinematic, ..Default::default() });
    w.set_kinematic_target(a, Iso::from_pos(Vec3::new(3.0, 0.0, 0.0)));
    assert_eq!(w.body(a).unwrap().iso.pos.x, 3.0, "a static body's target did not place it");

    w.remove_body(k);
    let b = drop_body(&mut w, Shape::sphere(0.5), Vec3::new(0.0, 5.0, 0.0));
    let c = fixed_point(&mut w, Vec3::new(0.0, 5.0, 0.0));
    run(&mut w, 0.5);
    assert!(w.body(b).unwrap().iso.pos.y < 4.5, "a dynamic body in a reused slot did not fall");
    assert_eq!(w.body(c).unwrap().iso.pos.y, 5.0, "a static body in a reused slot moved");
    assert_eq!(w.movable.len(), 1, "the list holds only the one dynamic body");
}

#[test]
fn a_box_falls_and_rests_on_the_ground() {
    let mut w = World::new(WorldSettings::default());
    ground(&mut w);
    let b = drop_body(&mut w, Shape::cuboid(Vec3::splat(0.5)), Vec3::new(0.0, 3.0, 0.0));
    run(&mut w, 3.0);
    let body = w.body(b).unwrap();
    assert!((body.iso.pos.y - 0.5).abs() < 0.02, "{:?}", body.iso.pos);
    assert!(body.iso.rot.angle_between(Quat::IDENTITY) < 0.01);
    assert!(body.is_sleeping(), "a resting box sleeps");
    let contacts: Vec<_> = w.contacts().collect();
    assert_eq!(contacts.len(), 1, "and is reported touching the ground while asleep");
}

/// A world entirely at rest skips its steps (see `World::step`), and every way
/// of disturbing it still gets through: something dropped on it, a push, and
/// taking the floor away.
#[test]
fn a_world_at_rest_skips_its_steps_and_still_wakes() {
    let mut w = World::new(WorldSettings::default());
    ground(&mut w);
    let a = drop_body(&mut w, Shape::cuboid(Vec3::splat(0.5)), Vec3::new(0.0, 0.5, 0.0));
    let b = drop_body(&mut w, Shape::cuboid(Vec3::splat(0.5)), Vec3::new(3.0, 0.5, 0.0));
    run(&mut w, 2.0);
    assert!(w.body(a).unwrap().is_sleeping() && w.body(b).unwrap().is_sleeping());
    w.step(1.0 / 60.0);
    assert_eq!(w.timings(), StepTimings::default(), "a world at rest does no work");
    assert_eq!(w.contacts().count(), 2, "and still reports what rests on what");

    // Something new falls on one of them: it lands on it, not through it.
    let c = drop_body(&mut w, Shape::cuboid(Vec3::splat(0.5)), Vec3::new(0.0, 3.0, 0.0));
    run(&mut w, 2.0);
    let y = w.body(c).unwrap().iso().pos.y;
    assert!((y - 1.5).abs() < 0.05, "the new box rests on the sleeping one, y = {y}");

    // A push wakes a body asleep in a world at rest.
    run(&mut w, 2.0);
    w.apply_impulse(b, Vec3::new(2.0, 0.0, 0.0));
    run(&mut w, 0.5);
    assert!(w.body(b).unwrap().iso().pos.x > 3.3, "the pushed box moved");

    // Taking the floor away wakes everything that rested on it.
    run(&mut w, 3.0);
    let floor: Vec<_> = w.colliders().filter(|(_, c)| c.body().is_none()).map(|(h, _)| h).collect();
    for h in floor {
        w.remove_collider(h);
    }
    run(&mut w, 0.5);
    assert!(w.body(a).unwrap().iso().pos.y < 0.0, "with the floor gone the boxes fall");
}

#[test]
fn a_ball_on_a_static_body_reports_its_contact() {
    let mut w = World::new(WorldSettings::default());
    let floor = w.add_body(BodyDesc { kind: BodyKind::Static, iso: Iso::from_pos(Vec3::new(0.0, -0.5, 0.0)), ..Default::default() });
    w.add_collider(ColliderDesc::new(Shape::cuboid(Vec3::new(10.0, 0.5, 10.0))), Some(floor));
    let b = drop_body(&mut w, Shape::sphere(0.5), Vec3::new(0.0, 3.0, 0.0));
    for i in 0..90 {
        w.step(1.0 / 60.0);
        if w.body(b).unwrap().iso.pos.y < 0.51 {
            assert_eq!(w.contacts().count(), 1, "step {i}: {:?}", w.pair_separations());
        }
    }
}

#[test]
fn a_sphere_and_a_capsule_rest_on_the_ground() {
    let mut w = World::new(WorldSettings::default());
    ground(&mut w);
    let s = drop_body(&mut w, Shape::sphere(0.5), Vec3::new(-2.0, 2.0, 0.0));
    let c = drop_body(&mut w, Shape::capsule(0.25, 0.25), Vec3::new(2.0, 2.0, 0.0));
    run(&mut w, 3.0);
    assert!((w.body(s).unwrap().iso.pos.y - 0.5).abs() < 0.02);
    assert!((w.body(c).unwrap().iso.pos.y - 0.5).abs() < 0.03, "{:?}", w.body(c).unwrap().iso.pos);
}

#[test]
fn a_stack_of_five_boxes_stands() {
    let mut w = World::new(WorldSettings::default());
    ground(&mut w);
    let boxes: Vec<_> =
        (0..5).map(|i| drop_body(&mut w, Shape::cuboid(Vec3::splat(0.5)), Vec3::new(0.0, 0.5 + i as f32, 0.0))).collect();
    run(&mut w, 5.0);
    for (i, b) in boxes.iter().enumerate() {
        let p = w.body(*b).unwrap().iso.pos;
        assert!((p.y - (0.5 + i as f32)).abs() < 0.05 && p.x.abs() < 0.05 && p.z.abs() < 0.05, "box {i} at {p:?}");
    }
}

#[test]
fn a_tumbling_box_settles_flat() {
    let mut w = World::new(WorldSettings::default());
    ground(&mut w);
    let b = w.add_body(BodyDesc {
        iso: Iso::new(Vec3::new(0.0, 2.0, 0.0), Quat::from_euler(glam::EulerRot::XYZ, 0.7, 0.3, 0.4)),
        mass: 1.0,
        angvel: Vec3::new(2.0, 1.0, -3.0),
        ..Default::default()
    });
    w.add_collider(ColliderDesc::new(Shape::cuboid(Vec3::splat(0.5))), Some(b));
    run(&mut w, 5.0);
    let body = w.body(b).unwrap();
    assert!((body.iso.pos.y - 0.5).abs() < 0.02, "{:?}", body.iso.pos);
    let up = body.iso.rot.inverse() * Vec3::Y;
    assert!(up.abs().max_element() > 0.999, "{up:?}");
    assert!(body.is_sleeping());
}

#[test]
fn a_box_rests_on_a_mesh_floor() {
    let mut w = World::new(WorldSettings::default());
    let floor = Shape::trimesh(
        vec![Vec3::new(-5.0, 0.0, -5.0), Vec3::new(5.0, 0.0, -5.0), Vec3::new(5.0, 0.0, 5.0), Vec3::new(-5.0, 0.0, 5.0)],
        vec![[0, 2, 1], [0, 3, 2]],
    );
    w.add_collider(ColliderDesc::new(floor), None);
    let b = drop_body(&mut w, Shape::cuboid(Vec3::splat(0.5)), Vec3::new(0.3, 2.0, -0.2));
    run(&mut w, 3.0);
    let p = w.body(b).unwrap().iso.pos;
    assert!((p.y - 0.5).abs() < 0.02 && (p.x - 0.3).abs() < 0.02, "{p:?}");
}

#[test]
fn a_pyramid_of_fifty_five_boxes_stands() {
    let mut w = World::new(WorldSettings::default());
    ground(&mut w);
    let mut tops = Vec::new();
    for row in 0..10 {
        for i in 0..(10 - row) {
            let x = (i as f32 - (9 - row) as f32 * 0.5) * 1.05;
            tops.push((drop_body(&mut w, Shape::cuboid(Vec3::splat(0.5)), Vec3::new(x, 0.5 + row as f32, 0.0)), x, row));
        }
    }
    run(&mut w, 8.0);
    for (b, x, row) in tops {
        let p = w.body(b).unwrap().iso.pos;
        assert!((p.x - x).abs() < 0.1 && (p.y - (0.5 + row as f32)).abs() < 0.1, "row {row} box at {p:?}");
    }
}

#[test]
fn a_heavy_box_on_a_light_one_stays_put() {
    let mut w = World::new(WorldSettings::default());
    ground(&mut w);
    let light = drop_body(&mut w, Shape::cuboid(Vec3::splat(0.5)), Vec3::new(0.0, 0.5, 0.0));
    let heavy = w.add_body(BodyDesc { iso: Iso::from_pos(Vec3::new(0.0, 1.5, 0.0)), mass: 100.0, ..Default::default() });
    w.add_collider(ColliderDesc::new(Shape::cuboid(Vec3::splat(0.5))), Some(heavy));
    run(&mut w, 3.0);
    assert!((w.body(light).unwrap().iso.pos.y - 0.5).abs() < 0.05);
    assert!((w.body(heavy).unwrap().iso.pos.y - 1.5).abs() < 0.08, "{:?}", w.body(heavy).unwrap().iso.pos);
}

#[test]
fn a_ball_bounces_with_restitution() {
    let mut w = World::new(WorldSettings::default());
    w.add_collider(
        ColliderDesc {
            local: Iso::from_pos(Vec3::new(0.0, -0.5, 0.0)),
            restitution: 1.0,
            ..ColliderDesc::new(Shape::cuboid(Vec3::new(20.0, 0.5, 20.0)))
        },
        None,
    );
    let b = w.add_body(BodyDesc { iso: Iso::from_pos(Vec3::new(0.0, 3.0, 0.0)), mass: 1.0, ..Default::default() });
    w.add_collider(ColliderDesc { restitution: 1.0, ..ColliderDesc::new(Shape::sphere(0.5)) }, Some(b));
    let mut peak_after = 0.0f32;
    let mut bounced = false;
    for _ in 0..180 {
        w.step(1.0 / 60.0);
        let body = w.body(b).unwrap();
        if body.linvel.y > 0.0 {
            bounced = true;
        }
        if bounced {
            peak_after = peak_after.max(body.iso.pos.y);
        }
    }
    assert!(bounced);
    assert!(peak_after > 2.0, "bounces most of the way back: {peak_after}");
}

#[test]
fn layers_filter_from_either_side() {
    let mut w = World::new(WorldSettings::default());
    w.add_collider(ColliderDesc { memberships: 2, ..ColliderDesc::new(Shape::cuboid(Vec3::new(20.0, 0.5, 20.0))) }, None);
    let b = w.add_body(BodyDesc { iso: Iso::from_pos(Vec3::new(0.0, 2.0, 0.0)), ..Default::default() });
    w.add_collider(ColliderDesc { filters: 1, ..ColliderDesc::new(Shape::sphere(0.5)) }, Some(b));
    run(&mut w, 2.0);
    assert!(w.body(b).unwrap().iso.pos.y < -2.0, "falls through a layer it does not collide with");
}

#[test]
fn a_planar_world_keeps_bodies_in_the_plane() {
    let mut w = World::new(WorldSettings { planar: true, ..Default::default() });
    ground(&mut w);
    let b = drop_body(&mut w, Shape::cuboid(Vec3::new(0.5, 0.5, 0.5)), Vec3::new(0.0, 2.0, 0.0));
    w.set_angvel(b, Vec3::new(3.0, 3.0, 3.0));
    w.set_linvel(b, Vec3::new(1.0, 0.0, 5.0));
    run(&mut w, 2.0);
    let body = w.body(b).unwrap();
    assert_eq!(body.iso.pos.z, 0.0);
    let (axis, angle) = body.iso.rot.to_axis_angle();
    assert!(angle.abs() < 1e-4 || axis.z.abs() > 0.999, "{axis:?}");
}

#[test]
fn a_one_way_platform_lets_a_body_up_and_holds_it_coming_down() {
    let mut w = World::new(WorldSettings::default());
    w.add_collider(ColliderDesc { one_way: Some(Vec3::Y), ..ColliderDesc::new(Shape::cuboid(Vec3::new(2.0, 0.1, 2.0))) }, None);
    let b = drop_body(&mut w, Shape::sphere(0.25), Vec3::new(0.0, -1.0, 0.0));
    w.set_linvel(b, Vec3::new(0.0, 8.0, 0.0));
    let mut highest = f32::MIN;
    for _ in 0..240 {
        w.step(1.0 / 60.0);
        highest = highest.max(w.body(b).unwrap().iso.pos.y);
    }
    assert!(highest > 1.0, "rose through: {highest}");
    let y = w.body(b).unwrap().iso.pos.y;
    assert!((y - 0.35).abs() < 0.03, "landed on top: {y}");
}

#[test]
fn a_kinematic_target_pushes_a_body() {
    let mut w = World::new(WorldSettings { gravity: Vec3::ZERO, ..Default::default() });
    let k = w.add_body(BodyDesc { kind: BodyKind::Kinematic, ..Default::default() });
    w.add_collider(ColliderDesc::new(Shape::cuboid(Vec3::splat(0.5))), Some(k));
    let b = drop_body(&mut w, Shape::sphere(0.5), Vec3::new(1.5, 0.0, 0.0));
    for i in 0..60 {
        w.set_kinematic_target(k, Iso::from_pos(Vec3::new(i as f32 * 0.05, 0.0, 0.0)));
        w.step(1.0 / 60.0);
    }
    assert!((w.body(k).unwrap().iso.pos.x - 2.95).abs() < 1e-4);
    assert!(w.body(b).unwrap().iso.pos.x > 3.4, "pushed ahead: {:?}", w.body(b).unwrap().iso.pos);
}

// ----- joints -----

#[test]
fn a_distance_joint_holds_a_weight_on_its_rope() {
    let mut w = World::new(WorldSettings::default());
    let top = fixed_point(&mut w, Vec3::new(0.0, 5.0, 0.0));
    // Hung from straight below, so it drops onto its rope rather than swinging.
    let weight = drop_body(&mut w, Shape::sphere(0.25), Vec3::new(0.0, 4.5, 0.0));
    w.add_joint(JointDesc::new(top, weight, JointKind::Distance { min: 0.0, max: 2.0 })).unwrap();
    run(&mut w, 4.0);
    let p = w.body(weight).unwrap().iso.pos;
    assert!((p - Vec3::new(0.0, 3.0, 0.0)).length() < 0.1, "hangs 2 below: {p:?}");
}

#[test]
fn a_chain_of_ten_hangs_without_stretching() {
    // Six substeps, what the engine runs.
    let mut w = World::new(WorldSettings { substeps: 6, ..Default::default() });
    let mut prev = fixed_point(&mut w, Vec3::new(0.0, 10.0, 0.0));
    let mut links = Vec::new();
    for i in 0..10 {
        let link = drop_body(&mut w, Shape::capsule(0.1, 0.25), Vec3::new(0.5 + i as f32 * 0.5, 10.0, 0.0));
        let mut j = JointDesc::new(
            prev,
            link,
            JointKind::Spherical { twist_axis: Vec3::Y, swing_limit: None, twist_limit: None },
        );
        j.anchor_a = if i == 0 { Vec3::ZERO } else { Vec3::new(0.25, 0.0, 0.0) };
        j.anchor_b = Vec3::new(-0.25, 0.0, 0.0);
        j.collide_connected = false;
        w.add_joint(j).unwrap();
        links.push(link);
        prev = link;
    }
    let mut worst = 0.0f32;
    let mut lowest = f32::MAX;
    for _ in 0..240 {
        w.step(1.0 / 60.0);
        lowest = lowest.min(w.body(*links.last().unwrap()).unwrap().iso.pos.y);
        let mut prev_end = Vec3::new(0.0, 10.0, 0.0);
        for l in &links {
            let iso = w.body(*l).unwrap().iso;
            let start = iso.transform_point(Vec3::new(-0.25, 0.0, 0.0));
            worst = worst.max(start.distance(prev_end));
            prev_end = iso.transform_point(Vec3::new(0.25, 0.0, 0.0));
        }
    }
    assert!(worst < 0.05, "a link came apart by {worst}");
    // Released level, a 5 m chain swings down through about y = 5.
    assert!(lowest < 6.0, "and the chain swings down, lowest end y = {lowest}");
}

#[test]
fn a_hinge_stops_at_its_limit() {
    let mut w = World::new(WorldSettings::default());
    let pin = fixed_point(&mut w, Vec3::new(0.0, 5.0, 0.0));
    let door = drop_body(&mut w, Shape::cuboid(Vec3::new(1.0, 0.1, 0.1)), Vec3::new(1.0, 5.0, 0.0));
    let mut j = JointDesc::new(pin, door, JointKind::Revolute { axis: Vec3::Z, limits: Some((-0.5, 0.5)), motor: None });
    j.anchor_b = Vec3::new(-1.0, 0.0, 0.0);
    w.add_joint(j).unwrap();
    run(&mut w, 3.0);
    let rot = w.body(door).unwrap().iso.rot;
    let angle = crate::engine::joint::twist_angle(rot, Vec3::Z);
    assert!((angle + 0.5).abs() < 0.05, "rests on its lower limit, angle {angle}");
    let pivot = w.body(door).unwrap().iso.transform_point(Vec3::new(-1.0, 0.0, 0.0));
    assert!(pivot.distance(Vec3::new(0.0, 5.0, 0.0)) < 0.02, "and stays on its pin: {pivot:?}");
}

#[test]
fn a_hinge_motor_spins_a_wheel_at_its_speed() {
    let mut w = World::new(WorldSettings { gravity: Vec3::ZERO, ..Default::default() });
    let axle = fixed_point(&mut w, Vec3::ZERO);
    let wheel = drop_body(&mut w, Shape::cylinder(0.5, 0.1), Vec3::ZERO);
    let motor = Motor { target_velocity: 4.0, max_force: 100.0 };
    w.add_joint(JointDesc::new(axle, wheel, JointKind::Revolute { axis: Vec3::Y, limits: None, motor: Some(motor) })).unwrap();
    run(&mut w, 1.0);
    let spin = w.body(wheel).unwrap().angvel;
    assert!((spin.y - 4.0).abs() < 0.05 && spin.x.abs() < 0.01 && spin.z.abs() < 0.01, "{spin:?}");
}

#[test]
fn a_slider_moves_only_along_its_axis_and_stops_at_its_end() {
    let mut w = World::new(WorldSettings { gravity: Vec3::new(-3.0, -9.81, 0.0), ..Default::default() });
    let rail = fixed_point(&mut w, Vec3::new(0.0, 2.0, 0.0));
    let cart = drop_body(&mut w, Shape::cuboid(Vec3::splat(0.2)), Vec3::new(0.0, 2.0, 0.0));
    w.add_joint(JointDesc::new(rail, cart, JointKind::Prismatic { axis: Vec3::X, limits: Some((-1.0, 1.0)), motor: None }))
        .unwrap();
    run(&mut w, 3.0);
    let p = w.body(cart).unwrap().iso.pos;
    assert!((p.x + 1.0).abs() < 0.03, "slid to its end: {p:?}");
    assert!((p.y - 2.0).abs() < 0.02 && p.z.abs() < 0.02, "and stayed on the rail: {p:?}");
}

#[test]
fn a_weld_holds_a_box_out_level() {
    let mut w = World::new(WorldSettings::default());
    let wall = fixed_point(&mut w, Vec3::new(0.0, 3.0, 0.0));
    let shelf = drop_body(&mut w, Shape::cuboid(Vec3::new(0.5, 0.05, 0.3)), Vec3::new(0.5, 3.0, 0.0));
    let mut j = JointDesc::new(wall, shelf, JointKind::Fixed);
    j.anchor_b = Vec3::new(-0.5, 0.0, 0.0);
    w.add_joint(j).unwrap();
    run(&mut w, 2.0);
    let iso = w.body(shelf).unwrap().iso;
    assert!((iso.pos - Vec3::new(0.5, 3.0, 0.0)).length() < 0.03, "{:?}", iso.pos);
    assert!(iso.rot.angle_between(Quat::IDENTITY) < 0.03, "{:?}", iso.rot);
}

#[test]
fn removing_a_joint_wakes_and_drops_what_it_held() {
    let mut w = World::new(WorldSettings::default());
    let top = fixed_point(&mut w, Vec3::new(0.0, 5.0, 0.0));
    let weight = drop_body(&mut w, Shape::sphere(0.25), Vec3::new(0.0, 4.0, 0.0));
    let j = w.add_joint(JointDesc::new(top, weight, JointKind::Distance { min: 1.0, max: 1.0 })).unwrap();
    run(&mut w, 3.0);
    w.remove_joint(j);
    run(&mut w, 0.5);
    assert!(w.body(weight).unwrap().iso.pos.y < 3.5);
}

// ----- continuous collision -----

#[test]
fn a_bullet_with_ccd_stops_at_a_thin_wall() {
    let mut w = World::new(WorldSettings { gravity: Vec3::ZERO, ..Default::default() });
    w.add_collider(
        ColliderDesc { local: Iso::from_pos(Vec3::new(5.0, 0.0, 0.0)), ..ColliderDesc::new(Shape::cuboid(Vec3::new(0.02, 2.0, 2.0))) },
        None,
    );
    let bullet = w.add_body(BodyDesc { linvel: Vec3::new(400.0, 0.0, 0.0), mass: 0.01, ccd: true, ..Default::default() });
    w.add_collider(ColliderDesc::new(Shape::sphere(0.05)), Some(bullet));
    run(&mut w, 0.5);
    let x = w.body(bullet).unwrap().iso.pos.x;
    assert!(x < 5.0, "stopped in front of the wall, x = {x}");
}

// ----- shapes -----

#[test]
fn a_box_and_a_cone_rest_on_an_endless_floor() {
    let mut w = World::new(WorldSettings::default());
    w.add_collider(ColliderDesc::new(Shape::HalfSpace), None);
    let b = drop_body(&mut w, Shape::cuboid(Vec3::splat(0.5)), Vec3::new(-50.0, 2.0, 30.0));
    let c = drop_body(&mut w, Shape::cone(0.5, 0.5), Vec3::new(3.0, 2.0, 0.0));
    run(&mut w, 3.0);
    assert!((w.body(b).unwrap().iso.pos.y - 0.5).abs() < 0.02, "{:?}", w.body(b).unwrap().iso.pos);
    assert!((w.body(c).unwrap().iso.pos.y - 0.5).abs() < 0.03, "{:?}", w.body(c).unwrap().iso.pos);
    let down = w.cast_ray(Vec3::new(100.0, 10.0, -100.0), Vec3::NEG_Y, 100.0, false, |_, _| true).unwrap();
    assert!((down.distance - 10.0).abs() < 1e-4);
}

// ----- rolling resistance and hooks -----

#[test]
fn rolling_resistance_stops_a_rolling_ball() {
    let roll = |resistance: f32| {
        let mut w = World::new(WorldSettings::default());
        w.add_collider(
            ColliderDesc {
                local: Iso::from_pos(Vec3::new(0.0, -0.5, 0.0)),
                rolling_resistance: resistance,
                ..ColliderDesc::new(Shape::cuboid(Vec3::new(50.0, 0.5, 50.0)))
            },
            None,
        );
        let b = drop_body(&mut w, Shape::sphere(0.5), Vec3::new(0.0, 0.5, 0.0));
        w.set_linvel(b, Vec3::new(3.0, 0.0, 0.0));
        w.set_angvel(b, Vec3::new(0.0, 0.0, -6.0));
        run(&mut w, 4.0);
        w.body(b).unwrap().linvel.x
    };
    assert!(roll(0.0) > 2.5, "without it a ball keeps rolling");
    assert!(roll(0.2) < 0.1, "with it the ball stops");
}

struct Conveyor;

impl ContactHook for Conveyor {
    fn modify(&self, edit: &mut ContactEdit) -> bool {
        // Collider 0 is the belt; anything on it is carried along +X.
        let toward_b = if edit.a.index == 0 { 1.0 } else { -1.0 };
        edit.tangent_velocity = Vec3::new(2.0, 0.0, 0.0) * toward_b;
        true
    }
}

struct Ghost;

impl ContactHook for Ghost {
    fn modify(&self, _: &mut ContactEdit) -> bool {
        false
    }
}

#[test]
fn a_contact_hook_can_make_a_conveyor_or_a_ghost() {
    let mut w = World::new(WorldSettings::default());
    ground(&mut w);
    let b = drop_body(&mut w, Shape::cuboid(Vec3::splat(0.3)), Vec3::new(0.0, 0.3, 0.0));
    w.set_contact_hook(Some(Arc::new(Conveyor)));
    run(&mut w, 2.0);
    let v = w.body(b).unwrap().linvel.x;
    assert!((v - 2.0).abs() < 0.2, "carried at the belt's speed: {v}");

    w.set_contact_hook(Some(Arc::new(Ghost)));
    run(&mut w, 1.0);
    assert!(w.body(b).unwrap().iso.pos.y < -1.0, "and falls through a ghost");
}

// ----- meshes -----

#[test]
fn a_box_slides_over_a_mesh_floor_without_catching_on_seams() {
    let n = 20u32;
    let mut vertices = Vec::new();
    for z in 0..=n {
        for x in 0..=n {
            vertices.push(Vec3::new(x as f32 - 10.0, 0.0, z as f32 - 10.0));
        }
    }
    let mut indices = Vec::new();
    for z in 0..n {
        for x in 0..n {
            let tl = z * (n + 1) + x;
            indices.push([tl, tl + n + 1, tl + 1]);
            indices.push([tl + 1, tl + n + 1, tl + n + 2]);
        }
    }
    let mut w = World::new(WorldSettings::default());
    w.add_collider(ColliderDesc { friction: 0.0, ..ColliderDesc::new(Shape::trimesh(vertices, indices)) }, None);
    let b = w.add_body(BodyDesc { iso: Iso::from_pos(Vec3::new(-8.0, 0.25, 0.3)), mass: 1.0, ..Default::default() });
    w.add_collider(ColliderDesc { friction: 0.0, ..ColliderDesc::new(Shape::cuboid(Vec3::splat(0.25))) }, Some(b));
    run(&mut w, 0.3);
    w.set_linvel(b, Vec3::new(6.0, 0.0, 0.0));
    let mut highest_bump = 0.0f32;
    for _ in 0..120 {
        w.step(1.0 / 60.0);
        highest_bump = highest_bump.max(w.body(b).unwrap().linvel.y);
    }
    let body = w.body(b).unwrap();
    assert!(highest_bump < 0.2, "a seam kicked it up at {highest_bump} m/s");
    assert!(body.linvel.x > 5.5, "kept its speed: {:?}", body.linvel);
}

// ----- determinism and snapshots -----

fn scene() -> World {
    let mut w = World::new(WorldSettings { parallel_threshold: 8, ..Default::default() });
    ground(&mut w);
    for i in 0..30 {
        let shape = match i % 3 {
            0 => Shape::cuboid(Vec3::splat(0.4)),
            1 => Shape::sphere(0.4),
            _ => Shape::capsule(0.2, 0.3),
        };
        let b = drop_body(&mut w, shape, Vec3::new((i % 5) as f32 * 0.3, 1.0 + i as f32 * 0.9, (i % 3) as f32 * 0.2));
        w.set_angvel(b, Vec3::new(0.3, i as f32 * 0.1, 0.0));
    }
    w
}

#[test]
fn the_same_world_stepped_twice_gives_identical_results() {
    let (mut a, mut b) = (scene(), scene());
    run(&mut a, 3.0);
    run(&mut b, 3.0);
    assert_eq!(a.state_hash(), b.state_hash());
}

#[test]
fn a_restored_snapshot_replays_exactly() {
    let mut w = scene();
    run(&mut w, 1.0);
    let snap = w.snapshot();
    run(&mut w, 1.0);
    let first = w.state_hash();
    w.restore(&snap);
    run(&mut w, 1.0);
    assert_eq!(w.state_hash(), first);
}

/// Big enough that the solver colours its contacts and runs on threads: the
/// result must still be the same bit for bit, however the threads interleave.
#[test]
fn a_threaded_solve_is_as_deterministic_as_a_serial_one() {
    let build = || {
        let mut w = World::new(WorldSettings { substeps: 6, ..Default::default() });
        ground(&mut w);
        for row in 0..30u32 {
            for i in 0..(30 - row) {
                let x = (i as f32 - (29 - row) as f32 * 0.5) * 1.05;
                drop_body(&mut w, Shape::cuboid(Vec3::splat(0.5)), Vec3::new(x, 0.5 + row as f32, 0.0));
            }
        }
        w
    };
    let (mut a, mut b) = (build(), build());
    for _ in 0..40 {
        a.step(1.0 / 60.0);
        b.step(1.0 / 60.0);
    }
    assert_eq!(a.state_hash(), b.state_hash());
}

/// Two big worlds stepped at the same moment from two threads, as tests and
/// a game with two physics worlds do. A big world's step runs on a physics
/// thread (see `World::step`); if a second one could block there while the
/// first's solver waited at a barrier for that same thread, this would hang.
/// Both must also come out the same as each other.
#[test]
fn two_big_worlds_stepping_at_once_neither_hang_nor_differ() {
    let build = || {
        let mut w = World::new(WorldSettings { substeps: 6, ..Default::default() });
        ground(&mut w);
        for row in 0..30u32 {
            for i in 0..(30 - row) {
                let x = (i as f32 - (29 - row) as f32 * 0.5) * 1.05;
                drop_body(&mut w, Shape::cuboid(Vec3::splat(0.5)), Vec3::new(x, 0.5 + row as f32, 0.0));
            }
        }
        w
    };
    let hashes: Vec<u64> = std::thread::scope(|s| {
        let runs: Vec<_> = (0..2)
            .map(|_| {
                s.spawn(move || {
                    let mut w = build();
                    for _ in 0..40 {
                        w.step(1.0 / 60.0);
                    }
                    w.state_hash()
                })
            })
            .collect();
        runs.into_iter().map(|r| r.join().unwrap()).collect()
    });
    assert_eq!(hashes[0], hashes[1]);
}

// ----- scale -----

#[test]
fn ten_thousand_static_boxes_cost_nothing_to_a_falling_one() {
    let mut w = World::new(WorldSettings::default());
    for x in 0..100 {
        for z in 0..100 {
            w.add_collider(
                ColliderDesc {
                    local: Iso::from_pos(Vec3::new(x as f32 * 2.0, -0.5, z as f32 * 2.0)),
                    ..ColliderDesc::new(Shape::cuboid(Vec3::new(1.0, 0.5, 1.0)))
                },
                None,
            );
        }
    }
    let b = drop_body(&mut w, Shape::sphere(0.5), Vec3::new(51.0, 3.0, 51.0));
    let start = std::time::Instant::now();
    run(&mut w, 2.0);
    let elapsed = start.elapsed();
    assert!((w.body(b).unwrap().iso.pos.y - 0.5).abs() < 0.03);
    // 120 steps; scanning every collider each step would take far longer.
    assert!(elapsed.as_millis() < 500, "took {elapsed:?}");
    let hit = w.cast_ray(Vec3::new(151.0, 10.0, 99.0), Vec3::NEG_Y, 20.0, false, |_, _| true).unwrap();
    assert!((hit.distance - 10.0).abs() < 1e-4);
}
