//! The widgets that bevy_ui drew with shaders of their own (gauges and knobs,
//! line charts and sparklines, waveforms, the colour picker, the curve editor,
//! the gradient bar) as [`Shape2d`]s, so a canvas holding one can be drawn as
//! 2D.
//!
//! Each is copied from its material's uniforms, which are exactly what its
//! shader was given, and drawn with the shader's own maths: the same sample
//! positions, line widths and colours, in the box's physical pixels. The
//! shapes come out in the box's frame (its centre at the origin, y up), bottom
//! first, like the shape widgets' (`widget_shapes`).
//!
//! What an outline cannot do exactly as a shader did:
//!
//! - Lines (a chart's, the curve's) are drawn as strips with mitred joins and
//!   square ends, where the shader measured the distance to each segment and
//!   so rounded both. At these widths the difference is a pixel at the ends.
//! - The colour picker's square was one colour per pixel from hue, saturation
//!   and value. Here it is white to the hue across, under black fading in down
//!   it, which is the same thing blended.
//! - Thin lines (grids, a playhead) are a pixel wide and sharp, where the
//!   shader faded them over about that pixel.
//!
//! The node graph's cable and grid are not here: they are only in editor
//! panels, never on a game canvas.

use bevy::ecs::query::QueryData;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::ui_render::prelude::MaterialNode;
use renzora_ui_api::shape::{GradientKind, GradientStop, Shape2d, Shape2dKind, ShapeGradient};

use crate::widgets::{ArcMaterial, ChartMaterial, CurveMaterial, GradientMaterial, PickerMaterial, WaveMaterial};

/// The colour the shaders drew a chart's grid in, linear.
const CHART_GRID: Vec3 = Vec3::new(0.42, 0.42, 0.5);
/// The colour of a chart's target line, linear.
const CHART_TARGET: Vec3 = Vec3::splat(0.39);
/// The colour of the curve editor's grid, linear.
const CURVE_GRID: Vec3 = Vec3::new(0.4, 0.4, 0.48);
/// The waveform's centre line, linear.
const WAVE_CENTRE: Vec3 = Vec3::new(0.45, 0.45, 0.53);
/// What the waveform's unplayed part is mixed towards, linear.
const WAVE_DIM: Vec3 = Vec3::new(0.32, 0.34, 0.40);
/// How many straight pieces a curve is drawn with, as its shader did.
const CURVE_PIECES: usize = 32;
/// The sharpest join a line strip mitres before it is cut off: a join sharper
/// than this would reach far past the line.
const MITRE_LIMIT: f32 = 0.3;

#[derive(QueryData)]
pub(super) struct WidgetMaterials {
    arc: Option<&'static MaterialNode<ArcMaterial>>,
    chart: Option<&'static MaterialNode<ChartMaterial>>,
    wave: Option<&'static MaterialNode<WaveMaterial>>,
    picker: Option<&'static MaterialNode<PickerMaterial>>,
    curve: Option<&'static MaterialNode<CurveMaterial>>,
    gradient: Option<&'static MaterialNode<GradientMaterial>>,
}

/// The widgets' materials. Each is optional: a build without a widget's
/// plugin has no assets for it, and no widget to draw either.
#[derive(SystemParam)]
pub(super) struct WidgetMaterialAssets<'w> {
    arcs: Option<Res<'w, Assets<ArcMaterial>>>,
    charts: Option<Res<'w, Assets<ChartMaterial>>>,
    waves: Option<Res<'w, Assets<WaveMaterial>>>,
    pickers: Option<Res<'w, Assets<PickerMaterial>>>,
    curves: Option<Res<'w, Assets<CurveMaterial>>>,
    gradients: Option<Res<'w, Assets<GradientMaterial>>>,
}

/// Look a widget's material up, when it has one and it is loaded.
fn material<'a, M: bevy::ui_render::prelude::UiMaterial>(
    node: Option<&MaterialNode<M>>,
    assets: &'a Option<Res<Assets<M>>>,
) -> Option<&'a M> {
    assets.as_ref()?.get(&node?.0)
}

