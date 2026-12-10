//! `shape="..."`: boxes that are not rectangles.
//!
//! bevy_ui draws every box as a rounded rectangle. Game UI wants hexagon icon
//! buttons, diamond badges, panels with cut corners and slanted tabs, often
//! with a gradient fill, a gradient frame and a coloured glow. A `shape` box
//! keeps its ordinary layout (size, padding, children) and its paint is held
//! in a [`BoxShape`], which the 2D shape renderer draws as the outline, fill,
//! frame, glow and drop shadow (see `game_ui::draw2d`).
//!
//! ## Attributes
//! - `shape="hexagon"` (point up), `"hexagon flat"`, `"diamond"`,
//!   `"octagon"`, `"chamfer 12px"` (every corner cut),
//!   `"chamfer 16px 0 16px 0"` (top-left, top-right, bottom-right,
//!   bottom-left), `"skew 14deg"` (a slanted tab; negative leans the other
//!   way), `"polygon 5"` (a regular polygon), `"star 5"` or `"star 5 40%"`
//!   (points, and how deep the notches go), `"ellipse"`, `"rect"` (a plain
//!   box, for the glow and gradient frame), and a free outline in CSS's
//!   clip-path form, `"polygon(50% 0%, 100% 100%, 0% 100%)"` (see
//!   `game_ui::element_shape`, which makes it the element's `Shape2d`).
//! - The box's own `background`, `gradient`, `border`, `border_color`,
//!   `border_radius` (rounds the shape's corners) and `shadow` are read as the
//!   shape's paint, so `hover:background` and `hover:border_color` keep
//!   working.
//! - `border_gradient="linear 90deg #A #B"`: a gradient frame.
//! - `glow="18px #8B5CF6"`: a soft light around the outline.
//! - On an `<image>`, the picture fills the shape (cropped to cover it), which
//!   is how a hexagon avatar is made.
//!
//! ## How it renders
//! The box's paint is drawn under its children by the 2D shape renderer,
//! reaching past the box as far as the glow and shadow go. Hit testing stays
//! the box's rectangle.

use bevy::prelude::*;

use super::decor::{parse_hex_color, GradientParts};

/// Most corners a shape has: an eight-pointed star.
const MAX_VERTS: usize = 16;
/// Most colour stops a fill or frame gradient keeps.
const MAX_STOPS: usize = 4;

/// The outline of a [`BoxShape`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ShapeKind {
    Rect,
    /// `flat` puts a flat edge on top instead of a point.
    Hexagon { flat: bool },
    Diamond,
    Octagon,
    /// Corner cuts in logical px: top-left, top-right, bottom-right,
    /// bottom-left.
    Chamfer([f32; 4]),
    /// A parallelogram leaning by this many degrees.
    Skew(f32),
    /// A regular polygon with this many sides (3 to 16), first corner on top.
    Polygon(u32),
    /// A star with this many points (3 to 8); `inner` is the notch depth as a
    /// share of the outer size.
    Star { points: u32, inner: f32 },
    /// The ellipse filling the box.
    Ellipse,
}

