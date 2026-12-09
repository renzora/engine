// A 2D shape: its fill (a colour or gradient, times its texture repeated across
// the shape in world units), and the stroke, glow and drop shadows round it.
//
// Each vertex's colour is data, not a colour: `xy` the point in the shape's own
// frame, `z` which layer it belongs to, `w` which shadow. The mesh always has
// vertex colours, so `VERTEX_COLORS` is always set. See `mesh.rs`.
//
// Almost every shape is one quad on layer 4: each pixel measures its signed
// distance to the outline once, and that one number gives the fill its smooth
// edge, places the stroke band, and fades the glow; each shadow measures again
// from where it is moved to. The smoothing is a pixel wide at any zoom, from
// how fast the distance changes across the screen.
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

const MAX_STOPS: u32 = 8u;
const MAX_SHADOWS: u32 = 4u;
const TAU: f32 = 6.283185307179586;

struct Gradient {
    colors: array<vec4<f32>, 8>,
    positions: array<vec4<f32>, 2>,
    geometry: vec4<f32>,
    info: vec4<f32>,
};

struct ShapeParams {
    fill: Gradient,
    stroke: Gradient,
    glow_color: vec4<f32>,
    shadow_colors: array<vec4<f32>, 4>,
    shadow_geometry: array<vec4<f32>, 4>,
    settings: vec4<f32>,
    stroke_band: vec4<f32>,
    clip: vec4<f32>,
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

fn stop_position(g: Gradient, i: u32) -> f32 {
    return g.positions[i / 4u][i % 4u];
}

// A gradient's colour at `p`, in the shape's frame: blended in sRGB between
// the two stops either side of where `p` falls along it, then made linear. A
// flat gradient is its one stop.
fn gradient_color(g: Gradient, p: vec2<f32>) -> vec4<f32> {
    let kind = u32(g.info.x + 0.5);
    let count = min(u32(g.info.y + 0.5), MAX_STOPS);
    var t = 0.0;
    if kind == 1u {
        let a = g.geometry.xy;
        let d = g.geometry.zw - a;
        t = dot(p - a, d) / max(dot(d, d), 1e-6);
    } else if kind == 2u {
        t = length(p - g.geometry.xy) / g.geometry.z;
    } else if kind == 3u {
        // Clockwise round the centre from the starting angle.
        let v = p - g.geometry.xy;
        t = fract((g.geometry.z - atan2(v.y, v.x)) / TAU);
    }
    var c = g.colors[0];
    if kind != 0u && count > 1u {
        if t >= stop_position(g, count - 1u) {
            c = g.colors[count - 1u];
        } else if t > stop_position(g, 0u) {
            for (var i = 1u; i < count; i++) {
                let hi = stop_position(g, i);
                if t <= hi {
                    let lo = stop_position(g, i - 1u);
                    c = mix(g.colors[i - 1u], g.colors[i], clamp((t - lo) / max(hi - lo, 1e-6), 0.0, 1.0));
                    break;
                }
            }
        }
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

// How much of a pixel `width` wide lies inside an edge `d` away (negative is
// inside): the smoothed edge.
fn coverage(d: f32, width: f32) -> f32 {
    return clamp(0.5 - d / width, 0.0, 1.0);
}

// A shadow's strength at signed distance `d` from its moved outline: solid
// under it, fading over its blur, or a smoothed hard edge with no blur.
fn shadow_strength(d: f32, blur: f32, width: f32) -> f32 {
    if blur <= 0.0 {
        return coverage(d, width);
    }
    return select(falloff(d / blur), 1.0, d <= 0.0);
}

// `top` over `under`, both premultiplied.
fn over(under: vec4<f32>, top: vec4<f32>) -> vec4<f32> {
    return top + under * (1.0 - top.a);
}

fn premultiplied(c: vec4<f32>, strength: f32) -> vec4<f32> {
    let a = c.a * strength;
    return vec4<f32>(c.rgb * a, a);
}

// The whole shape at `p`, premultiplied: shadows, then the glow, the fill and
// the stroke, each over the last.
fn whole_shape(p: vec2<f32>, d: f32, width: f32, texel: vec4<f32>) -> vec4<f32> {
    var out = vec4<f32>(0.0);

    // The last shadow first, so the first one listed sits on top.
    let shadows = min(u32(params.settings.y + 0.5), MAX_SHADOWS);
    for (var k = 0u; k < shadows; k++) {
        let i = shadows - 1u - k;
        let geo = params.shadow_geometry[i];
        let ds = outline_distance(p - geo.xy);
        out = over(out, premultiplied(params.shadow_colors[i], shadow_strength(ds, geo.z, width)));
    }

    let fill_cover = coverage(d, width);
    let glow = params.settings.z;
    if glow > 0.0 {
        // Only outside: the fill covers the inside, and a see-through fill
        // should not show glow behind it.
        out = over(out, premultiplied(params.glow_color, falloff(max(d, 0.0) / glow) * (1.0 - fill_cover)));
    }

    out = over(out, premultiplied(gradient_color(params.fill, p) * texel, fill_cover));

    if params.stroke_band.z > 0.5 {
        let band = coverage(d - params.stroke_band.y, width) * (1.0 - coverage(d - params.stroke_band.x, width));
        out = over(out, premultiplied(gradient_color(params.stroke, p), band));
    }
    return out;
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let uv = in.uv;
    // Sampled before choosing a layer: the screen-space gradients need every
    // pixel of the quad to take the same path.
    let texel = textureSampleGrad(shape_texture, shape_sampler, fract(uv), dpdx(uv), dpdy(uv));
    let data = in.color;
    let layer = u32(data.z + 0.5);
    // Also before choosing a layer, for the same reason: the smoothed edge is
    // a pixel wide, measured by how fast the distance changes across the
    // screen. The layered mesh pays for a distance it uses only on its glow
    // and shadows, but it is drawn only for the rare very long outline.
    let d = outline_distance(data.xy);
    let width = max(fwidth(d), 1e-4);
    // The clip rectangle's edge is smoothed the same way, by a pixel's width
    // in world units, so a box scrolled half out of its panel is not cut with
    // a stair-stepped edge.
    let world = in.world_position.xy;
    let world_pixel = max(fwidth(world), vec2<f32>(1e-4));

    var color: vec4<f32>;
    if layer == 4u {
        let whole = whole_shape(data.xy, d, width, texel);
        color = vec4<f32>(whole.rgb / max(whole.a, 1e-5), whole.a);
    } else if layer == 0u {
        color = gradient_color(params.fill, data.xy) * texel;
    } else if layer == 1u {
        color = gradient_color(params.stroke, data.xy);
    } else if layer == 2u {
        // Only outside: the fill covers the inside, and a see-through fill
        // should not show glow behind it.
        color = params.glow_color;
        color.a *= select(falloff(d / max(params.settings.z, 1e-4)), 0.0, d <= 0.0);
    } else {
        // Solid under the moved shape, fading over the blur round it.
        let i = min(u32(data.w + 0.5), MAX_SHADOWS - 1u);
        let geo = params.shadow_geometry[i];
        let d = outline_distance(data.xy - geo.xy);
        color = params.shadow_colors[i];
        color.a *= select(select(0.0, falloff(d / geo.z), geo.z > 0.0), 1.0, d <= 0.0);
    }
    color.a *= params.settings.x;
    if params.clip.z > params.clip.x {
        // How far outside the rectangle, per axis, in pixels.
        let outside = max(params.clip.xy - world, world - params.clip.zw) / world_pixel;
        color.a *= clamp(0.5 - outside.x, 0.0, 1.0) * clamp(0.5 - outside.y, 0.0, 1.0);
    }

@if(TONEMAP_IN_SHADER)
    color = tonemapping::tone_mapping(color, view.color_grading);
@if(SRGB_OUTPUT)
    color = vec4(linear_to_srgb(color.rgb), color.a);
@if(OKLAB_OUTPUT)
    color = vec4(linear_rgb_to_oklab(color.rgb), color.a);
    return color;
}
