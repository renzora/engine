// A markup box drawn as a shape: drop shadow, glow, fill (colour, gradient
// or picture) and frame, from the signed distance to a polygon outline.
// Everything is in physical pixels from the box centre; see `shape.rs`.

import bevy_ui_render::ui_vertex_output::UiVertexOutput;

struct BoxShapeParams {
    verts: array<vec4<f32>, 8>,
    // x corner count, y rounding, z frame width, w 1 when a picture fills.
    info: vec4<f32>,
    fill: array<vec4<f32>, 4>,
    // x stop count, y angle (radians), z 1 for radial.
    fill_info: vec4<f32>,
    stroke: array<vec4<f32>, 4>,
    stroke_info: vec4<f32>,
    glow: vec4<f32>,
    glow_info: vec4<f32>,
    shadow: vec4<f32>,
    shadow_info: vec4<f32>,
    image_uv: vec4<f32>,
    half: vec4<f32>,
}

@group(1) @binding(0) var<uniform> shape: BoxShapeParams;
@group(1) @binding(1) var shape_texture: texture_2d<f32>;
@group(1) @binding(2) var shape_sampler: sampler;

fn corner(i: i32) -> vec2<f32> {
    let pair = shape.verts[i / 2];
    if (i % 2) == 0 {
        return pair.xy;
    }
    return pair.zw;
}

// Signed distance to the polygon (negative inside). Works for any simple
// polygon, convex or not.
fn sd_polygon(p: vec2<f32>) -> f32 {
    let n = i32(shape.info.x);
    var d = dot(p - corner(0), p - corner(0));
    var s = 1.0;
    var j = n - 1;
    for (var i = 0; i < n; i = i + 1) {
        let vi = corner(i);
        let vj = corner(j);
        let e = vj - vi;
        let w = p - vi;
        let b = w - e * clamp(dot(w, e) / dot(e, e), 0.0, 1.0);
        d = min(d, dot(b, b));
        let c1 = p.y >= vi.y;
        let c2 = p.y < vj.y;
        let c3 = e.x * w.y > e.y * w.x;
        if (c1 && c2 && c3) || (!c1 && !c2 && !c3) {
            s = -s;
        }
        j = i;
    }
    return s * sqrt(d);
}

// Position along a gradient, 0 to 1, for a point `p` in a box of half-size
// `half`. Linear follows the CSS angle (0 up, 90 right); radial runs from
// the centre to the corners.
fn gradient_t(p: vec2<f32>, info: vec4<f32>) -> f32 {
    let half = shape.half.xy;
    if info.z > 0.5 {
        return clamp(length(p / half) / 1.41421356, 0.0, 1.0);
    }
    let dir = vec2<f32>(sin(info.y), -cos(info.y));
    let extent = abs(dir.x) * half.x + abs(dir.y) * half.y;
    return clamp(0.5 + dot(p, dir) / (2.0 * max(extent, 0.0001)), 0.0, 1.0);
}

fn fill_color(p: vec2<f32>) -> vec4<f32> {
    let n = i32(shape.fill_info.x);
    if n <= 1 {
        return shape.fill[0];
    }
    let x = gradient_t(p, shape.fill_info) * f32(n - 1);
    let i = min(i32(floor(x)), n - 2);
    return mix(shape.fill[i], shape.fill[i + 1], x - f32(i));
}

fn stroke_color(p: vec2<f32>) -> vec4<f32> {
    let n = i32(shape.stroke_info.x);
    if n <= 1 {
        return shape.stroke[0];
    }
    let x = gradient_t(p, shape.stroke_info) * f32(n - 1);
    let i = min(i32(floor(x)), n - 2);
    return mix(shape.stroke[i], shape.stroke[i + 1], x - f32(i));
}

// Premultiplied "src over dst".
fn over(dst: vec4<f32>, src_straight: vec4<f32>, coverage: f32) -> vec4<f32> {
    let a = clamp(src_straight.a * coverage, 0.0, 1.0);
    return vec4<f32>(src_straight.rgb * a, a) + dst * (1.0 - a);
}

@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    if shape.info.x < 3.0 {
        discard;
    }
    let p = (in.uv - vec2<f32>(0.5)) * in.size;
    let round = shape.info.y;
    let d = sd_polygon(p) - round;
    var col = vec4<f32>(0.0);

    // Drop shadow: the same outline, moved and softened.
    if shape.shadow.a > 0.0 {
        let blur = max(shape.shadow_info.z, 0.5);
        let ds = sd_polygon(p - shape.shadow_info.xy) - round;
        let a = 1.0 - smoothstep(-blur, blur, ds);
        col = over(col, shape.shadow, a);
    }

    // Glow: light falling off outside the outline.
    let reach = shape.glow_info.x;
    if shape.glow.a > 0.0 && reach > 0.0 {
        let t = clamp(d / reach, 0.0, 1.0);
        let a = (1.0 - t) * (1.0 - t) * step(-1.0, d);
        col = over(col, shape.glow, a);
    }

    // Fill, edge softened by a pixel.
    let inside = 1.0 - smoothstep(-0.5, 0.5, d);
    if shape.info.w > 0.5 {
        let box_uv = (p / shape.half.xy) * 0.5 + vec2<f32>(0.5);
        let uv = box_uv * shape.image_uv.xy + shape.image_uv.zw;
        let tex = textureSample(shape_texture, shape_sampler, uv);
        col = over(col, tex, inside);
    } else if shape.fill_info.x > 0.5 {
        col = over(col, fill_color(p), inside);
    }

    // Frame: the band just inside the outline.
    let width = shape.info.z;
    if width > 0.0 && shape.stroke_info.x > 0.5 {
        let band = inside * smoothstep(-width - 0.5, -width + 0.5, d);
        col = over(col, stroke_color(p), band);
    }

    // half.z is the shape's opacity, so a faded shape fades as a whole.
    let a = col.a * shape.half.z;
    if a < 0.002 {
        discard;
    }
    return vec4<f32>(col.rgb / col.a, a);
}
