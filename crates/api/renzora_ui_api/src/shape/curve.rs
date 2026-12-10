//! Curved edges: how a free polygon bends at each of its points.
//!
//! Every edge is a cubic Bezier from one point to the next, with each end's
//! control point given by that end's handle. That is how a vector drawing
//! program's paths work, so the controls behave the way an artist already
//! expects:
//!
//! - **Sharp**: no handles, a corner. An edge between two sharp points is
//!   straight.
//! - **Auto**: handles worked out from the points either side (a Catmull-Rom
//!   tangent), so the curve runs smoothly through the point and follows it
//!   when its neighbours move. Nothing to drag, which makes it the quick way to
//!   round a hill.
//! - **Smooth**: two handles kept in one line, each its own length, so the
//!   curve passes through without a kink but can be tighter on one side.
//! - **Corner**: two handles that move on their own, a kink where the curve
//!   changes direction (a wave crest, a leaf tip).
//!
//! Handles are stored as offsets from their point, so moving a point carries
//! its handles with it.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use super::Shape2d;

/// How the outline bends at one point. See the module docs.
#[derive(Reflect, Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[reflect(Default, Serialize, Deserialize)]
#[type_path = "renzora_shape_2d::curve"]
pub enum PointMode {
    #[default]
    Sharp,
    Auto,
    Smooth,
    Corner,
}

impl PointMode {
    /// Whether the point has handles of its own to drag.
    pub fn has_own_handles(self) -> bool {
        matches!(self, PointMode::Smooth | PointMode::Corner)
    }
}

/// One point's curve: its [`PointMode`] and, for Smooth and Corner, its two
/// handles as offsets from the point. `handle_in` shapes the edge arriving
/// from the previous point, `handle_out` the edge leaving to the next.
#[derive(Reflect, Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[reflect(Default, Serialize, Deserialize)]
#[type_path = "renzora_shape_2d::curve"]
#[serde(default)]
pub struct PointCurve {
    pub mode: PointMode,
    pub handle_in: Vec2,
    pub handle_out: Vec2,
}

/// Point `t` (0 to 1) along the cubic Bezier `c`.
pub fn bezier(c: &[Vec2; 4], t: f32) -> Vec2 {
    let u = 1.0 - t;
    c[0] * (u * u * u) + c[1] * (3.0 * u * u * t) + c[2] * (3.0 * u * t * t) + c[3] * (t * t * t)
}

/// How many straight pieces a curved edge is drawn with: about one per 6 world
/// units of its control polygon, which bounds the curve's length, so a long
/// sweep stays round and a short bend stays cheap.
fn curve_steps(c: &[Vec2; 4]) -> u32 {
    let length = c[0].distance(c[1]) + c[1].distance(c[2]) + c[2].distance(c[3]);
    ((length / 6.0) as u32).clamp(4, 32)
}

impl Shape2d {
    /// Point `i`'s curve; sharp past the end of `curves`.
    pub fn curve(&self, i: usize) -> PointCurve {
        self.curves.get(i).copied().unwrap_or_default()
    }

    /// Point `i`'s curve to change, or `None` past the last point.
    pub fn curve_mut(&mut self, i: usize) -> Option<&mut PointCurve> {
        if i >= self.points.len() {
            return None;
        }
        self.pad_curves();
        self.curves.get_mut(i)
    }

    /// `curves` lined up with `points`, so inserting and removing by index
    /// moves the right curves.
    fn pad_curves(&mut self) {
        self.curves.resize(self.points.len(), PointCurve::default());
    }

    /// The Auto handle leaving point `i`: a third of the way along a sixth of
    /// the line from the point before to the point after, which makes the
    /// curve a Catmull-Rom spline through the points.
    fn auto_out(&self, i: usize) -> Vec2 {
        let p = &self.points;
        let n = p.len();
        (p[(i + 1) % n] - p[(i + n - 1) % n]) / 6.0
    }

    /// Point `i`'s handles as `(in, out)` offsets, worked out for an Auto
    /// point, or `None` for a sharp one.
    pub fn handles(&self, i: usize) -> Option<(Vec2, Vec2)> {
        if self.points.len() < 3 || i >= self.points.len() {
            return None;
        }
        let c = self.curve(i);
        match c.mode {
            PointMode::Sharp => None,
            PointMode::Auto => {
                let t = self.auto_out(i);
                Some((-t, t))
            }
            PointMode::Smooth | PointMode::Corner => Some((c.handle_in, c.handle_out)),
        }
    }