impl ShapeKind {
    /// Parse a `shape="..."` value. `None` for anything unrecognised, which
    /// the loader reports rather than drawing a plain box in silence.
    ///
    /// A free outline, `polygon(50% 0%, ...)`, parses as a plain box: its
    /// points become the element's `Shape2d` (see `game_ui::element_shape`),
    /// which is what draws them. Where nothing does (a canvas still drawn by
    /// bevy_ui) the box keeps the shape's paint and frame on a rectangle.
    pub fn parse(value: &str) -> Option<Self> {
        if value.trim_start().get(..8).is_some_and(|p| p.eq_ignore_ascii_case("polygon(")) {
            return Some(Self::Rect);
        }
        let mut tokens = value.split_whitespace();
        let kind = tokens.next()?.to_ascii_lowercase();
        let rest: Vec<&str> = tokens.collect();
        let px = |s: &str| s.trim_end_matches("px").parse::<f32>().ok();
        match kind.as_str() {
            "rect" | "box" => Some(Self::Rect),
            "ellipse" | "circle" => Some(Self::Ellipse),
            "hexagon" | "hex" => Some(Self::Hexagon {
                flat: rest.first().is_some_and(|t| t.eq_ignore_ascii_case("flat")),
            }),
            "diamond" | "rhombus" => Some(Self::Diamond),
            "octagon" => Some(Self::Octagon),
            "chamfer" | "cut" => {
                let cuts: Vec<f32> = rest.iter().filter_map(|t| px(t)).collect();
                let c = match cuts.as_slice() {
                    [a] => [*a; 4],
                    [a, b] => [*a, *b, *a, *b],
                    [a, b, c, d] => [*a, *b, *c, *d],
                    _ => return None,
                };
                Some(Self::Chamfer(c.map(|v| v.max(0.0))))
            }
            "skew" | "slant" => {
                let deg = rest
                    .first()
                    .map(|t| t.trim_end_matches("deg"))
                    .and_then(|t| t.parse::<f32>().ok())
                    .unwrap_or(12.0);
                Some(Self::Skew(deg.clamp(-60.0, 60.0)))
            }
            "polygon" | "ngon" => {
                let sides = rest.first().and_then(|t| t.parse::<u32>().ok()).unwrap_or(6);
                Some(Self::Polygon(sides.clamp(3, MAX_VERTS as u32)))
            }
            "star" => {
                let points = rest.first().and_then(|t| t.parse::<u32>().ok()).unwrap_or(5);
                let inner = rest
                    .get(1)
                    .and_then(|t| t.trim_end_matches('%').parse::<f32>().ok())
                    .map(|v| if v > 1.0 { v / 100.0 } else { v })
                    .unwrap_or(0.5);
                Some(Self::Star {
                    points: points.clamp(3, MAX_VERTS as u32 / 2),
                    inner: inner.clamp(0.1, 0.95),
                })
            }
            _ => None,
        }
    }

    /// The outline's corners, relative to the box centre, for a box with
    /// half-size `half`. Corners that land on top of each other are dropped:
    /// the outline's distance function divides by each edge's length.
    pub fn vertices(self, half: Vec2) -> Vec<Vec2> {
        let (w, h) = (half.x, half.y);
        let raw: Vec<Vec2> = match self {
            Self::Rect => vec![vec2(-w, -h), vec2(w, -h), vec2(w, h), vec2(-w, h)],
            Self::Hexagon { flat: false } => vec![
                vec2(0.0, -h),
                vec2(w, -h * 0.5),
                vec2(w, h * 0.5),
                vec2(0.0, h),
                vec2(-w, h * 0.5),
                vec2(-w, -h * 0.5),
            ],
            Self::Hexagon { flat: true } => vec![
                vec2(-w, 0.0),
                vec2(-w * 0.5, -h),
                vec2(w * 0.5, -h),
                vec2(w, 0.0),
                vec2(w * 0.5, h),
                vec2(-w * 0.5, h),
            ],
            Self::Diamond => vec![vec2(0.0, -h), vec2(w, 0.0), vec2(0.0, h), vec2(-w, 0.0)],
            Self::Octagon => {
                let c = w.min(h) * 0.29;
                Self::Chamfer([c; 4]).vertices(half)
            }
            Self::Chamfer([tl, tr, br, bl]) => {
                let lim = w.min(h);
                let (tl, tr, br, bl) = (tl.min(lim), tr.min(lim), br.min(lim), bl.min(lim));
                vec![
                    vec2(-w + tl, -h),
                    vec2(w - tr, -h),
                    vec2(w, -h + tr),
                    vec2(w, h - br),
                    vec2(w - br, h),
                    vec2(-w + bl, h),
                    vec2(-w, h - bl),
                    vec2(-w, -h + tl),
                ]
            }
            Self::Skew(deg) => {
                // The lean, capped so the top and bottom edges never cross.
                // Leaning right moves the top edge right; leaning left moves
                // the bottom edge right.
                let s = (deg.to_radians().tan() * h * 2.0).clamp(-w * 1.8, w * 1.8);
                let (top, bottom) = if s >= 0.0 { (s, 0.0) } else { (0.0, -s) };
                vec![
                    vec2(-w + top, -h),
                    vec2(w - bottom, -h),
                    vec2(w - top, h),
                    vec2(-w + bottom, h),
                ]
            }
            // As many corners as an outline keeps, which is round at any
            // size a box is drawn.
            Self::Ellipse => return Self::Polygon(MAX_VERTS as u32).vertices(half),
            // Corners on the ellipse that fits the box, starting at the top
            // and going clockwise (y points down).
            Self::Polygon(sides) => (0..sides)
                .map(|i| {
                    let a = std::f32::consts::TAU * i as f32 / sides as f32;
                    vec2(a.sin() * w, -a.cos() * h)
                })
                .collect(),
            Self::Star { points, inner } => (0..points * 2)
                .map(|i| {
                    let a = std::f32::consts::PI * i as f32 / points as f32;
                    let r = if i % 2 == 0 { 1.0 } else { inner };
                    vec2(a.sin() * w * r, -a.cos() * h * r)
                })
                .collect(),
        };
        let mut out: Vec<Vec2> = Vec::with_capacity(raw.len());
        for v in raw {
            if out.last().is_none_or(|l: &Vec2| l.distance(v) > 0.01) {
                out.push(v);
            }
        }
        if out.len() > 1 && out[0].distance(*out.last().unwrap()) <= 0.01 {
            out.pop();
        }
        out.truncate(MAX_VERTS);
        out
    }
}

