//! The geometry of a shape: its outline, and that outline cut into triangles.
//!
//! Plain math on `Vec2`s with no ECS in it, so the editor's point handles, the
//! picker's outline and the mesh are all the same points, and the tests can
//! check the triangulation without a renderer.

use bevy::prelude::*;

use crate::{Shape2d, Shape2dKind};

/// How many points an ellipse gets, from how big it is. Small circles stay
/// cheap; big ones get enough points that the edge never shows as facets at a
/// normal zoom (about one point per 8 world units of edge, a 16-unit tile
/// being a typical small thing).
fn ellipse_segments(size: Vec2) -> u32 {
    let a = size.x.abs() * 0.5;
    let b = size.y.abs() * 0.5;
    // Ramanujan's approximation of the perimeter; exactness does not matter.
    let perimeter = std::f32::consts::PI * (3.0 * (a + b) - ((3.0 * a + b) * (a + 3.0 * b)).max(0.0).sqrt());
    ((perimeter / 8.0) as u32).clamp(24, 128)
}

/// `count` points round the ellipse of `size`, counter-clockwise, the first
/// one at the top so a triangle points up and a square sits on its corner as a
/// diamond, which is what "a regular polygon" usually means in a 2D tool.
fn ring(size: Vec2, count: u32) -> Vec<Vec2> {
    let half = size * 0.5;
    (0..count)
        .map(|i| {
            let angle = std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * i as f32 / count as f32;
            Vec2::new(angle.cos() * half.x, angle.sin() * half.y)
        })
        .collect()
}

impl Shape2d {
    /// The outline in the entity's local frame, counter-clockwise.
    ///
    /// A free polygon is returned as authored apart from its winding (and its
    /// curved edges, traced as short straight pieces, see [`crate::curve`]):
    /// points added in either
    /// direction draw the same shape, and the triangulation below expects one
    /// winding.
    pub fn outline(&self) -> Vec<Vec2> {
        let mut points = match self.kind {
            Shape2dKind::Rectangle => {
                let h = self.size * 0.5;
                round_corners(
                    vec![Vec2::new(-h.x, -h.y), Vec2::new(h.x, -h.y), Vec2::new(h.x, h.y), Vec2::new(-h.x, h.y)],
                    self.corner_radius,
                )
            }
            Shape2dKind::Ellipse => ring(self.size, ellipse_segments(self.size)),
            Shape2dKind::RegularPolygon => round_corners(ring(self.size, self.sides.clamp(3, 64)), self.corner_radius),
            Shape2dKind::Polygon => self.traced_points(),
        };
        if signed_area(&points) < 0.0 {
            points.reverse();
        }
        points
    }

    /// The outline's bounding box, `(min, max)`, in the local frame.
    pub fn bounds(&self) -> Option<(Vec2, Vec2)> {
        let outline = self.outline();
        let first = *outline.first()?;
        Some(outline.iter().fold((first, first), |(lo, hi), p| (lo.min(*p), hi.max(*p))))
    }
}

/// Replace each corner of a closed outline with a circular arc of `radius`.
///
/// The arc meets both edges at a tangent, so the edge runs straight into it.
/// A corner whose edges are too short for the whole radius rounds as far as
/// half of the shorter edge allows, so turning the radius up past the shape's
/// size gives a capsule or a circle rather than loops.
pub fn round_corners(points: Vec<Vec2>, radius: f32) -> Vec<Vec2> {
    let n = points.len();
    if radius <= 0.0 || n < 3 {
        return points;
    }
    let mut out = Vec::with_capacity(n * 8);
    for i in 0..n {
        let (prev, cur, next) = (points[(i + n - 1) % n], points[i], points[(i + 1) % n]);
        let (to_prev, to_next) = (prev - cur, next - cur);
        let (a, c) = (to_prev.normalize_or_zero(), to_next.normalize_or_zero());
        // Half the angle between the two edges at the corner.
        let half = a.dot(c).clamp(-1.0, 1.0).acos() * 0.5;
        if a == Vec2::ZERO || c == Vec2::ZERO || half < 1e-3 || half > std::f32::consts::FRAC_PI_2 - 1e-3 {
            // A point with no corner to round (straight on, or doubled back).
            out.push(cur);
            continue;
        }
        let along = (radius / half.tan()).min(to_prev.length().min(to_next.length()) * 0.5);
        let r = along * half.tan();
        let (start, end) = (cur + a * along, cur + c * along);
        let center = cur + (a + c).normalize() * (r / half.sin());
        let (from, to) = (start - center, end - center);
        let sweep = from.perp_dot(to).atan2(from.dot(to));
        // About one point per 10 degrees of arc, so a large radius stays round.
        let steps = ((sweep.abs() / 10f32.to_radians()).ceil() as usize).max(2);
        out.extend((0..=steps).map(|k| center + Vec2::from_angle(sweep * k as f32 / steps as f32).rotate(from)));
    }
    out
}

