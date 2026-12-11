//! The geometry of a shape: its outline, and that outline cut into triangles.
//!
//! Plain math on `Vec2`s with no ECS in it, so the editor's point handles, the
//! picker's outline and the mesh are all the same points, and the tests can
//! check the triangulation without a renderer.

use bevy::prelude::*;

use super::{Shape2d, Shape2dKind};

/// How many points an ellipse gets, from how big it is: about one per 4 world
/// units of edge. The renderer smooths the edge to a pixel at any zoom, which
/// makes a flat facet show more than the old hard-edged mesh did; at one point
/// per 8 units a 100-unit circle showed facets at 5x zoom. The cap keeps an
/// ellipse well under the renderer's 256-point limit for its one-quad draw.
fn ellipse_segments(size: Vec2) -> u32 {
    let a = size.x.abs() * 0.5;
    let b = size.y.abs() * 0.5;
    // Ramanujan's approximation of the perimeter; exactness does not matter.
    let perimeter = std::f32::consts::PI * (3.0 * (a + b) - ((3.0 * a + b) * (a + 3.0 * b)).max(0.0).sqrt());
    ((perimeter / 4.0) as u32).clamp(32, 192)
}

/// `count` points round the ellipse of `size`, counter-clockwise, the first
/// one at the top (turned by `turn` degrees) so a triangle points up and a
/// square sits on its corner as a diamond, which is what "a regular polygon"
/// usually means in a 2D tool.
fn ring(size: Vec2, count: u32, turn: f32) -> Vec<Vec2> {
    let half = size * 0.5;
    (0..count)
        .map(|i| {
            let angle =
                std::f32::consts::FRAC_PI_2 + turn.to_radians() + std::f32::consts::TAU * i as f32 / count as f32;
            Vec2::new(angle.cos() * half.x, angle.sin() * half.y)
        })
        .collect()
}

/// A star's `count` points round the ellipse of `size`, with a notch between
/// each pair `depth` of the way in from the edge to the middle.
fn star(size: Vec2, count: u32, depth: f32, turn: f32) -> Vec<Vec2> {
    let outer = ring(size, count * 2, turn);
    let depth = depth.clamp(0.0, 1.0);
    outer.into_iter().enumerate().map(|(i, p)| if i % 2 == 1 { p * depth } else { p }).collect()
}

/// A parallelogram filling `size`, its sides leaning `degrees`.
///
/// The lean is taken out of the width rather than added to it, so the shape
/// stays inside its box: a skewed button is exactly as wide as its layout
/// says, and its text, centred in that box, stays centred in the shape.
fn skewed(size: Vec2, degrees: f32) -> Vec<Vec2> {
    let h = size * 0.5;
    let lean = (size.y * degrees.to_radians().tan()).clamp(-size.x * 0.9, size.x * 0.9);
    // How far the top edge's ends sit from the box's, and the bottom's.
    let (top, bottom) = if lean >= 0.0 { (lean, 0.0) } else { (0.0, -lean) };
    vec![
        Vec2::new(-h.x + bottom, -h.y),
        Vec2::new(h.x - lean.max(0.0), -h.y),
        Vec2::new(h.x - bottom, h.y),
        Vec2::new(-h.x + top, h.y),
    ]
}

/// A rectangle with each corner cut off: `cuts` is top-left, top-right,
/// bottom-right, bottom-left, as CSS lists corners.
fn chamfered(size: Vec2, cuts: Vec4) -> Vec<Vec2> {
    let h = size * 0.5;
    let most = h.x.min(h.y).max(0.0);
    let [tl, tr, br, bl] = cuts.to_array().map(|c| c.clamp(0.0, most));
    let mut out = Vec::with_capacity(8);
    // Each corner is one point when it is not cut, two when it is, so a cut
    // of zero does not leave a doubled point for the stroke to choke on.
    let mut corner = |at: Vec2, cut: f32, along_in: Vec2, along_out: Vec2| {
        if cut <= 0.0 {
            out.push(at);
        } else {
            out.push(at + along_in * cut);
            out.push(at + along_out * cut);
        }
    };
    corner(Vec2::new(-h.x, -h.y), bl, Vec2::Y, Vec2::X);
    corner(Vec2::new(h.x, -h.y), br, -Vec2::X, Vec2::Y);
    corner(Vec2::new(h.x, h.y), tr, -Vec2::Y, -Vec2::X);
    corner(Vec2::new(-h.x, h.y), tl, Vec2::X, -Vec2::Y);
    out
}

