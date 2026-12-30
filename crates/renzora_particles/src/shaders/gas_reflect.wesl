// A gas emitter seen in the shiny surfaces of a camera Solari lights, for
// gpu/gas_reflect.rs. See mirror.wesl.

import bevy_solari::scene::bindings::{trace_ray, RAY_T_MIN};
import super::gas_march::{box_span, dither, march, viewport};
import super::mirror::{lay_over, mirror_at, view};

enable wgpu_ray_query;

// The most samples along a ray: fewer than the camera takes, since a
// reflection is mostly curved, small or dimmed.
const MOST_STEPS: i32 = 128;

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
    let corner = vec2<u32>(viewport.xy);
    let mirror = mirror_at(id.xy, corner, size);
    if mirror.shown <= 0.0 {
        return;
    }
    let pixel = id.xy + corner;
    let place = vec2<f32>(pixel);
    let seen = seen_along(mirror.place, mirror.way, dither(place), place);
    if seen.a <= 0.0005 {
        return;
    }
    lay_over(mirror, pixel, seen.rgb * view.exposure, vec3<f32>(1.0 - seen.a));
}
