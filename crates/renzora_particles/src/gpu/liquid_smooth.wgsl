// Blending a liquid's balls into a sheet, for gpu/liquid.rs.
//
// `smooth_x` and `smooth_y` are the narrow-range filter (Truong and Yuksel
// 2018), one direction at a time: a blur of the distance that ignores what is
// far behind and takes what is far in front as only a little in front, so a
// near drop does not smear over the pool behind it, and a sheet comes out flat
// where a bilateral filter leaves the balls showing.

struct Liquid {
    world_from_sim: mat4x4<f32>,
    size: vec4<f32>,
    look: vec4<f32>,
    viewport: vec4<f32>,
    camera: vec4<f32>,
};

@group(0) @binding(0) var<uniform> liquid: Liquid;
@group(0) @binding(1) var distance_in: texture_2d<f32>;
@group(0) @binding(2) var distance_out: texture_storage_2d<rg32float, write>;
@group(0) @binding(3) var thickness_in: texture_2d<f32>;
@group(0) @binding(4) var thickness_out: texture_storage_2d<rgba16float, write>;

// Samples to each side. A wider blend spaces them out, so standing with a
// camera in the liquid costs no more than looking at it from afar.
const REACH: f32 = 14.0;

fn pixels_of(length: f32, distance: f32) -> f32 {
    return length * liquid.camera.x / select(max(distance, 1e-4), 1.0, liquid.camera.y > 0.5);
}

// What a pixel holds: x the liquid's distance, 0 for none, and y how much of
// the pixel's surroundings is liquid, whose half-way line is the outline.
fn inside(pixel: vec2<i32>, size: vec2<i32>) -> bool {
    return all(pixel >= vec2<i32>(0)) && all(pixel < size);
}

// The distance of the liquid nearest to an empty pixel, or 0: what fills the
// notches between the balls along an outline, which the blurred outline passes
// outside of. The steps widen, since a ball may be a hundred pixels across.
fn fill(pixel: vec2<i32>, way: vec2<i32>, size: vec2<i32>) -> f32 {
    var steps = array<i32, 10>(1, 2, 3, 5, 8, 12, 18, 26, 38, 55);
    for (var i = 0; i < 10; i = i + 1) {
        var a = 0.0;
        var b = 0.0;
        if inside(pixel + way * steps[i], size) {
            a = textureLoad(distance_in, pixel + way * steps[i], 0).x;
        }
        if inside(pixel - way * steps[i], size) {
            b = textureLoad(distance_in, pixel - way * steps[i], 0).x;
        }
        if a > 0.0 && b > 0.0 {
            return min(a, b);
        }
        if a + b > 0.0 {
            return a + b;
        }
    }
    return 0.0;
}

// The outline, blurred over a bit more than half a ball: enough to lose the
// shape of the balls along it, and not a drop of one ball.
fn cover_along(pixel: vec2<i32>, way: vec2<i32>, size: vec2<i32>, distance: f32) -> f32 {
    let sigma = max(pixels_of(liquid.size.x * 0.6, distance), 0.7);
    // Fewer samples than the distances get: only where it crosses a half shows.
    let count = min(ceil(sigma * 2.0), 7.0);
    let spacing = max(sigma * 2.0 / 7.0, 1.0);
    var sum = textureLoad(distance_in, pixel, 0).y;
    var weight = 1.0;
    for (var k = 1.0; k <= count; k = k + 1.0) {
        let off = way * i32(round(k * spacing));
        let t = k * spacing / sigma;
        let w = exp(-0.5 * t * t);
        // The screen's edge is not the liquid's, so past it nothing counts.
        if inside(pixel + off, size) {
            sum = sum + textureLoad(distance_in, pixel + off, 0).y * w;
            weight = weight + w;
        }
        if inside(pixel - off, size) {
            sum = sum + textureLoad(distance_in, pixel - off, 0).y * w;
            weight = weight + w;
        }
    }
    return sum / weight;
}