/// The slice of the ellipse of `size` from `start` degrees (0 at the top,
/// clockwise) through `sweep`, hollowed to `inner` of the radius.
///
/// A slice with a hole is its rim one way and its inner edge back the other,
/// which is one outline only while the two do not meet, so its sweep stops
/// just short of a whole turn. A whole turn with no hole is the ellipse.
fn arc(size: Vec2, start: f32, sweep: f32, inner: f32) -> Vec<Vec2> {
    let half = size * 0.5;
    let inner = inner.clamp(0.0, 0.99);
    let most = if inner > 0.0 { 359.5 } else { 360.0 };
    let sweep = sweep.clamp(0.0, most);
    if sweep >= 360.0 {
        return ring(size, ellipse_segments(size), 0.0);
    }
    let at = |degrees: f32| {
        let a = degrees.to_radians();
        Vec2::new(a.sin() * half.x, a.cos() * half.y)
    };
    let steps = ((ellipse_segments(size) as f32 * sweep / 360.0).ceil() as usize).max(2);
    let rim: Vec<Vec2> = (0..=steps).map(|i| at(start + sweep * i as f32 / steps as f32)).collect();
    let mut out = rim.clone();
    if inner > 0.0 {
        out.extend(rim.iter().rev().map(|p| *p * inner));
    } else {
        out.push(Vec2::ZERO);
    }
    out
}

