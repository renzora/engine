//! A UI element's outline as a real [`Shape2d`], shown on the Shape 2D card
//! and edited point by point in the 2D view like any other shape.
//!
//! # What the shape is for
//!
//! Only the outline. The element's box still paints itself: its fill, border,
//! gradient, glow, shadow and hover colours all come from the box as before,
//! drawn in this outline instead of a rectangle (`draw2d::paint`). So the
//! shape carries [`ShapeOutlineOnly`], which keeps the shape renderer from
//! drawing it a second time and the Shape 2D card from offering paint that
//! would do nothing.
//!
//! # Sizes
//!
//! The box decides how large the outline is. A named kind (rectangle, star,
//! chamfer) is drawn at the box's size, and its `size` is kept equal to the
//! box's (in logical pixels) so the card and "Edit Points" see the shape the
//! box shows. A free polygon's points are in logical pixels about the box's
//! centre, at a box of `size`, and stretch with the box when it is any other
//! size: a button whose label grows keeps its outline.
//!
//! # Markup
//!
//! `shape="..."` is how an outline is written in HTML. Importing it (an HTML
//! view saved, a template converted, a scene saved before this existed) gives
//! the element its `Shape2d`, and the HTML view writes the shape back out
//! (`scene_node::export_html`). A free polygon is written in CSS's clip-path
//! form, `polygon(50% 0%, 100% 100%, 0% 100%)`: each point as percentages of
//! the box from its top-left corner, optionally followed by how it bends:
//! `auto`, or `smooth`/`corner` and its two handles as percentages
//! (`in x, in y, out x, out y`).

use bevy::ecs::world::DeferredWorld;
use bevy::prelude::*;
use bevy::ui::ComputedNode;

use renzora_ui_api::shape::{PointCurve, PointMode, Shape2d, Shape2dKind, ShapeOutlineOnly};

use crate::game_ui::components::UiMarkup;
use crate::markup::shape::ShapeKind;

/// The box a parsed `polygon(...)` is laid out in, in logical pixels. Any
/// size would do, since the points stretch to the box; 100 makes a point's
/// percentages its coordinates.
const REFERENCE: f32 = 100.0;

/// The `shape="..."` an element's `Shape2d` was last made from. Lets a change
/// to the attribute (typed in the inspector) remake the outline while an
/// unrelated markup edit leaves an outline edited point by point alone. Not
/// saved: a loaded element whose shape came with it records its attribute on
/// arrival, and is not remade from it.
#[derive(Component, Clone, Debug, PartialEq)]
pub(crate) struct ShapeSeed(String);

pub(crate) fn register(app: &mut App) {
    app.add_observer(mark_shape)
        .add_observer(mark_markup)
        .add_observer(mark_node)
        .add_systems(Update, (seed_from_markup, fit_size_to_box));
}

/// Whether `entity` is a game UI element: a scene UI node, or any bevy_ui box
/// that is not a canvas (a world canvas has a real place in the scene).
fn is_element(world: &DeferredWorld, entity: Entity) -> bool {
    (world.get::<UiMarkup>(entity).is_some() || world.get::<Node>(entity).is_some())
        && world.get::<crate::game_ui::UiCanvas>(entity).is_none()
}

// A shape and an element can arrive in either order (a scene inserts both at
// once, a scene node gets its `Node` only when it is built, the inspector adds
// a shape to a built box), so each side marks the pair when it is the second.

// On every insert, not only the first: `Shape2d` requires a `Transform`, so
// putting a shape back whole (an undo, Cancel point edits) gives the element
// one again, and the 2D view then framed the element at the world's origin.
fn mark_shape(trigger: On<Insert<Shape2d>>, world: DeferredWorld, mut commands: Commands) {
    if is_element(&world, trigger.entity) {
        make_outline(&mut commands, trigger.entity);
    }
}

fn mark_markup(trigger: On<Add<UiMarkup>>, world: DeferredWorld, mut commands: Commands) {
    if world.get::<Shape2d>(trigger.entity).is_some() && is_element(&world, trigger.entity) {
        make_outline(&mut commands, trigger.entity);
    }
}

