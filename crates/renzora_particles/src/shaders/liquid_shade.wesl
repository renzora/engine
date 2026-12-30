// The liquid itself, for gpu/liquid.rs: a fullscreen draw over the finished
// opaque scene, which it has a copy of to look through.
//
// The pipeline is Bevy's deferred lighting one with this shader put in its
// place, so group 0 is the camera's whole lighting state and
// `apply_pbr_lighting` gives the liquid the scene's own lights, shadows and sky.

import bevy_pbr::render::mesh_view_bindings::view;
import bevy_pbr::render::pbr_functions;
import bevy_pbr::render::pbr_types;
import bevy_pbr::render::mesh_types::MESH_FLAGS_SHADOW_RECEIVER_BIT;
import bevy_pbr::render::view_transformations;
@if(DEPTH_PREPASS) import bevy_pbr::prepass::utils as prepass_utils;

struct Liquid {
    world_from_sim: mat4x4<f32>,
    size: vec4<f32>,
    // x clarity, y cloudiness, z refraction, w roughness
    look: vec4<f32>,
    viewport: vec4<f32>,
    camera: vec4<f32>,
};

@group(2) @binding(0) var<uniform> liquid: Liquid;
@group(2) @binding(1) var distance_map: texture_2d<f32>;
@group(2) @binding(2) var thickness_map: texture_2d<f32>;
@group(2) @binding(3) var thickness_sampler: sampler;
@group(2) @binding(4) var scene: texture_2d<f32>;

// Water's refractive index, and the share of light it reflects head on.
const INDEX: f32 = 1.33;
const HEAD_ON: f32 = 0.02;
// Further than this into the liquid a ray no longer bends the picture more:
// what it would show is mostly off the screen.
const DEEPEST_BEND: f32 = 1.5;

@vertex
fn vertex(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32(index >> 1u), f32(index & 1u)) * 2.0;
    return vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
}

// A point of the surface in view space, from a pixel of the viewport.
fn view_point(pixel: vec2<f32>, distance: f32) -> vec3<f32> {
    let uv = pixel / liquid.viewport.zw;
    let h = view.view_from_clip * vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 1.0, 1.0);
    let near = h.xyz / h.w;
    if liquid.camera.y > 0.5 {
        return vec3<f32>(near.xy, -distance);
    }
    return near * (distance / max(-near.z, 1e-9));
}

// x the liquid's distance, 0 for none, y how much of the surroundings it covers.
fn map_at(texel: vec2<i32>) -> vec2<f32> {
    let last = vec2<i32>(textureDimensions(distance_map)) - vec2<i32>(1);
    return textureLoad(distance_map, clamp(texel, vec2<i32>(0), last), 0).xy;
}

struct Sheet {
    distance: f32,
    // 0..1; the liquid's outline is where this crosses a half.
    cover: f32,
};

// The distance map between its texels, `at` being in texels. The map is half
// the picture's size, and read a texel at a time would show it. Texels further than a few balls from
// `near` are another sheet, and averaging the two would be on neither.
fn sheet_at(at: vec2<f32>, near: f32) -> Sheet {
    let corner = floor(at - 0.5);
    let f = at - 0.5 - corner;
    let reach = liquid.size.x * 4.0;
    var out = Sheet(0.0, 0.0);
    var weight = 0.0;
    for (var i = 0; i < 4; i = i + 1) {
        let step = vec2<i32>(i & 1, i >> 1u);
        let d = map_at(vec2<i32>(corner) + step);
        let s = select(vec2<f32>(1.0) - f, f, step == vec2<i32>(1));
        let w = s.x * s.y;
        out.cover = out.cover + d.y * w;
        if d.x > 0.0 && abs(d.x - near) < reach {
            out.distance = out.distance + d.x * w;
            weight = weight + w;
        }
    }
    if weight > 0.0 {
        out.distance = out.distance / weight;
    }
    return out;
}

