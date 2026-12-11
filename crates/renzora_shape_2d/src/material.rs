//! The material a shape is drawn with: its fill (a colour or gradient, times a
//! texture repeated in world units), its stroke, glow and shadows. See
//! `shape2d.wesl` for how they are drawn, and why the repeat is in the shader.

use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, BlendComponent, BlendFactor, BlendOperation, BlendState, RenderPipelineDescriptor, ShaderType,
    SpecializedMeshPipelineError,
};
use bevy::shader::ShaderRef;
use bevy::sprite_render::{AlphaMode2d, Material2d, Material2dKey, Material2dPipeline};

use crate::style::{GradientKind, ShapeBlend, ShapeGradient, StrokeAlign, MAX_GRADIENT_STOPS, MAX_SHADOWS};
use crate::Shape2d;

pub const SHADER: &str = "embedded://renzora_shape_2d/shape2d.wesl";

/// One gradient, packed for the shader.
#[derive(Clone, Copy, Debug, Default, ShaderType)]
pub struct GradientParams {
    /// The stops' colours, sRGB, alpha straight: a gradient is blended in
    /// sRGB, as drawing programs blend one, so its middle is not washed out;
    /// the shader turns the result linear.
    pub colors: [Vec4; MAX_GRADIENT_STOPS],
    /// The stops' positions, four to a slot.
    pub positions: [Vec4; MAX_GRADIENT_STOPS / 4],
    /// In the shape's own frame: a linear gradient's start and end points
    /// (`xy`, `zw`), a radial one's centre (`xy`) and radius (`z`), or a
    /// conic one's centre (`xy`) and starting angle in radians (`z`).
    pub geometry: Vec4,
    /// `x`: the kind (0 flat, 1 linear, 2 radial, 3 conic). `y`: how many
    /// stops.
    pub info: Vec4,
}

impl GradientParams {
    /// `gradient` across a shape bounded by `lo`..`hi`, starting at `start`
    /// (the colour a two-colour gradient begins with). A flat gradient is the
    /// one stop `start`.
    pub fn of(gradient: &ShapeGradient, start: [f32; 4], lo: Vec2, hi: Vec2) -> Self {
        let (center, half) = ((lo + hi) * 0.5, (hi - lo) * 0.5);
        let (kind, geometry) = match gradient.kind {
            GradientKind::None => (0.0, Vec4::ZERO),
            GradientKind::Linear => {
                // From one side of the bounds to the other along the angle,
                // so the end colours land on the shape's edges.
                let dir = Vec2::from_angle(gradient.angle.to_radians());
                let reach = (half.x * dir.x).abs() + (half.y * dir.y).abs();
                let (a, b) = (center - dir * reach, center + dir * reach);
                (1.0, Vec4::new(a.x, a.y, b.x, b.y))
            }
            GradientKind::Radial => (2.0, Vec4::new(center.x, center.y, half.max_element().max(0.001), 0.0)),
            GradientKind::Conic => (3.0, Vec4::new(center.x, center.y, gradient.angle.to_radians(), 0.0)),
        };
        let stops =
            if gradient.kind == GradientKind::None { vec![crate::GradientStop::new(start, 0.0)] } else { gradient.resolved_stops(start) };
        let mut out = Self { geometry, info: Vec4::new(kind, stops.len() as f32, 0.0, 0.0), ..default() };
        for (i, s) in stops.iter().enumerate() {
            out.colors[i] = Vec4::from_array(s.color);
            out.positions[i / 4][i % 4] = s.position;
        }
        out
    }
}

