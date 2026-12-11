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
// A texture region (`ShapeTextureRegion`) narrows each repeat to part of the
// image, a sprite-sheet frame or a crop, and can nine-slice it: that too is a
// remap of the coordinate before sampling, in `region_uv`.
//
// The output side (tonemapping, sRGB and Oklab output) is Bevy's own
// ColorMaterial's, so a shape in the default colour matches a sprite tinted the
// same.
//
// `SHAPE_3D` is set when the shape is drawn in the 3D scene (`ShapeMaterial3d`):
// the inputs then come from the 3D mesh pipeline, which carries the same uv,
// vertex colour and view. Only the clip changes, measured in the shape's own
// frame there, since a 3D world position is not a place on the shape's plane.

@if(!SHAPE_3D)
import bevy_sprite_render::mesh2d::vertex_output::VertexOutput;
@if(!SHAPE_3D)
import bevy_sprite_render::mesh2d::view_bindings::view;
@if(SHAPE_3D)
import bevy_pbr::render::forward_io::VertexOutput;
@if(SHAPE_3D)
import bevy_pbr::render::mesh_view_bindings::view;
@if(SHAPE_LIT)
import bevy_pbr::render::pbr_functions;
@if(SHAPE_LIT)
import bevy_pbr::render::pbr_types;
@if(SHAPE_LIT)
import bevy_pbr::render::mesh_types::MESH_FLAGS_SHADOW_RECEIVER_BIT;

@if(TONEMAP_IN_SHADER)
import bevy_core_pipeline::tonemapping;
@if(SRGB_OUTPUT)
import bevy_render::color_operations::linear_to_srgb;
@if(OKLAB_OUTPUT)
import bevy_render::color_operations::linear_rgb_to_oklab;

const MAX_STOPS: u32 = 8u;
const MAX_SHADOWS: u32 = 4u;

// `ShapeBlend`, numbered as `ShapeBlend::ALL` lists them.
const BLEND_ADD: u32 = 1u;
const BLEND_MULTIPLY: u32 = 2u;
const BLEND_SCREEN: u32 = 3u;
const BLEND_DARKEN: u32 = 4u;
const BLEND_LIGHTEN: u32 = 5u;
const BLEND_OVERLAY: u32 = 6u;
const BLEND_DIFFERENCE: u32 = 7u;

// `own` mixed with `behind` by `mode`, both straight linear colour, before
// coverage. Worked out on the colours as they look (gamma 2.2), as CSS and
// drawing programs blend: in linear light a white `difference` over a light
// sky came out a pale cream rather than its dark opposite. Multiply, darken
// and lighten give the same either way.
fn blend_with(behind_linear: vec3<f32>, own_linear: vec3<f32>, mode: u32) -> vec3<f32> {
    let g = vec3<f32>(1.0 / 2.2);
    let behind = pow(max(behind_linear, vec3<f32>(0.0)), g);
    let own = pow(max(own_linear, vec3<f32>(0.0)), g);
    let b = clamp(behind, vec3<f32>(0.0), vec3<f32>(1.0));
    var out = own;
    switch mode {
        case BLEND_ADD: { out = behind + own; }
        case BLEND_MULTIPLY: { out = behind * own; }
        case BLEND_SCREEN: { out = b + own - b * own; }
        case BLEND_DARKEN: { out = min(behind, own); }
        case BLEND_LIGHTEN: { out = max(behind, own); }
        case BLEND_OVERLAY: {
            out = select(1.0 - 2.0 * (1.0 - b) * (1.0 - own), 2.0 * b * own, b < vec3<f32>(0.5));
        }
        case BLEND_DIFFERENCE: { out = abs(behind - own); }
        default: { return own_linear; }
    }
    return pow(max(out, vec3<f32>(0.0)), vec3<f32>(2.2));
}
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
    stroke_dash: vec4<f32>,
    blend: vec4<f32>,
    clip: vec4<f32>,
    clip_round: vec4<f32>,
    colour_filter: vec4<f32>,
    backdrop: vec4<f32>,
    texture_region: vec4<f32>,
    slice_border: vec4<f32>,
    slice_border_uv: vec4<f32>,
    slice_repeat: vec4<f32>,
    slice_tile: vec4<f32>,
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
// A mask: the outline of the box that clips this shape, in the clip's units.
// No points for none.
@group(constants::MATERIAL_BIND_GROUP) @binding(4) var<uniform> clip_outline: ShapeOutline;
// Frosted glass (`ShapeBackdrop`): a blurred copy of what the camera's source
// drew, covering the camera's viewport, each mip blurrier than the last (see
// `backdrop.rs`). Bevy's fallback when the shape has no backdrop, never read.
@group(constants::MATERIAL_BIND_GROUP) @binding(5) var backdrop_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(6) var backdrop_sampler: sampler;

