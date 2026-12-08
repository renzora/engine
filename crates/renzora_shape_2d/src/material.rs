//! The material a shape is drawn with: its fill (a colour or gradient, times a
//! texture repeated in world units) and the colours of its stroke, glow and
//! shadow. See `shape2d.wesl` for how the layers are told apart, and why the
//! repeat is in the shader.

use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;
use bevy::sprite_render::{AlphaMode2d, Material2d};

use crate::style::GradientKind;
use crate::Shape2d;

pub const SHADER: &str = "embedded://renzora_shape_2d/shape2d.wesl";

#[derive(Clone, Copy, Debug, Default, ShaderType)]
pub struct ShapeParams {
    /// The fill colour, or where a gradient starts. sRGB, alpha straight: a
    /// gradient is blended in sRGB, as drawing programs blend one, so its
    /// middle is not washed out; the shader turns the result linear.
    pub color: Vec4,
    /// Where a gradient ends. sRGB, alpha straight.
    pub end_color: Vec4,
    /// Linear RGBA, alpha straight.
    pub stroke_color: Vec4,
    /// Linear RGBA, alpha straight.
    pub glow_color: Vec4,
    /// Linear RGBA, alpha straight.
    pub shadow_color: Vec4,
    /// In the shape's own frame: a linear gradient's start and end points
    /// (`xy`, `zw`), or a radial one's centre (`xy`) and radius (`z`).
    pub gradient: Vec4,
    /// `x`: the gradient's kind (0 none, 1 linear, 2 radial). `y`: opacity.
    pub settings: Vec4,
    /// `x`: the glow's size. `y`: the shadow's blur. `zw`: the shadow's
    /// offset.
    pub effects: Vec4,
}

impl ShapeParams {
    pub fn of(shape: &Shape2d) -> Self {
        let linear = |c: [f32; 4]| Color::srgba(c[0], c[1], c[2], c[3]).to_linear().to_vec4();
        let (lo, hi) = shape.bounds().unwrap_or_default();
        let (center, half) = ((lo + hi) * 0.5, (hi - lo) * 0.5);
        let (kind, gradient) = match shape.gradient.kind {
            GradientKind::None => (0.0, Vec4::ZERO),
            GradientKind::Linear => {
                // From one side of the bounds to the other along the angle,
                // so the end colours land on the shape's edges.
                let dir = Vec2::from_angle(shape.gradient.angle.to_radians());
                let reach = (half.x * dir.x).abs() + (half.y * dir.y).abs();
                let (a, b) = (center - dir * reach, center + dir * reach);
                (1.0, Vec4::new(a.x, a.y, b.x, b.y))
            }
            GradientKind::Radial => (2.0, Vec4::new(center.x, center.y, half.max_element().max(0.001), 0.0)),
        };
        Self {
            color: Vec4::from_array(shape.color),
            end_color: Vec4::from_array(shape.gradient.end_color),
            stroke_color: linear(shape.stroke.color),
            glow_color: linear(shape.glow.color),
            shadow_color: linear(shape.shadow.color),
            gradient,
            settings: Vec4::new(kind, shape.opacity.clamp(0.0, 1.0), 0.0, 0.0),
            effects: Vec4::new(
                shape.glow.size.max(0.0),
                shape.shadow.blur.max(0.0),
                shape.shadow.offset.x,
                shape.shadow.offset.y,
            ),
        }
    }
}

/// The most outline points the glow and shadow measure against.
pub const MAX_OUTLINE_POINTS: usize = 256;

/// The shape's outline, for the shader to measure each pixel's distance from
/// it. That is how the glow and the soft shadow fade.
///
/// They were first a band built along the outline, which folds over itself
/// wherever the outline turns sharply inward: a crack notch threw a bright
/// spike of doubled glow far out of the shape. A distance worked out per
/// pixel has nothing to fold. An outline longer than the array is thinned
/// evenly, which a glow, blurred over its size anyway, does not show.
#[derive(Clone, Copy, Debug, ShaderType)]
pub struct ShapeOutline {
    pub count: u32,
    /// Two points per entry: `xy` then `zw`.
    pub points: [Vec4; MAX_OUTLINE_POINTS / 2],
}

