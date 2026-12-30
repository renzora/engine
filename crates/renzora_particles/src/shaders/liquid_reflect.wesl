// A liquid seen in the shiny surfaces of a camera Solari lights, for
// gpu/particle_reflect.rs. See mirror.wesl for what a mirror is, and
// particle_reflect.wesl for the boxes, one round each of the liquid's particles.
//
// The camera's own picture of a liquid (liquid_shade.wesl) smooths the particles
// into a sheet across the screen, and a mirror has no screen of its own. So the
// surface is found where each ray meets it instead: a ball's distance from the
// middle of the particles round about (Zhu and Bridson 2005), which is level
// over a level pool where the particles' own balls would be a bed of bumps.
//
// What is behind the liquid is the reflection that is there already, tinted by
// how much liquid is in front of it. It is not bent.

import bevy_solari::scene::bindings::{trace_ray, RAY_T_MAX, RAY_T_MIN};
import super::mirror::{lay_over, mirror_at, view};

enable wgpu_ray_query;

// As in particle_reflect.wesl; tests/shaders.rs holds the two together.
// BEGIN POINT STRUCT
struct Point {
    // w the width
    center: vec4<f32>,
    // what it lies along, w the height
    axis: vec4<f32>,
    color: vec4<f32>,
    // seed, life, frame; w the turn, or how far along its ribbon (-0.5 to 0.5)
    extra: vec4<f32>,
};
// END POINT STRUCT

// BEGIN LOOK STRUCT
struct Look {
    // towards the sun
    to_sun: vec4<f32>,
    sun: vec4<f32>,
    sky: vec4<f32>,
    // over the particles' own colour; a liquid's clarity, cloudiness, roughness
    // and the space between its particles
    tint: vec4<f32>,
    // a mesh particle turns with the entity
    turn: mat4x4<f32>,
    // x what the points are, y which emitter
    what: vec4<u32>,
};
// END LOOK STRUCT

@group(1) @binding(5) var<uniform> viewport: vec4<f32>;
@group(1) @binding(6) var<storage, read> tiles: array<u32>;
@group(2) @binding(0) var particle_boxes: acceleration_structure;
@group(2) @binding(1) var<storage, read> points: array<Point>;
@group(2) @binding(2) var<uniform> look: Look;

const PI: f32 = 3.14159265;
// Water's share of light reflected head on.
const HEAD_ON: f32 = 0.02;
// How far a particle has a say in where the surface is, in spaces between
// particles. The boxes reach as far (LIQUID_REACH in gpu/particle_reflect.rs).
const REACH: f32 = 2.0;
// Steps to the surface from the first ball the ray meets.
const STEPS: u32 = 4u;

struct Surface {
    // negative inside the liquid
    distance: f32,
    normal: vec3<f32>,
    there: bool,
};

// The liquid's surface near `at`.
fn surface_at(at: vec3<f32>) -> Surface {
    let spacing = look.tint.w;
    let reach2 = REACH * REACH * spacing * spacing;
    var middle = vec3<f32>(0.0);
    var radius = 0.0;
    var weight = 0.0;
    // A ray too short to go anywhere: it finds the boxes it starts in.
    var rq: ray_query;
    rayQueryInitialize(&rq, particle_boxes, RayDesc(RAY_FLAG_NONE, 0xffu, 0.0, 1e-3 * spacing, at, vec3<f32>(0.0, 1.0, 0.0)));
    while rayQueryProceed(&rq) {
        let p = points[rayQueryGetCandidateIntersection(&rq).primitive_index].center;
        let off = p.xyz - at;
        let near = 1.0 - dot(off, off) / reach2;
        if near <= 0.0 {
            continue;
        }
        let w = near * near * near;
        middle = middle + off * w;
        radius = radius + p.w * w;
        weight = weight + w;
    }
    if weight <= 1e-6 {
        return Surface(spacing, vec3<f32>(0.0), false);
    }
    middle = middle / weight;
    let away = length(middle);
    return Surface(away - radius / weight, -middle / max(away, 1e-6), away > 1e-6);
}

fn sun_reaches(at: vec3<f32>) -> f32 {
    if dot(look.sun.rgb, look.sun.rgb) <= 0.0 {
        return 0.0;
    }
    let hit = trace_ray(at, look.to_sun.xyz, 0.01, RAY_T_MAX, RAY_FLAG_TERMINATE_ON_FIRST_HIT);
    return select(0.0, 1.0, hit.kind == RAY_QUERY_INTERSECTION_NONE);
}

// The sun's highlight (GGX, with Kelemen's visibility), without its Fresnel.
fn highlight(normal: vec3<f32>, to_eye: vec3<f32>, roughness: f32) -> f32 {
    let to_sun = look.to_sun.xyz;
    let half_way = normalize(to_sun + to_eye);
    let n_l = max(dot(normal, to_sun), 0.0);
    let n_h = max(dot(normal, half_way), 0.0);
    let l_h = max(dot(to_sun, half_way), 0.05);
    let alpha = roughness * roughness;
    let d = n_h * n_h * (alpha * alpha - 1.0) + 1.0;
    return n_l * alpha * alpha / (PI * d * d) * 0.25 / (l_h * l_h);
}

