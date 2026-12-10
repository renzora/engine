//! The 2D shapes in the Shape Library's 2D tab.
//!
//! Each is an ordinary [`Shape2d`], so everything the Shape 2D card does
//! (points, curves, stroke, glow, gradient) works on it once it is placed. They
//! arrive about 100 units across, the size Add Entity's 2D shapes and a new
//! Sprite get, so shapes placed side by side start at the same scale.

use std::f32::consts::{PI, TAU};

use bevy::prelude::*;
use renzora_editor_api::{Shape2dCatalogue, Shape2dEntry};
use renzora_shape_2d::{PointCurve, PointMode, Shape2d, Shape2dKind};

fn spawn(world: &mut World, name: &str, shape: Shape2d) -> Entity {
    world.spawn((Name::new(name.to_string()), shape)).id()
}

fn sized(kind: Shape2dKind, w: f32, h: f32) -> Shape2d {
    Shape2d { kind, size: Vec2::new(w, h), ..default() }
}

fn regular(sides: u32) -> Shape2d {
    Shape2d { kind: Shape2dKind::RegularPolygon, sides, ..default() }
}

/// A free polygon whose every point bends automatically: a smooth closed curve
/// through them.
fn smooth(points: Vec<Vec2>) -> Shape2d {
    let curves = points.iter().map(|_| PointCurve { mode: PointMode::Auto, ..default() }).collect();
    Shape2d { curves, ..Shape2d::polygon(points) }
}

/// A heart: smooth lobes on top, one sharp point at the bottom.
fn heart() -> Shape2d {
    let points = vec![
        Vec2::new(0.0, -50.0),
        Vec2::new(-46.0, 0.0),
        Vec2::new(-26.0, 40.0),
        Vec2::new(0.0, 22.0),
        Vec2::new(26.0, 40.0),
        Vec2::new(46.0, 0.0),
    ];
    let curves = (0..points.len())
        .map(|i| PointCurve { mode: if i == 0 || i == 3 { PointMode::Sharp } else { PointMode::Auto }, ..default() })
        .collect();
    Shape2d { curves, ..Shape2d::polygon(points) }
}

