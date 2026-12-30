// A gas emitter seen in the shiny surfaces of a camera Solari lights, for
// gpu/gas_reflect.rs. Solari traces solid meshes and knows nothing of a gas, so
// its finished image has mirrors with no fire in them. This looks out of each
// shiny pixel once more, for the gas alone, and lays what it sees over the
// reflection Solari found there.

import bevy_render::view::View;
import bevy_solari::realtime::gbuffer_utils::gpixel_resolve;
import bevy_solari::scene::bindings::{trace_ray, RAY_T_MIN};
import super::gas_march::{box_span, dither, march, viewport};

enable wgpu_ray_query;

@group(1) @binding(0) var image: texture_storage_2d<rgba16float, read_write>;
@group(1) @binding(1) var gbuffer: texture_2d<u32>;
@group(1) @binding(2) var depth_buffer: texture_depth_2d;
@group(1) @binding(3) var<uniform> view: View;

// The most samples along a ray: fewer than the camera takes, since a
// reflection is mostly curved, small or dimmed.
const MOST_STEPS: i32 = 128;
// The perceptual roughness over which a reflection of the gas fades out. A
// rough surface blurs it, and nothing here denoises: averaged over a few rays,
// a flame in brushed metal was a cloud of bright specks.
const FADES_FROM: f32 = 0.12;
const FADES_TO: f32 = 0.35;

// The gas along a ray out of a surface, up to the first solid thing in its way.
fn seen_along(from_place: vec3<f32>, way: vec3<f32>, offset: f32, pixel: vec2<f32>) -> vec4<f32> {
    let span = box_span(from_place, way);
    if span.y <= span.x {
        return vec4<f32>(0.0);
    }
    var leave = span.y;
    let hit = trace_ray(from_place, way, RAY_T_MIN, leave, RAY_FLAG_NONE);
    if hit.kind != RAY_QUERY_INTERSECTION_NONE {
        leave = min(leave, hit.t);
    }
    if leave <= span.x {
        return vec4<f32>(0.0);
    }
    return march(from_place, way, span.x, leave, offset, MOST_STEPS, pixel);
}

@compute @workgroup_size(8, 8, 1)
fn reflect_gas(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = vec2<u32>(viewport.zw);
    if any(id.xy >= size) {
        return;
    }
    let pixel = id.xy + vec2<u32>(viewport.xy);
    let depth = textureLoad(depth_buffer, pixel, 0);
    if depth <= 0.0 {
        return;
    }
    let surface = gpixel_resolve(textureLoad(gbuffer, pixel, 0), depth, id.xy, vec2<f32>(size), view.world_from_clip, view.world_position);
    let material = surface.material;
    let shown = 1.0 - smoothstep(FADES_FROM, FADES_TO, material.perceptual_roughness);
    if shown <= 0.0 {
        return;
    }
    let n = surface.world_normal;
    let to_eye = normalize(view.world_position - surface.world_position);
    let place = vec2<f32>(pixel);
    let seen = seen_along(surface.world_position, reflect(-to_eye, n), dither(place), place);
    if seen.a <= 0.0005 {
        return;
    }

    let head_on = mix(vec3<f32>(0.16 * material.reflectance * material.reflectance), material.base_color, material.metallic);
    let mirrored = head_on + (1.0 - head_on) * pow(1.0 - saturate(dot(n, to_eye)), 5.0);
    // What the gas hides is only the reflected part of what is there: all of a
    // metal's, and little of anything else's.
    let reflected = mix((mirrored.r + mirrored.g + mirrored.b) / 3.0, 1.0, material.metallic);
    let was = textureLoad(image, pixel);
    let rgb = was.rgb * (1.0 - seen.a * reflected * shown) + seen.rgb * view.exposure * mirrored * shown;
    textureStore(image, pixel, vec4<f32>(rgb, was.a));
}
