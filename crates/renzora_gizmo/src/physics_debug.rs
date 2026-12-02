//! Physics debug drawing: what the simulation is doing, drawn over the scene.
//!
//! The collider wireframes ([`crate::collider_gizmo`]) show what was
//! *authored*. This shows what the *backend* is doing with it, from the data
//! every backend writes through the physics contract, so it reads the same on
//! avian, on Renzora Physics, or on a plugin's engine:
//!
//! - **Contacts**: each touching point, with its normal pointing at the body
//!   being pushed. A body that hovers, sinks or jitters shows here first.
//! - **Velocities**: where each moving body will be a quarter second from now,
//!   and the axis it spins about.
//! - **Simulated shapes**: every `ResolvedCollider` as the backend got it, mesh
//!   triangles and heightfields included, scale applied. A collider bigger or
//!   smaller than its object shows as two outlines that disagree.
//! - **Sleeping bodies**: greyed out (see `BodyAsleep`).
//! - **Queries**: every ray and shape sweep made this frame, by anything
//!   (character controllers, particles, scripts), and what it hit.
//!
//! Switched on per item from the viewport's Gizmos menu (Physics section).
//!
//! The 3D and 2D views each run their own copy ([`draw_physics_debug`] is
//! generic over the world): the 3D view draws in the overlay group its camera
//! renders, the 2D view in the default group the 2D camera sees, and sizes
//! there are in the 2D world's units (pixels), where a 0.35 arrow would be
//! invisible.

use std::sync::atomic::Ordering;

use bevy::ecs::query::QueryFilter;
use bevy::gizmos::config::GizmoConfigGroup;
use bevy::prelude::*;
use renzora_physics_api::physics::{
    BodyAsleep, BodyVelocity, Cast, CastHit, CastLog, CastShape, PhysicsBodyData, PhysicsContacts, PhysicsDim,
    ResolvedCollider, ResolvedShape,
};
use renzora_viewport_api::PhysicsDebugView;

const CONTACT: Color = Color::srgb(1.0, 0.85, 0.1);
const SENSOR: Color = Color::srgb(0.3, 0.7, 1.0);
const LINEAR: Color = Color::srgb(0.2, 0.95, 0.95);
const ANGULAR: Color = Color::srgb(0.95, 0.3, 0.9);
const SIMULATED: Color = Color::srgba(1.0, 1.0, 1.0, 0.75);
const ASLEEP: Color = Color::srgb(0.45, 0.45, 0.5);
const RAY_MISS: Color = Color::srgba(0.6, 0.6, 0.6, 0.6);
const RAY_HIT: Color = Color::srgb(1.0, 0.25, 0.2);

/// Length a contact normal is drawn, in world units of a 3D scene.
const NORMAL_LENGTH: f32 = 0.35;
/// How far ahead a velocity arrow reaches, in seconds of travel.
const VELOCITY_SECONDS: f32 = 0.25;
/// A mesh collider is drawn edge by edge; past this many triangles in one
/// frame the rest are skipped, so a whole level's collision mesh cannot stall
/// the editor while the view is on.
const TRIANGLE_BUDGET: usize = 40_000;

/// What the 2D world measures in for every size here: its units are pixels.
pub const UNIT_2D: f32 = 16.0;

/// This frame's casts, taken from the [`CastLog`] once and drawn by both
/// views, each picking out its own world's.
#[derive(Resource, Default)]
pub struct DebugCasts(Vec<(Cast, Option<CastHit>)>);

/// Switch the cast log on while Queries is, and take this frame's casts.
pub fn collect_casts(view: Option<Res<PhysicsDebugView>>, log: Option<Res<CastLog>>, mut casts: ResMut<DebugCasts>) {
    let wanted = view.is_some_and(|v| v.queries);
    let Some(log) = log else { return };
    if log.enabled.load(Ordering::Relaxed) != wanted {
        log.enabled.store(wanted, Ordering::Relaxed);
    }
    casts.0 = if wanted { log.take() } else { Vec::new() };
}

type ShapeItem<'a> = (Entity, &'a ResolvedCollider, &'a GlobalTransform, Has<BodyAsleep>);
type BodyItem<'a> = (&'a BodyVelocity, &'a GlobalTransform, Has<BodyAsleep>);

