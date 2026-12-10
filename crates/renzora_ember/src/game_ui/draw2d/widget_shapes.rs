//! The UI shape widgets (`game_ui::shapes`: circle, rectangle, polygon,
//! triangle, arc, wedge, radial progress, line, and the script canvas's free
//! triangles) as [`Shape2d`]s, so a canvas holding one can be drawn as 2D.
//!
//! Each widget was a UI material whose shader drew its shape into the box from
//! the box's own coordinates, -1 to 1 across and down. The copies here work the
//! outline out in those same coordinates and with the same maths, then turn it
//! into the box's physical pixels with y up, so a widget looks as it did.
//!
//! Two things are drawn differently because an outline cannot be drawn the way
//! the shader did it:
//!
//! - A whole ring has a hole, which one outline cannot hold, so it is an ellipse
//!   with only a stroke. An arc short of a full turn is a band, outlined.
//! - A radial progress ring blended its two colours per pixel; here it is two
//!   bands, the filled one and the rest, which covers the same pixels in the
//!   same colours.
//!
//! The polygon widget's corners could fall outside its box (a triangle's do),
//! and the box cut them off. Its outline is cut to the box the same way.

use bevy::ecs::query::QueryData;
use bevy::prelude::*;
use renzora_ui_api::shape::{Shape2d, Shape2dKind, ShapeStroke, StrokeAlign};

use crate::game_ui::shapes::{
    ArcShape, CircleShape, LineShape, PolygonShape, RadialProgressShape, RectangleShape, Tri3Shape, TriangleShape,
    WedgeShape,
};

use std::f32::consts::TAU;

/// How many points a whole turn of an arc is drawn with.
const TURN_POINTS: f32 = 96.0;

#[derive(QueryData)]
pub(super) struct WidgetShapes {
    circle: Option<&'static CircleShape>,
    rectangle: Option<&'static RectangleShape>,
    polygon: Option<&'static PolygonShape>,
    triangle: Option<&'static TriangleShape>,
    tri3: Option<&'static Tri3Shape>,
    arc: Option<&'static ArcShape>,
    wedge: Option<&'static WedgeShape>,
    radial: Option<&'static RadialProgressShape>,
    line: Option<&'static LineShape>,
}

impl WidgetShapesItem<'_, '_> {
    /// The shapes this box's widget draws, bottom first, for a box `size`
    /// physical pixels across at `scale` physical pixels per logical one.
    pub(super) fn shapes(&self, size: Vec2, scale: f32, out: &mut Vec<Shape2d>) {
        if size.x <= 0.0 || size.y <= 0.0 {
            return;
        }
        let half = size * 0.5;
        // The shaders' -1..1 box coordinates (y down) as the box's pixels (y up).
        let place = |uv: Vec2| Vec2::new(uv.x * half.x, -uv.y * half.y);

        if let Some(c) = self.circle {
            let mut s = Shape2d { kind: Shape2dKind::Ellipse, size, ..default() };
            s.color = srgba(c.color);
            s.stroke = inside_stroke(c.stroke_width, c.stroke_color);
            out.push(s);
        }
        if let Some(r) = self.rectangle {
            // `Shape2d` rounds every corner alike, so the largest is kept, as
            // for a box (`paint::corner_radius`).
            let radius = r.corner_radius.into_iter().fold(0.0f32, f32::max).min(half.min_element());
            let mut s = Shape2d { kind: Shape2dKind::Rectangle, size, corner_radius: radius, ..default() };
            s.color = srgba(r.color);
            s.stroke = inside_stroke(r.stroke_width, r.stroke_color);
            out.push(s);
        }
        if let Some(p) = self.polygon {
            let sides = p.sides.clamp(3, 64);
            let step = TAU / sides as f32;
            // The shader's polygon is 0.8 from its centre to each edge, its
            // edges facing `k * step` once turned by `rotation`.
            let corner = 0.8 / (step * 0.5).cos();
            let rotation = p.rotation.to_radians();
            let uv: Vec<Vec2> =
                (0..sides).map(|k| Vec2::from_angle((k as f32 + 0.5) * step - rotation) * corner).collect();
            let mut s = Shape2d::polygon(clip_to_box(&uv).into_iter().map(place).collect());
            s.color = srgba(p.color);
            s.stroke = inside_stroke(p.stroke_width, p.stroke_color);
            out.push(s);
        }
        if let Some(t) = self.triangle {
            // An equilateral triangle with sides 1, its base below its
            // centre in the shader's frame, drawn at 1 / 1.15 of that.
            let r3 = 3.0f32.sqrt();
            let corners = [Vec2::new(0.0, 1.0 / r3), Vec2::new(0.5, -0.5 / r3), Vec2::new(-0.5, -0.5 / r3)];
            let angle = t.rotation.to_radians();
            let points = corners.iter().map(|c| place(Vec2::from_angle(-angle).rotate(*c / 1.15))).collect();
            let mut s = Shape2d::polygon(points);
            s.color = srgba(t.color);
            s.stroke = inside_stroke(t.stroke_width, t.stroke_color);
            out.push(s);
        }
        if let Some(t) = self.tri3 {
            // Logical pixels from the box's top-left corner, y down.
            let local = |p: Vec2| Vec2::new(p.x * scale - half.x, half.y - p.y * scale);
            let mut s = Shape2d::polygon(vec![local(t.a), local(t.b), local(t.c)]);
            s.color = srgba(t.color);
            out.push(s);
        }
        if let Some(a) = self.arc {
            // 0 to the right, turning towards +y, which is down the screen.
            let at = |angle: f32| Vec2::new(angle.cos(), angle.sin());
            let (start, end) = span(a.start_angle.to_radians(), a.end_angle.to_radians());
            out.extend(band(at, start, end, 1.0 - a.thickness, a.color, size, &place));
        }
        if let Some(w) = self.wedge {
            let (start, end) = span(w.start_angle.to_radians(), w.end_angle.to_radians());
            out.extend(band(from_top, start, end, w.inner_radius, w.color, size, &place));
        }
        if let Some(r) = self.radial {
            let inner = 1.0 - r.thickness;
            let filled = r.value.clamp(0.0, 1.0) * TAU;
            out.extend(band(from_top, filled, TAU, inner, r.bg_color, size, &place));
            out.extend(band(from_top, 0.0, filled, inner, r.color, size, &place));
        }
        if let Some(l) = self.line {
            // Through the middle of the box at `angle`, cut by the box.
            let dir = Vec2::from_angle(l.angle.to_radians());
            let across = dir.perp() * l.thickness * 0.5;
            let reach = dir * size.length();
            let strip = [-reach - across, reach - across, reach + across, -reach + across];
            // The box's pixels, y down, as the -1..1 frame the cut works in.
            let uv: Vec<Vec2> = strip.iter().map(|p| *p / half).collect();
            let points: Vec<Vec2> = clip_to_box(&uv).into_iter().map(place).collect();
            if points.len() >= 3 {
                let mut s = Shape2d::polygon(points);
                s.color = srgba(l.color);
                out.push(s);
            }
        }
    }
}

