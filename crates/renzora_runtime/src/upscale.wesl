// Stretch a picture drawn smaller than the window over it, keeping edges crisp.
//
// Plain bilinear blends the four nearest texels, so every edge becomes a soft
// ramp as wide as a texel, and at twice the size the whole picture looks out of
// focus. This starts from the same blend and corrects its brightness towards a
// Lanczos filter over the twelve nearest texels, where a texel counts for less
// the more it differs from the ones around the point: across an edge the far
// side is left out, along it nothing is. The method is that of Snapdragon Game
// Super Resolution 1 (one pass, twelve taps), written for this engine. One pass
// is the point: it needs no texture the size of the window, and the cost grows
// only with this shader, not with anything the scene does.

import bevy_sprite_render::mesh2d::vertex_output::VertexOutput;

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var picture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var picture_sampler: sampler;

/// How far the correction overshoots the filter. 1 only undoes the blur; 2 made
/// film grain and distant foliage crawl.
const SHARPNESS: f32 = 1.5;
/// Contrast under which a spot is flat, and left as the blend has it.
const EDGE: f32 = 8.0 / 255.0;
/// The most a pixel's brightness may move, so a lone bright texel cannot ring.
const MOST: f32 = 23.0 / 255.0;

/// Brightness as the eye has it, near enough: contrast in linear light would
/// find every edge in the highlights and none in the shadows.
fn brightness(color: vec3<f32>) -> f32 {
    return sqrt(max(dot(color, vec3(0.2126, 0.7152, 0.0722)), 0.0));
}

fn texel(at: vec2<i32>, last: vec2<i32>) -> f32 {
    return brightness(textureLoad(picture, clamp(at, vec2(0), last), 0).rgb);
}

/// A tap's weight, and its weighted value, for a tap `away` texels off whose
/// brightness is `value` from the mean. `(x - 1)(x - 4)^3` is a cheap Lanczos 2.
fn tap(away: vec2<f32>, value: f32, spread: f32) -> vec2<f32> {
    let x = dot(away, away) * 0.55 + clamp(abs(value) * spread, 0.0, 1.0);
    let far = x - 4.0;
    let weight = (x - 1.0) * far * far * far;
    return vec2(weight, weight * value);
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(picture));
    let blend = textureSample(picture, picture_sampler, in.uv).rgb;
    // Texels per pixel. At one to one there is nothing to restore.
    let step = vec2(length(vec2(dpdx(in.uv.x), dpdy(in.uv.x))), length(vec2(dpdx(in.uv.y), dpdy(in.uv.y)))) * size;
    if max(step.x, step.y) > 0.995 {
        return vec4(blend, 1.0);
    }

    let point = in.uv * size - 0.5;
    let base = floor(point);
    let part = point - base;
    let at = vec2<i32>(base);
    let last = vec2<i32>(size) - 1;

    // The four texels round the point.
    let a = texel(at, last);
    let b = texel(at + vec2(1, 0), last);
    let c = texel(at + vec2(0, 1), last);
    let d = texel(at + vec2(1, 1), last);
    let here = brightness(blend);
    let low = min(min(a, b), min(c, d));
    let high = max(max(a, b), max(c, d));
    if high - low < EDGE {
        return vec4(blend, 1.0);
    }

    // The eight beyond them, all measured from the mean of the four.
    let mean = (a + b + c + d) * 0.25;
    let inner = vec4(a, b, c, d) - mean;
    let rows = vec4(
        texel(at + vec2(0, -1), last), texel(at + vec2(1, -1), last),
        texel(at + vec2(0, 2), last), texel(at + vec2(1, 2), last),
    ) - mean;
    let sides = vec4(
        texel(at + vec2(-1, 0), last), texel(at + vec2(2, 0), last),
        texel(at + vec2(-1, 1), last), texel(at + vec2(2, 1), last),
    ) - mean;
    let total = dot(abs(inner) + abs(rows) + abs(sides), vec4(1.0));
    let spread = 2.181818 / max(total, 0.0001);

    var sum = tap(part, inner.x, spread);
    sum += tap(part - vec2(1.0, 0.0), inner.y, spread);
    sum += tap(part - vec2(0.0, 1.0), inner.z, spread);
    sum += tap(part - vec2(1.0, 1.0), inner.w, spread);
    sum += tap(part - vec2(0.0, -1.0), rows.x, spread);
    sum += tap(part - vec2(1.0, -1.0), rows.y, spread);
    sum += tap(part - vec2(0.0, 2.0), rows.z, spread);
    sum += tap(part - vec2(1.0, 2.0), rows.w, spread);
    sum += tap(part - vec2(-1.0, 0.0), sides.x, spread);
    sum += tap(part - vec2(2.0, 0.0), sides.y, spread);
    sum += tap(part - vec2(-1.0, 1.0), sides.z, spread);
    sum += tap(part - vec2(2.0, 1.0), sides.w, spread);

    // Never past the four texels round the point, which is what stops halos.
    let wanted = clamp(SHARPNESS * sum.y / sum.x, low - mean, high - mean);
    let change = clamp(wanted - (here - mean), -MOST, MOST);
    let sharp = clamp(sqrt(max(blend, vec3(0.0))) + change, vec3(0.0), vec3(1.0));
    return vec4(sharp * sharp, 1.0);
}
