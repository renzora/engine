// Lays a camera's half-resolution clouds (`lowres.wesl`) over its sky.
//
// Drawn as the first item of the transparent pass, where the dome used to
// draw: after the opaque scene and the atmosphere's sky, before glass and
// particles, so those still draw over the clouds. The pipeline's depth test
// (`GreaterEqual` against a triangle at depth 0, the far plane under
// reverse-Z) passes only where nothing was drawn, so cloud edges against
// buildings stay sharp at full resolution however soft the clouds are.

import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;

struct CloudComposite {
    // xy = the viewport's origin in the target, physical pixels. zw = the
    // half-resolution texture's size in texels.
    viewport: vec4<f32>,
}

@group(0) @binding(0) var clouds_texture: texture_2d<f32>;
@group(0) @binding(1) var clouds_sampler: sampler;
@group(0) @binding(2) var<uniform> composite: CloudComposite;

@fragment
fn fragment(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    // Each texel covers a 2x2 block of screen pixels; see `lowres.wesl`.
    let texel = (in.position.xy - composite.viewport.xy) * 0.5;

    // A tent two texels in radius over the 4x4 texels round the pixel, where a
    // bilinear lookup read only the nearest 2x2.
    //
    // Each texel is one march, started at a dithered depth that changes every
    // frame, so a thin cloud edge is a little more or less opaque in each
    // texel each frame. The temporal AA was meant to average that away, but it
    // holds its history to what the current frame shows, and a 2x2 block of
    // pixels that all changed together passes for a real change: the edges
    // jumped. The dither is interleaved gradient noise, which is built so that
    // neighbouring texels between them cover its whole range, so averaging
    // across them is most of what averaging over frames would have done.
    let last = vec2<i32>(textureDimensions(clouds_texture)) - 1;
    let corner = floor(texel - 0.5);
    let t = texel - 0.5 - corner;
    let wx = vec4<f32>(1.0 - t.x, 2.0 - t.x, 1.0 + t.x, t.x);
    let wy = vec4<f32>(1.0 - t.y, 2.0 - t.y, 1.0 + t.y, t.y);

    var sum = vec4<f32>(0.0);
    var weight = 0.0;
    for (var y = 0; y < 4; y++) {
        for (var x = 0; x < 4; x++) {
            let at = clamp(vec2<i32>(corner) + vec2(x, y) - 1, vec2(0), last);
            let c = textureLoad(clouds_texture, at, 0);
            // A texel behind the scene was never marched (see `lowres.wesl`).
            // Averaged in as clear sky it would cut a halo into the clouds
            // along every roofline.
            if c.a < 0.0 {
                continue;
            }
            let w = wx[x] * wy[y];
            sum += c * w;
            weight += w;
        }
    }
    // Premultiplied: the blend dims the sky by the cloud's coverage and adds
    // the cloud's own light.
    return sum / max(weight, 1e-4);
}
