//! `shape="..."`: boxes that are not rectangles.
//!
//! bevy_ui draws every box as a rounded rectangle. Game UI wants hexagon icon
//! buttons, diamond badges, panels with cut corners and slanted tabs, often
//! with a gradient fill, a gradient frame and a coloured glow. A `shape` box
//! keeps its ordinary layout (size, padding, children) and hands its paint to
//! [`BoxShapeMaterial`], an SDF shader that draws the outline, fill, frame,
//! glow and drop shadow in one pass.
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
//! The paint goes on a child node ([`ShapeLayer`]) that is stretched past the
//! box on every side by as far as the glow and shadow reach, and sits under
//! the box's other children. The box itself draws nothing. Hit testing stays
//! the box's rectangle.

use bevy::picking::Pickable;
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;
use bevy::ui_render::prelude::{MaterialNode, UiMaterial, UiMaterialPlugin};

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
            // As many corners as the shader takes, which is round at any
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

/// A gradient as the shape shader takes it: up to [`MAX_STOPS`] colours spaced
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
    /// 0 to 1, from `opacity` and its fades. Applied to the whole shape in
    /// the shader, so a picture fades with it.
    pub opacity: f32,
}

impl BoxShape {
    /// How far past the box the paint can reach, in logical px. The layer is
    /// stretched by this much on each side.
    pub fn reach(&self) -> f32 {
        let glow = self.glow.map_or(0.0, |(r, _)| r);
        let shadow = self
            .shadow
            .map_or(0.0, |(o, blur, _)| blur + o.x.abs().max(o.y.abs()));
        glow.max(shadow).ceil() + 2.0
    }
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

/// The child that carries a shape's paint. Points back at its box.
#[derive(Component)]
pub struct ShapeLayer {
    pub owner: Entity,
    /// How far past the box the layer was made to reach, in logical px. The
    /// shape is drawn inset by this much. It is kept here rather than taken
    /// from [`BoxShape::reach`] each frame because a hover glow changes that
    /// reach while the layer keeps its size: a box whose glow only shows on
    /// hover was drawn stretched over the room kept for the glow.
    pub reach: f32,
}

/// The layer entity of a box, so the box can find it again.
#[derive(Component)]
pub struct ShapeLayerOf(pub Entity);

/// Undo the shape on `entity`, so a scene UI node whose markup changed paints
/// from the new markup: the layer goes, and the box is a plain box until the
/// rebuild gives it a new `BoxShape`. `layer` is its [`ShapeLayerOf`], if any.
pub(crate) fn forget(commands: &mut Commands, entity: Entity, layer: Option<Entity>) {
    if let Some(layer) = layer {
        commands.entity(layer).try_despawn();
    }
    commands.entity(entity).remove::<(BoxShape, ShapeLayerOf)>();
}

#[derive(ShaderType, Debug, Clone, Copy, Default, PartialEq)]
pub struct BoxShapeParams {
    /// Corners in physical px from the centre, two per vec4.
    pub verts: [Vec4; MAX_VERTS / 2],
    /// x corner count, y rounding px, z frame width px, w 1 when an image fills.
    pub info: Vec4,
    pub fill: [Vec4; 4],
    /// x stop count, y angle (radians), z 1 for radial.
    pub fill_info: Vec4,
    pub stroke: [Vec4; 4],
    pub stroke_info: Vec4,
    pub glow: Vec4,
    /// x reach px.
    pub glow_info: Vec4,
    pub shadow: Vec4,
    /// xy offset px, z blur px.
    pub shadow_info: Vec4,
    /// Cover fit for the image: xy scale, zw offset, applied to the box's uv.
    pub image_uv: Vec4,
    /// xy the box's half-size in physical px.
    pub half: Vec4,
}

#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct BoxShapeMaterial {
    #[uniform(0)]
    pub params: BoxShapeParams,
    #[texture(1)]
    #[sampler(2)]
    pub image: Option<Handle<Image>>,
}

impl UiMaterial for BoxShapeMaterial {
    fn fragment_shader() -> ShaderRef {
        "embedded://renzora_ember/markup/shape.wesl".into()
    }
}