impl WidgetMaterialsItem<'_, '_> {
    /// The shapes this box's widget draws, bottom first, for a box `size`
    /// physical pixels across.
    pub(super) fn shapes(&self, assets: &WidgetMaterialAssets, size: Vec2, out: &mut Vec<Shape2d>) {
        if size.x <= 0.0 || size.y <= 0.0 {
            return;
        }
        if let Some(m) = material(self.arc, &assets.arcs) {
            gauge(m, size, out);
        }
        if let Some(m) = material(self.chart, &assets.charts) {
            chart(m, size, out);
        }
        if let Some(m) = material(self.wave, &assets.waves) {
            waveform(m, size, out);
        }
        if let Some(m) = material(self.picker, &assets.pickers) {
            picker(m, size, out);
        }
        if let Some(m) = material(self.curve, &assets.curves) {
            curve(m, size, out);
        }
        if let Some(m) = material(self.gradient, &assets.gradients) {
            gradient_bar(m, size, out);
        }
    }
}

/// From the shaders' frame (the box's top-left corner, y down, physical
/// pixels) to the box's own (its centre, y up).
fn to_box(size: Vec2) -> impl Fn(Vec2) -> Vec2 {
    let half = size * 0.5;
    move |p: Vec2| Vec2::new(p.x - half.x, half.y - p.y)
}

/// A dial: the track swept from the start angle, and the fill over the part of
/// it between the pivot and the value.
fn gauge(m: &ArcMaterial, size: Vec2, out: &mut Vec<Shape2d>) {
    let value = m.params.x.clamp(0.0, 1.0);
    let (a0, sweep, thickness) = (m.params.y, m.params.z, m.params.w);
    let pivot = m.extra.x.clamp(0.0, 1.0);
    // The shader's ring: centred, its outer edge 1.5 pixels inside the
    // shorter side, `thickness` of that radius deep.
    let radius = size.min_element() * 0.5 - 1.5;
    if radius <= 0.0 || sweep <= 0.0 {
        return;
    }
    let inner = 1.0 - thickness.clamp(0.0, 1.0);
    let (lo, hi) = (pivot.min(value), pivot.max(value));
    // Angle 0 to the right, turning towards +y, which is down the screen.
    let at = |t: f32| Vec2::from_angle(a0 + sweep * t);
    let ring = |from: f32, to: f32, colour: Vec4, out: &mut Vec<Shape2d>| {
        out.extend(ring_band(&at, from, to, inner, radius, linear(colour)));
    };
    ring(0.0, lo, m.track, out);
    ring(hi, 1.0, m.track, out);
    ring(lo, hi, m.fill, out);
}

/// The band between `inner` (a share of `radius`) and the rim, from `from` to
/// `to` of the sweep `at` walks. A whole turn is a stroked circle, since one
/// outline cannot hold the hole.
fn ring_band(at: &impl Fn(f32) -> Vec2, from: f32, to: f32, inner: f32, radius: f32, colour: [f32; 4]) -> Option<Shape2d> {
    if to - from <= 1e-5 || colour[3] <= 0.0 || inner >= 1.0 {
        return None;
    }
    // The y-down frame's points, y turned over.
    let place = |p: Vec2| Vec2::new(p.x, -p.y) * radius;
    // A whole turn: the band's two ends meet.
    let whole = (to - from) >= 1.0 - 1e-5 && (at(to) - at(from)).length() < 1e-3;
    if whole {
        let mut s = Shape2d { kind: Shape2dKind::Ellipse, size: Vec2::splat(radius * 2.0), ..default() };
        s.color = [0.0; 4];
        s.stroke = renzora_ui_api::shape::ShapeStroke {
            enabled: true,
            width: (1.0 - inner) * radius,
            color: colour,
            align: renzora_ui_api::shape::StrokeAlign::Inside,
            ..default()
        };
        return Some(s);
    }
    let n = (((to - from) * 96.0).ceil() as usize).max(2);
    let rim: Vec<Vec2> = (0..=n).map(|i| at(from + (to - from) * i as f32 / n as f32)).collect();
    let mut points: Vec<Vec2> = rim.iter().map(|p| place(*p)).collect();
    if inner > 0.0 {
        points.extend(rim.iter().rev().map(|p| place(*p * inner)));
    } else {
        points.push(Vec2::ZERO);
    }
    Some(filled(Shape2d::polygon(points), colour))
}