/// The debug drawing for one world: `G` the gizmo group its view renders, `F`
/// the filter that picks out that world's entities, `PLANAR` the 2D world.
#[allow(clippy::too_many_arguments)]
pub fn draw_physics_debug<G: GizmoConfigGroup, F: QueryFilter + 'static, const PLANAR: bool>(
    mut gizmos: Gizmos<G>,
    view: Option<Res<PhysicsDebugView>>,
    casts: Res<DebugCasts>,
    contacts: Query<(&PhysicsContacts, &GlobalTransform), F>,
    bodies: Query<BodyItem, (With<PhysicsBodyData>, F)>,
    shapes: Query<ShapeItem, F>,
    asleep: Query<(), With<BodyAsleep>>,
    parents: Query<&ChildOf>,
) {
    let view = view.map(|v| *v).unwrap_or_default();
    if view == PhysicsDebugView::default() {
        return;
    }
    let unit = if PLANAR { UNIT_2D } else { 1.0 };

    if view.contacts {
        for (list, gt) in &contacts {
            for c in &list.0 {
                if c.normal == Vec3::ZERO {
                    // A sensor overlap: no surface, just "inside".
                    marker(&mut gizmos, gt.translation(), 0.08 * unit, SENSOR, PLANAR);
                    continue;
                }
                cross(&mut gizmos, c.point, 0.06 * unit, CONTACT);
                gizmos.arrow(c.point, c.point + c.normal * NORMAL_LENGTH * unit, CONTACT);
            }
        }
    }

    if view.velocities {
        for (velocity, gt, sleeping) in &bodies {
            if sleeping {
                continue;
            }
            let p = gt.translation();
            if velocity.linear.length_squared() > (0.01 * unit).powi(2) {
                gizmos.arrow(p, p + velocity.linear * VELOCITY_SECONDS, LINEAR);
            }
            let spin = velocity.angular.length();
            if spin > 1e-2 {
                if PLANAR {
                    // In the plane a spin is a turn about Z: an arc whose
                    // length says how fast, ending where the turn is going.
                    let reach = 0.5 * unit;
                    let sweep = (velocity.angular.z * 0.25).clamp(-3.0, 3.0);
                    let steps = 12;
                    let mut prev = p + Vec3::X * reach;
                    for i in 1..=steps {
                        let a = sweep * i as f32 / steps as f32;
                        let q = p + Vec3::new(a.cos(), a.sin(), 0.0) * reach;
                        gizmos.line(prev, q, ANGULAR);
                        prev = q;
                    }
                } else {
                    let axis = velocity.angular / spin;
                    let reach = (spin * 0.1).clamp(0.15, 1.0);
                    gizmos.line(p - axis * reach, p + axis * reach, ANGULAR);
                    gizmos.circle(
                        Isometry3d::new(p + axis * reach, Quat::from_rotation_arc(Vec3::Z, axis)),
                        0.06,
                        ANGULAR,
                    );
                }
            }
        }
    }

    if view.simulated_shapes || view.sleep {
        let mut budget = TRIANGLE_BUDGET;
        for (entity, resolved, gt, own_sleep) in &shapes {
            // A collider sleeps with its body, which may be an ancestor.
            let sleeping =
                view.sleep && (own_sleep || parents.iter_ancestors(entity).any(|a| asleep.contains(a)));
            if !view.simulated_shapes && !sleeping {
                continue;
            }
            let color = if sleeping { ASLEEP } else { SIMULATED };
            draw_resolved(&mut gizmos, resolved, gt, color, &mut budget);
        }
    }

    if view.queries {
        let dim = if PLANAR { PhysicsDim::D2 } else { PhysicsDim::D3 };
        for (cast, hit) in casts.0.iter().filter(|(c, _)| c.dim == dim) {
            let end = cast.origin + cast.direction * cast.max_distance.min(1000.0 * unit);
            match hit {
                Some(h) => {
                    let at = cast.origin + cast.direction * h.distance;
                    gizmos.line(cast.origin, at, RAY_HIT);
                    cross(&mut gizmos, h.point, 0.05 * unit, RAY_HIT);
                    gizmos.arrow(h.point, h.point + h.normal * 0.25 * unit, RAY_HIT);
                    if !matches!(cast.shape, CastShape::Ray) {
                        // A sweep: mark where the shape stopped.
                        marker(&mut gizmos, at, 0.04 * unit, RAY_HIT, PLANAR);
                    }
                }
                None => gizmos.line(cast.origin, end, RAY_MISS),
            }
        }
    }
}

fn cross<G: GizmoConfigGroup>(gizmos: &mut Gizmos<G>, p: Vec3, r: f32, color: Color) {
    gizmos.line(p - Vec3::X * r, p + Vec3::X * r, color);
    gizmos.line(p - Vec3::Y * r, p + Vec3::Y * r, color);
    gizmos.line(p - Vec3::Z * r, p + Vec3::Z * r, color);
}