// What is behind `screen` (0 to 1 across the viewport), blurred by about
// `blur` pixels. Mip 0 is the viewport's own picture, and each mip after it
// halves and spreads a pixel over about its own texel, so a blur of `b` pixels
// is mip log2(b). A tent over the mip's texels smooths its blockiness away.
// No blur (a blend mode against the game) is the picture as it is.
fn backdrop_at(screen: vec2<f32>, blur: f32) -> vec3<f32> {
    if blur < 1.0 {
        return textureSampleLevel(backdrop_texture, backdrop_sampler, screen, 0.0).rgb;
    }
    let levels = f32(textureNumLevels(backdrop_texture));
    let lod = clamp(log2(blur), 0.0, levels - 1.0);
    let texel = exp2(lod) / vec2<f32>(textureDimensions(backdrop_texture, 0));
    var sum = vec3<f32>(0.0);
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let weight = f32((2 - abs(x)) * (2 - abs(y)));
            let at = screen + vec2<f32>(f32(x), f32(y)) * texel;
            sum += textureSampleLevel(backdrop_texture, backdrop_sampler, at, lod).rgb * weight;
        }
    }
    return sum / 16.0;
}

fn clip_outline_point(i: u32) -> vec2<f32> {
    let v = clip_outline.points[i / 2u];
    return select(v.zw, v.xy, i % 2u == 0u);
}