/// A line or area chart: a faint grid at every quarter of the height, the
/// target line when there is one, the soft fill under the line, the line, and
/// a dot on the latest sample.
fn chart(m: &ChartMaterial, size: Vec2, out: &mut Vec<Shape2d>) {
    let n = (m.params.x.max(0.0) as usize).min(32);
    let (width, fill_alpha, target) = (m.params.y, m.params.z, m.params.w);
    let place = to_box(size);
    for k in 0..=4 {
        let y = k as f32 / 4.0 * size.y;
        out.extend(band_across(y, 1.0, size, &place, linear(CHART_GRID.extend(0.16))));
    }
    if target >= 0.0 {
        let y = (1.0 - target) * size.y;
        out.extend(band_across(y, 1.5, size, &place, linear(CHART_TARGET.extend(0.5))));
    }
    if n < 2 {
        return;
    }
    let sample = |i: usize| m.data[i / 4][i % 4];
    let denom = (n - 1) as f32;
    let line: Vec<Vec2> = (0..n).map(|i| Vec2::new(i as f32 / denom * size.x, (1.0 - sample(i)) * size.y)).collect();

    let colour = m.color;
    if fill_alpha > 0.0 {
        let mut under: Vec<Vec2> = line.iter().map(|p| place(*p)).collect();
        under.push(place(Vec2::new(size.x, size.y)));
        under.push(place(Vec2::new(0.0, size.y)));
        out.push(filled(Shape2d::polygon(under), linear(colour.truncate().extend(colour.w * fill_alpha))));
    }
    out.extend(strip(&line, width, &place, linear(colour)));
    // The dot: centred two pixels in from the right edge, about 3 across.
    let last = Vec2::new(size.x - 2.0, (1.0 - sample(n - 1)) * size.y);
    out.push(filled(disc(place(last), 3.25), linear(colour)));
}

/// An audio envelope mirrored about the middle, bright up to the playhead and
/// dimmed after it, over a faint centre line, with the playhead on top.
fn waveform(m: &WaveMaterial, size: Vec2, out: &mut Vec<Shape2d>) {
    let n = (m.params.x.max(0.0) as usize).min(32);
    let progress = m.params.y.clamp(0.0, 1.0);
    let place = to_box(size);
    let mid = size.y * 0.5;
    out.extend(band_across(mid, 1.0, size, &place, linear(WAVE_CENTRE.extend(0.3))));
    if n >= 1 {
        let sample = |i: usize| m.data[i / 4][i % 4];
        let denom = n.saturating_sub(1).max(1) as f32;
        // The amplitude at `x` across the box, as the shader blends it.
        let amplitude = |x: f32| {
            let fx = (x / size.x).clamp(0.0, 1.0) * denom;
            let i0 = (fx.floor() as usize).min(n.saturating_sub(2));
            let b = if n >= 2 { sample(i0 + 1) } else { 0.0 };
            sample(i0) + (b - sample(i0)) * (fx - i0 as f32).clamp(0.0, 1.0)
        };
        let colour = m.color.truncate();
        let unplayed = WAVE_DIM.lerp(colour, 0.28);
        let split = progress * size.x;
        let pieces = [(0.0, split, colour), (split, size.x, unplayed)];
        for (from, to, rgb) in pieces {
            if to - from <= 1e-3 {
                continue;
            }
            // The samples between the two ends, and the ends themselves.
            let mut xs = vec![from];
            xs.extend((0..n).map(|i| i as f32 / denom * size.x).filter(|x| *x > from && *x < to));
            xs.push(to);
            let top: Vec<Vec2> = xs.iter().map(|x| place(Vec2::new(*x, mid - amplitude(*x) * mid))).collect();
            let mut outline = top;
            outline.extend(xs.iter().rev().map(|x| place(Vec2::new(*x, mid + amplitude(*x) * mid))));
            out.push(filled(Shape2d::polygon(outline), linear(rgb.extend(m.color.w))));
        }
    }
    // The playhead, drawn even at the start, as the shader did.
    let x = progress * size.x;
    out.extend(band_down(x, 1.5, size, &place, linear(m.color.truncate().extend(0.9))));
}