    /// Give point `i` another mode. A point gaining handles of its own starts
    /// from the ones it shows now (or the Auto ones, from a sharp point), so
    /// the shape does not jump when the mode changes.
    pub fn set_mode(&mut self, i: usize, mode: PointMode) {
        if i >= self.points.len() {
            return;
        }
        let (h_in, h_out) = self.handles(i).unwrap_or_else(|| {
            let t = if self.points.len() >= 3 { self.auto_out(i) } else { Vec2::ZERO };
            (-t, t)
        });
        if let Some(c) = self.curve_mut(i) {
            c.mode = mode;
            if mode.has_own_handles() {
                c.handle_in = h_in;
                c.handle_out = h_out;
            }
        }
    }

    /// Drag one of point `i`'s handles (`out` or in) to `offset` from the
    /// point.
    ///
    /// The other handle stays in line with it, keeping its own length, unless
    /// `break_pair` is set or the point is already a Corner, in which case only
    /// this one moves and the point becomes a Corner. An Auto point dragged by
    /// its handle becomes Smooth, holding the handles it had.
    pub fn set_handle(&mut self, i: usize, out: bool, offset: Vec2, break_pair: bool) {
        let Some((mut h_in, mut h_out)) = self.handles(i) else { return };
        let corner = break_pair || self.curve(i).mode == PointMode::Corner;
        if out {
            h_out = offset;
        } else {
            h_in = offset;
        }
        if !corner {
            let (moved, other) = if out { (h_out, &mut h_in) } else { (h_in, &mut h_out) };
            if moved.length_squared() > 1e-8 {
                *other = -moved.normalize() * other.length();
            }
        }
        if let Some(c) = self.curve_mut(i) {
            c.mode = if corner { PointMode::Corner } else { PointMode::Smooth };
            c.handle_in = h_in;
            c.handle_out = h_out;
        }
    }

    /// Pull a pair of mirrored handles out of point `i` along `drag`: what
    /// dragging a point with `Alt` does, the vector-art way of turning a corner
    /// into a curve in one stroke.
    ///
    /// The pair lies along the drag, with the out handle on whichever end
    /// faces the next point. A drawing program makes that the end dragged
    /// towards, because the path is drawn in the direction of the drag; here
    /// the points run whichever way they were made, which the person dragging
    /// cannot see, and a pair the wrong way round ties the curve in a loop.
    pub fn pull_handles(&mut self, i: usize, drag: Vec2) {
        let n = self.points.len();
        if i >= n {
            return;
        }
        let along = self.points[(i + 1) % n] - self.points[(i + n - 1) % n];
        let out = if drag.dot(along) < 0.0 { -drag } else { drag };
        if let Some(c) = self.curve_mut(i) {
            *c = PointCurve { mode: PointMode::Smooth, handle_in: -out, handle_out: out };
        }
    }

    /// Put a point in at `i` with the given curve, keeping every other point's
    /// curve on the point it belongs to.
    pub fn insert_point(&mut self, i: usize, at: Vec2, curve: PointCurve) {
        self.pad_curves();
        let i = i.min(self.points.len());
        self.points.insert(i, at);
        self.curves.insert(i, curve);
    }

    /// Take point `i` out, with its curve.
    pub fn remove_point(&mut self, i: usize) {
        if i >= self.points.len() {
            return;
        }
        self.pad_curves();
        self.points.remove(i);
        self.curves.remove(i);
    }

    /// The curve of a free polygon's edge from point `i` to the next, as a
    /// cubic Bezier, or `None` when both its ends are sharp and it is straight.
    /// A sharp end aims its control point a third of the way along the edge,
    /// so a curve meets a corner without bending back on itself.
    pub fn edge_curve(&self, i: usize) -> Option<[Vec2; 4]> {
        let p = &self.points;
        let n = p.len();
        if n < 3 || i >= n {
            return None;
        }
        let j = (i + 1) % n;
        let (ha, hb) = (self.handles(i), self.handles(j));
        if ha.is_none() && hb.is_none() {
            return None;
        }
        let (a, b) = (p[i], p[j]);
        let c1 = ha.map_or(a + (b - a) / 3.0, |h| a + h.1);
        let c2 = hb.map_or(b - (b - a) / 3.0, |h| b + h.0);
        Some([a, c1, c2, b])
    }

    /// The middle of a free polygon's edge from point `i` to the next, on the
    /// curve when the edge is curved: where its add-a-point dot sits, and
    /// where the point it adds goes.
    pub fn edge_midpoint(&self, i: usize) -> Vec2 {
        if let Some(c) = self.edge_curve(i) {
            return bezier(&c, 0.5);
        }
        let n = self.points.len();
        (self.points[i] + self.points[(i + 1) % n]) * 0.5
    }