/// Pack a solid colour or a gradient into the shader's stop array. A solid
/// colour is one stop; nothing at all is zero stops, which draws nothing.
fn pack_paint(solid: Option<Color>, gradient: Option<&ShapeGradient>) -> ([Vec4; 4], Vec4) {
    let mut stops = [Vec4::ZERO; 4];
    let to_v = |c: Color| Vec4::from_array(c.to_linear().to_f32_array());
    if let Some(c) = solid {
        stops[0] = to_v(c);
        return (stops, Vec4::new(1.0, 0.0, 0.0, 0.0));
    }
    let Some(g) = gradient else {
        return (stops, Vec4::ZERO);
    };
    for (slot, c) in stops.iter_mut().zip(&g.stops) {
        *slot = to_v(*c);
    }
    let n = g.stops.len().min(MAX_STOPS) as f32;
    (stops, Vec4::new(n, g.angle_deg.to_radians(), if g.radial { 1.0 } else { 0.0 }, 0.0))
}

/// Work out the shader parameters for one box. `layer_size` is the layer's
/// physical size, `reach` how far (logical px) it was made to reach past the
/// box (see [`ShapeLayer::reach`]), and `scale` converts logical px to
/// physical.
pub fn shape_params(
    shape: &BoxShape,
    layer_size: Vec2,
    reach: f32,
    scale: f32,
    image_size: Option<Vec2>,
) -> BoxShapeParams {
    let pad = reach * scale;
    let round = shape.round.max(0.0) * scale;
    let half = (layer_size * 0.5 - Vec2::splat(pad)).max(Vec2::splat(1.0));
    // Rounding grows the outline outwards, so build it that much smaller and
    // the rounded shape still fills the box.
    let inner = (half - Vec2::splat(round)).max(Vec2::splat(0.5));
    let verts = shape.kind.vertices(inner);
    let mut packed = [Vec4::ZERO; MAX_VERTS / 2];
    for (i, v) in verts.iter().enumerate() {
        let slot = &mut packed[i / 2];
        if i % 2 == 0 {
            slot.x = v.x;
            slot.y = v.y;
        } else {
            slot.z = v.x;
            slot.w = v.y;
        }
    }

    let (fill, fill_info) = pack_paint(shape.fill, shape.gradient.as_ref());
    let stroke_width = if shape.stroke.is_some() || shape.stroke_gradient.is_some() {
        shape.stroke_width * scale
    } else {
        0.0
    };
    let (stroke, stroke_info) = pack_paint(
        if shape.stroke_gradient.is_some() { None } else { shape.stroke },
        shape.stroke_gradient.as_ref(),
    );
    let lin = |c: Color| Vec4::from_array(c.to_linear().to_f32_array());
    let (glow, glow_info) = match shape.glow {
        Some((r, c)) => (lin(c), Vec4::new(r * scale, 0.0, 0.0, 0.0)),
        None => (Vec4::ZERO, Vec4::ZERO),
    };
    let (shadow, shadow_info) = match shape.shadow {
        Some((o, blur, c)) => (lin(c), Vec4::new(o.x * scale, o.y * scale, blur * scale, 0.0)),
        None => (Vec4::ZERO, Vec4::ZERO),
    };

    // Cover fit: scale the picture up until it fills the box on both axes
    // and crop the overflow evenly.
    let has_image = shape.image.is_some();
    let image_uv = match image_size {
        Some(img) if img.x > 0.0 && img.y > 0.0 => {
            let box_aspect = half.x / half.y;
            let img_aspect = img.x / img.y;
            let (sx, sy) = if img_aspect > box_aspect {
                (box_aspect / img_aspect, 1.0)
            } else {
                (1.0, img_aspect / box_aspect)
            };
            Vec4::new(sx, sy, (1.0 - sx) * 0.5, (1.0 - sy) * 0.5)
        }
        _ => Vec4::new(1.0, 1.0, 0.0, 0.0),
    };

    BoxShapeParams {
        verts: packed,
        info: Vec4::new(verts.len() as f32, round, stroke_width, if has_image { 1.0 } else { 0.0 }),
        fill,
        fill_info,
        stroke,
        stroke_info,
        glow,
        glow_info,
        shadow,
        shadow_info,
        image_uv,
        half: Vec4::new(half.x, half.y, shape.opacity.clamp(0.0, 1.0), 0.0),
    }
}