/// The colour picker's two surfaces: the saturation and value square for a
/// hue, or the hue strip.
fn picker(m: &PickerMaterial, size: Vec2, out: &mut Vec<Shape2d>) {
    let hue = m.params.y;
    let whole = |stops: Vec<GradientStop>, angle: f32| {
        let mut s = Shape2d { kind: Shape2dKind::Rectangle, size, ..default() };
        s.color = stops[0].color;
        s.gradient = ShapeGradient { kind: GradientKind::Linear, angle, stops, ..default() };
        s
    };
    if m.params.x < 0.5 {
        // Saturation across, from white to the hue; value down, from the
        // colour to black.
        let pure = hsv(hue, 1.0, 1.0);
        out.push(whole(
            vec![GradientStop::new([1.0, 1.0, 1.0, 1.0], 0.0), GradientStop::new([pure.x, pure.y, pure.z, 1.0], 1.0)],
            0.0,
        ));
        out.push(whole(
            vec![GradientStop::new([0.0, 0.0, 0.0, 0.0], 0.0), GradientStop::new([0.0, 0.0, 0.0, 1.0], 1.0)],
            270.0,
        ));
    } else {
        // Hue down the strip: red, yellow, green, cyan, blue, magenta, red.
        let stops = (0..=6)
            .map(|k| {
                let c = hsv(k as f32 / 6.0, 1.0, 1.0);
                GradientStop::new([c.x, c.y, c.z, 1.0], k as f32 / 6.0)
            })
            .collect();
        out.push(whole(stops, 270.0));
    }
}

/// The easing curve over a faint grid at every quarter.
fn curve(m: &CurveMaterial, size: Vec2, out: &mut Vec<Shape2d>) {
    let place = to_box(size);
    let grid = linear(CURVE_GRID.extend(0.14));
    for k in 0..=4 {
        let t = k as f32 / 4.0;
        out.extend(band_across(t * size.y, 1.0, size, &place, grid));
        out.extend(band_down(t * size.x, 1.0, size, &place, grid));
    }
    // Control points in 0..1, y up, as pixels from the top-left, y down.
    let point = |p: Vec2| Vec2::new(p.x, 1.0 - p.y) * size;
    let (p0, p1) = (point(Vec2::new(m.ab.x, m.ab.y)), point(Vec2::new(m.ab.z, m.ab.w)));
    let (p2, p3) = (point(Vec2::new(m.cd.x, m.cd.y)), point(Vec2::new(m.cd.z, m.cd.w)));
    let line: Vec<Vec2> = (0..=CURVE_PIECES)
        .map(|i| {
            let t = i as f32 / CURVE_PIECES as f32;
            let u = 1.0 - t;
            p0 * (u * u * u) + p1 * (3.0 * u * u * t) + p2 * (3.0 * u * t * t) + p3 * (t * t * t)
        })
        .collect();
    out.extend(strip(&line, m.params.x, &place, linear(m.color)));
}

/// The gradient editor's bar: its stops left to right.
fn gradient_bar(m: &GradientMaterial, size: Vec2, out: &mut Vec<Shape2d>) {
    let count = (m.params.x.max(0.0) as usize).min(m.colors.len());
    // Stored as sRGB with the position in `w`, as the shader read them.
    let stops: Vec<GradientStop> =
        m.colors[..count.max(1)].iter().map(|c| GradientStop::new([c.x, c.y, c.z, 1.0], c.w)).collect();
    let mut s = Shape2d { kind: Shape2dKind::Rectangle, size, ..default() };
    s.color = stops[0].color;
    if stops.len() > 1 {
        s.gradient = ShapeGradient { kind: GradientKind::Linear, angle: 0.0, stops, ..default() };
    }
    out.push(s);
}

