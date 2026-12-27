// Lays the distance fog over the sky.
//
// Drawn as a full-screen triangle at the far plane, right after the clouds and
// before glass and particles. The pipeline's depth test passes only where
// nothing else was drawn, so the scene's own fog is never applied twice.

import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;

struct SkyFog {
    // Clip space to world axes centred on the eye. The eye's position is left
    // out: subtracting it here would round to blocks far from the origin.
    ray_from_clip: mat4x4<f32>,
    // rgb = the fog's colour, as bright as it is on the scene.
    color: vec4<f32>,
    // rgb = the glow toward the sun at its strongest, a = how tightly it
    // gathers there.
    glow: vec4<f32>,
    // xyz = unit vector toward the sun.
    toward_sun: vec4<f32>,
    // rgb = how much of what is behind the fog is lost per metre, a = how many
    // metres of fog lie straight overhead.
    extinction: vec4<f32>,
    // rgb = how much fog colour is gained per metre.
    inscattering: vec4<f32>,
}

@group(0) @binding(0) var<uniform> fog: SkyFog;

@fragment
fn fragment(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let ndc = vec2<f32>(in.uv.x * 2.0 - 1.0, 1.0 - in.uv.y * 2.0);
    // A point on the near plane (z = 1 under reverse-Z).
    let near = fog.ray_from_clip * vec4<f32>(ndc, 1.0, 1.0);
    let ray = normalize(near.xyz / near.w);

    // The way out of a flat layer of fog: short overhead, very long along the
    // ground, and endless at the horizon and below it, where the sky meets
    // land that is itself lost in the fog.
    let path = fog.extinction.a / max(ray.y, 0.0005);
    let lost = 1.0 - exp(-path * fog.extinction.rgb);
    let gained = 1.0 - exp(-path * fog.inscattering.rgb);

    // The same glow the scene's fog has, so a ridge and the sky just above it
    // agree.
    let toward_sun = pow(max(dot(ray, fog.toward_sun.xyz), 0.0), fog.glow.a);
    let color = fog.color.rgb + fog.glow.rgb * toward_sun;

    // Premultiplied: the blend dims the sky by the alpha and adds the colour.
    return vec4<f32>(color * gained, dot(lost, vec3<f32>(1.0 / 3.0)));
}
