// Lays the distance fog over the surfaces a ray tracer lit.
//
// Two full-screen draws, because the fog takes away red, green and blue at
// different rates and one blend has a single alpha to do it with: `keep` dims
// what is there per channel, `gain` adds the fog's own colour.
//
// The amounts match Bevy's `fog.wesl`, which every other surface goes through.

import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;

struct SurfaceFog {
    // Clip space to world axes centred on the eye.
    ray_from_clip: mat4x4<f32>,
    // rgb = the fog's colour, as bright as it is on the scene.
    color: vec4<f32>,
    // rgb = the glow toward the sun at its strongest, a = how tightly it
    // gathers there.
    glow: vec4<f32>,
    // xyz = unit vector toward the sun.
    toward_sun: vec4<f32>,
    // rgb = how much of what is behind the fog is lost per metre.
    extinction: vec4<f32>,
    // rgb = how much fog colour is gained per metre.
    inscattering: vec4<f32>,
    // x = the mode (0 linear, 2 exponential squared, anything else plain
    // exponential), y and z = where linear fog starts and ends.
    falloff: vec4<f32>,
}

@group(0) @binding(0) var<uniform> fog: SurfaceFog;
@group(0) @binding(1) var depth: texture_depth_2d;
@group(0) @binding(2) var lighting_pass: texture_2d<u32>;

// From the eye to the surface under this pixel, in metres.
fn to_surface(in: FullscreenVertexOutput) -> vec3<f32> {
    let pixel = vec2<i32>(in.position.xy);
    // Zero is the sky, or a mesh drawn forward, which has fogged itself.
    if textureLoad(lighting_pass, pixel, 0).r == 0u {
        discard;
    }
    let ndc = vec2<f32>(in.uv.x * 2.0 - 1.0, 1.0 - in.uv.y * 2.0);
    let position = fog.ray_from_clip * vec4<f32>(ndc, textureLoad(depth, pixel, 0), 1.0);
    return position.xyz / position.w;
}

fn amount(distance: f32, per_metre: vec3<f32>) -> vec3<f32> {
    if fog.falloff.x == 0.0 {
        let span = max(fog.falloff.z - fog.falloff.y, 0.001);
        return vec3<f32>(1.0 - clamp((fog.falloff.z - distance) / span, 0.0, 1.0));
    }
    var optical = distance * per_metre;
    if fog.falloff.x == 2.0 {
        optical = optical * optical;
    }
    return 1.0 - exp(-optical);
}

@fragment
fn keep(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(1.0 - amount(length(to_surface(in)), fog.extinction.rgb), 1.0);
}

@fragment
fn gain(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let surface = to_surface(in);
    let distance = max(length(surface), 0.0001);
    let toward_sun = pow(max(dot(surface / distance, fog.toward_sun.xyz), 0.0), fog.glow.a);
    let color = fog.color.rgb + fog.glow.rgb * toward_sun;
    return vec4<f32>(color * amount(distance, fog.inscattering.rgb), 0.0);
}