impl Shape2d {
    /// The outline in the entity's local frame, counter-clockwise.
    ///
    /// A free polygon is returned as authored apart from its winding (and its
    /// curved edges, traced as short straight pieces, see [`crate::shape::curve`]):
    /// points added in either
    /// direction draw the same shape, and the triangulation below expects one
    /// winding.
    pub fn outline(&self) -> Vec<Vec2> {
        let mut points = match self.kind {
            Shape2dKind::Rectangle => {
                let h = self.size * 0.5;
                // Bottom left, bottom right, top right, top left: y is up.
                let points =
                    vec![Vec2::new(-h.x, -h.y), Vec2::new(h.x, -h.y), Vec2::new(h.x, h.y), Vec2::new(-h.x, h.y)];
                match self.corners {
                    // `corners` is top left, top right, bottom right, bottom left.
                    Some(c) => round_each_corner(points, &[c.w, c.z, c.y, c.x]),
                    None => round_corners(points, self.corner_radius),
                }
            }
            Shape2dKind::Ellipse => ring(self.size, ellipse_segments(self.size), 0.0),
            Shape2dKind::RegularPolygon => {
                round_corners(ring(self.size, self.sides.clamp(3, 64), self.angle), self.corner_radius)
            }
            Shape2dKind::Star => round_corners(
                star(self.size, self.sides.clamp(3, 32), self.star_depth, self.angle),
                self.corner_radius,
            ),
            Shape2dKind::Skew => round_corners(skewed(self.size, self.skew), self.corner_radius),
            Shape2dKind::Chamfer => round_corners(chamfered(self.size, self.chamfer), self.corner_radius),
            Shape2dKind::Arc => arc(self.size, self.arc_start, self.arc_sweep, self.arc_inner),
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
    let radii = vec![radius; points.len()];
    round_each_corner(points, &radii)
}

/// [`round_corners`] with a radius of its own at each point, `radii[i]` at
/// `points[i]`: a card rounded only along its top, a tab, a speech bubble's
/// square corner. A point with no radius stays sharp.
pub fn round_each_corner(points: Vec<Vec2>, radii: &[f32]) -> Vec<Vec2> {
    let n = points.len();
    if n < 3 || radii.iter().all(|r| *r <= 0.0) {
        return points;
    }
    let mut out = Vec::with_capacity(n * 8);
    for i in 0..n {
        let (prev, cur, next) = (points[(i + n - 1) % n], points[i], points[(i + 1) % n]);
        let radius = radii.get(i).copied().unwrap_or(0.0);
        let (to_prev, to_next) = (prev - cur, next - cur);
        let (a, c) = (to_prev.normalize_or_zero(), to_next.normalize_or_zero());
        // Half the angle between the two edges at the corner.
        let half = a.dot(c).clamp(-1.0, 1.0).acos() * 0.5;
        if radius <= 0.0
            || a == Vec2::ZERO || c == Vec2::ZERO || half < 1e-3 || half > std::f32::consts::FRAC_PI_2 - 1e-3 {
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
        assert!(small >= 32 && big > small && big <= 192);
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
    fn each_corner_rounds_on_its_own_in_css_order() {
        // Rounded along the top only (top left, top right), y up.
        let tab = Shape2d { size: Vec2::splat(10.0), corners: Some(Vec4::new(3.0, 3.0, 0.0, 0.0)), ..default() };
        let outline = tab.outline();
        assert!(!contains(&outline, Vec2::new(-4.9, 4.9)) && !contains(&outline, Vec2::new(4.9, 4.9)));
        // The bottom corners are still there, exactly.
        assert!(outline.contains(&Vec2::new(-5.0, -5.0)) && outline.contains(&Vec2::new(5.0, -5.0)));
        // Only the top right.
        let one = Shape2d { size: Vec2::splat(10.0), corners: Some(Vec4::new(0.0, 3.0, 0.0, 0.0)), ..default() };
        let outline = one.outline();
        assert!(outline.contains(&Vec2::new(-5.0, 5.0)) && !contains(&outline, Vec2::new(4.9, 4.9)));
        // `corners` wins over `corner_radius`.
        let both = Shape2d { corner_radius: 3.0, ..one };
        assert!(both.outline().contains(&Vec2::new(-5.0, 5.0)));
    }

    #[test]
    fn a_skewed_box_stays_inside_its_size_and_leans_the_right_way() {
        let s = Shape2d { kind: Shape2dKind::Skew, size: Vec2::new(200.0, 60.0), skew: 14.0, ..default() };
        let o = s.outline();
        assert_eq!(o.len(), 4);
        assert!(o.iter().all(|p| p.x.abs() <= 100.0 + 1e-3 && p.y.abs() <= 30.0 + 1e-3));
        // Leaning right: the top-right corner is the box's, the bottom-left too.
        assert!(o.contains(&Vec2::new(100.0, 30.0)) && o.contains(&Vec2::new(-100.0, -30.0)));
        assert!(!contains(&o, Vec2::new(-98.0, 28.0)), "the top-left is cut away");
        let left = Shape2d { skew: -14.0, ..s.clone() }.outline();
        assert!(left.contains(&Vec2::new(-100.0, 30.0)));
        assert!(signed_area(&left) > 0.0 && signed_area(&o) > 0.0);
    }

    #[test]
    fn chamfer_cuts_only_the_corners_it_is_given() {
        let s = Shape2d {
            kind: Shape2dKind::Chamfer,
            size: Vec2::splat(100.0),
            chamfer: Vec4::new(18.0, 0.0, 18.0, 0.0),
            ..default()
        };
        let o = s.outline();
        // Two cut corners of two points, two whole ones of one.
        assert_eq!(o.len(), 6);
        assert!(!contains(&o, Vec2::new(-49.0, 49.0)), "top-left is cut");
        assert!(contains(&o, Vec2::new(49.0, 49.0)), "top-right is whole");
        assert!(!contains(&o, Vec2::new(49.0, -49.0)), "bottom-right is cut");
        assert!(signed_area(&o) > 0.0);
    }

    #[test]
    fn a_star_has_its_points_on_the_edge_and_its_notches_inside() {
        let s = Shape2d { kind: Shape2dKind::Star, sides: 5, size: Vec2::splat(100.0), star_depth: 0.4, ..default() };
        let o = s.outline();
        assert_eq!(o.len(), 10);
        let lengths: Vec<f32> = o.iter().map(|p| p.length()).collect();
        assert!(lengths.iter().step_by(2).all(|l| (l - 50.0).abs() < 1e-3));
        assert!(lengths.iter().skip(1).step_by(2).all(|l| (l - 20.0).abs() < 1e-3));
        assert!((o[0] - Vec2::new(0.0, 50.0)).length() < 1e-3, "the first point is at the top");
    }

    #[test]
    fn a_turned_hexagon_lies_flat() {
        let s = Shape2d { kind: Shape2dKind::RegularPolygon, sides: 6, size: Vec2::splat(2.0), angle: 30.0, ..default() };
        let top = s.outline().into_iter().fold(f32::MIN, |m, p| m.max(p.y));
        // A flat top sits lower than a point would.
        assert!((top - 3f32.sqrt() * 0.5).abs() < 1e-4);
    }

    #[test]
    fn contains_matches_the_fill() {
        let shape = Shape2d { kind: Shape2dKind::Rectangle, size: Vec2::new(4.0, 2.0), ..default() };
        let outline = shape.outline();
        assert!(contains(&outline, Vec2::new(1.9, 0.9)));
        assert!(!contains(&outline, Vec2::new(2.1, 0.0)));
        assert_eq!(shape.bounds(), Some((Vec2::new(-2.0, -1.0), Vec2::new(2.0, 1.0))));
    }

    #[test]
    fn a_quarter_pie_runs_clockwise_from_the_top() {
        let s = Shape2d { kind: Shape2dKind::Arc, size: Vec2::splat(100.0), arc_sweep: 90.0, ..default() };
        let outline = s.outline();
        // The top, the right, and the middle that closes it; nothing on the left.
        assert!(outline.iter().any(|p| (*p - Vec2::new(0.0, 50.0)).length() < 1e-3));
        assert!(outline.iter().any(|p| (*p - Vec2::new(50.0, 0.0)).length() < 1e-3));
        assert!(outline.contains(&Vec2::ZERO));
        assert!(outline.iter().all(|p| p.x >= -1e-3 && p.y >= -1e-3));
        assert!(contains(&outline, Vec2::new(20.0, 20.0)));
        assert!(!contains(&outline, Vec2::new(-20.0, 20.0)));
    }

    #[test]
    fn a_band_has_its_hole_and_stops_short_of_a_whole_turn() {
        let s = Shape2d {
            kind: Shape2dKind::Arc,
            size: Vec2::splat(100.0),
            arc_sweep: 360.0,
            arc_inner: 0.5,
            ..default()
        };
        let outline = s.outline();
        assert!(!contains(&outline, Vec2::ZERO), "the middle is the hole");
        assert!(contains(&outline, Vec2::new(0.0, -37.0)), "the band goes all the way round");
        // A whole turn with no hole is the whole ellipse.
        let disc = Shape2d { arc_inner: 0.0, ..s };
        assert!(contains(&disc.outline(), Vec2::ZERO));
    }
}
