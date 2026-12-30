// Walking a ray through a gas emitter's box and adding up what glows and what
// hides: what the camera's picture of a gas (gas_draw.wesl) and its reflections
// under Solari (gas_reflect.wesl) both do, so that a fire looks the same in both.
//
// RAY_TRACED is the reflections' pass. It has Solari's traced scene to ask what
// shades the smoke, where the camera's has its shadow maps.

@if(!RAY_TRACED) import bevy_pbr::render::mesh_view_bindings::lights;
@if(!RAY_TRACED) import bevy_pbr::render::mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT;
@if(!RAY_TRACED) import bevy_pbr::render::shadows::fetch_directional_shadow;
@if(!RAY_TRACED) import bevy_pbr::render::view_transformations;
@if(RAY_TRACED) import bevy_solari::scene::bindings::{trace_ray, RAY_T_MAX};

@if(RAY_TRACED) enable wgpu_ray_query;

// As in gpu/gas.wgsl; tests/shaders.rs holds the two together.
// BEGIN GAS STRUCT
struct Gas {
    // cells of air; w cells of gas to one of air
    air: vec4<u32>,
    // x 1 with a solid floor, y the particles, z 1 when the box has moved, w 1
    // when something pushes the gas
    flags: vec4<u32>,
    // the box's lowest corner, w the side of a cell of air
    origin: vec4<f32>,
    // the box's size, w the step
    size: vec4<f32>,
    world_from_box: mat4x4<f32>,
    box_from_world: mat4x4<f32>,
    box_from_sim: mat4x4<f32>,
    was_from_box: mat4x4<f32>,
    // the way up, w the time
    up: vec4<f32>,
    wind: vec4<f32>,
    // x lift, y weight, z swirl, w turbulence
    motion: vec4<f32>,
    // x fade, y cooling, z burn rate, w expansion
    decay: vec4<f32>,
    // x fuel, y heat, z smoke, w soot
    feed: vec4<f32>,
    // rgb, w density
    smoke: vec4<f32>,
    // rgb, w brightness
    flame: vec4<f32>,
    to_sun: vec4<f32>,
    sun: vec4<f32>,
    sky: vec4<f32>,
    // spheres in the box, two rows each: a centre with its radius (0 for none),
    // then a velocity with the seconds it took to come
    pushers: array<vec4<f32>, 16>,
};
// END GAS STRUCT

@group(2) @binding(0) var<uniform> gas: Gas;
// xy the viewport's corner in the target, zw its size, in pixels.
@group(2) @binding(1) var<uniform> viewport: vec4<f32>;
@group(2) @binding(2) var gas_grid: texture_3d<f32>;
@group(2) @binding(3) var light_grid: texture_3d<f32>;
@group(2) @binding(4) var smooth_sampler: sampler;

const PI: f32 = 3.14159265;
// Lookups of the level's shadows along a ray, which cost far more than a sample
// of the gas and change far slower.
@if(!RAY_TRACED) const SHADOW_LOOKUPS: i32 = 12;
@if(RAY_TRACED) const SHADOW_LOOKUPS: i32 = 3;
// What a full flame is, in kelvin.
const FULL_FLAME: f32 = 1950.0;

// BEGIN FLAME
// How bright gas at this temperature glows, 1 at a full flame. The visible part
// of a black body's light, which falls off far faster than its heat; softened,
// or only the very hottest gas would show.
fn flame_light(heat: f32) -> f32 {
    return exp(7.0 * (1.0 - 1.0 / max(heat, 0.05)));
}

// How thick the soot that glows is, over the width of the box. None where it
// is too cool to shine, or a flame would have a black skin.
fn flame_thickness(heat: f32) -> f32 {
    return 26.0 * smoothstep(0.35, 0.95, heat);
}
// END FLAME

// A black body's colour, brightest part 1: Wien's law at a red, a green and a
// blue, levelled to be white at 6500 K.
fn flame_color(heat: f32) -> vec3<f32> {
    let kelvin = clamp(heat, 0.35, 2.0) * FULL_FLAME;
    return vec3<f32>(1.0, 1.49 * exp(-2573.0 / kelvin), 3.1 * exp(-7352.0 / kelvin));
}

// Spreads the steps' banding into a fine pattern (Jimenez 2014).
fn dither(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(pixel, vec2<f32>(0.06711056, 0.00583715))));
}

// How much light coming from ahead or behind smoke turns towards the eye.
fn scatter(cosine: f32, forward: f32) -> f32 {
    let k = 1.0 + forward * forward - 2.0 * forward * cosine;
    return (1.0 - forward * forward) / (4.0 * PI * k * sqrt(k));
}

// Which of the camera's directional lights is the gas's sun, -1 where it has no
// shadows to ask about.
@if(!RAY_TRACED)
fn shadowing_sun() -> i32 {
    let to_sun = (gas.world_from_box * vec4<f32>(gas.to_sun.xyz, 0.0)).xyz;
    var best = -1;
    var nearest = 0.99 * length(to_sun);
    for (var i = 0u; i < lights.n_directional_lights; i = i + 1u) {
        let toward = dot(to_sun, lights.directional_lights[i].direction_to_light);
        if toward > nearest {
            nearest = toward;
            best = i32(i);
        }
    }
    if best >= 0 && (lights.directional_lights[best].flags & DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) == 0u {
        return -1;
    }
    return best;
}

// Any sun that shines can be traced towards.
@if(RAY_TRACED)
fn shadowing_sun() -> i32 {
    return select(-1, 0, dot(gas.sun.rgb, gas.sun.rgb) > 0.0);
}

