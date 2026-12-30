// A liquid's particles into the camera's own textures, for gpu/liquid.rs.
//
// Two passes over the same quads: `surface` draws each particle as a ball and
// keeps the nearest one's distance, which liquid_smooth.wgsl then blends into a
// sheet; `thickness` adds up how much liquid is along each ray, and its colour.
//
// The quads are pulled from the simulation's pool, six vertices a slot; there
// is no mesh.

import bevy_render::view::View;

// As in particle3d.wesl; tests/shaders.rs holds the two together.
// BEGIN PARTICLE STRUCT
// One particle, 96 bytes. A slot is free while `lifetime` is negative; a
// live particle's lifetime is sanitized to zero or more at birth.
struct Particle {
    position: vec3<f32>,
    age: f32,
    velocity: vec3<f32>,
    lifetime: f32,
    color: vec4<f32>,
    base_color: vec4<f32>,
    size: vec2<f32>,
    base_size: vec2<f32>,
    rotation: f32,
    angular_velocity: f32,
    id: u32,
    seed: f32,
};
// END PARTICLE STRUCT

// `LiquidUniform` in gpu/liquid.rs; also in liquid_smooth.wgsl and
// liquid_shade.wesl.
struct Liquid {
    world_from_sim: mat4x4<f32>,
    // x ball radius, y thickness radius, z thickness through a ball's middle,
    // w the blend's reach, all in world units
    size: vec4<f32>,
    // x clarity, y cloudiness, z refraction, w roughness
    look: vec4<f32>,
    // xy the viewport's corner in the target, zw its size, in pixels
    viewport: vec4<f32>,
    // x texels of the half-size maps a world unit covers at distance 1 (or at
    // any, for an orthographic camera), y 1 for an orthographic
    // camera, z 1 when the scene's depth is bound
    camera: vec4<f32>,
};

@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<uniform> liquid: Liquid;
@group(0) @binding(2) var<storage, read> particles: array<Particle>;
@group(0) @binding(3) var scene_depth: texture_depth_2d;

struct Splat {
    @builtin(position) position: vec4<f32>,
    @location(0) corner: vec2<f32>,
    // The ball's middle, in view space.
    @location(1) @interpolate(flat) center: vec3<f32>,
    @location(2) @interpolate(flat) radius: f32,
    @location(3) @interpolate(flat) color: vec4<f32>,
};

fn splat(vertex: u32, ball: f32) -> Splat {
    var out: Splat;
    // Behind the near plane: a quad with no area, for a slot with no particle.
    out.position = vec4<f32>(0.0, 0.0, -1.0, 1.0);
    let slot = vertex / 6u;
    if slot >= arrayLength(&particles) {
        return out;
    }
    let p = particles[slot];
    // Not `<=`, so a NaN is not drawn either.
    if !(p.lifetime > 0.0) {
        return out;
    }
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0),
    );
    // Size Over Life thins the liquid; the graph's Size itself does not, since
    // the fluid's radius says how big a particle is.
    let grown = clamp(p.size.x / max(p.base_size.x, 1e-6), 0.0, 1.0);
    let radius = ball * grown;
    let world = liquid.world_from_sim * vec4<f32>(p.position, 1.0);
    let center = (view.view_from_world * world).xyz;
    let corner = corners[vertex % 6u];
    out.corner = corner;
    out.center = center;
    out.radius = radius;
    out.color = vec4<f32>(max(p.color.rgb, vec3<f32>(0.0)), clamp(p.color.a, 0.0, 1.0) * grown);
    // A ball the camera is inside of would cover the whole screen, so it is
    // left out: the camera sees the liquid beyond it.
    if liquid.camera.y < 0.5 && -center.z < radius {
        return out;
    }
    let at = vec3<f32>(center.xy + corner * radius, center.z);
    out.position = view.clip_from_view * vec4<f32>(at, 1.0);
    return out;
}

@vertex
fn surface_vertex(@builtin(vertex_index) vertex: u32) -> Splat {
    return splat(vertex, liquid.size.x);
}

@vertex
fn thickness_vertex(@builtin(vertex_index) vertex: u32) -> Splat {
    return splat(vertex, liquid.size.y);
}

struct Surface {
    // Distance along the view direction, and 1 for liquid; the texture is
    // cleared to 0.
    @location(0) distance: vec2<f32>,
    @builtin(frag_depth) depth: f32,
};

@fragment
fn surface(in: Splat) -> Surface {
    let r2 = dot(in.corner, in.corner);
    if r2 > 1.0 {
        discard;
    }
    let z = in.center.z + in.radius * sqrt(1.0 - r2);
    let clip = view.clip_from_view * vec4<f32>(in.center.xy + in.corner * in.radius, z, 1.0);
    return Surface(vec2<f32>(-z, 1.0), clip.z / clip.w);
}

@fragment
fn thickness(in: Splat) -> @location(0) vec4<f32> {
    let r2 = dot(in.corner, in.corner);
    if r2 > 1.0 {
        discard;
    }
    // Liquid behind something solid is not looked through. This target is
    // quarter size, so its pixel is four of the scene's.
    if liquid.camera.z > 0.5 {
        let pixel = vec2<i32>(in.position.xy * 4.0 + liquid.viewport.xy);
        let scene = textureLoad(scene_depth, pixel, 0);
        let clip = view.clip_from_view * vec4<f32>(0.0, 0.0, in.center.z, 1.0);
        if clip.z / clip.w < scene {
            discard;
        }
    }
    let through = liquid.size.z * (in.radius / max(liquid.size.y, 1e-6)) * sqrt(1.0 - r2) * in.color.a;
    return vec4<f32>(in.color.rgb * through, through);
}
