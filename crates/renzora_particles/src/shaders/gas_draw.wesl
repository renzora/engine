// A gas emitter's box seen by a camera, for gpu/gas_draw.rs: a fullscreen draw
// that walks each pixel's ray through the box (gas_march.wesl).
//
// The pipeline is Bevy's deferred lighting one with this shader put in its
// place, as liquid_shade.wesl's is, for the camera's own tonemapping.

import bevy_pbr::render::mesh_view_bindings::view;
import bevy_pbr::render::view_transformations;
import super::gas_march::{box_span, dither, march, viewport};
@if(DEPTH_PREPASS) import bevy_pbr::prepass::utils as prepass_utils;
@if(TONEMAP_IN_SHADER) import bevy_core_pipeline::tonemapping::tone_mapping;

// The most samples along a ray.
const MOST_STEPS: i32 = 320;

@vertex
fn vertex(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32(index >> 1u), f32(index & 1u)) * 2.0;
    return vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
}

fn world_at(pixel: vec2<f32>, depth: f32) -> vec3<f32> {
    let uv = (pixel - viewport.xy) / viewport.zw;
    let h = view.world_from_clip * vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), depth, 1.0);
    return h.xyz / h.w;
}

struct Out {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

@fragment
fn fragment(@builtin(position) position: vec4<f32>) -> Out {
    // The ray, from the near plane so an orthographic camera works too.
    let near = world_at(position.xy, 1.0);
    let ahead = world_at(position.xy, 0.5);
    let world_way = normalize(ahead - near);
    let span = box_span(near, world_way);
    let enter = span.x;
    var leave = span.y;
    @if(DEPTH_PREPASS) {
        let solid = prepass_utils::prepass_depth(position, 0u);
        if solid > 0.0 {
            leave = min(leave, dot(world_at(position.xy, solid) - near, world_way));
        }
    }
    if leave <= enter {
        discard;
    }
    let seen = march(near, world_way, enter, leave, dither(position.xy), MOST_STEPS, position.xy);
    let hidden = seen.a;
    if hidden <= 0.0005 {
        discard;
    }
    var rgb = seen.rgb * view.exposure;
    // What the camera has drawn so far is tonemapped already, so this must be
    // too, as it would be if it were solid.
    @if(TONEMAP_IN_SHADER) {
        rgb = tone_mapping(vec4<f32>(rgb / hidden, 1.0), view.color_grading).rgb * hidden;
    }
    // The near side of the box, so that what the depth buffer has in front of
    // all of it (water, which no prepass knows) hides it.
    let entry = view_transformations::position_world_to_clip(near + world_way * max(enter, 1e-4));
    return Out(vec4<f32>(rgb, hidden), clamp(entry.z / entry.w, 0.0, 1.0));
}