pub(crate) fn register(app: &mut App) {
    let entries = vec![
        Shape2dEntry { id: "square", name: "Square", icon: "square", spawn: |w| spawn(w, "Square", Shape2d::default()) },
        Shape2dEntry {
            id: "rectangle",
            name: "Rectangle",
            icon: "rectangle",
            spawn: |w| spawn(w, "Rectangle", sized(Shape2dKind::Rectangle, 160.0, 100.0)),
        },
        Shape2dEntry {
            id: "rounded_square",
            name: "Rounded Square",
            icon: "square",
            spawn: |w| spawn(w, "Rounded Square", Shape2d { corner_radius: 20.0, ..default() }),
        },
        Shape2dEntry {
            id: "pill",
            name: "Pill",
            icon: "pill",
            spawn: |w| spawn(w, "Pill", Shape2d { corner_radius: 30.0, ..sized(Shape2dKind::Rectangle, 160.0, 60.0) }),
        },
        Shape2dEntry {
            id: "circle",
            name: "Circle",
            icon: "circle",
            spawn: |w| spawn(w, "Circle", sized(Shape2dKind::Ellipse, 100.0, 100.0)),
        },
        Shape2dEntry {
            id: "ellipse",
            name: "Ellipse",
            icon: "circle",
            spawn: |w| spawn(w, "Ellipse", sized(Shape2dKind::Ellipse, 160.0, 100.0)),
        },
        Shape2dEntry { id: "triangle", name: "Triangle", icon: "triangle", spawn: |w| spawn(w, "Triangle", regular(3)) },
        Shape2dEntry {
            id: "right_triangle",
            name: "Right Triangle",
            icon: "triangle",
            spawn: |w| {
                let pts = vec![Vec2::new(-50.0, -50.0), Vec2::new(50.0, -50.0), Vec2::new(-50.0, 50.0)];
                spawn(w, "Right Triangle", Shape2d::polygon(pts))
            },
        },
        Shape2dEntry { id: "diamond", name: "Diamond", icon: "diamond", spawn: |w| spawn(w, "Diamond", regular(4)) },
        Shape2dEntry { id: "pentagon", name: "Pentagon", icon: "pentagon", spawn: |w| spawn(w, "Pentagon", regular(5)) },
        Shape2dEntry { id: "hexagon", name: "Hexagon", icon: "hexagon", spawn: |w| spawn(w, "Hexagon", regular(6)) },
        Shape2dEntry { id: "octagon", name: "Octagon", icon: "octagon", spawn: |w| spawn(w, "Octagon", regular(8)) },
        // Stars are their own kind, so the point count and notch depth stay
        // settings in the Inspector rather than points to drag one by one.
        Shape2dEntry {
            id: "star",
            name: "Star",
            icon: "star",
            spawn: |w| spawn(w, "Star", Shape2d { kind: Shape2dKind::Star, sides: 5, star_depth: 0.45, ..default() }),
        },
        Shape2dEntry {
            id: "burst",
            name: "Burst",
            icon: "sun",
            spawn: |w| spawn(w, "Burst", Shape2d { kind: Shape2dKind::Star, sides: 12, star_depth: 0.72, ..default() }),
        },
        Shape2dEntry {
            id: "pie",
            name: "Pie Slice",
            icon: "chart-pie",
            spawn: |w| spawn(w, "Pie Slice", Shape2d { kind: Shape2dKind::Arc, arc_sweep: 270.0, ..default() }),
        },
        Shape2dEntry {
            id: "arc",
            name: "Arc",
            icon: "circle-notch",
            spawn: |w| {
                spawn(w, "Arc", Shape2d { kind: Shape2dKind::Arc, arc_start: -120.0, arc_sweep: 240.0, arc_inner: 0.75, ..default() })
            },
        },
        Shape2dEntry {
            id: "banner",
            name: "Slanted Banner",
            icon: "parallelogram",
            spawn: |w| spawn(w, "Slanted Banner", Shape2d { skew: 14.0, ..sized(Shape2dKind::Skew, 220.0, 64.0) }),
        },
        Shape2dEntry {
            id: "cut_corners",
            name: "Cut Corners",
            icon: "octagon",
            spawn: |w| {
                let shape = Shape2d { chamfer: Vec4::new(18.0, 0.0, 18.0, 0.0), ..sized(Shape2dKind::Chamfer, 200.0, 120.0) };
                spawn(w, "Cut Corners", shape)
            },
        },
        Shape2dEntry {
            id: "cross",
            name: "Cross",
            icon: "plus",
            spawn: |w| {
                let (a, b) = (16.0, 50.0);
                let pts = vec![
                    Vec2::new(-a, b),
                    Vec2::new(a, b),
                    Vec2::new(a, a),
                    Vec2::new(b, a),
                    Vec2::new(b, -a),
                    Vec2::new(a, -a),
                    Vec2::new(a, -b),
                    Vec2::new(-a, -b),
                    Vec2::new(-a, -a),
                    Vec2::new(-b, -a),
                    Vec2::new(-b, a),
                    Vec2::new(-a, a),
                ];
                spawn(w, "Cross", Shape2d::polygon(pts))
            },
        },
        Shape2dEntry {
            id: "arrow",
            name: "Arrow",
            icon: "arrow-right",
            spawn: |w| {
                let pts = vec![
                    Vec2::new(-60.0, 16.0),
                    Vec2::new(10.0, 16.0),
                    Vec2::new(10.0, 40.0),
                    Vec2::new(60.0, 0.0),
                    Vec2::new(10.0, -40.0),
                    Vec2::new(10.0, -16.0),
                    Vec2::new(-60.0, -16.0),
                ];
                spawn(w, "Arrow", Shape2d::polygon(pts))
            },
        },
        Shape2dEntry {
            id: "chevron",
            name: "Chevron",
            icon: "caret-right",
            spawn: |w| {
                let pts = vec![
                    Vec2::new(-40.0, 50.0),
                    Vec2::new(0.0, 50.0),
                    Vec2::new(50.0, 0.0),
                    Vec2::new(0.0, -50.0),
                    Vec2::new(-40.0, -50.0),
                    Vec2::new(10.0, 0.0),
                ];
                spawn(w, "Chevron", Shape2d::polygon(pts))
            },
        },
        Shape2dEntry { id: "heart", name: "Heart", icon: "heart", spawn: |w| spawn(w, "Heart", heart()) },
        Shape2dEntry {
            id: "blob",
            name: "Blob",
            icon: "drop",
            spawn: |w| {
                // Six points at uneven radii, so it reads as organic and is
                // an obvious invitation to pull its points around.
                let radii = [50.0, 38.0, 46.0, 34.0, 48.0, 40.0];
                let pts = radii
                    .iter()
                    .enumerate()
                    .map(|(i, r)| {
                        let a = PI / 2.0 + i as f32 * TAU / radii.len() as f32;
                        Vec2::new(a.cos(), a.sin()) * *r
                    })
                    .collect();
                spawn(w, "Blob", smooth(pts))
            },
        },
        Shape2dEntry {
            id: "hill",
            name: "Hill",
            icon: "mountains",
            spawn: |w| {
                let pts = vec![
                    Vec2::new(-80.0, -40.0),
                    Vec2::new(80.0, -40.0),
                    Vec2::new(80.0, 0.0),
                    Vec2::new(30.0, 40.0),
                    Vec2::new(-20.0, 20.0),
                    Vec2::new(-80.0, 30.0),
                ];
                spawn(w, "Hill", Shape2d::polygon(pts))
            },
        },
    ];
    app.world_mut().get_resource_or_insert_with(Shape2dCatalogue::default).entries.extend(entries);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shape_spawns_a_drawable_outline() {
        let mut app = App::new();
        register(&mut app);
        let entries = app.world().resource::<Shape2dCatalogue>().entries.clone();
        assert!(entries.len() >= 15);
        let mut ids = std::collections::HashSet::new();
        for entry in entries {
            assert!(ids.insert(entry.id), "duplicate id {}", entry.id);
            let e = (entry.spawn)(app.world_mut());
            let shape = app.world().get::<Shape2d>(e).unwrap();
            assert!(shape.outline().len() >= 3, "{} has no outline", entry.id);
            assert_eq!(app.world().get::<Name>(e).unwrap().as_str(), entry.name);
        }
    }
}