/// Twice the area enclosed by `points`, positive when they run
/// counter-clockwise.
pub fn signed_area(points: &[Vec2]) -> f32 {
    let n = points.len();
    (0..n).map(|i| points[i].perp_dot(points[(i + 1) % n])).sum::<f32>() * 0.5
}

/// Whether `p` is inside the closed outline (even-odd, so either winding).
pub fn contains(outline: &[Vec2], p: Vec2) -> bool {
    let mut inside = false;
    let mut j = outline.len().wrapping_sub(1);
    for i in 0..outline.len() {
        let (a, b) = (outline[i], outline[j]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Cut a counter-clockwise simple polygon into triangles, as indices into it.
///
/// Ear clipping: repeatedly cut off a corner that bends inward-free (convex,
/// with no other point inside it). It handles any simple polygon, concave ones
/// included, which is the point of a free polygon: a hillside, a cave mouth, an
/// L-shaped ledge. Quadratic, which is nothing at the few hundred points a hand
/// drawn shape has.
///
/// An outline that crosses itself has no right answer. Rather than draw
/// nothing (the shape would vanish mid-edit, as a point is dragged across an
/// edge, and could not be clicked to fix it), whatever is left when no ear can
/// be found is fanned from its first point, so a tangled shape still draws
/// something that can be grabbed and untangled.
pub fn triangulate(points: &[Vec2]) -> Vec<u32> {
    let mut indices = Vec::new();
    if points.len() < 3 {
        return indices;
    }
    let mut remaining: Vec<usize> = (0..points.len()).collect();
    // Repeated points and points on a straight line make zero-area ears that
    // would otherwise stop the search; they are cut off like any other.
    let mut guard = remaining.len() * remaining.len();
    while remaining.len() > 3 && guard > 0 {
        guard -= 1;
        let n = remaining.len();
        let ear = (0..n).find(|&i| {
            let (a, b, c) = (points[remaining[(i + n - 1) % n]], points[remaining[i]], points[remaining[(i + 1) % n]]);
            if (b - a).perp_dot(c - b) < 0.0 {
                return false;
            }
            remaining.iter().all(|&k| {
                let p = points[k];
                p == a || p == b || p == c || !in_triangle(p, a, b, c)
            })
        });
        let Some(i) = ear else { break };
        indices.extend([remaining[(i + n - 1) % n], remaining[i], remaining[(i + 1) % n]].map(|k| k as u32));
        remaining.remove(i);
    }
    for i in 1..remaining.len().saturating_sub(1) {
        indices.extend([remaining[0], remaining[i], remaining[i + 1]].map(|k| k as u32));
    }
    indices
}

/// Whether `p` is inside the counter-clockwise triangle `a b c` or on its
/// edges. The edges count: a corner lying exactly on the cut `a`-`c` (the L
/// shape's inner corner, on the diagonal across it) would otherwise let the cut
/// through, and what is left is no longer a simple polygon. Points at the
/// ear's own corners, repeated points included, are skipped by the caller.
fn in_triangle(p: Vec2, a: Vec2, b: Vec2, c: Vec2) -> bool {
    (b - a).perp_dot(p - a) >= 0.0 && (c - b).perp_dot(p - b) >= 0.0 && (a - c).perp_dot(p - c) >= 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area_of(points: &[Vec2], indices: &[u32]) -> f32 {
        indices
            .chunks(3)
            .map(|t| signed_area(&[points[t[0] as usize], points[t[1] as usize], points[t[2] as usize]]))
            .sum()
    }

    #[test]
    fn a_concave_polygon_is_covered_exactly() {
        // An L: a 2x2 square with its top-right quarter missing.
        let l = [
            Vec2::new(0.0, 0.0),
            Vec2::new(2.0, 0.0),
            Vec2::new(2.0, 1.0),
            Vec2::new(1.0, 1.0),
            Vec2::new(1.0, 2.0),
            Vec2::new(0.0, 2.0),
        ];
        let tris = triangulate(&l);
        assert_eq!(tris.len(), 3 * 4);
        assert!((area_of(&l, &tris) - 3.0).abs() < 1e-5);
        // Every triangle keeps the outline's winding, so none is drawn inside out.
        assert!(tris.chunks(3).all(|t| signed_area(&[l[t[0] as usize], l[t[1] as usize], l[t[2] as usize]]) >= 0.0));
    }

    #[test]
    fn points_added_clockwise_draw_the_same_shape() {
        let shape = Shape2d {
            kind: Shape2dKind::Polygon,
            points: vec![Vec2::new(0.0, 0.0), Vec2::new(0.0, 4.0), Vec2::new(4.0, 4.0), Vec2::new(4.0, 0.0)],
            ..default()
        };
        let outline = shape.outline();
        assert!(signed_area(&outline) > 0.0);
        assert!((area_of(&outline, &triangulate(&outline)) - 16.0).abs() < 1e-4);
    }

    #[test]
    fn repeated_and_collinear_points_still_fill() {
        let p = [
            Vec2::new(0.0, 0.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(2.0, 0.0),
            Vec2::new(2.0, 2.0),
            Vec2::new(0.0, 2.0),
        ];
        assert!((area_of(&p, &triangulate(&p)) - 4.0).abs() < 1e-5);
    }

    #[test]
    fn a_tangled_outline_still_draws_something() {
        // A bow tie: its edges cross.
        let p = [Vec2::new(0.0, 0.0), Vec2::new(2.0, 2.0), Vec2::new(2.0, 0.0), Vec2::new(0.0, 2.0)];
        assert!(!triangulate(&p).is_empty());
    }

    #[test]
    fn regular_polygons_point_up_and_ellipses_scale_their_points() {
        let tri = Shape2d { kind: Shape2dKind::RegularPolygon, sides: 3, size: Vec2::splat(2.0), ..default() };
        let top = tri.outline().into_iter().fold(f32::MIN, |m, p| m.max(p.y));
        assert!((top - 1.0).abs() < 1e-5);
        let small = Shape2d { kind: Shape2dKind::Ellipse, size: Vec2::splat(16.0), ..default() }.outline().len();
        let big = Shape2d { kind: Shape2dKind::Ellipse, size: Vec2::splat(400.0), ..default() }.outline().len();
        assert!(small >= 24 && big > small && big <= 128);
    }

    #[test]
    fn rounded_corners_stay_inside_and_meet_the_edges() {
        let square = Shape2d { size: Vec2::splat(10.0), corner_radius: 2.0, ..default() };
        let outline = square.outline();
        assert!(outline.len() > 4 * 3);
        // Within the square, touching its sides, and never reaching a corner.
        assert!(outline.iter().all(|p| p.x.abs() <= 5.0 + 1e-4 && p.y.abs() <= 5.0 + 1e-4));
        assert!(outline.iter().any(|p| (p.x - 5.0).abs() < 1e-4 && p.y.abs() < 3.0 + 1e-4));
        assert!(!outline.iter().any(|p| p.x > 4.0 && p.y > 4.0 && (p.x - 5.0).abs() < 0.1 && (p.y - 5.0).abs() < 0.1));
        // A corner of radius 2 cuts the corner away: (5, 5) is outside now.
        assert!(!contains(&outline, Vec2::new(4.9, 4.9)));
        // Past the shape's size it becomes a circle, not a tangle.
        let circle = Shape2d { size: Vec2::splat(10.0), corner_radius: 100.0, ..default() }.outline();
        assert!(circle.iter().all(|p| (p.length() - 5.0).abs() < 0.05), "{:?}", circle.iter().map(|p| p.length()).collect::<Vec<_>>());
    }

    #[test]
    fn contains_matches_the_fill() {
        let shape = Shape2d { kind: Shape2dKind::Rectangle, size: Vec2::new(4.0, 2.0), ..default() };
        let outline = shape.outline();
        assert!(contains(&outline, Vec2::new(1.9, 0.9)));
        assert!(!contains(&outline, Vec2::new(2.1, 0.0)));
        assert_eq!(shape.bounds(), Some((Vec2::new(-2.0, -1.0), Vec2::new(2.0, 1.0))));
    }
}