/// A shape's fill or frame gradient: up to [`MAX_STOPS`] colours spaced
/// evenly, along a CSS angle or out from the centre.
#[derive(Clone, Debug, PartialEq)]
pub struct ShapeGradient {
    pub radial: bool,
    /// CSS convention: 0 points up, 90 right, 180 down.
    pub angle_deg: f32,
    pub stops: Vec<Color>,
}

impl From<GradientParts> for ShapeGradient {
    fn from(g: GradientParts) -> Self {
        let mut stops = g.stops;
        stops.truncate(MAX_STOPS);
        Self { radial: g.radial, angle_deg: g.angle_deg, stops }
    }
}

/// A box drawn as a shape. See the module docs for the attributes.
#[derive(Component, Clone, Debug)]
pub struct BoxShape {
    pub kind: ShapeKind,
    /// Corner rounding, logical px.
    pub round: f32,
    /// Solid fill. Wins over `gradient` while set, which is how
    /// `hover:background` lights up a gradient button.
    pub fill: Option<Color>,
    pub gradient: Option<ShapeGradient>,
    /// Frame width in logical px (the box's `border`).
    pub stroke_width: f32,
    pub stroke: Option<Color>,
    pub stroke_gradient: Option<ShapeGradient>,
    /// Glow reach (logical px) and colour.
    pub glow: Option<(f32, Color)>,
    /// Drop shadow: offset, blur (logical px) and colour.
    pub shadow: Option<(Vec2, f32, Color)>,
    /// A picture filling the shape, taken from the box's `ImageNode`.
    pub image: Option<Handle<Image>>,
    /// 0 to 1, from `opacity` and its fades. Applied to the whole shape, so
    /// a picture fades with it.
    pub opacity: f32,
}

/// Parse `glow="18px #8B5CF6"`: a reach and a colour, in either order.
pub fn parse_glow(value: &str) -> Option<(f32, Color)> {
    let mut reach = None;
    let mut color = None;
    for tok in value.split_whitespace() {
        if let Some(c) = parse_hex_color(tok) {
            color = Some(c);
        } else if let Ok(v) = tok.trim_end_matches("px").parse::<f32>() {
            reach = Some(v.max(0.0));
        }
    }
    Some((reach?, color.unwrap_or(Color::WHITE)))
}

/// Undo the shape on `entity`, so a scene UI node whose markup changed paints
/// from the new markup: the box is a plain box until the rebuild gives it a
/// new `BoxShape`.
pub(crate) fn forget(commands: &mut Commands, entity: Entity) {
    commands.entity(entity).remove::<BoxShape>();
}