// How far `p` is from the mask's outline: positive outside, negative inside.
// The same measure as `outline_distance`, over the other outline: WGSL cannot
// hand a function one uniform array or the other.
fn clip_outline_distance(p: vec2<f32>) -> f32 {
    let count = clip_outline.count;
    var best = 1e20;
    var inside = false;
    for (var i = 0u; i < count; i++) {
        let a = clip_outline_point(i);
        let b = clip_outline_point((i + 1u) % count);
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

// Whether the outline turns sharply at point `i`: more than a rounded
// corner's steps (about 10 degrees each) ever do, so a rounded corner is no
// corner here and its dashes run on round it.
fn is_corner(i: u32, count: u32) -> bool {
    let p = outline_point(i);
    let a = p - outline_point((i + count - 1u) % count);
    let b = outline_point((i + 1u) % count) - p;
    let la = length(a);
    let lb = length(b);
    if la < 1e-4 || lb < 1e-4 {
        return false;
    }
    // cos(25 degrees).
    return dot(a, b) / (la * lb) < 0.906;
}

// Which stretch of the outline a dash at `p` belongs to: how far along it the
// nearest point lies (`x`) and how long it is (`y`). A stretch runs from one
// sharp corner to the next, so each gets its own whole number of dashes with
// one centred on every corner, as CSS draws them; an outline with no sharp
// corner (a circle, a rounded box) is one stretch from its first point.
fn dash_stretch(p: vec2<f32>) -> vec2<f32> {
    let count = outline.count;
    var best = 1e20;
    var at = 0.0;
    var run = 0.0;
    for (var i = 0u; i < count; i++) {
        let a = outline_point(i);
        let ab = outline_point((i + 1u) % count) - a;
        let len = length(ab);
        let h = clamp(dot(p - a, ab) / max(dot(ab, ab), 1e-12), 0.0, 1.0);
        let off = p - a - ab * h;
        let dd = dot(off, off);
        if dd < best {
            best = dd;
            at = run + h * len;
        }
        run += len;
    }
    let total = run;

    // The corners on either side of `at`, wrapping round past the first point.
    var first = -1.0;
    var last = -1.0;
    var before = -1.0;
    var after = -1.0;
    run = 0.0;
    for (var i = 0u; i < count; i++) {
        if is_corner(i, count) {
            if first < 0.0 {
                first = run;
            }
            last = run;
            if run <= at {
                before = run;
            } else if after < 0.0 {
                after = run;
            }
        }
        run += length(outline_point((i + 1u) % count) - outline_point(i));
    }
    if first < 0.0 {
        return vec2<f32>(at, total);
    }
    if before < 0.0 {
        before = last - total;
    }
    if after < 0.0 {
        after = first + total;
    }
    return vec2<f32>(at - before, after - before);
}

// How much of a dashed stroke covers `p`, `d` from the outline, given how much
// a solid one would (`band`). The pattern is stretched so a whole number of
// dashes fills each stretch, with a dash centred on both its ends.
fn dashed(p: vec2<f32>, d: f32, band: f32, width: f32) -> f32 {
    let dash = params.stroke_dash.x;
    let gap = params.stroke_dash.y;
    let along = dash_stretch(p);
    let period = along.y / max(1.0, round(along.y / max(dash + gap, 1e-3)));
    let on = dash * period / max(dash + gap, 1e-3);
    let t = fract((along.x + on * 0.5) / period) * period;
    // Signed distance along the outline to the nearest dash: negative in one.
    let ends = select(-min(t, on - t), min(t - on, period - t), t > on);
    if params.stroke_dash.z > 0.5 {
        // Round ends: a capsule round the dash, as wide as the stroke.
        let mid = (params.stroke_band.x + params.stroke_band.y) * 0.5;
        let radius = (params.stroke_band.y - params.stroke_band.x) * 0.5;
        return coverage(length(vec2<f32>(max(ends, 0.0), d - mid)) - radius, width);
    }
    return band * coverage(ends, width);
}

// A nine-slice's borders along one axis, `a` before and `b` after, shrunk
// together when one repeat `len` is too short to hold both, so the corners meet
// rather than overlap.
fn fitted_borders(len: f32, a: f32, b: f32) -> vec2<f32> {
    let k = min(1.0, len / max(a + b, 1e-5));
    return vec2<f32>(a, b) * k;
}

// Where along one axis of the region (0 to 1) a nine-sliced point `p` world
// units into a repeat `len` long samples. The borders keep their width; the
// middle stretches, or repeats every `repeat` units when that is above 0.
fn slice_axis(p: f32, len: f32, border: vec2<f32>, border_uv: vec2<f32>, repeat: f32) -> f32 {
    if p < border.x {
        return p / border.x * border_uv.x;
    }
    if p > len - border.y {
        return 1.0 - (len - p) / border.y * border_uv.y;
    }
    let q = p - border.x;
    var f = q / max(len - border.x - border.y, 1e-5);
    if repeat > 0.0 {
        f = fract(q / repeat);
    }
    return border_uv.x + f * (1.0 - border_uv.x - border_uv.y);
}

// The texture coordinate a point `uv` (counted in repeats, rows running down)
// samples: its place in the repeat, nine-sliced when the region says so, then
// carried into the region, which a flipped image gives back to front.
fn region_uv(uv: vec2<f32>) -> vec2<f32> {
    var t = fract(uv);
    if params.slice_tile.z > 0.5 {
        let tile = params.slice_tile.xy;
        let p = t * tile;
        let bx = fitted_borders(tile.x, params.slice_border.x, params.slice_border.z);
        let by = fitted_borders(tile.y, params.slice_border.y, params.slice_border.w);
        // The top and bottom rows are edges, whose middle follows the sides'
        // repeat; so are the left and right columns, down.
        let edge_row = p.y < by.x || p.y > tile.y - by.y;
        let edge_column = p.x < bx.x || p.x > tile.x - bx.y;
        let r = params.slice_repeat;
        t.x = slice_axis(p.x, tile.x, bx, params.slice_border_uv.xz, select(r.z, r.x, edge_row));
        t.y = slice_axis(p.y, tile.y, by, params.slice_border_uv.yw, select(r.w, r.y, edge_column));
    }
    return mix(params.texture_region.xy, params.texture_region.zw, t);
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

// An inset shadow's strength at signed distance `d` from its moved outline:
// solid where the moved shape has left (outside it), fading over its blur
// into the moved shape. The caller keeps it inside the real outline.
fn inset_strength(d: f32, blur: f32, width: f32) -> f32 {
    if blur <= 0.0 {
        return 1.0 - coverage(d, width);
    }
    return select(falloff(-d / blur), 1.0, d >= 0.0);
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
// the stroke, each over the last. `fill` is the fill's colour (texture
// included) already premultiplied, so a premultiplied picture's light with no
// coverage is kept.
fn whole_shape(p: vec2<f32>, d: f32, width: f32, fill: vec4<f32>) -> vec4<f32> {
    var out = vec4<f32>(0.0);

    // The last shadow first, so the first one listed sits on top.
    let shadows = min(u32(params.settings.y + 0.5), MAX_SHADOWS);
    for (var k = 0u; k < shadows; k++) {
        let i = shadows - 1u - k;
        let geo = params.shadow_geometry[i];
        if geo.w > 0.5 {
            continue;
        }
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

    out = over(out, fill * fill_cover);

    // Inset shadows, on the fill and under the frame, the first on top.
    for (var k = 0u; k < shadows; k++) {
        let i = shadows - 1u - k;
        let geo = params.shadow_geometry[i];
        if geo.w < 0.5 {
            continue;
        }
        let ds = outline_distance(p - geo.xy);
        out = over(out, premultiplied(params.shadow_colors[i], inset_strength(ds, geo.z, width) * fill_cover));
    }

    if params.stroke_band.z > 0.5 {
        var band = coverage(d - params.stroke_band.y, width) * (1.0 - coverage(d - params.stroke_band.x, width));
        // Only pixels near the band measure where round the outline they
        // are: it is a second pass over every point.
        let near = d > params.stroke_band.x - width && d < params.stroke_band.y + width;
        if params.stroke_dash.y > 0.0 {
            if near {
                band = dashed(p, d, band, width);
            } else {
                band = 0.0;
            }
        }
        out = over(out, premultiplied(gradient_color(params.stroke, p), band));
    }
    return out;
}

/// `rgb` shaded by the scene's lights, as a fully rough, non-metal surface.
@if(SHAPE_LIT)
fn lit(in: VertexOutput, rgb: vec3<f32>) -> vec3<f32> {
    let ortho = view.clip_from_view[3].w == 1.0;
    let v = pbr_functions::calculate_view(in.world_position, ortho);
    var n = in.world_normal / max(length(in.world_normal), 1e-6);
    if dot(n, v) < 0.0 {
        n = -n;
    }
    var pbr_input = pbr_types::pbr_input_new();
    pbr_input.material.base_color = vec4<f32>(rgb, 1.0);
    pbr_input.material.perceptual_roughness = 1.0;
    pbr_input.material.metallic = 0.0;
    pbr_input.frag_coord = in.position;
    pbr_input.world_position = in.world_position;
    pbr_input.world_normal = n;
    pbr_input.N = n;
    pbr_input.V = v;
    pbr_input.is_orthographic = ortho;
    pbr_input.flags = MESH_FLAGS_SHADOW_RECEIVER_BIT;
    return pbr_functions::apply_pbr_lighting(pbr_input).rgb;
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let uv = in.uv;
    // Sampled before choosing a layer: the screen-space gradients need every
    // pixel of the quad to take the same path.
    // The gradients are the unwrapped ones scaled to the region; a slice's
    // borders are drawn at another scale, but UI images rarely carry mips.
    let span = params.texture_region.zw - params.texture_region.xy;
    var texel = textureSampleGrad(shape_texture, shape_sampler, region_uv(uv), dpdx(uv) * span, dpdy(uv) * span);
    // A premultiplied picture (a camera's, drawn over clear) back to straight
    // colour, which is what the fill multiplies by. In 3D the picture's own
    // premultiplied colour is kept as well, for the light it holds with no
    // coverage (see the end).
    let from_camera = params.settings.w > 0.5;
    let picture = texel;
    if from_camera {
        texel = vec4<f32>(texel.rgb / max(texel.a, 1e-5), texel.a);
    }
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
    var world = in.world_position.xy;
@if(SHAPE_3D)
    world = data.xy;
    let world_pixel = max(fwidth(world), vec2<f32>(1e-4));

    // The fill, texture included, premultiplied. From a premultiplied
    // picture it is worked out from the picture as sampled, not from the
    // straightened texel: light the picture holds with no coverage (an
    // additive spark over clear) has an alpha of zero, and dividing it back
    // out loses it.
    let fill = gradient_color(params.fill, data.xy);
    var fill_premultiplied = premultiplied(fill * texel, 1.0);
    if from_camera {
        fill_premultiplied = vec4<f32>(fill.rgb * fill.a * picture.rgb, fill.a * picture.a);
    }
    // Frosted glass: the fill laid over the blurred picture of what is
    // behind, which makes the inside of the shape solid.
    if params.backdrop.x > 0.5 {
        let screen = (in.position.xy - view.viewport.xy) / view.viewport.zw;
        var behind = backdrop_at(screen, params.backdrop.y);
        let luma = dot(behind, vec3<f32>(0.2126, 0.7152, 0.0722));
        behind = max(mix(vec3<f32>(luma), behind, params.backdrop.z) * params.backdrop.w, vec3<f32>(0.0));
        // The fill mixed with what is behind by its blend mode, then laid
        // over it by its coverage: Normal is the fill over the backdrop.
        let a = fill_premultiplied.a;
        let own = fill_premultiplied.rgb / max(a, 1e-5);
        let mixed = blend_with(behind, own, u32(params.blend.y + 0.5));
        fill_premultiplied = vec4<f32>(behind * (1.0 - a) + mixed * a, 1.0);
    }

    // `color` is straight, what a blended shape draws; `light` is the same
    // colour premultiplied, before the fade, which only a premultiplied
    // picture in 3D draws (see the end).
    var color: vec4<f32>;
    var light: vec3<f32>;
    if layer == 4u {
        let whole = whole_shape(data.xy, d, width, fill_premultiplied);
        color = vec4<f32>(whole.rgb / max(whole.a, 1e-5), whole.a);
        light = whole.rgb;
    } else if layer == 0u {
        color = fill * texel;
        if params.backdrop.x > 0.5 {
            color = vec4<f32>(fill_premultiplied.rgb / max(fill_premultiplied.a, 1e-5), fill_premultiplied.a);
        }
        light = fill_premultiplied.rgb;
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
        // The layered mesh gives an inset shadow no rectangle; never drawn
        // as an outer one.
        color.a *= select(1.0, 0.0, geo.w > 0.5);
    }
    var fade = params.settings.x;
    if params.clip.z > params.clip.x {
        let radius = params.clip_round.x;
        if radius > 0.0 {
            // A rounded rectangle's signed distance, in pixels: what cuts a
            // picture to a rounded card's corners.
            let centre = (params.clip.xy + params.clip.zw) * 0.5;
            let half = (params.clip.zw - params.clip.xy) * 0.5;
            let q = abs(world - centre) - half + vec2<f32>(radius);
            let distance = length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - radius;
            fade *= clamp(0.5 - distance / max(world_pixel.x, world_pixel.y), 0.0, 1.0);
        } else {
            // How far outside the rectangle, per axis, in pixels.
            let outside = max(params.clip.xy - world, world - params.clip.zw) / world_pixel;
            fade *= clamp(0.5 - outside.x, 0.0, 1.0) * clamp(0.5 - outside.y, 0.0, 1.0);
        }
        if clip_outline.count >= 3u {
            // Masked to the clipping box's own shape, its edge smoothed by a
            // pixel like the rectangle's.
            let distance = clip_outline_distance(world);
            fade *= clamp(0.5 - distance / max(world_pixel.x, world_pixel.y), 0.0, 1.0);
        }
    }
    if layer != 4u && layer != 0u {
        light = color.rgb * color.a;
    }
    if params.colour_filter.z > 0.5 {
        // Saturation then brightness: both scale the colour, so they hold
        // for the premultiplied `light` as well as the straight `color`.
        let luma = vec3<f32>(0.2126, 0.7152, 0.0722);
        let saturation = params.colour_filter.x;
        let brightness = params.colour_filter.y;
        color = vec4<f32>(max(mix(vec3<f32>(dot(color.rgb, luma)), color.rgb, saturation) * brightness, vec3<f32>(0.0)), color.a);
        light = max(mix(vec3<f32>(dot(light, luma)), light, saturation) * brightness, vec3<f32>(0.0));
    }
    color.a *= fade;
    light *= fade;
    // In 3D the shape writes depth (`ShapeMaterial3d`), so a pixel it leaves
    // clear (the quad's margin, a clip, a fade) must not, or it would hide
    // whatever is behind it with nothing drawn in its place.
@if(SHAPE_3D)
    if max(color.a, select(0.0, max(light.r, max(light.g, light.b)), from_camera)) < 0.004 {
        discard;
    }
    // Lit (`ShapeIn3d::lit`): shaded by the scene's lights like a matte card,
    // so a sign in a dark room is dark. Lit as the side being seen. Lighting
    // scales colour, so a premultiplied one is lit the same way.
@if(SHAPE_LIT)
    color = vec4<f32>(lit(in, color.rgb), color.a);
@if(SHAPE_LIT)
    light = lit(in, light);
@if(SHAPE_3D)
    if from_camera {
        color = vec4<f32>(light, color.a);
    }

    // What the GPU's blend for the shape's mode expects (see `blend_state`):
    // the colour premultiplied for those that add it, and faded to white or
    // black by coverage for those that take the darker or the lighter, so a
    // smoothed edge fades out of the blend rather than cutting it.
    // Shaped after the conversions below, which expect straight colour.
@if(TONEMAP_IN_SHADER)
    color = tonemapping::tone_mapping(color, view.color_grading);
@if(SRGB_OUTPUT)
    color = vec4(linear_to_srgb(color.rgb), color.a);
@if(OKLAB_OUTPUT)
    color = vec4(linear_rgb_to_oklab(color.rgb), color.a);
    let gpu_blend = u32(params.blend.x + 0.5);
    if gpu_blend == BLEND_ADD || gpu_blend == BLEND_SCREEN || gpu_blend == BLEND_LIGHTEN {
        color = vec4<f32>(color.rgb * color.a, color.a);
    } else if gpu_blend == BLEND_MULTIPLY || gpu_blend == BLEND_DARKEN {
        color = vec4<f32>(mix(vec3<f32>(1.0), color.rgb, color.a), color.a);
    }
    return color;
}