#[derive(Clone, Copy, Debug, Default, ShaderType)]
pub struct ShapeParams {
    pub fill: GradientParams,
    pub stroke: GradientParams,
    /// Linear RGBA, alpha straight.
    pub glow_color: Vec4,
    /// Linear RGBA, alpha straight, the first shadow drawn on top.
    pub shadow_colors: [Vec4; MAX_SHADOWS],
    /// Each shadow's offset (`xy`) and blur (`z`); `w` 1 for an inset one.
    pub shadow_geometry: [Vec4; MAX_SHADOWS],
    /// `x`: opacity. `y`: how many shadows. `z`: the glow's size (0 for
    /// none). `w`: 1 when the texture's colours are premultiplied
    /// ([`crate::ShapeTexturePremultiplied`]).
    pub settings: Vec4,
    /// Where the stroke's band runs, as distances from the outline (negative
    /// inside): from `x` to `y`. `z`: 1 when there is a stroke.
    pub stroke_band: Vec4,
    /// A dashed stroke: `x` the dash, `y` the gap (0 for a solid stroke),
    /// `z` 1 for round ends.
    pub stroke_dash: Vec4,
    /// A [`crate::ShapeBlend`]: `x` the mode the GPU blends with (Normal
    /// when the shader mixes it itself), which the shader shapes its output
    /// for; `y` the shape's own mode, mixed with a backdrop when it has one.
    pub blend: Vec4,
    /// A [`crate::ShapeClip`] rectangle in world units: `xy` its lower corner,
    /// `zw` its upper one. All zero (the default) is no clip, which the shader
    /// tells by `z` not being past `x`.
    pub clip: Vec4,
    /// `x`: the clip rectangle's corner radius ([`crate::ShapeClipRadius`]),
    /// in world units; 0 for square corners.
    pub clip_round: Vec4,
    /// A [`crate::ShapeFilter`]: `x` saturation, `y` brightness, `z` 1 when
    /// there is one (all zero, the default, is none).
    pub colour_filter: Vec4,
    /// A [`crate::ShapeBackdrop`]: `x` 1 when there is one, `y` its blur in
    /// the camera's pixels, `z` and `w` its filter's saturation and
    /// brightness.
    pub backdrop: Vec4,
    /// A [`crate::ShapeTextureRegion`]: where a repeat starts in the texture
    /// (`xy`) and ends (`zw`). The whole texture, `(0, 0, 1, 1)`, without one.
    pub texture_region: Vec4,
    /// A nine-slice's borders in world units, left, top, right, bottom.
    pub slice_border: Vec4,
    /// The same borders as a share of the region.
    pub slice_border_uv: Vec4,
    /// How long one copy of the edges (`xy`) and the middle (`zw`) is, in
    /// world units; 0 stretches.
    pub slice_repeat: Vec4,
    /// One repeat of the texture in world units (`xy`, the shape's
    /// `texture_size`); `z` is 1 when the region is sliced.
    pub slice_tile: Vec4,
}

impl ShapeParams {
    pub fn of(shape: &Shape2d) -> Self {
        let linear = |c: [f32; 4]| Color::srgba(c[0], c[1], c[2], c[3]).to_linear().to_vec4();
        let (lo, hi) = shape.bounds().unwrap_or_default();
        let mut out = Self {
            fill: GradientParams::of(&shape.gradient, shape.color, lo, hi),
            stroke: GradientParams::of(&shape.stroke.gradient, shape.stroke.color, lo, hi),
            glow_color: linear(shape.glow.color),
            // All zero would squeeze the texture to its corner texel.
            texture_region: Vec4::new(0.0, 0.0, 1.0, 1.0),
            ..default()
        };
        let mut count = 0;
        for (i, s) in shape.shadows().enumerate() {
            out.shadow_colors[i] = linear(s.color);
            out.shadow_geometry[i] = Vec4::new(s.offset.x, s.offset.y, s.blur.max(0.0), if s.inset { 1.0 } else { 0.0 });
            count = i + 1;
        }
        let glow = if shape.glow.enabled { shape.glow.size.max(0.0) } else { 0.0 };
        out.settings = Vec4::new(shape.opacity.clamp(0.0, 1.0), count as f32, glow, 0.0);
        let stroke = &shape.stroke;
        if stroke.enabled && stroke.width > 0.0 {
            let w = stroke.width;
            let (inner, outer) = match stroke.align {
                StrokeAlign::Inside => (-w, 0.0),
                StrokeAlign::Center => (-w * 0.5, w * 0.5),
                StrokeAlign::Outside => (0.0, w),
            };
            out.stroke_band = Vec4::new(inner, outer, 1.0, 0.0);
            if stroke.is_dashed() {
                out.stroke_dash = Vec4::new(stroke.dash, stroke.gap, if stroke.round_dashes { 1.0 } else { 0.0 }, 0.0);
            }
        }
        out
    }