// `tidy` is the last round, a narrow blur over every pixel. The wide ones skip
// pixels, so neighbours are blurred from different ones and differ by a hair,
// which the normals turn into a crosshatch. It also blurs the outline.
fn smooth_along(pixel: vec2<i32>, way: vec2<i32>, tidy: bool) {
    let size = vec2<i32>(textureDimensions(distance_in));
    if any(pixel >= size) {
        return;
    }
    let found = textureLoad(distance_in, pixel, 0);
    let here = found.x;
    var cover = found.y;
    if here <= 0.0 {
        var filled = 0.0;
        if tidy {
            filled = fill(pixel, way, size);
            if filled > 0.0 {
                cover = cover_along(pixel, way, size, filled);
            }
        }
        textureStore(distance_out, pixel, vec4<f32>(filled, cover, 0.0, 0.0));
        return;
    }
    var sigma = pixels_of(liquid.size.w, here);
    if tidy {
        sigma = clamp(sigma * 2.0 / REACH, min(sigma, 1.5), REACH * 0.5);
        cover = cover_along(pixel, way, size, here);
    }
    let count = min(ceil(sigma * 2.0), REACH);
    if count < 1.0 {
        textureStore(distance_out, pixel, vec4<f32>(here, cover, 0.0, 0.0));
        return;
    }
    let spacing = max(sigma * 2.0 / REACH, 1.0);
    let radius = liquid.size.x;
    let nearest = here - radius;
    var farthest = here + radius * 4.0;
    var sum = here;
    var weight = 1.0;
    for (var k = 1.0; k <= count; k = k + 1.0) {
        let off = way * i32(round(k * spacing));
        let a_at = pixel + off;
        let b_at = pixel - off;
        // Past the screen there is no liquid, the same as an empty pixel.
        var a = 0.0;
        var b = 0.0;
        if all(a_at < size) {
            a = textureLoad(distance_in, a_at, 0).x;
        }
        if all(b_at >= vec2<i32>(0)) {
            b = textureLoad(distance_in, b_at, 0).x;
        }
        // Both or neither: one side alone would tilt the sheet at its edge.
        if a <= 0.0 || b <= 0.0 || a > farthest || b > farthest {
            continue;
        }
        let t = k * spacing / sigma;
        let w = exp(-0.5 * t * t);
        sum = sum + (max(a, nearest) + max(b, nearest)) * w;
        weight = weight + 2.0 * w;
        // A surface that slopes away keeps being followed.
        farthest = max(farthest, max(a, b) + radius * 2.0);
    }
    textureStore(distance_out, pixel, vec4<f32>(sum / weight, cover, 0.0, 0.0));
}

@compute @workgroup_size(8, 8)
fn smooth_x(@builtin(global_invocation_id) id: vec3<u32>) {
    smooth_along(vec2<i32>(id.xy), vec2<i32>(1, 0), false);
}

@compute @workgroup_size(8, 8)
fn smooth_y(@builtin(global_invocation_id) id: vec3<u32>) {
    smooth_along(vec2<i32>(id.xy), vec2<i32>(0, 1), false);
}

@compute @workgroup_size(8, 8)
fn tidy_x(@builtin(global_invocation_id) id: vec3<u32>) {
    smooth_along(vec2<i32>(id.xy), vec2<i32>(1, 0), true);
}

@compute @workgroup_size(8, 8)
fn tidy_y(@builtin(global_invocation_id) id: vec3<u32>) {
    smooth_along(vec2<i32>(id.xy), vec2<i32>(0, 1), true);
}

// The thickness is a plain blur: it only tints, and nothing in it has an edge
// to keep. Three texels a side of a quarter-size texture.
fn blur_along(pixel: vec2<i32>, way: vec2<i32>) {
    let size = vec2<i32>(textureDimensions(thickness_in));
    if any(pixel >= size) {
        return;
    }
    var sum = vec4<f32>(0.0);
    var weight = 0.0;
    for (var k = -3; k <= 3; k = k + 1) {
        let at = clamp(pixel + way * k, vec2<i32>(0), size - vec2<i32>(1));
        let w = exp(-0.25 * f32(k * k));
        sum = sum + textureLoad(thickness_in, at, 0) * w;
        weight = weight + w;
    }
    textureStore(thickness_out, pixel, sum / weight);
}

@compute @workgroup_size(8, 8)
fn blur_x(@builtin(global_invocation_id) id: vec3<u32>) {
    blur_along(vec2<i32>(id.xy), vec2<i32>(1, 0));
}

@compute @workgroup_size(8, 8)
fn blur_y(@builtin(global_invocation_id) id: vec3<u32>) {
    blur_along(vec2<i32>(id.xy), vec2<i32>(0, 1));
}