// How much of the sun the level lets through to a place in the world. The
// smoke's own shadow is in the light volume; this is the street's.
@if(!RAY_TRACED)
fn street_sun(sun: i32, at: vec3<f32>, way: vec3<f32>, pixel: vec2<f32>) -> f32 {
    let depth = view_transformations::position_world_to_view(at).z;
    return fetch_directional_shadow(u32(sun), vec4<f32>(at, 1.0), -way, depth, pixel);
}

@if(RAY_TRACED)
fn street_sun(sun: i32, at: vec3<f32>, way: vec3<f32>, pixel: vec2<f32>) -> f32 {
    let to_sun = normalize((gas.world_from_box * vec4<f32>(gas.to_sun.xyz, 0.0)).xyz);
    let hit = trace_ray(at, to_sun, 0.01, RAY_T_MAX, RAY_FLAG_TERMINATE_ON_FIRST_HIT);
    return select(0.0, 1.0, hit.kind == RAY_QUERY_INTERSECTION_NONE);
}

// Where a ray enters the box and where it leaves it, in world distance along
// `way`. It misses where the second is no more than the first.
fn box_span(near: vec3<f32>, way: vec3<f32>) -> vec2<f32> {
    let start = (gas.box_from_world * vec4<f32>(near, 1.0)).xyz;
    let turned = (gas.box_from_world * vec4<f32>(way, 0.0)).xyz;
    let safe = select(turned, vec3<f32>(1e-7), abs(turned) < vec3<f32>(1e-7));
    let a = (gas.origin.xyz - start) / safe;
    let b = (gas.origin.xyz + gas.size.xyz - start) / safe;
    let first = min(a, b);
    let last = max(a, b);
    return vec2<f32>(max(max(first.x, first.y), max(first.z, 0.0)), min(last.x, min(last.y, last.z)));
}

// The gas between two distances along the ray from `near` along the unit `way`,
// both in the world: its light before exposure, w how much it hides of what is
// behind.
fn march(near: vec3<f32>, world_way: vec3<f32>, enter: f32, leave: f32, offset: f32, most_steps: i32, pixel: vec2<f32>) -> vec4<f32> {
    let start = (gas.box_from_world * vec4<f32>(near, 1.0)).xyz;
    // Not made a unit in the box: a step along it stays a step in the world.
    let way = (gas.box_from_world * vec4<f32>(world_way, 0.0)).xyz;
    let low = gas.origin.xyz;
    let high = low + gas.size.xyz;

    let box_speed = length(way);
    let cell = gas.origin.w / f32(gas.air.w);
    let room = (leave - enter) * box_speed;
    // Two to a cell, or the dither shows as a weave in thin flame.
    let count = clamp(i32(ceil(2.0 * room / cell)), 1, most_steps);
    let stride = (leave - enter) / f32(count);
    let thick = stride * box_speed;
    let width = min(gas.size.x, min(gas.size.y, gas.size.z));
    // Smoke scatters the sun mostly onwards, and what has bounced about in it
    // comes out any way.
    let cosine = dot(normalize(way), gas.to_sun.xyz);
    let sun = gas.sun.rgb * (0.6 * scatter(cosine, 0.45) + 0.4 / (4.0 * PI));
    // How far the light volume spread the fire's light, for its strength.
    let glow_reach = 6.0 * gas.origin.w / width;
    let glow = gas.flame.rgb * gas.flame.w * flame_color(0.9) * glow_reach;
    let edge = 3.0 * gas.origin.w;

    var light = vec3<f32>(0.0);
    var through = 1.0;
    let shading_sun = shadowing_sun();
    let shadow_every = max(count / SHADOW_LOOKUPS, 1);
    var street = 1.0;
    var next_shadow = 0;
    for (var i = 0; i < count; i = i + 1) {
        let at = start + way * (enter + stride * (f32(i) + offset));
        let uvw = (at - low) / gas.size.xyz;
        let held = textureSampleLevel(gas_grid, smooth_sampler, uvw, 0.0);
        if held.x < 0.3 && held.z < 0.002 {
            continue;
        }
        // The box's sides are where the grid ends and not where smoke does.
        let from_low = at - low;
        let from_high = high - at;
        var inner = min(min(from_low.x, from_low.z), min(from_high.x, from_high.z));
        inner = min(inner, from_high.y);
        if gas.flags.x == 0u {
            inner = min(inner, from_low.y);
        }
        let shown = smoothstep(0.0, edge, inner);
        let smoke = held.z * gas.smoke.w * shown;
        let flame = flame_thickness(held.x) / width * shown;
        let total = smoke + flame;
        if total <= 0.0 {
            continue;
        }
        let lit = textureSampleLevel(light_grid, smooth_sampler, uvw, 0.0);
        // The fourth root is light that has been scattered on the way in: it
        // gets much deeper than the direct.
        let sunlight = 0.7 * lit.x + 0.3 * sqrt(sqrt(max(lit.x, 0.0)));
        // Asked where there is smoke to be lit, and not in the clear air before.
        if shading_sun >= 0 && smoke > 0.0 && i >= next_shadow {
            street = street_sun(shading_sun, near + world_way * (enter + stride * (f32(i) + offset)), world_way, pixel);
            next_shadow = i + shadow_every;
        }
        let falls = sun * street * sunlight + gas.sky.rgb * lit.y + glow * lit.z;
        let shines = gas.flame.rgb * gas.flame.w * flame_light(held.x) * flame_color(held.x);
        let colour = (falls * gas.smoke.rgb * smoke + shines * flame) / total;
        let kept = exp(-total * thick);
        light = light + through * (1.0 - kept) * colour;
        through = through * kept;
        if through < 0.005 {
            through = 0.0;
            break;
        }
    }
    return vec4<f32>(light, 1.0 - through);
}