/// 0 at the top, turning clockwise: the wedge's and the radial progress's
/// angles, in the shaders' frame.
fn from_top(angle: f32) -> Vec2 {
    Vec2::new(angle.sin(), -angle.cos())
}

/// An arc from `start` to `end`, wrapped the way the shaders wrap it: an end
/// before the start goes a turn further.
fn span(start: f32, end: f32) -> (f32, f32) {
    if end < start {
        (start, end + TAU)
    } else {
        (start, end)
    }
}

/// The band between `inner` (a share of the radius, 0 for a pie) and the rim,
/// from angle `start` to `end` along `at`, in `colour`. A whole turn is an
/// ellipse, filled, or with only an inward stroke when it has a hole. `None`
/// when it covers nothing.
fn band(
    at: impl Fn(f32) -> Vec2,
    start: f32,
    end: f32,
    inner: f32,
    colour: Color,
    size: Vec2,
    place: &impl Fn(Vec2) -> Vec2,
) -> Option<Shape2d> {
    let inner = inner.clamp(0.0, 1.0);
    let sweep = end - start;
    let colour = srgba(colour);
    if sweep <= 1e-4 || inner >= 1.0 || colour[3] <= 0.0 {
        return None;
    }
    if sweep >= TAU - 1e-4 {
        let mut s = Shape2d { kind: Shape2dKind::Ellipse, size, ..default() };
        if inner > 0.0 {
            s.color = [0.0; 4];
            s.stroke = ShapeStroke {
                enabled: true,
                width: (1.0 - inner) * size.min_element() * 0.5,
                color: colour,
                align: StrokeAlign::Inside,
                ..default()
            };
        } else {
            s.color = colour;
        }
        return Some(s);
    }
    let n = ((sweep / TAU) * TURN_POINTS).ceil().max(2.0) as usize;
    let rim: Vec<Vec2> = (0..=n).map(|i| at(start + sweep * i as f32 / n as f32)).collect();
    let mut points: Vec<Vec2> = rim.iter().map(|p| place(*p)).collect();
    if inner > 0.0 {
        points.extend(rim.iter().rev().map(|p| place(*p * inner)));
    } else {
        points.push(place(Vec2::ZERO));
    }
    let mut s = Shape2d::polygon(points);
    s.color = colour;
    Some(s)
}