/// Hand a new shaped box's own paint to its shape: the picture an `<image>`
/// shows fills the outline, and the box's colours, frame and shadow, which
/// the shape already holds, stop being drawn as a rectangle under it.
///
/// That matters where bevy_ui draws the canvas itself (see `draw2d`'s
/// `classify`), which knows nothing of the shape: the box is then drawn as
/// nothing rather than as a rectangle in the shape's colours. Drawn as 2D,
/// the box is painted from its `BoxShape` alone and the cleared components
/// were never read.
fn adopt_shaped_boxes(
    mut commands: Commands,
    mut boxes: Query<(Entity, &mut BoxShape, Option<&mut ImageNode>), Added<BoxShape>>,
) {
    for (entity, mut shape, image) in &mut boxes {
        if let Some(mut image) = image {
            // Kept, made invisible: the picture still sizes an `<image>` that
            // has no width of its own.
            if shape.image.is_none() {
                shape.image = Some(image.image.clone());
            }
            image.color = Color::NONE;
        }
        commands.entity(entity).insert((BackgroundColor(Color::NONE), BorderColor::all(Color::NONE)));
        commands.entity(entity).remove::<(BackgroundGradient, BorderGradient, BoxShadow)>();
    }
}

pub fn plugin(app: &mut App) {
    app.add_systems(
        PostUpdate,
        adopt_shaped_boxes.after(bevy::ui::UiSystems::Layout).run_if(any_with_component::<BoxShape>),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shape_values_parse() {
        assert_eq!(ShapeKind::parse("hexagon"), Some(ShapeKind::Hexagon { flat: false }));
        assert_eq!(ShapeKind::parse("hexagon flat"), Some(ShapeKind::Hexagon { flat: true }));
        assert_eq!(ShapeKind::parse("chamfer 12px"), Some(ShapeKind::Chamfer([12.0; 4])));
        assert_eq!(
            ShapeKind::parse("chamfer 16px 0 16px 0"),
            Some(ShapeKind::Chamfer([16.0, 0.0, 16.0, 0.0]))
        );
        assert_eq!(ShapeKind::parse("skew -10deg"), Some(ShapeKind::Skew(-10.0)));
        assert_eq!(ShapeKind::parse("polygon 5"), Some(ShapeKind::Polygon(5)));
        assert_eq!(
            ShapeKind::parse("star 6 40%"),
            Some(ShapeKind::Star { points: 6, inner: 0.4 })
        );
        assert_eq!(ShapeKind::parse("blob"), None);
        assert_eq!(ShapeKind::parse("chamfer"), None);
    }

    #[test]
    fn uncut_corners_do_not_leave_zero_length_edges() {
        let verts = ShapeKind::Chamfer([16.0, 0.0, 16.0, 0.0]).vertices(vec2(100.0, 40.0));
        assert_eq!(verts.len(), 6);
        for (i, v) in verts.iter().enumerate() {
            let next = verts[(i + 1) % verts.len()];
            assert!(v.distance(next) > 0.01, "{verts:?}");
        }
    }

    #[test]
    fn every_shape_stays_inside_its_box() {
        let half = vec2(60.0, 30.0);
        for kind in [
            ShapeKind::Rect,
            ShapeKind::Hexagon { flat: false },
            ShapeKind::Hexagon { flat: true },
            ShapeKind::Diamond,
            ShapeKind::Octagon,
            ShapeKind::Chamfer([10.0; 4]),
            ShapeKind::Skew(20.0),
            ShapeKind::Skew(-20.0),
            ShapeKind::Polygon(3),
            ShapeKind::Polygon(16),
            ShapeKind::Star { points: 5, inner: 0.5 },
            ShapeKind::Star { points: 8, inner: 0.4 },
        ] {
            let verts = kind.vertices(half);
            assert!(verts.len() >= 3 && verts.len() <= MAX_VERTS, "{kind:?}");
            for v in verts {
                assert!(v.x.abs() <= half.x + 0.01 && v.y.abs() <= half.y + 0.01, "{kind:?} {v}");
            }
        }
    }

    #[test]
    fn glow_parses_in_either_order() {
        let (r, _) = parse_glow("18px #8B5CF6").unwrap();
        assert_eq!(r, 18.0);
        let (r, _) = parse_glow("#8B5CF6 6").unwrap();
        assert_eq!(r, 6.0);
        assert!(parse_glow("#8B5CF6").is_none());
    }
}