// The step across the surface to the next texel, by whichever side is on the
// same sheet: across an edge the difference is a cliff and not a slope.
fn slope(at: vec2<f32>, scale: vec2<f32>, here: vec3<f32>, way: vec2<f32>) -> vec3<f32> {
    let a = sheet_at(at + way, -here.z).distance;
    let b = sheet_at(at - way, -here.z).distance;
    let ahead = view_point((at + way) * scale, a) - here;
    let behind = here - view_point((at - way) * scale, b);
    if a > 0.0 && b > 0.0 {
        return ahead + behind;
    }
    if a > 0.0 {
        return ahead;
    }
    if b > 0.0 {
        return behind;
    }
    // Alone: flat to the camera.
    return view_point((at + way) * scale, -here.z) - here;
}

struct Out {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

@fragment
fn fragment(@builtin(position) position: vec4<f32>) -> Out {
    let pixel = vec2<i32>(position.xy - liquid.viewport.xy);
    // Pixels to a texel of the map: 2, or a hair less when the size is odd.
    let scale = liquid.viewport.zw / vec2<f32>(textureDimensions(distance_map));
    let at = (vec2<f32>(pixel) + 0.5) / scale;
    let near = map_at(vec2<i32>(at)).x;
    let sheet = sheet_at(at, near);
    // The outline, a pixel soft. The derivative is taken before anything is
    // discarded: it needs uniform control flow.
    let edge = max(fwidth(sheet.cover), 1e-4);
    let shown = clamp((sheet.cover - 0.5) / edge + 0.5, 0.0, 1.0);
    if near <= 0.0 || shown <= 0.0 {
        discard;
    }
    let here = view_point(vec2<f32>(pixel) + 0.5, sheet.distance);
    let clip = view.clip_from_view * vec4<f32>(here, 1.0);
    let depth = clip.z / clip.w;

    let right = slope(at, scale, here, vec2<f32>(1.0, 0.0));
    let up = slope(at, scale, here, vec2<f32>(0.0, -1.0));
    var normal = normalize(cross(right, up));
    let ortho = liquid.camera.y > 0.5;
    let to_eye = select(normalize(-here), vec3<f32>(0.0, 0.0, 1.0), ortho);
    // At the outline the surface is the side of a ball and not of the liquid,
    // and mirrors whatever is beyond as a dark rim. It is turned to the camera
    // there, which thin water at an edge nearly is.
    let inner = smoothstep(0.5, 0.95, sheet.cover);
    normal = normalize(mix(to_eye, normal, inner));
    // A normal off its own edge would reflect from behind.
    let facing = dot(normal, to_eye);
    if facing < 0.02 {
        normal = normalize(normal + to_eye * (0.02 - facing));
    }

    // A surface that turns within a pixel catches the sun in one pixel and not
    // the next, as a row of sparkles, so it is made as rough as it turns
    // (Tokuyoshi and Kaplanyan 2019). Turning the outline to the camera sweeps
    // it past the sun as well, so there it is matte.
    let turn_x = dpdx(normal);
    let turn_y = dpdy(normal);
    let turning = min(0.5 * (dot(turn_x, turn_x) + dot(turn_y, turn_y)), 0.5);
    let smooth_roughness = clamp(liquid.look.w, 0.045, 1.0);
    let alpha = smooth_roughness * smooth_roughness;
    let through = textureSampleLevel(thickness_map, thickness_sampler, (vec2<f32>(pixel) + 0.5) / liquid.viewport.zw, 0.0);
    let thickness = max(through.a, 0.0);
    // A film about one particle deep is a bed of bumps the liquid does not
    // have, each of them a mirror for the sun: it is a wet sheen instead.
    let film = 1.0 - smoothstep(liquid.size.y, liquid.size.y * 4.0, thickness);
    let own = max(pow(min(alpha * alpha + turning, 1.0), 0.25), 0.65 * film);
    let roughness = mix(1.0, own, inner);

    let tint = clamp(through.rgb / max(thickness, 1e-6), vec3<f32>(0.0), vec3<f32>(1.0));

    // Where the light seen through the surface comes from: the ray bent at the
    // surface and followed for the liquid's thickness.
    let inward = refract(-to_eye, normal, 1.0 / mix(1.0, INDEX, liquid.look.z));
    let exit = here + inward * min(thickness, DEEPEST_BEND);
    let exit_clip = view.clip_from_view * vec4<f32>(exit, 1.0);
    let exit_uv = exit_clip.xy / max(exit_clip.w, 1e-6) * vec2<f32>(0.5, -0.5) + 0.5;
    let most = vec2<i32>(liquid.viewport.zw) - vec2<i32>(1);
    var source = clamp(vec2<i32>(exit_uv * liquid.viewport.zw), vec2<i32>(0), most) + vec2<i32>(liquid.viewport.xy);
    // Something in front of the liquid cannot be seen through it.
    @if(DEPTH_PREPASS) {
        if prepass_utils::prepass_depth(vec4<f32>(vec2<f32>(source) + 0.5, 0.0, 0.0), 0u) > depth {
            source = vec2<i32>(position.xy);
        }
    }
    let behind = textureLoad(scene, source, 0).rgb;

    // Light is absorbed towards the liquid's colour as it goes through, and a
    // cloudy liquid replaces it with its own.
    let depth_in = thickness / liquid.look.x;
    let kept = pow(max(tint, vec3<f32>(0.002)), vec3<f32>(depth_in));
    let cloud = liquid.look.y * (1.0 - exp(-3.0 * depth_in));
    let grazing = pow(1.0 - clamp(dot(normal, to_eye), 0.0, 1.0), 5.0);
    let reflected = HEAD_ON + (1.0 - HEAD_ON) * grazing;
    let transmitted = behind * kept * (1.0 - reflected) * (1.0 - cloud);

    let world_normal = normalize(view_transformations::direction_view_to_world(normal));
    let world = vec4<f32>(view_transformations::position_view_to_world(here), 1.0);
    var pbr_input = pbr_types::pbr_input_new();
    // Only the clouded part is lit as a solid; the rest was lit already, as the
    // scene behind.
    pbr_input.material.base_color = vec4<f32>(tint * cloud, 1.0);
    pbr_input.material.perceptual_roughness = roughness;
    pbr_input.material.metallic = 0.0;
    // Bevy squares this into 0.16 r^2: water's 0.02.
    // None at the outline: matte, it still caught enough light to be drawn round
    // the liquid as a thin grey line.
    pbr_input.material.reflectance = vec3<f32>(0.354 * inner);
    pbr_input.frag_coord = vec4<f32>(position.xy, depth, 1.0);
    pbr_input.world_position = world;
    pbr_input.world_normal = world_normal;
    pbr_input.N = world_normal;
    pbr_input.V = pbr_functions::calculate_view(world, ortho);
    pbr_input.is_orthographic = ortho;
    pbr_input.flags = MESH_FLAGS_SHADOW_RECEIVER_BIT;
    var lit = vec4<f32>(pbr_functions::apply_pbr_lighting(pbr_input).rgb, 1.0);

    // Fog, and tonemapping where the camera does it in the shader. There the
    // copied scene has been tonemapped already, and must not be twice.
    @if(TONEMAP_IN_SHADER) {
        lit = pbr_functions::main_pass_post_lighting_processing(pbr_input, lit);
        lit = vec4<f32>(lit.rgb + transmitted, 1.0);
    } @else {
        lit = vec4<f32>(lit.rgb + transmitted, 1.0);
        lit = pbr_functions::main_pass_post_lighting_processing(pbr_input, lit);
    }
    let bare = textureLoad(scene, vec2<i32>(position.xy), 0).rgb;
    return Out(vec4<f32>(mix(bare, lit.rgb, shown), 1.0), depth);
}