fn mark_node(trigger: On<Add<Node>>, world: DeferredWorld, mut commands: Commands) {
    if world.get::<Shape2d>(trigger.entity).is_some()
        && world.get::<ShapeOutlineOnly>(trigger.entity).is_none()
        && is_element(&world, trigger.entity)
    {
        make_outline(&mut commands, trigger.entity);
    }
}

/// Mark an element's shape as its outline, and take back the transform the
/// shape brought with it. A UI box is placed by its layout and has no
/// `Transform`; given one, every shaped box nested in another logged Bevy's
/// "parent without GlobalTransform" warning, and the scene saved a transform
/// nothing reads. The warning is checked later in the frame and skips an
/// entity that no longer has one, so removing it here is in time.
fn make_outline(commands: &mut Commands, entity: Entity) {
    commands
        .entity(entity)
        .try_insert(ShapeOutlineOnly)
        .try_remove::<(Transform, GlobalTransform, bevy::transform::components::TransformTreeChanged)>();
}

/// Give a scene element the outline its `shape="..."` names, when it has none
/// yet or the attribute was changed.
fn seed_from_markup(
    changed: Query<(Entity, &UiMarkup, Option<&ShapeSeed>, Has<Shape2d>), Changed<UiMarkup>>,
    mut commands: Commands,
) {
    for (entity, markup, seed, has_shape) in &changed {
        let spec = markup.get("shape").map(str::trim).filter(|s| !s.is_empty());
        let Some(spec) = spec else {
            if seed.is_some() {
                commands.entity(entity).remove::<ShapeSeed>();
            }
            continue;
        };
        if seed.is_some_and(|s| s.0 == spec) {
            continue;
        }
        let record = ShapeSeed(spec.to_string());
        // Arrived with a shape of its own (loaded, or given one in the
        // inspector): that shape is the outline; the attribute is only noted.
        if has_shape && seed.is_none() {
            commands.entity(entity).insert(record);
            continue;
        }
        match outline_from_markup(markup) {
            Some(shape) => {
                commands.entity(entity).insert((shape, record));
            }
            None => {
                commands.entity(entity).insert(record);
            }
        }
    }
}

/// Keep a named outline as large as its box (see the module docs). A free
/// polygon keeps the size its points were drawn at, which is what they
/// stretch from.
fn fit_size_to_box(mut shapes: Query<(&mut Shape2d, &ComputedNode), With<ShapeOutlineOnly>>) {
    for (mut shape, computed) in &mut shapes {
        if shape.kind == Shape2dKind::Polygon {
            continue;
        }
        let logical = computed.size() * computed.inverse_scale_factor();
        if logical.x < 1.0 || logical.y < 1.0 {
            continue;
        }
        if shape.size.distance(logical) > 0.01 {
            shape.size = logical;
        }
    }
}

/// How far a free polygon at `shape.size` stretches to fill a box `logical`
/// pixels across.
pub fn stretch(shape: &Shape2d, logical: Vec2) -> Vec2 {
    if shape.size.x > 0.0 && shape.size.y > 0.0 {
        logical / shape.size
    } else {
        Vec2::ONE
    }
}

/// A box refitted to its free polygon, from [`fit_box_to_outline`].
#[derive(Clone, Debug, PartialEq)]
pub struct OutlineFit {
    /// The outline re-centred in the new box, drawn exactly where it was.
    pub shape: Shape2d,
    /// The new box's size, in logical pixels.
    pub size: Vec2,
    /// How far the box's centre moves, in logical pixels, y down.
    pub shift: Vec2,
}