    /// Show only `region` of the texture in each repeat, sliced if it says so.
    /// `tile` is the shape's `texture_size`, one repeat in world units.
    pub fn set_region(&mut self, region: &crate::ShapeTextureRegion, tile: Vec2) {
        self.texture_region = Vec4::new(region.uv_start.x, region.uv_start.y, region.uv_end.x, region.uv_end.y);
        if let Some(slice) = region.slice {
            self.slice_border = slice.border.max(Vec4::ZERO);
            self.slice_border_uv = slice.border_uv.clamp(Vec4::ZERO, Vec4::ONE);
            self.slice_repeat = Vec4::new(
                slice.sides_repeat.x,
                slice.sides_repeat.y,
                slice.center_repeat.x,
                slice.center_repeat.y,
            )
            .max(Vec4::ZERO);
            let tile = tile.abs().max(Vec2::splat(0.001));
            self.slice_tile = Vec4::new(tile.x, tile.y, 1.0, 0.0);
        }
    }
}

/// The most outline points the shader measures against. A shape whose
/// outline fits is drawn as one quad whose every pixel is shaded from its
/// distance to the outline; a longer one (a large hand-drawn hill) keeps a
/// triangulated fill instead, and its glow and shadows measure against the
/// outline thinned to this many points.
pub const MAX_OUTLINE_POINTS: usize = 256;

/// The shape's outline, for the shader to measure each pixel's distance from
/// it. That is how the edge is smoothed, the stroke placed and the glow and
/// soft shadows faded.
///
/// The glow was first a band built along the outline, which folds over itself
/// wherever the outline turns sharply inward: a crack notch threw a bright
/// spike of doubled glow far out of the shape. A distance worked out per
/// pixel has nothing to fold.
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

/// The mode the GPU blends a shape with. A shape with a backdrop mixes with
/// it in the shader and lays the result down normally; a mode the GPU cannot
/// do without reading the colour behind is drawn normally.
pub(crate) fn hardware_blend(blend: ShapeBlend, backdrop: bool) -> ShapeBlend {
    if backdrop || !blend.by_hardware() {
        ShapeBlend::Normal
    } else {
        blend
    }
}

/// The GPU blend for `blend`, given what the shader writes for it (see the
/// end of `shape2d.wesl`). Alpha is left as it was for every mode but
/// Normal: they change the colour under them, not how much is covered, so a
/// glow added over a clear UI canvas stays colour with no coverage and is
/// added onto the game when the canvas is laid over it.
fn blend_state(blend: ShapeBlend) -> BlendState {
    let keep = BlendComponent { src_factor: BlendFactor::Zero, dst_factor: BlendFactor::One, operation: BlendOperation::Add };
    let color = |src_factor, dst_factor, operation| BlendComponent { src_factor, dst_factor, operation };
    let color = match blend {
        ShapeBlend::Add => color(BlendFactor::One, BlendFactor::One, BlendOperation::Add),
        ShapeBlend::Multiply => color(BlendFactor::Dst, BlendFactor::Zero, BlendOperation::Add),
        ShapeBlend::Screen => color(BlendFactor::OneMinusDst, BlendFactor::One, BlendOperation::Add),
        ShapeBlend::Darken => color(BlendFactor::One, BlendFactor::One, BlendOperation::Min),
        ShapeBlend::Lighten => color(BlendFactor::One, BlendFactor::One, BlendOperation::Max),
        _ => return BlendState::ALPHA_BLENDING,
    };
    BlendState { color, alpha: keep }
}

/// What picks a 2D shape's pipeline: its GPU blend.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ShapeMaterialKey {
    pub blend: ShapeBlend,
}

impl From<&ShapeMaterial> for ShapeMaterialKey {
    fn from(material: &ShapeMaterial) -> Self {
        Self { blend: material.blend }
    }
}

#[derive(Asset, TypePath, AsBindGroup, Clone, Debug, Default)]
#[bind_group_data(ShapeMaterialKey)]
pub struct ShapeMaterial {
    #[uniform(0)]
    pub params: ShapeParams,
    #[uniform(3)]
    pub outline: ShapeOutline,
    /// A [`crate::ShapeClipOutline`] mask, in the clip's units; no points for
    /// none.
    #[uniform(4)]
    pub clip_outline: ShapeOutline,
    /// `None` binds Bevy's white fallback, so an untextured shape is its colour.
    #[texture(1)]
    #[sampler(2)]
    pub texture: Option<Handle<Image>>,
    /// A [`crate::ShapeBackdrop`]'s blurred picture; the fallback, unread,
    /// without one.
    #[texture(5)]
    #[sampler(6)]
    pub backdrop: Option<Handle<Image>>,
    /// The GPU blend, from [`hardware_blend`].
    pub blend: ShapeBlend,
}

impl Material2d for ShapeMaterial {
    fn fragment_shader() -> ShaderRef {
        SHADER.into()
    }