/// Shaped boxes that have not been given their paint layer yet.
type NewShapedBoxes<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static mut BoxShape, &'static Node, Option<&'static mut ImageNode>),
    (Added<BoxShape>, Without<ShapeLayerOf>),
>;

/// Give every new shaped box its paint layer, and hide whatever the box would
/// have drawn itself: its colours, frame and picture now belong to the shape.
fn attach_shape_layers(
    mut commands: Commands,
    mut boxes: NewShapedBoxes,
    mut materials: ResMut<Assets<BoxShapeMaterial>>,
) {
    for (entity, mut shape, node, image) in &mut boxes {
        if let Some(mut image) = image {
            // Kept, made invisible: the picture still sizes an `<image>` that
            // has no width of its own.
            if shape.image.is_none() {
                shape.image = Some(image.image.clone());
            }
            image.color = Color::NONE;
        }
        // An absolutely placed child is measured from inside its parent's
        // border, so reach past the border as well as past the box.
        let reach = shape.reach();
        let side = |v: Val| match v {
            Val::Px(p) => p,
            _ => 0.0,
        };
        let handle = materials.add(BoxShapeMaterial {
            params: BoxShapeParams::default(),
            image: shape.image.clone(),
        });
        let layer = commands
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(-(reach + side(node.border.left))),
                    right: Val::Px(-(reach + side(node.border.right))),
                    top: Val::Px(-(reach + side(node.border.top))),
                    bottom: Val::Px(-(reach + side(node.border.bottom))),
                    ..default()
                },
                // Under the box's other children, which keep the default 0.
                ZIndex(-1),
                MaterialNode(handle),
                Pickable::IGNORE,
                ShapeLayer { owner: entity, reach },
                renzora_scene_api::HideInHierarchy,
                Name::new("shape-layer"),
            ))
            .id();
        commands.entity(entity).add_child(layer).insert((
            ShapeLayerOf(layer),
            BackgroundColor(Color::NONE),
            BorderColor::all(Color::NONE),
        ));
        commands.entity(entity).remove::<(BackgroundGradient, BorderGradient, BoxShadow)>();
    }
}

/// Keep each layer's material in step with its box: its size, the scale
/// factor, the paint (which hover changes) and the picture once it loads.
///
/// Compared before writing, since a write marks the material for re-upload
/// and most frames change nothing.
fn sync_shape_layers(
    layers: Query<(&ShapeLayer, &ComputedNode, &MaterialNode<BoxShapeMaterial>)>,
    boxes: Query<&BoxShape>,
    images: Res<Assets<Image>>,
    mut materials: ResMut<Assets<BoxShapeMaterial>>,
) {
    for (layer, computed, handle) in &layers {
        let Ok(shape) = boxes.get(layer.owner) else {
            continue;
        };
        let size = computed.size();
        if size.x <= 0.0 || size.y <= 0.0 {
            continue;
        }
        let scale = 1.0 / computed.inverse_scale_factor().max(1e-6);
        let image_size = shape
            .image
            .as_ref()
            .and_then(|h| images.get(h))
            .map(|img| img.size_f32());
        let params = shape_params(shape, size, layer.reach, scale, image_size);
        let unchanged = materials
            .get(&handle.0)
            .is_some_and(|m| m.params == params && m.image == shape.image);
        if unchanged {
            continue;
        }
        if let Some(mut m) = materials.get_mut(&handle.0) {
            m.params = params;
            m.image = shape.image.clone();
        }
    }
}

pub fn plugin(app: &mut App) {
    bevy::asset::embedded_asset!(app, "shape.wesl");
    app.add_plugins(UiMaterialPlugin::<BoxShapeMaterial>::default());
    app.add_systems(
        PostUpdate,
        (attach_shape_layers, sync_shape_layers)
            .chain()
            .after(bevy::ui::UiSystems::Layout)
            .run_if(any_with_component::<BoxShape>),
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