/// A stroke inside the outline, as every widget shader drew one; none when it
/// has no width or no colour.
fn inside_stroke(width: f32, colour: Color) -> ShapeStroke {
    let colour = srgba(colour);
    if width <= 0.0 || colour[3] <= 0.0 {
        return ShapeStroke::default();
    }
    ShapeStroke { enabled: true, width, color: colour, align: StrokeAlign::Inside, ..default() }
}

fn srgba(c: Color) -> [f32; 4] {
    c.to_srgba().to_f32_array()
}

/// A convex outline in the box's -1..1 frame, cut to the box: what the widget
/// showed when its shape reached past the box's edge.
fn clip_to_box(points: &[Vec2]) -> Vec<Vec2> {
    let mut out = points.to_vec();
    // Each edge of the box as the axis it limits, which side, and the limit.
    for (axis, sign) in [(0, 1.0f32), (0, -1.0), (1, 1.0), (1, -1.0)] {
        let inside = |p: Vec2| p[axis] * sign <= 1.0;
        let input = std::mem::take(&mut out);
        let Some(&last) = input.last() else { break };
        let mut prev = last;
        for &p in &input {
            if inside(p) != inside(prev) {
                let t = (sign - prev[axis]) / (p[axis] - prev[axis]);
                out.push(prev + (p - prev) * t);
            }
            if inside(p) {
                out.push(p);
            }
            prev = p;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(size: Vec2) -> impl Fn(Vec2) -> Vec2 {
        move |uv: Vec2| Vec2::new(uv.x * size.x * 0.5, -uv.y * size.y * 0.5)
    }

    #[test]
    fn an_outline_past_the_box_is_cut_to_it() {
        let big = [Vec2::new(0.0, -2.0), Vec2::new(2.0, 2.0), Vec2::new(-2.0, 2.0)];
        let cut = clip_to_box(&big);
        assert!(cut.len() > 3);
        assert!(cut.iter().all(|p| p.x.abs() <= 1.0 + 1e-5 && p.y.abs() <= 1.0 + 1e-5));
        let inside = [Vec2::new(0.0, -0.5), Vec2::new(0.5, 0.5), Vec2::new(-0.5, 0.5)];
        assert_eq!(clip_to_box(&inside), inside.to_vec());
    }

    #[test]
    fn a_whole_ring_is_an_ellipse_stroked_inward_in_the_band_colour() {
        let size = Vec2::new(100.0, 100.0);
        let ring = band(from_top, 0.0, TAU, 0.8, Color::WHITE, size, &place(size)).unwrap();
        assert_eq!(ring.kind, Shape2dKind::Ellipse);
        assert_eq!(ring.color[3], 0.0, "the hole is not filled");
        assert!(ring.stroke.enabled && (ring.stroke.width - 10.0).abs() < 1e-4);
        assert!(ring.stroke.color.iter().all(|c| (c - 1.0).abs() < 1e-5));

        let disc = band(from_top, 0.0, TAU, 0.0, Color::WHITE, size, &place(size)).unwrap();
        assert!(!disc.stroke.enabled && disc.color[3] == 1.0);
    }

    #[test]
    fn a_quarter_from_the_top_runs_clockwise_to_the_right() {
        let size = Vec2::splat(100.0);
        let pie = band(from_top, 0.0, TAU / 4.0, 0.0, Color::WHITE, size, &place(size)).unwrap();
        assert_eq!(pie.kind, Shape2dKind::Polygon);
        let first = pie.points[0];
        let last_rim = pie.points[pie.points.len() - 2];
        // Starts at the top, ends at the right, the centre closes it; y is up.
        assert!((first - Vec2::new(0.0, 50.0)).length() < 1e-3);
        assert!((last_rim - Vec2::new(50.0, 0.0)).length() < 1e-3);
        assert_eq!(*pie.points.last().unwrap(), Vec2::ZERO);
    }

    #[test]
    fn an_end_before_the_start_goes_round_the_far_way() {
        let (start, end) = span(3.0, 1.0);
        assert!((end - start - (TAU - 2.0)).abs() < 1e-5);
        assert!(band(from_top, 1.0, 1.0, 0.0, Color::WHITE, Vec2::ONE, &place(Vec2::ONE)).is_none(), "an empty arc");
    }

    #[test]
    fn nothing_is_drawn_in_an_invisible_colour() {
        let size = Vec2::splat(10.0);
        assert!(band(from_top, 0.0, 1.0, 0.0, Color::NONE, size, &place(size)).is_none());
        assert!(!inside_stroke(2.0, Color::NONE).enabled);
        assert!(!inside_stroke(0.0, Color::WHITE).enabled);
    }
}