    fn specialize(
        _pipeline: &Material2dPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &bevy::mesh::MeshVertexBufferLayoutRef,
        key: Material2dKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if key.bind_group_data.blend != ShapeBlend::Normal {
            let state = blend_state(key.bind_group_data.blend);
            if let Some(fragment) = descriptor.fragment.as_mut() {
                for target in fragment.targets.iter_mut().flatten() {
                    target.blend = Some(state);
                }
            }
        }
        Ok(())
    }

    /// Always blended, never the opaque phase. Only the transparent 2D phase is
    /// sorted by the hierarchy's draw order (`renzora_engine::sprite_order`);
    /// an opaque shape would draw in its own phase, before every sprite and
    /// regardless of where it sits in the Hierarchy. The smoothed edge needs
    /// blending anyway.
    fn alpha_mode(&self) -> AlphaMode2d {
        AlphaMode2d::Blend
    }
}

#[cfg(feature = "render_3d")]
pub use three::ShapeMaterial3d;

/// The same material for a shape drawn in the 3D scene ([`crate::ShapeIn3d`]):
/// the same bindings and the same shader, which `SHAPE_3D` switches onto the
/// 3D mesh pipeline's inputs.
///
/// A type of its own rather than [`ShapeMaterial`] implementing both material
/// traits: each trait prepares a GPU copy of every asset of its type, so one
/// type for both would give every 2D shape a 3D bind group it never draws
/// with, and every 3D one a 2D group.
#[cfg(feature = "render_3d")]
mod three {
    use super::*;
    use bevy::mesh::MeshVertexBufferLayoutRef;
    use bevy::pbr::{Material, MaterialPipeline, MaterialPipelineKey};
    use bevy::render::render_resource::{RenderPipelineDescriptor, SpecializedMeshPipelineError};

    #[derive(Asset, TypePath, AsBindGroup, Clone, Debug, Default)]
    #[bind_group_data(ShapeMaterial3dKey)]
    pub struct ShapeMaterial3d {
        #[uniform(0)]
        pub params: ShapeParams,
        #[uniform(3)]
        pub outline: ShapeOutline,
        #[uniform(4)]
        pub clip_outline: ShapeOutline,
        #[texture(1)]
        #[sampler(2)]
        pub texture: Option<Handle<Image>>,
        /// Bound because the shader declares it; a shape in 3D never has a
        /// backdrop.
        #[texture(5)]
        #[sampler(6)]
        pub backdrop: Option<Handle<Image>>,
        /// [`crate::ShapeIn3d::sort_bias`].
        pub sort_bias: f32,
        /// [`crate::ShapeIn3d::lit`].
        pub lit: bool,
    }