/// Fit a box `logical` pixels across to its free polygon, once its points
/// have been dragged: the outline's bounds become the box. The box is what is
/// clicked, laid out and resized, so a point left outside it would be drawn
/// where no click reaches it and the layout makes no room for it.
///
/// The points are moved so the outline stays exactly where it is on screen,
/// and the shape's `size` becomes the outline's bounds, so the points stretch
/// to the new box by the same amount they did to the old one. `None` when the
/// box already fits, or the shape is not a free polygon.
pub fn fit_box_to_outline(shape: &Shape2d, logical: Vec2) -> Option<OutlineFit> {
    if shape.kind != Shape2dKind::Polygon {
        return None;
    }
    let (lo, hi) = shape.bounds()?;
    let st = stretch(shape, logical);
    let size = (hi - lo) * st;
    if size.x < 1.0 || size.y < 1.0 {
        return None;
    }
    let mid = (lo + hi) * 0.5;
    let shift = Vec2::new(mid.x * st.x, -mid.y * st.y);
    if shift.length() < 0.01 && size.distance(logical) < 0.01 {
        return None;
    }
    let mut fitted = shape.clone();
    for p in &mut fitted.points {
        *p -= mid;
    }
    fitted.size = hi - lo;
    Some(OutlineFit { shape: fitted, size, shift })
}

/// The outline an element's markup describes: its `shape`, rounded by its
/// `border_radius` (the largest corner, as a shape rounds all four alike).
pub fn outline_from_markup(markup: &UiMarkup) -> Option<Shape2d> {
    let mut shape = outline_from_spec(markup.get("shape")?)?;
    if let Some(radius) = markup.get("border_radius").and_then(largest_px) {
        if !matches!(shape.kind, Shape2dKind::Ellipse | Shape2dKind::Polygon) {
            shape.corner_radius = radius;
        }
    }
    Some(shape)
}

/// The largest pixel length in a CSS-style list, `"8px 8px 0 0"`.
pub(crate) fn largest_px(value: &str) -> Option<f32> {
    value
        .split_whitespace()
        .filter_map(|t| t.trim_end_matches("px").parse::<f32>().ok())
        .reduce(f32::max)
}

/// A `shape="..."` value as an outline, in logical pixels.
pub fn outline_from_spec(spec: &str) -> Option<Shape2d> {
    let spec = spec.trim();
    if let Some(points) = polygon_body(spec) {
        return parse_points(points);
    }
    let base = Shape2d { size: Vec2::splat(REFERENCE), ..default() };
    let half = Vec2::splat(REFERENCE * 0.5);
    let shape = match ShapeKind::parse(spec)? {
        ShapeKind::Rect => Shape2d { kind: Shape2dKind::Rectangle, ..base },
        ShapeKind::Ellipse => Shape2d { kind: Shape2dKind::Ellipse, ..base },
        ShapeKind::Diamond => Shape2d { kind: Shape2dKind::RegularPolygon, sides: 4, ..base },
        ShapeKind::Polygon(sides) => Shape2d { kind: Shape2dKind::RegularPolygon, sides, ..base },
        ShapeKind::Star { points, inner } => {
            Shape2d { kind: Shape2dKind::Star, sides: points, star_depth: inner, ..base }
        }
        ShapeKind::Skew(degrees) => Shape2d { kind: Shape2dKind::Skew, skew: degrees, ..base },
        ShapeKind::Chamfer(cuts) => Shape2d { kind: Shape2dKind::Chamfer, chamfer: Vec4::from_array(cuts), ..base },
        // Markup's hexagon reaches the box's sides and its octagon cuts in by
        // a share of the box; neither is a regular polygon of the box's size,
        // so both come across as their corners, which stretch with the box
        // exactly as markup draws them.
        kind @ (ShapeKind::Hexagon { .. } | ShapeKind::Octagon) => Shape2d {
            kind: Shape2dKind::Polygon,
            points: kind.vertices(half).into_iter().map(|v| Vec2::new(v.x, -v.y)).collect(),
            ..base
        },
    };
    Some(shape)
}

/// The inside of `polygon(...)`, if `spec` is one.
fn polygon_body(spec: &str) -> Option<&str> {
    let lower = spec.get(..8)?;
    if !lower.eq_ignore_ascii_case("polygon(") {
        return None;
    }
    spec[8..].trim_end().strip_suffix(')')
}