/// A line `width` pixels wide along `path` (top-left frame, y down), as an
/// outline: each side offset by half the width, the joins mitred.
fn strip(path: &[Vec2], width: f32, place: &impl Fn(Vec2) -> Vec2, colour: [f32; 4]) -> Option<Shape2d> {
    if path.len() < 2 || width <= 0.0 || colour[3] <= 0.0 {
        return None;
    }
    let half = width * 0.5;
    let mut left = Vec::with_capacity(path.len());
    let mut right = Vec::with_capacity(path.len());
    for (i, p) in path.iter().enumerate() {
        let into = if i > 0 { (*p - path[i - 1]).normalize_or_zero() } else { Vec2::ZERO };
        let onto = path.get(i + 1).map_or(Vec2::ZERO, |n| (*n - *p).normalize_or_zero());
        let along = if onto == Vec2::ZERO { into } else { onto };
        let tangent = (into + onto).try_normalize().unwrap_or(along);
        let normal = tangent.perp();
        // Longer at a bend, so the sides stay `half` from both segments.
        let reach = half / normal.dot(along.perp()).abs().max(MITRE_LIMIT);
        left.push(*p + normal * reach);
        right.push(*p - normal * reach);
    }
    left.extend(right.into_iter().rev());
    Some(filled(Shape2d::polygon(left.into_iter().map(place).collect()), colour))
}

/// A band `width` pixels high right across the box at `y` (from the top), cut
/// to the box.
fn band_across(y: f32, width: f32, size: Vec2, place: &impl Fn(Vec2) -> Vec2, colour: [f32; 4]) -> Option<Shape2d> {
    let (top, bottom) = ((y - width * 0.5).max(0.0), (y + width * 0.5).min(size.y));
    rect(Vec2::new(0.0, top), Vec2::new(size.x, bottom), place, colour)
}

/// A band `width` pixels wide right down the box at `x` (from the left), cut
/// to the box.
fn band_down(x: f32, width: f32, size: Vec2, place: &impl Fn(Vec2) -> Vec2, colour: [f32; 4]) -> Option<Shape2d> {
    let (left, right) = ((x - width * 0.5).max(0.0), (x + width * 0.5).min(size.x));
    rect(Vec2::new(left, 0.0), Vec2::new(right, size.y), place, colour)
}

/// The rectangle from `min` to `max` (top-left frame), as an outline.
fn rect(min: Vec2, max: Vec2, place: &impl Fn(Vec2) -> Vec2, colour: [f32; 4]) -> Option<Shape2d> {
    if max.x - min.x <= 0.0 || max.y - min.y <= 0.0 || colour[3] <= 0.0 {
        return None;
    }
    let corners = [min, Vec2::new(max.x, min.y), max, Vec2::new(min.x, max.y)];
    Some(filled(Shape2d::polygon(corners.iter().map(|c| place(*c)).collect()), colour))
}

/// A small round dot at `centre` (box frame), as an outline.
fn disc(centre: Vec2, radius: f32) -> Shape2d {
    let points = (0..16).map(|i| centre + Vec2::from_angle(i as f32 / 16.0 * std::f32::consts::TAU) * radius).collect();
    Shape2d::polygon(points)
}

fn filled(mut shape: Shape2d, colour: [f32; 4]) -> Shape2d {
    shape.color = colour;
    shape
}

/// A shader's linear colour as the sRGB a shape is given.
fn linear(c: Vec4) -> [f32; 4] {
    Color::linear_rgba(c.x, c.y, c.z, c.w).to_srgba().to_f32_array()
}