    /// What picks a 3D shape's pipeline: lit or not is a shader variant.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct ShapeMaterial3dKey {
        pub lit: bool,
    }

    impl From<&ShapeMaterial3d> for ShapeMaterial3dKey {
        fn from(material: &ShapeMaterial3d) -> Self {
            Self { lit: material.lit }
        }
    }

    impl ShapeMaterial3d {
        pub fn new(flat: ShapeMaterial, sort_bias: f32, lit: bool) -> Self {
            let ShapeMaterial { mut params, outline, clip_outline, texture, .. } = flat;
            params.backdrop = Vec4::ZERO;
            // Drawn normally in 3D (see `ShapeBlend`).
            params.blend = Vec4::ZERO;
            Self { params, outline, clip_outline, texture, backdrop: None, sort_bias, lit }
        }
    }

    impl Material for ShapeMaterial3d {
        fn fragment_shader() -> ShaderRef {
            SHADER.into()
        }

        /// Blended for the smoothed edge, as in 2D. A premultiplied picture
        /// (`settings.w`) is blended premultiplied: what a camera drew with
        /// additive light over a clear picture is colour with no coverage,
        /// which straight alpha cannot hold, so a glow or a spark would be
        /// thrown away as clear.
        fn alpha_mode(&self) -> AlphaMode {
            if self.params.settings.w > 0.5 {
                AlphaMode::Premultiplied
            } else {
                AlphaMode::Blend
            }
        }

        fn depth_bias(&self) -> f32 {
            self.sort_bias
        }

        /// A shape is a flat card with see-through edges: it has no depth of
        /// its own to give a prepass, and a shadow of the whole quad would be
        /// a dark rectangle.
        fn enable_prepass() -> bool {
            false
        }

        fn enable_shadows() -> bool {
            false
        }

        fn specialize(
            _pipeline: &MaterialPipeline,
            descriptor: &mut RenderPipelineDescriptor,
            _layout: &MeshVertexBufferLayoutRef,
            key: MaterialPipelineKey<Self>,
        ) -> Result<(), SpecializedMeshPipelineError> {
            if let Some(fragment) = descriptor.fragment.as_mut() {
                fragment.shader_defs.push("SHAPE_3D".into());
                if key.bind_group_data.lit {
                    fragment.shader_defs.push("SHAPE_LIT".into());
                }
            }
            // Seen from behind as well, like a sign's back.
            descriptor.primitive.cull_mode = None;
            // Blended, yet writing depth. A blended mesh normally writes none,
            // and is ordered against the scene's other see-through things by
            // its sort distance alone: the editor's floor grid passes through
            // a sign's centre and sorts from about the same point, so it drew
            // over the sign or under it by turns as the camera moved, and
            // showed through it. Written depth hides whatever is behind the
            // shape, whichever is drawn first. The shader discards what it
            // leaves wholly clear, so only the shape itself hides anything.
            if let Some(depth) = descriptor.depth_stencil.as_mut() {
                depth.depth_write_enabled = Some(true);
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::GradientStop;

    #[test]
    fn a_linear_gradient_spans_the_shape_along_its_angle() {
        let mut s = Shape2d { size: Vec2::new(20.0, 10.0), ..default() };
        s.gradient.kind = GradientKind::Linear;
        s.gradient.angle = 90.0;
        let g = ShapeParams::of(&s).fill.geometry;
        assert!((Vec2::new(g.x, g.y) - Vec2::new(0.0, -5.0)).length() < 1e-4);
        assert!((Vec2::new(g.z, g.w) - Vec2::new(0.0, 5.0)).length() < 1e-4);
        s.gradient.angle = 0.0;
        let g = ShapeParams::of(&s).fill.geometry;
        assert!((g.x + 10.0).abs() < 1e-4 && (g.z - 10.0).abs() < 1e-4);
    }

    /// A camera's premultiplied picture keeps the light it holds with no
    /// coverage only if the sign blends it premultiplied.
    #[cfg(feature = "render_3d")]
    #[test]
    fn a_premultiplied_picture_in_3d_is_blended_premultiplied() {
        use bevy::pbr::Material;
        let mut m = ShapeMaterial3d::default();
        assert_eq!(m.alpha_mode(), AlphaMode::Blend);
        m.params.settings.w = 1.0;
        assert_eq!(m.alpha_mode(), AlphaMode::Premultiplied);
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
        assert_eq!(p.fill.info.x, 2.0);
        assert!((p.fill.geometry.z - 20.0).abs() < 1e-3);
    }

    #[test]
    fn a_flat_fill_is_one_stop_of_its_colour_and_stops_pack_four_a_slot() {
        let s = Shape2d { color: [0.5, 0.25, 1.0, 1.0], ..default() };
        let p = ShapeParams::of(&s);
        assert_eq!(p.fill.info, Vec4::new(0.0, 1.0, 0.0, 0.0));
        assert_eq!(p.fill.colors[0], Vec4::new(0.5, 0.25, 1.0, 1.0));

        let mut s = Shape2d::default();
        s.gradient.kind = GradientKind::Linear;
        s.gradient.stops = (0..6).map(|i| GradientStop::new([1.0; 4], i as f32 * 0.2)).collect();
        let p = ShapeParams::of(&s);
        assert_eq!(p.fill.info.y, 6.0);
        assert!((p.fill.positions[1].y - 1.0).abs() < 1e-6, "the sixth stop is the second in the second slot");
    }

    #[test]
    fn shadows_after_the_first_are_drawn_and_capped() {
        let mut s = Shape2d::default();
        s.shadow.enabled = true;
        s.more_shadows = vec![crate::ShapeShadow { enabled: true, blur: 30.0, ..default() }; 6];
        let p = ShapeParams::of(&s);
        assert_eq!(p.settings.y as usize, MAX_SHADOWS);
        assert_eq!(p.shadow_geometry[1].z, 30.0);
    }

    #[test]
    fn blend_modes_are_numbered_as_the_shader_reads_them() {
        let shader = include_str!("shape2d.wesl");
        for mode in ShapeBlend::ALL.into_iter().skip(1) {
            let name = format!("const BLEND_{}: u32 = {}u;", mode.label().to_uppercase(), mode.index());
            assert!(shader.contains(&name), "the shader has no `{name}`");
        }
    }

    #[test]
    fn a_blend_goes_to_the_gpu_unless_the_shader_mixes_it() {
        assert_eq!(hardware_blend(ShapeBlend::Multiply, false), ShapeBlend::Multiply);
        // Mixed with the backdrop in the shader, then laid down normally.
        assert_eq!(hardware_blend(ShapeBlend::Multiply, true), ShapeBlend::Normal);
        // The GPU cannot do overlay without reading the colour behind.
        assert_eq!(hardware_blend(ShapeBlend::Overlay, false), ShapeBlend::Normal);
        // Coverage is kept for every mode but Normal.
        let multiply = blend_state(ShapeBlend::Multiply);
        assert_eq!((multiply.color.src_factor, multiply.alpha.dst_factor), (BlendFactor::Dst, BlendFactor::One));
        assert_eq!(blend_state(ShapeBlend::Normal), BlendState::ALPHA_BLENDING);
    }

    #[test]
    fn a_dashed_stroke_tells_the_shader_its_pattern_and_a_solid_one_none() {
        let mut s = Shape2d::default();
        s.stroke = crate::ShapeStroke { enabled: true, width: 4.0, dash: 12.0, gap: 6.0, ..default() };
        assert_eq!(ShapeParams::of(&s).stroke_dash, Vec4::new(12.0, 6.0, 0.0, 0.0));
        // Dots: no dash, round ends.
        s.stroke.dash = 0.0;
        s.stroke.round_dashes = true;
        assert_eq!(ShapeParams::of(&s).stroke_dash, Vec4::new(0.0, 6.0, 1.0, 0.0));
        s.stroke.gap = 0.0;
        assert_eq!(ShapeParams::of(&s).stroke_dash, Vec4::ZERO, "no gap is a solid line");
    }

    #[test]
    fn an_inset_shadow_is_marked_for_the_shader_and_reaches_nothing_outside() {
        let mut s = Shape2d::default();
        s.shadow = crate::ShapeShadow { enabled: true, offset: Vec2::new(0.0, -4.0), blur: 10.0, inset: true, ..default() };
        let p = ShapeParams::of(&s);
        assert_eq!(p.shadow_geometry[0], Vec4::new(0.0, -4.0, 10.0, 1.0));
        assert_eq!(s.reach(), Vec2::ZERO, "an inset shadow stays inside the outline");
        s.shadow.inset = false;
        assert_eq!(ShapeParams::of(&s).shadow_geometry[0].w, 0.0);
        assert_eq!(s.reach(), Vec2::new(10.0, 14.0));
    }

    #[test]
    fn a_shape_samples_its_whole_texture_unless_a_region_narrows_it() {
        let s = Shape2d::default();
        let mut p = ShapeParams::of(&s);
        assert_eq!(p.texture_region, Vec4::new(0.0, 0.0, 1.0, 1.0));
        assert_eq!(p.slice_tile.z, 0.0, "not sliced");

        let flipped = crate::ShapeTextureRegion { uv_start: Vec2::new(0.5, 0.0), uv_end: Vec2::new(0.25, 1.0), slice: None };
        p.set_region(&flipped, s.texture_size);
        assert_eq!(p.texture_region, Vec4::new(0.5, 0.0, 0.25, 1.0));

        let slice = crate::ShapeSlice {
            border: Vec4::splat(8.0),
            border_uv: Vec4::splat(0.25),
            sides_repeat: Vec2::ZERO,
            center_repeat: Vec2::splat(16.0),
        };
        p.set_region(&crate::ShapeTextureRegion { slice: Some(slice), ..default() }, Vec2::new(200.0, 50.0));
        assert_eq!(p.slice_tile, Vec4::new(200.0, 50.0, 1.0, 0.0));
        assert_eq!(p.slice_repeat, Vec4::new(0.0, 0.0, 16.0, 16.0));
    }

    #[test]
    fn a_centred_stroke_straddles_the_outline() {
        let mut s = Shape2d::default();
        s.stroke.enabled = true;
        s.stroke.width = 4.0;
        assert_eq!(ShapeParams::of(&s).stroke_band, Vec4::new(-2.0, 2.0, 1.0, 0.0));
        s.stroke.enabled = false;
        assert_eq!(ShapeParams::of(&s).stroke_band.z, 0.0);
    }
}