fn parse_points(body: &str) -> Option<Shape2d> {
    let pct = |t: &str| t.trim().trim_end_matches('%').parse::<f32>().ok();
    let mut points = Vec::new();
    let mut curves = Vec::new();
    for part in body.split(',') {
        let tokens: Vec<&str> = part.split_whitespace().collect();
        let (Some(x), Some(y)) = (tokens.first().and_then(|t| pct(t)), tokens.get(1).and_then(|t| pct(t))) else {
            continue;
        };
        // From the box's top-left in percent, y down, to its centre, y up.
        points.push(Vec2::new(x - 50.0, 50.0 - y) * (REFERENCE / 100.0));
        let mode = match tokens.get(2).map(|t| t.to_ascii_lowercase()) {
            Some(m) if m == "auto" => PointMode::Auto,
            Some(m) if m == "smooth" => PointMode::Smooth,
            Some(m) if m == "corner" => PointMode::Corner,
            _ => PointMode::Sharp,
        };
        let handle = |i: usize| {
            let (x, y) = (tokens.get(i).and_then(|t| pct(t))?, tokens.get(i + 1).and_then(|t| pct(t))?);
            Some(Vec2::new(x, -y) * (REFERENCE / 100.0))
        };
        let (handle_in, handle_out) = match mode {
            PointMode::Smooth | PointMode::Corner => (handle(3).unwrap_or_default(), handle(5).unwrap_or_default()),
            _ => (Vec2::ZERO, Vec2::ZERO),
        };
        curves.push(PointCurve { mode, handle_in, handle_out });
    }
    if points.len() < 3 {
        return None;
    }
    // A list of sharp points needs no curves at all, as a shape drawn with
    // sharp points has none.
    if curves.iter().all(|c| c.mode == PointMode::Sharp) {
        curves.clear();
    }
    Some(Shape2d { kind: Shape2dKind::Polygon, size: Vec2::splat(REFERENCE), points, curves, ..default() })
}

/// An outline as a `shape="..."` value: a named kind where markup has one,
/// and its corners as `polygon(...)` otherwise.
pub fn spec_from_outline(shape: &Shape2d) -> String {
    let unturned = shape.angle.abs() < 0.001;
    match shape.kind {
        Shape2dKind::Rectangle => "rect".into(),
        Shape2dKind::Ellipse => "ellipse".into(),
        Shape2dKind::RegularPolygon if unturned && shape.sides == 4 => "diamond".into(),
        Shape2dKind::RegularPolygon if unturned => format!("polygon {}", shape.sides),
        Shape2dKind::Star if unturned => format!("star {} {}%", shape.sides, num(shape.star_depth * 100.0)),
        Shape2dKind::Skew => format!("skew {}deg", num(shape.skew)),
        Shape2dKind::Chamfer => {
            let c = shape.chamfer;
            format!("chamfer {}px {}px {}px {}px", num(c.x), num(c.y), num(c.z), num(c.w))
        }
        Shape2dKind::Polygon => points_spec(shape),
        // A turned polygon or star: its corners.
        _ => {
            let corners = Shape2d { kind: Shape2dKind::Polygon, points: shape.outline(), curves: Vec::new(), ..shape.clone() };
            points_spec(&corners)
        }
    }
}

fn points_spec(shape: &Shape2d) -> String {
    let size = shape.size.max(Vec2::splat(0.001));
    let pct = |v: Vec2| Vec2::new(v.x / size.x, -v.y / size.y) * 100.0;
    let parts: Vec<String> = shape
        .points
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let at = pct(*p) + Vec2::splat(50.0);
            let mut s = format!("{}% {}%", num(at.x), num(at.y));
            let c = shape.curve(i);
            match c.mode {
                PointMode::Sharp => {}
                PointMode::Auto => s.push_str(" auto"),
                PointMode::Smooth | PointMode::Corner => {
                    let (h_in, h_out) = (pct(c.handle_in), pct(c.handle_out));
                    let word = if c.mode == PointMode::Smooth { "smooth" } else { "corner" };
                    s.push_str(&format!(
                        " {word} {}% {}% {}% {}%",
                        num(h_in.x),
                        num(h_in.y),
                        num(h_out.x),
                        num(h_out.y)
                    ));
                }
            }
            s
        })
        .collect();
    format!("polygon({})", parts.join(", "))
}