    /// Add a point halfway along the edge from point `i`, leaving the outline
    /// as it was, and return the new point's index. See [`Self::split_edge_at`].
    pub fn split_edge(&mut self, i: usize) -> usize {
        self.split_edge_at(i, 0.5)
    }

    /// Add a point `t` of the way (0 to 1) along the edge from point `i`,
    /// leaving the outline as it was, and return the new point's index.
    ///
    /// A straight edge gains a sharp point. A curved one is cut in two exactly
    /// (de Casteljau at `t`): the new point is Smooth with the handles that cut
    /// gives, and the handles of the two ends on that edge shorten to match. An
    /// Auto end is first fixed as Smooth at the handles it has, and a sharp end
    /// as a Corner, since the handles each works out would otherwise change
    /// with its new neighbour and pull the curve. Between two Auto points the
    /// new point is Auto too, which keeps the whole run automatic.
    pub fn split_edge_at(&mut self, i: usize, t: f32) -> usize {
        let n = self.points.len();
        if i >= n {
            return n;
        }
        let t = t.clamp(0.0, 1.0);
        let j = (i + 1) % n;
        let Some(c) = self.edge_curve(i) else {
            let at = self.points[i].lerp(self.points[j], t);
            self.insert_point(i + 1, at, PointCurve::default());
            return i + 1;
        };
        let (mode_a, mode_b) = (self.curve(i).mode, self.curve(j).mode);
        let mid = bezier(&c, t);
        if mode_a == PointMode::Auto && mode_b == PointMode::Auto {
            self.insert_point(i + 1, mid, PointCurve { mode: PointMode::Auto, ..default() });
            return i + 1;
        }
        let p01 = c[0].lerp(c[1], t);
        let p12 = c[1].lerp(c[2], t);
        let p23 = c[2].lerp(c[3], t);
        let p012 = p01.lerp(p12, t);
        let p123 = p12.lerp(p23, t);
        for (end, mode) in [(i, mode_a), (j, mode_b)] {
            match mode {
                PointMode::Auto => self.set_mode(end, PointMode::Smooth),
                // A sharp end aims a third of the way along each of its
                // edges, and this edge is about to get shorter, which would
                // move that third and the curve with it. Fixed as a Corner
                // with the handles it had, nothing moves: its other edge
                // stays exactly as it was too, straight if it was straight.
                PointMode::Sharp => {
                    let at = self.points[end];
                    let before = self.points[(end + n - 1) % n];
                    let after = self.points[(end + 1) % n];
                    if let Some(c) = self.curve_mut(end) {
                        *c = PointCurve {
                            mode: PointMode::Corner,
                            handle_in: (before - at) / 3.0,
                            handle_out: (after - at) / 3.0,
                        };
                    }
                }
                _ => {}
            }
        }
        if self.curve(i).mode.has_own_handles() {
            if let Some(curve) = self.curve_mut(i) {
                curve.handle_out = p01 - c[0];
            }
        }
        if self.curve(j).mode.has_own_handles() {
            if let Some(curve) = self.curve_mut(j) {
                curve.handle_in = p23 - c[3];
            }
        }
        let curve = PointCurve { mode: PointMode::Smooth, handle_in: p012 - mid, handle_out: p123 - mid };
        self.insert_point(i + 1, mid, curve);
        i + 1
    }