/// The pickers' hue, saturation and value to sRGB, as their shader worked it.
fn hsv(h: f32, s: f32, v: f32) -> Vec3 {
    let c = v * s;
    let hp = (h * 6.0).rem_euclid(6.0);
    let x = c * (1.0 - ((hp % 2.0) - 1.0).abs());
    let rgb = match hp as u32 {
        0 => Vec3::new(c, x, 0.0),
        1 => Vec3::new(x, c, 0.0),
        2 => Vec3::new(0.0, c, x),
        3 => Vec3::new(0.0, x, c),
        4 => Vec3::new(x, 0.0, c),
        _ => Vec3::new(c, 0.0, x),
    };
    rgb + Vec3::splat(v - c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_straight_line_strip_is_its_width_across() {
        let place = |p: Vec2| p;
        let s = strip(&[Vec2::ZERO, Vec2::new(10.0, 0.0)], 2.0, &place, [1.0; 4]).unwrap();
        assert_eq!(s.points.len(), 4);
        let ys: Vec<f32> = s.points.iter().map(|p| p.y).collect();
        assert!(ys.iter().all(|y| (y.abs() - 1.0).abs() < 1e-5), "{ys:?}");
    }

    #[test]
    fn a_bent_strip_keeps_its_width_from_both_segments() {
        let place = |p: Vec2| p;
        let path = [Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0)];
        let s = strip(&path, 2.0, &place, [1.0; 4]).unwrap();
        // The outer corner of a right angle sits at (1, 1) beyond the bend.
        let corner = s.points[1];
        assert!((corner - Vec2::new(11.0, -1.0)).length() < 1e-4 || (corner - Vec2::new(9.0, 1.0)).length() < 1e-4);
    }

    #[test]
    fn hue_steps_round_the_colour_wheel() {
        assert_eq!(hsv(0.0, 1.0, 1.0), Vec3::new(1.0, 0.0, 0.0));
        assert!((hsv(1.0 / 3.0, 1.0, 1.0) - Vec3::new(0.0, 1.0, 0.0)).length() < 1e-5);
        assert_eq!(hsv(0.5, 0.0, 0.5), Vec3::splat(0.5));
    }

    #[test]
    fn a_gauge_fills_from_its_pivot_to_its_value_over_the_track() {
        let m = ArcMaterial {
            track: Vec4::new(0.1, 0.1, 0.1, 1.0),
            fill: Vec4::new(1.0, 0.0, 0.0, 1.0),
            params: Vec4::new(0.75, 2.0, 4.0, 0.2),
            extra: Vec4::new(0.5, 0.0, 0.0, 0.0),
        };
        let mut out = Vec::new();
        gauge(&m, Vec2::splat(100.0), &mut out);
        // Track below the pivot, track above the value, then the fill.
        assert_eq!(out.len(), 3);
        assert_eq!(out[2].color, linear(m.fill));
        // The ring's outer edge is 1.5 pixels inside the box.
        let reach = out[0].points.iter().map(|p| p.length()).fold(0.0f32, f32::max);
        assert!((reach - 48.5).abs() < 1e-3, "{reach}");
    }

    #[test]
    fn a_chart_line_runs_through_its_samples_left_to_right() {
        let mut data = [Vec4::ZERO; 8];
        data[0] = Vec4::new(0.0, 1.0, 0.5, 0.0);
        let m = ChartMaterial { data, color: Vec4::ONE, params: Vec4::new(3.0, 2.0, 0.0, -1.0) };
        let mut out = Vec::new();
        chart(&m, Vec2::new(100.0, 50.0), &mut out);
        // Five grid lines, no target, no fill, the line, the dot.
        assert_eq!(out.len(), 7);
        // The line runs the box's width, and its middle sample (1.0) touches
        // the top, which is y = 25 in the box's frame.
        let line = &out[5];
        let xs = line.points.iter().map(|p| p.x);
        let (left, right) = xs.clone().fold((f32::MAX, f32::MIN), |(lo, hi), x| (lo.min(x), hi.max(x)));
        assert!(left < -49.0 && right > 49.0, "{left} {right}");
        let top = line.points.iter().map(|p| p.y).fold(f32::MIN, f32::max);
        assert!(top > 25.0 && top < 27.0, "{top}");
    }

    #[test]
    fn a_waveform_splits_at_its_playhead() {
        let mut data = [Vec4::ZERO; 8];
        data[0] = Vec4::splat(0.5);
        let m = WaveMaterial { data, color: Vec4::ONE, params: Vec4::new(4.0, 0.5, 0.0, 0.0) };
        let mut out = Vec::new();
        waveform(&m, Vec2::new(100.0, 40.0), &mut out);
        // Centre line, played half, unplayed half, playhead.
        assert_eq!(out.len(), 4);
        let played_right = out[1].points.iter().map(|p| p.x).fold(f32::MIN, f32::max);
        assert!((played_right - 0.0).abs() < 1e-4, "the played part ends at the middle: {played_right}");
    }
}
