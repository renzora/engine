// A 2D shape: its fill (a colour or gradient, times its texture repeated across
// the shape in world units), and the stroke, glow and drop shadow round it.
//
// All of them are one mesh (see `mesh.rs`). Each vertex's colour is data, not
// a colour: `xy` the point in the shape's own frame, `z` which layer it belongs
// to. The mesh always has vertex colours, so `VERTEX_COLORS` is always set.
//
// The glow and the shadow are rectangles; what shapes them is each pixel's
// distance from the outline, measured here against the outline's points.
//
// The repeat is done here, with fract, and not by the sampler's address mode.
// A shape's texture is often the same image a sprite draws, and the asset
// server hands both the one image, so one sampler: the project's 2D filter with
// clamped edges, which `renzora_runtime::sprite_filter` keeps on every sprite
// image. A repeating sampler would have to fight that. The gradients are taken
// from the unwrapped coordinates so the seam where fract jumps back to 0 does
// not pick a tiny mip and flash a line.
//
// The output side (tonemapping, sRGB and Oklab output) is Bevy's own
// ColorMaterial's, so a shape in the default colour matches a sprite tinted the
// same.

import bevy_sprite_render::mesh2d::vertex_output::VertexOutput;
import bevy_sprite_render::mesh2d::view_bindings::view;

@if(TONEMAP_IN_SHADER)
import bevy_core_pipeline::tonemapping;
@if(SRGB_OUTPUT)
import bevy_render::color_operations::linear_to_srgb;
@if(OKLAB_OUTPUT)
import bevy_render::color_operations::linear_rgb_to_oklab;

struct ShapeParams {
    color: vec4<f32>,
    end_color: vec4<f32>,
    stroke_color: vec4<f32>,
    glow_color: vec4<f32>,
    shadow_color: vec4<f32>,
    gradient: vec4<f32>,
    settings: vec4<f32>,
    effects: vec4<f32>,
};

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> params: ShapeParams;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var shape_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var shape_sampler: sampler;

struct ShapeOutline {
    count: u32,
    // Two points per entry: `xy` then `zw`.
    points: array<vec4<f32>, 128>,
};

@group(constants::MATERIAL_BIND_GROUP) @binding(3) var<uniform> outline: ShapeOutline;

fn outline_point(i: u32) -> vec2<f32> {
    let v = outline.points[i / 2u];
    return select(v.zw, v.xy, i % 2u == 0u);
}

// How far `p` is from the outline: positive outside, negative inside.
fn outline_distance(p: vec2<f32>) -> f32 {
    let count = outline.count;
    var best = 1e20;
    var inside = false;
    for (var i = 0u; i < count; i++) {
        let a = outline_point(i);
        let b = outline_point((i + 1u) % count);
        let ab = b - a;
        let h = clamp(dot(p - a, ab) / max(dot(ab, ab), 1e-12), 0.0, 1.0);
        let off = p - a - ab * h;
        best = min(best, dot(off, off));
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
    }
    let d = sqrt(best);
    return select(d, -d, inside);
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(high, low, c <= vec3<f32>(0.04045));
}

// The fill's colour at `p`, in the shape's frame: flat, or blended in sRGB
// between the two gradient colours, then made linear.
fn fill_color(p: vec2<f32>) -> vec4<f32> {
    let kind = u32(params.settings.x + 0.5);
    var c = params.color;
    if kind == 1u {
        let a = params.gradient.xy;
        let d = params.gradient.zw - a;
        let t = clamp(dot(p - a, d) / max(dot(d, d), 1e-6), 0.0, 1.0);
        c = mix(params.color, params.end_color, t);
    } else if kind == 2u {
        let t = clamp(length(p - params.gradient.xy) / params.gradient.z, 0.0, 1.0);
        c = mix(params.color, params.end_color, t);
    }
    return vec4<f32>(srgb_to_linear(c.rgb), c.a);
}

// How strong a glow or soft shadow is `t` of the way out: a bell that starts
// full at the outline and reaches exactly nothing at the outer edge, so the
// ring never shows a hard rim.
fn falloff(t: f32) -> f32 {
    let e = exp(-4.0);
    return clamp((exp(-4.0 * t * t) - e) / (1.0 - e), 0.0, 1.0);
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let uv = in.uv;
    // Sampled before choosing a layer: the screen-space gradients need every
    // pixel of the quad to take the same path.
    let texel = textureSampleGrad(shape_texture, shape_sampler, fract(uv), dpdx(uv), dpdy(uv));
    let data = in.color;
    let layer = u32(data.z + 0.5);

    var color: vec4<f32>;
    if layer == 0u {
        color = fill_color(data.xy) * texel;
    } else if layer == 1u {
        color = params.stroke_color;
    } else if layer == 2u {
        // Only outside: the fill covers the inside, and a see-through fill
        // should not show glow behind it.
        let d = outline_distance(data.xy);
        color = params.glow_color;
        color.a *= select(falloff(d / max(params.effects.x, 1e-4)), 0.0, d <= 0.0);
    } else {
        // Solid under the moved shape, fading over the blur round it.
        let d = outline_distance(data.xy - params.effects.zw);
        color = params.shadow_color;
        let blur = params.effects.y;
        color.a *= select(select(0.0, falloff(d / blur), blur > 0.0), 1.0, d <= 0.0);
    }
    color.a *= params.settings.y;

@if(TONEMAP_IN_SHADER)
    color = tonemapping::tone_mapping(color, view.color_grading);
@if(SRGB_OUTPUT)
    color = vec4(linear_to_srgb(color.rgb), color.a);
@if(OKLAB_OUTPUT)
    color = vec4(linear_rgb_to_oklab(color.rgb), color.a);
    return color;
}