@compute @workgroup_size(8, 8, 1)
fn reflect_liquid(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_id) local: vec3<u32>) {
    // Only where mirror_tiles.wesl found this liquid may show: a quarter of a tile.
    let size = vec2<u32>(viewport.zw);
    let across = (size + 15u) / 16u;
    let tile = tiles[look.what.y * across.x * across.y + group.x];
    let id = vec2<u32>(tile & 0xffffu, tile >> 16u) * 16u + vec2<u32>(group.y & 1u, group.y >> 1u) * 8u + local.xy;
    if any(id >= size) {
        return;
    }
    let corner = vec2<u32>(viewport.xy);
    let mirror = mirror_at(id, corner, size);
    if mirror.shown <= 0.0 {
        return;
    }
    let start = mirror.place;
    let way = mirror.way;
    var any_there: ray_query;
    rayQueryInitialize(&any_there, particle_boxes, RayDesc(RAY_FLAG_NONE, 0xffu, RAY_T_MIN, RAY_T_MAX, start, way));
    if !rayQueryProceed(&any_there) {
        return;
    }
    var reach = RAY_T_MAX;
    let wall = trace_ray(start, way, RAY_T_MIN, RAY_T_MAX, RAY_FLAG_NONE);
    if wall.kind != RAY_QUERY_INTERSECTION_NONE {
        reach = wall.t;
    }

    // How much liquid the ray passes, its colour, and the first ball it meets.
    let spacing = look.tint.w;
    var first = RAY_T_MAX;
    var through = vec4<f32>(0.0);
    var rq: ray_query;
    rayQueryInitialize(&rq, particle_boxes, RayDesc(RAY_FLAG_NONE, 0xffu, RAY_T_MIN, reach, start, way));
    while rayQueryProceed(&rq) {
        let p = points[rayQueryGetCandidateIntersection(&rq).primitive_index];
        let off = p.center.xyz - start;
        let t = dot(off, way);
        if t <= 0.0 || t >= reach {
            continue;
        }
        let beside2 = dot(off, off) - t * t;
        // As liquid_splat.wesl adds it up: a ball whose chord through the middle
        // holds the liquid a particle stands for.
        let grown = p.axis.w;
        let wide = spacing * grown;
        if beside2 < wide * wide {
            let chord = 1.5 / PI * wide * sqrt(1.0 - beside2 / (wide * wide)) * p.color.a;
            through = through + vec4<f32>(p.color.rgb, 1.0) * chord;
        }
        let ball2 = p.center.w * p.center.w;
        if beside2 < ball2 {
            first = min(first, max(t - sqrt(ball2 - beside2), 0.0));
        }
    }
    if first >= reach {
        return;
    }

    var t = first;
    var normal = -way;
    for (var i = 0u; i < STEPS; i = i + 1u) {
        let s = surface_at(start + way * t);
        if !s.there {
            break;
        }
        normal = s.normal;
        // Not divided by much where the ray grazes, or it would step past.
        t = clamp(t + clamp(s.distance / max(-dot(normal, way), 0.35), -spacing, spacing), 0.0, reach);
    }
    let facing = dot(normal, -way);
    if facing < 0.02 {
        normal = normalize(normal - way * (0.02 - facing));
    }

    // From here as liquid_shade.wesl.
    let thickness = through.a;
    let tint = clamp(through.rgb / max(thickness, 1e-6), vec3<f32>(0.0), vec3<f32>(1.0));
    let depth_in = thickness / look.tint.x;
    let kept = pow(max(tint, vec3<f32>(0.002)), vec3<f32>(depth_in));
    let cloud = look.tint.y * (1.0 - exp(-3.0 * depth_in));
    let reflected = HEAD_ON + (1.0 - HEAD_ON) * pow(1.0 - saturate(dot(normal, -way)), 5.0);
    let transmitted = kept * (1.0 - reflected) * (1.0 - cloud);

    let at = start + way * t;
    let sun = look.sun.rgb * sun_reaches(at + normal * spacing);
    // A film is matte: about one particle deep, each of its bumps would catch
    // the sun.
    let film = 1.0 - smoothstep(spacing, spacing * 4.0, thickness);
    let roughness = max(clamp(look.tint.z, 0.09, 1.0), 0.65 * film);
    let shone = sun * (max(dot(normal, look.to_sun.xyz), 0.0) / PI) + look.sky.rgb;
    let light = tint * cloud * shone + reflected * (look.sky.rgb + sun * highlight(normal, -way, roughness));
    lay_over(mirror, id + corner, light * view.exposure, transmitted);
}