/// A small round marker: a circle facing the 2D camera, a sphere in 3D.
fn marker<G: GizmoConfigGroup>(gizmos: &mut Gizmos<G>, p: Vec3, r: f32, color: Color, planar: bool) {
    if planar {
        gizmos.circle(Isometry3d::from_translation(p), r, color);
    } else {
        gizmos.sphere(Isometry3d::from_translation(p), r, color);
    }
}

/// A resolved collider in the world, sized the way backends size it: boxes
/// stretch per axis, round shapes take the largest scale of the axes that
/// define them.
fn draw_resolved<G: GizmoConfigGroup>(
    gizmos: &mut Gizmos<G>,
    resolved: &ResolvedCollider,
    gt: &GlobalTransform,
    color: Color,
    budget: &mut usize,
) {
    let (scale, entity_rot, pos) = gt.to_scale_rotation_translation();
    let center = pos + entity_rot * (resolved.offset * scale);
    let rot = entity_rot * resolved.rotation;
    let iso = Isometry3d::new(center, rot);
    let s = scale.abs();
    match &resolved.shape {
        ResolvedShape::Cuboid { half_extents } => {
            gizmos.cube(Transform { translation: center, rotation: rot, scale: *half_extents * s * 2.0 }, color);
        }
        ResolvedShape::Sphere { radius } => {
            gizmos.sphere(iso, radius * s.max_element(), color);
        }
        ResolvedShape::Capsule { radius, half_height } => {
            crate::collider_gizmo::draw_capsule(gizmos, center, rot, radius * s.x.max(s.z), half_height * s.y, color);
        }
        ResolvedShape::Cylinder { radius, half_height } => {
            crate::collider_gizmo::draw_cylinder(gizmos, center, rot, radius * s.x.max(s.z), half_height * s.y, color);
        }
        ResolvedShape::TriMesh(mesh) => {
            let place = |v: Vec3| center + rot * (v * scale);
            for t in &mesh.indices {
                if *budget == 0 {
                    return;
                }
                *budget -= 1;
                let [a, b, c] = t.map(|i| mesh.vertices.get(i as usize).copied().unwrap_or_default());
                let (a, b, c) = (place(a), place(b), place(c));
                gizmos.line(a, b, color);
                gizmos.line(b, c, color);
                gizmos.line(c, a, color);
            }
        }
        ResolvedShape::Heightfield(field) => {
            if field.columns < 2 || field.rows < 2 || field.heights.len() != field.columns * field.rows {
                return;
            }
            let place = |v: Vec3| center + rot * (v * scale);
            // The grid's lines rather than its triangles: half the lines for
            // the same reading of the ground's shape.
            for z in 0..field.rows {
                for x in 0..field.columns {
                    if *budget == 0 {
                        return;
                    }
                    *budget -= 1;
                    let p = place(field.point(x, z));
                    if x + 1 < field.columns {
                        gizmos.line(p, place(field.point(x + 1, z)), color);
                    }
                    if z + 1 < field.rows {
                        gizmos.line(p, place(field.point(x, z + 1)), color);
                    }
                }
            }
        }
        ResolvedShape::Rectangle { half_extents } => {
            let h = *half_extents * s.truncate();
            let corners = [Vec2::new(-h.x, -h.y), Vec2::new(h.x, -h.y), Vec2::new(h.x, h.y), Vec2::new(-h.x, h.y)];
            outline(gizmos, center, rot, &corners, color);
        }
        ResolvedShape::Circle { radius } => {
            gizmos.circle(iso, radius * s.x.max(s.y), color);
        }
        ResolvedShape::Capsule2d { radius, half_height } => {
            let (r, hh) = (radius * s.x, half_height * s.y);
            let mut points = Vec::with_capacity(34);
            for (cy, start) in [(hh, 0.0f32), (-hh, std::f32::consts::PI)] {
                for i in 0..=16 {
                    let a = start + i as f32 / 16.0 * std::f32::consts::PI;
                    points.push(Vec2::new(a.cos() * r, cy + a.sin() * r));
                }
            }
            outline(gizmos, center, rot, &points, color);
        }
        ResolvedShape::Polygon2d(points) => {
            let scaled: Vec<Vec2> = points.iter().map(|p| *p * s.truncate()).collect();
            outline(gizmos, center, rot, &scaled, color);
        }
    }
}

fn outline<G: GizmoConfigGroup>(gizmos: &mut Gizmos<G>, center: Vec3, rot: Quat, points: &[Vec2], color: Color) {
    let n = points.len();
    for i in 0..n {
        let a = center + rot * points[i].extend(0.0);
        let b = center + rot * points[(i + 1) % n].extend(0.0);
        gizmos.line(a, b, color);
    }
}