impl Default for ShapeOutline {
    fn default() -> Self {
        Self { count: 0, points: [Vec4::ZERO; MAX_OUTLINE_POINTS / 2] }
    }
}

impl ShapeOutline {
    pub fn of(outline: &[Vec2]) -> Self {
        let n = outline.len();
        let count = n.min(MAX_OUTLINE_POINTS);
        let mut out = Self { count: count as u32, ..default() };
        for k in 0..count {
            let p = outline[k * n / count];
            let v = &mut out.points[k / 2];
            if k % 2 == 0 {
                (v.x, v.y) = (p.x, p.y);
            } else {
                (v.z, v.w) = (p.x, p.y);
            }
        }
        out
    }
}

#[derive(Asset, TypePath, AsBindGroup, Clone, Debug, Default)]
pub struct ShapeMaterial {
    #[uniform(0)]
    pub params: ShapeParams,
    #[uniform(3)]
    pub outline: ShapeOutline,
    /// `None` binds Bevy's white fallback, so an untextured shape is its colour.
    #[texture(1)]
    #[sampler(2)]
    pub texture: Option<Handle<Image>>,
}

impl Material2d for ShapeMaterial {
    fn fragment_shader() -> ShaderRef {
        SHADER.into()
    }

    /// Always blended, never the opaque phase. Only the transparent 2D phase is
    /// sorted by the hierarchy's draw order (`renzora_engine::sprite_order`);
    /// an opaque shape would draw in its own phase, before every sprite and
    /// regardless of where it sits in the Hierarchy.
    fn alpha_mode(&self) -> AlphaMode2d {
        AlphaMode2d::Blend
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_linear_gradient_spans_the_shape_along_its_angle() {
        let mut s = Shape2d { size: Vec2::new(20.0, 10.0), ..default() };
        s.gradient.kind = GradientKind::Linear;
        s.gradient.angle = 90.0;
        let g = ShapeParams::of(&s).gradient;
        assert!((Vec2::new(g.x, g.y) - Vec2::new(0.0, -5.0)).length() < 1e-4);
        assert!((Vec2::new(g.z, g.w) - Vec2::new(0.0, 5.0)).length() < 1e-4);
        s.gradient.angle = 0.0;
        let g = ShapeParams::of(&s).gradient;
        assert!((g.x + 10.0).abs() < 1e-4 && (g.z - 10.0).abs() < 1e-4);
    }

    #[test]
    fn the_outline_is_packed_two_points_a_slot_and_thinned_when_long() {
        let square = [Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(1.0, 1.0)];
        let o = ShapeOutline::of(&square);
        assert_eq!(o.count, 3);
        assert_eq!(o.points[0], Vec4::new(0.0, 0.0, 1.0, 0.0));
        assert_eq!(o.points[1].truncate().truncate(), Vec2::new(1.0, 1.0));
        let long: Vec<Vec2> = (0..1000).map(|i| Vec2::new(i as f32, 0.0)).collect();
        let o = ShapeOutline::of(&long);
        assert_eq!(o.count as usize, MAX_OUTLINE_POINTS);
        // Spread evenly along it, reaching near the end.
        assert!(o.points[MAX_OUTLINE_POINTS / 2 - 1].z > 990.0);
    }

    #[test]
    fn a_radial_gradient_reaches_the_far_side() {
        let mut s = Shape2d { kind: crate::Shape2dKind::Ellipse, size: Vec2::splat(40.0), ..default() };
        s.gradient.kind = GradientKind::Radial;
        let p = ShapeParams::of(&s);
        assert_eq!(p.settings.x, 2.0);
        assert!((p.gradient.z - 20.0).abs() < 1e-3);
    }
}