/// A number as markup writes it: at most two decimals, no trailing zeros.
fn num(v: f32) -> String {
    let s = format!("{v:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clip_path_polygon_reads_as_points_about_the_centre() {
        let s = outline_from_spec("polygon(50% 0%, 100% 100%, 0% 100%)").unwrap();
        assert_eq!(s.kind, Shape2dKind::Polygon);
        assert_eq!(s.points, vec![Vec2::new(0.0, 50.0), Vec2::new(50.0, -50.0), Vec2::new(-50.0, -50.0)]);
        assert!(s.curves.is_empty());
    }

    #[test]
    fn a_polygon_with_curves_survives_a_round_trip() {
        let spec = "polygon(50% 0% auto, 100% 100% smooth -10% 0% 10% 0%, 0% 100%)";
        let s = outline_from_spec(spec).unwrap();
        assert_eq!(s.curve(0).mode, PointMode::Auto);
        assert_eq!(s.curve(1).mode, PointMode::Smooth);
        assert_eq!(s.curve(1).handle_out, Vec2::new(10.0, 0.0));
        assert_eq!(spec_from_outline(&s), spec);
    }

    #[test]
    fn named_kinds_go_out_as_they_came_in() {
        for spec in ["rect", "ellipse", "diamond", "polygon 5", "star 5 50%", "skew 14deg", "chamfer 12px 0px 12px 0px"] {
            let s = outline_from_spec(spec).unwrap();
            assert_eq!(spec_from_outline(&s), spec, "{spec}");
        }
    }

    #[test]
    fn a_hexagon_comes_in_as_markups_own_corners() {
        let s = outline_from_spec("hexagon").unwrap();
        assert_eq!(s.kind, Shape2dKind::Polygon);
        // Point up, reaching the box's top and sides.
        assert!(s.points.contains(&Vec2::new(0.0, 50.0)));
        assert!(s.points.iter().any(|p| (p.x - 50.0).abs() < 0.01));
    }

    #[test]
    fn the_box_radius_rounds_a_named_outline() {
        let mut m = UiMarkup::new("button");
        m.set("shape", "chamfer 8px");
        m.set("border_radius", "4px 6px 0 0");
        assert_eq!(outline_from_markup(&m).unwrap().corner_radius, 6.0);
    }

    #[test]
    fn a_polygon_stretches_from_the_size_it_was_drawn_at() {
        let s = outline_from_spec("polygon(50% 0%, 100% 100%, 0% 100%)").unwrap();
        assert_eq!(stretch(&s, Vec2::new(200.0, 50.0)), Vec2::new(2.0, 0.5));
    }

    #[test]
    fn a_point_dragged_out_of_the_box_grows_it_and_stays_put() {
        // Drawn at 100, shown in a 200 x 50 box: two pixels across per unit,
        // half a pixel up.
        let mut s = outline_from_spec("polygon(0% 0%, 100% 0%, 100% 100%, 0% 100%)").unwrap();
        let logical = Vec2::new(200.0, 50.0);
        // The top-right corner dragged 50 units to the right.
        s.points[1].x += 50.0;
        let fit = fit_box_to_outline(&s, logical).unwrap();
        assert_eq!(fit.size, Vec2::new(300.0, 50.0));
        // Grown to the right only: its centre moves half the growth.
        assert_eq!(fit.shift, Vec2::new(50.0, 0.0));
        // Every point is drawn where it was: old centre + point x stretch is
        // new centre + new point x the same stretch.
        let st = stretch(&fit.shape, fit.size);
        assert_eq!(st, stretch(&s, logical));
        for (old, new) in s.points.iter().zip(&fit.shape.points) {
            let before = Vec2::new(old.x, -old.y) * st;
            let after = fit.shift + Vec2::new(new.x, -new.y) * st;
            assert!(before.distance(after) < 0.001, "{before} vs {after}");
        }
    }

    #[test]
    fn an_outline_that_fills_its_box_needs_no_fit() {
        let s = outline_from_spec("hexagon").unwrap();
        assert_eq!(fit_box_to_outline(&s, Vec2::new(38.0, 42.0)), None);
        let rect = outline_from_spec("rect").unwrap();
        assert_eq!(fit_box_to_outline(&rect, Vec2::new(38.0, 42.0)), None);
    }
}
