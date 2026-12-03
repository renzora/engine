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
    let uv = texel / composite.viewport.zw;
    // Premultiplied: the blend dims the sky by the cloud's coverage and adds
    // the cloud's own light.
    return textureSampleLevel(clouds_texture, clouds_sampler, uv, 0.0);
}