    /// The place on a free polygon's outline nearest `at`, as
    /// `(edge, t, point)`: the edge from point `edge` to the next, how far
    /// along it, and where that is. `None` for fewer than three points.
    ///
    /// A curved edge is searched by sampling and then narrowed around the best
    /// sample, which is plenty for a click a few pixels from the line.
    pub fn nearest_on_outline(&self, at: Vec2) -> Option<(usize, f32, Vec2)> {
        let n = self.points.len();
        if n < 3 {
            return None;
        }
        let mut best: Option<(usize, f32, Vec2)> = None;
        let mut best_d = f32::INFINITY;
        for i in 0..n {
            let (t, p) = match self.edge_curve(i) {
                None => {
                    let (a, b) = (self.points[i], self.points[(i + 1) % n]);
                    let ab = b - a;
                    let t = if ab.length_squared() > 1e-12 { ((at - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
                    (t, a + ab * t)
                }
                Some(c) => {
                    const SAMPLES: u32 = 32;
                    let mut t = (0..=SAMPLES)
                        .map(|k| k as f32 / SAMPLES as f32)
                        .min_by(|x, y| bezier(&c, *x).distance_squared(at).total_cmp(&bezier(&c, *y).distance_squared(at)))
                        .unwrap_or(0.5);
                    // Halve the step round the best sample a few times.
                    let mut step = 0.5 / SAMPLES as f32;
                    for _ in 0..8 {
                        let lo = (t - step).max(0.0);
                        let hi = (t + step).min(1.0);
                        t = [lo, t, hi]
                            .into_iter()
                            .min_by(|x, y| bezier(&c, *x).distance_squared(at).total_cmp(&bezier(&c, *y).distance_squared(at)))
                            .unwrap_or(t);
                        step *= 0.5;
                    }
                    (t, bezier(&c, t))
                }
            };
            let d = p.distance_squared(at);
            if d < best_d {
                best_d = d;
                best = Some((i, t, p));
            }
        }
        best
    }

    /// A free polygon's points with its curved edges filled in.
    pub(crate) fn traced_points(&self) -> Vec<Vec2> {
        let mut out = Vec::with_capacity(self.points.len());
        for (i, p) in self.points.iter().enumerate() {
            out.push(*p);
            if let Some(c) = self.edge_curve(i) {
                let steps = curve_steps(&c);
                out.extend((1..steps).map(|k| bezier(&c, k as f32 / steps as f32)));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shape::outline::{signed_area, triangulate};

    fn square() -> Shape2d {
        Shape2d::polygon(vec![Vec2::new(-1.0, -1.0), Vec2::new(1.0, -1.0), Vec2::new(1.0, 1.0), Vec2::new(-1.0, 1.0)])
    }

    fn fill_area(points: &[Vec2]) -> f32 {
        triangulate(points)
            .chunks(3)
            .map(|t| signed_area(&[points[t[0] as usize], points[t[1] as usize], points[t[2] as usize]]))
            .sum()
    }

    #[test]
    fn auto_points_curve_through_every_point() {
        let mut shape = square();
        assert_eq!(shape.outline().len(), 4);
        assert_eq!(shape.edge_curve(0), None);
        for i in 0..4 {
            shape.set_mode(i, PointMode::Auto);
        }
        let outline = shape.outline();
        // At least the fewest pieces a curved edge gets, 4, on each of 4 edges.
        assert!(outline.len() >= 16);
        assert!(shape.points.iter().all(|p| outline.contains(p)));
        // A rounded square bulges past its straight edges, and still fills.
        let mid = shape.edge_midpoint(0);
        assert!(mid.y < -1.0 && mid.x.abs() < 1e-5, "{mid}");
        assert!(fill_area(&outline) > 4.0);
    }

    #[test]
    fn a_curve_meets_a_sharp_corner_straight() {
        let mut shape = Shape2d::polygon(vec![Vec2::ZERO, Vec2::new(4.0, 0.0), Vec2::new(4.0, 4.0), Vec2::new(0.0, 4.0)]);
        shape.set_mode(1, PointMode::Auto);
        let c = shape.edge_curve(0).unwrap();
        assert!((c[1] - Vec2::new(4.0 / 3.0, 0.0)).length() < 1e-5);
        assert_eq!(shape.edge_curve(2), None);
    }

    #[test]
    fn a_smooth_point_keeps_its_handles_in_line() {
        let mut shape = square();
        shape.set_mode(0, PointMode::Smooth);
        let (_, out) = shape.handles(0).unwrap();
        let other_len = shape.handles(0).unwrap().0.length();
        shape.set_handle(0, true, Vec2::new(0.0, -3.0), false);
        let (h_in, h_out) = shape.handles(0).unwrap();
        assert_eq!(h_out, Vec2::new(0.0, -3.0));
        // Opposite the moved one, its own length kept.
        assert!((h_in - Vec2::new(0.0, other_len)).length() < 1e-5, "{h_in} {out}");
        assert_eq!(shape.curve(0).mode, PointMode::Smooth);
    }

    #[test]
    fn breaking_a_pair_moves_one_handle_and_makes_a_corner() {
        let mut shape = square();
        shape.set_mode(0, PointMode::Smooth);
        let (before_in, _) = shape.handles(0).unwrap();
        shape.set_handle(0, true, Vec2::new(5.0, 5.0), true);
        let (h_in, h_out) = shape.handles(0).unwrap();
        assert_eq!((h_in, h_out), (before_in, Vec2::new(5.0, 5.0)));
        assert_eq!(shape.curve(0).mode, PointMode::Corner);
        // A corner stays one: its handles keep moving on their own.
        shape.set_handle(0, false, Vec2::new(-2.0, 0.0), false);
        assert_eq!(shape.handles(0).unwrap(), (Vec2::new(-2.0, 0.0), Vec2::new(5.0, 5.0)));
    }

    #[test]
    fn an_auto_point_dragged_by_a_handle_becomes_smooth_where_it_was() {
        let mut shape = square();
        shape.set_mode(1, PointMode::Auto);
        let (h_in, _) = shape.handles(1).unwrap();
        shape.set_handle(1, true, Vec2::new(0.0, 2.0), false);
        assert_eq!(shape.curve(1).mode, PointMode::Smooth);
        // The other handle turned to line up, at the length it had.
        assert!((shape.handles(1).unwrap().0.length() - h_in.length()).abs() < 1e-5);
    }

    #[test]
    fn pulled_handles_face_along_the_path_whichever_way_the_drag_went() {
        // Point 0 (bottom left) comes from point 3 above it and goes on to
        // point 1 on its right.
        let mut a = square();
        let mut b = square();
        a.pull_handles(0, Vec2::new(2.0, 0.0));
        b.pull_handles(0, Vec2::new(-2.0, 0.0));
        assert_eq!(a.handles(0), b.handles(0));
        assert_eq!(a.handles(0).unwrap().1, Vec2::new(2.0, 0.0));
    }

    #[test]
    fn splitting_a_curved_edge_leaves_the_curve_where_it_was() {
        let mut shape = square();
        shape.pull_handles(0, Vec2::new(1.0, -1.0));
        shape.set_mode(1, PointMode::Corner);
        let c = shape.edge_curve(0).unwrap();
        let before: Vec<Vec2> = (0..=8).map(|k| bezier(&c, k as f32 / 8.0)).collect();
        let new = shape.split_edge(0);
        assert_eq!(new, 1);
        assert_eq!(shape.points.len(), 5);
        // Each half retraces its half of the old curve.
        let first = shape.edge_curve(0).unwrap();
        let second = shape.edge_curve(1).unwrap();
        for k in 0..=4 {
            let t = k as f32 / 4.0;
            assert!(bezier(&first, t).distance(before[k]) < 1e-4);
            assert!(bezier(&second, t).distance(before[k + 4]) < 1e-4);
        }
    }

    #[test]
    fn a_point_added_anywhere_on_a_curve_keeps_the_curve() {
        let mut shape = square();
        shape.pull_handles(0, Vec2::new(1.0, -1.0));
        let c = shape.edge_curve(0).unwrap();
        let (edge, t, at) = shape.nearest_on_outline(bezier(&c, 0.3) + Vec2::new(0.0, -0.01)).unwrap();
        assert_eq!(edge, 0);
        assert!((t - 0.3).abs() < 0.01, "{t}");
        let new = shape.split_edge_at(edge, t);
        assert!(shape.points[new].distance(at) < 1e-5);
        let (first, second) = (shape.edge_curve(0).unwrap(), shape.edge_curve(1).unwrap());
        for k in 0..=4 {
            let s = k as f32 / 4.0;
            assert!(bezier(&first, s).distance(bezier(&c, s * t)) < 1e-3);
            assert!(bezier(&second, s).distance(bezier(&c, t + s * (1.0 - t))) < 1e-3);
        }
    }

    #[test]
    fn the_nearest_place_on_a_straight_edge_is_its_projection() {
        let shape = square();
        let (edge, t, at) = shape.nearest_on_outline(Vec2::new(0.5, -1.2)).unwrap();
        assert_eq!(edge, 0);
        assert!((t - 0.75).abs() < 1e-5);
        assert_eq!(at, Vec2::new(0.5, -1.0));
    }

    #[test]
    fn inserting_and_removing_keeps_each_curve_on_its_point() {
        let mut shape = Shape2d::polygon(vec![Vec2::ZERO, Vec2::X, Vec2::Y]);
        shape.set_mode(2, PointMode::Auto);
        shape.insert_point(1, Vec2::ONE, PointCurve::default());
        assert_eq!(shape.curve(3).mode, PointMode::Auto);
        assert_eq!(shape.curve(1).mode, PointMode::Sharp);
        shape.remove_point(0);
        assert_eq!(shape.curve(2).mode, PointMode::Auto);
        assert_eq!(shape.points.len(), shape.curves.len());
    }
}
