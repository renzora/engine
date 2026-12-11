// The steps of a backdrop (`backdrop.rs`). `copy` puts the camera's source
// picture into the first mip as it is, for a blend mode to read sharp.
// `fragment` is one halving, with a 13-tap filter that weighs a 4x4 block of
// input pixels and its overlapping neighbours; run from each mip into the
// next, it builds a chain in which every mip is a wider blur than the last,
// without the shimmer a plain 2x2 average leaves on moving edges.

import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;

@group(0) @binding(0) var input_texture: texture_2d<f32>;
@group(0) @binding(1) var input_sampler: sampler;

fn tap(uv: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(input_texture, input_sampler, uv, 0.0).rgb;
}

@fragment
fn copy(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(tap(in.uv), 1.0);
}

@fragment
fn fragment(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let px = 1.0 / vec2<f32>(textureDimensions(input_texture, 0));
    let uv = in.uv;
    // Bilinear taps on pixel corners, each the average of four pixels.
    let a = tap(uv + px * vec2<f32>(-2.0, 2.0));
    let b = tap(uv + px * vec2<f32>(0.0, 2.0));
    let c = tap(uv + px * vec2<f32>(2.0, 2.0));
    let d = tap(uv + px * vec2<f32>(-2.0, 0.0));
    let e = tap(uv);
    let f = tap(uv + px * vec2<f32>(2.0, 0.0));
    let g = tap(uv + px * vec2<f32>(-2.0, -2.0));
    let h = tap(uv + px * vec2<f32>(0.0, -2.0));
    let i = tap(uv + px * vec2<f32>(2.0, -2.0));
    let j = tap(uv + px * vec2<f32>(-1.0, 1.0));
    let k = tap(uv + px * vec2<f32>(1.0, 1.0));
    let l = tap(uv + px * vec2<f32>(-1.0, -1.0));
    let m = tap(uv + px * vec2<f32>(1.0, -1.0));
    // The centre block counts half; the four overlapping corner blocks share
    // the rest.
    var sum = (j + k + l + m) * 0.125;
    sum += (a + c + g + i) * 0.03125;
    sum += (b + d + f + h) * 0.0625;
    sum += e * 0.125;
    return vec4<f32>(sum, 1.0);
}
