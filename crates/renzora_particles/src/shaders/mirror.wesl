// The shiny surfaces of a camera Solari lights, for the passes that add to its
// reflections what it does not trace: a gas (gas_reflect.wesl) and particles
// (particle_reflect.wesl). Solari traces solid meshes, so its finished image has
// mirrors with neither in them. Each pass looks out of each shiny pixel once
// more, for its own thing alone, and lays what it sees over the reflection
// Solari found there.

import bevy_render::view::View;
import bevy_solari::realtime::gbuffer_utils::gpixel_resolve;

@group(1) @binding(0) var image: texture_storage_2d<rgba16float, read_write>;
@group(1) @binding(1) var gbuffer: texture_2d<u32>;
@group(1) @binding(2) var depth_buffer: texture_depth_2d;
@group(1) @binding(3) var<uniform> view: View;

// The perceptual roughness over which these reflections fade out. A rough
// surface blurs them, and nothing here denoises: averaged over a few rays, a
// flame in brushed metal was a cloud of bright specks.
const FADES_FROM: f32 = 0.12;
const FADES_TO: f32 = 0.35;

struct Mirror {
    place: vec3<f32>,
    normal: vec3<f32>,
    // the way the reflection comes from
    way: vec3<f32>,
    // what share of the light from there reaches the eye
    mirrored: vec3<f32>,
    // how much of what is on the image already is reflection: all of a metal's,
    // and little of anything else's
    reflected: f32,
    // 0 where there is nothing to look for
    shown: f32,
};

// The surface at pixel `id` of a viewport `size` pixels large, whose corner is
// at `corner` in the target.
fn mirror_at(id: vec2<u32>, corner: vec2<u32>, size: vec2<u32>) -> Mirror {
    var m: Mirror;
    let depth = textureLoad(depth_buffer, id + corner, 0);
    if depth <= 0.0 {
        return m;
    }
    let texel = textureLoad(gbuffer, id + corner, 0);
    let surface = gpixel_resolve(texel, depth, id, vec2<f32>(size), view.world_from_clip, view.world_position);
    let material = surface.material;
    let to_eye = normalize(view.world_position - surface.world_position);
    let head_on = mix(vec3<f32>(0.16 * material.reflectance * material.reflectance), material.base_color, material.metallic);
    m.place = surface.world_position;
    m.normal = surface.world_normal;
    m.way = reflect(-to_eye, m.normal);
    m.mirrored = head_on + (1.0 - head_on) * pow(1.0 - saturate(dot(m.normal, to_eye)), 5.0);
    m.reflected = mix((m.mirrored.r + m.mirrored.g + m.mirrored.b) / 3.0, 1.0, material.metallic);
    m.shown = 1.0 - smoothstep(FADES_FROM, FADES_TO, material.perceptual_roughness);
    return m;
}

// Lay over the image what the mirror sees: `light`, exposed, and how much of
// what is behind it still comes through.
fn lay_over(m: Mirror, pixel: vec2<u32>, light: vec3<f32>, through: vec3<f32>) {
    let was = textureLoad(image, pixel);
    let rgb = was.rgb * (1.0 - (1.0 - through) * m.reflected * m.shown) + light * m.mirrored * m.shown;
    textureStore(image, pixel, vec4<f32>(rgb, was.a));
}
