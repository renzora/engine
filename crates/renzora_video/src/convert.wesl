// An NV12 video frame turned into colour (`convert.rs`): a brightness plane
// at full size and a colour plane at half size each way, combined with the
// video's colour matrix and drawn into the frame's sRGB image.

import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;

@group(0) @binding(0) var luma: texture_2d<f32>;
@group(0) @binding(1) var chroma: texture_2d<f32>;
@group(0) @binding(2) var planes: sampler;
// x: 1 for HD's matrix (BT.709), 0 for SD's (BT.601).
// y: 1 when brightness runs 0 to 255, 0 for video's usual 16 to 235.
@group(0) @binding(3) var<uniform> settings: vec4<f32>;

// The sRGB curve undone: the target is an sRGB image, which encodes again on
// write, and the numbers decoded here are already encoded.
fn to_linear(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(high, low, c <= vec3<f32>(0.04045));
}

@fragment
fn fragment(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    var y = textureSampleLevel(luma, planes, in.uv, 0.0).r;
    var c = textureSampleLevel(chroma, planes, in.uv, 0.0).rg - vec2<f32>(128.0 / 255.0);
    if settings.y < 0.5 {
        // Studio range: black at 16, white at 235, colour 16 to 240.
        y = (y - 16.0 / 255.0) * (255.0 / 219.0);
        c = c * (255.0 / 224.0);
    }
    let u = c.x;
    let v = c.y;
    var rgb: vec3<f32>;
    if settings.x > 0.5 {
        rgb = vec3<f32>(y + 1.5748 * v, y - 0.1873 * u - 0.4681 * v, y + 1.8556 * u);
    } else {
        rgb = vec3<f32>(y + 1.402 * v, y - 0.344136 * u - 0.714136 * v, y + 1.772 * u);
    }
    return vec4<f32>(to_linear(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0))), 1.0);
}
