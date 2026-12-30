// Particles seen in the shiny surfaces of a camera Solari lights, for
// gpu/particle_reflect.rs. See mirror.wesl for what a mirror is.
//
// Two jobs:
//
// GATHER writes out each of an emitter's particles where it stands in the world,
// with a box round it, for the GPU to build a structure of boxes that a ray can
// search. GPU_PARTICLES reads them from the simulation's own pool, by the fetch
// the camera's vertex shader uses; without it the CPU has listed them.
//
// The other (`reflect_particles`) looks along each mirror's reflection for the
// boxes, works out where the ray meets the particle in each, and colours that
// with the very functions the camera's picture is drawn with.
//
// A particle turns to face whoever looks at it, so here it faces the ray: it
// could not be a triangle turned to the camera, which a mirror sees edge on.

@if(GATHER && GPU_PARTICLES) import super::particle3d::{fetch, params, particles, Vertex};
@if(!GATHER) import bevy_solari::scene::bindings::{trace_ray, RAY_T_MAX, RAY_T_MIN};
@if(!GATHER) import super::mirror::{lay_over, mirror_at, view, Mirror};
@if(!GATHER) import super::particle3d::{
    blend_mode, mesh_orientation, params, particle_color, particle_texture, sheet_uv, texel_mip, VertexOut
};

@if(!GATHER) enable wgpu_ray_query;

// A particle, or one end of a stretch of ribbon. gpu/particle_reflect.rs's
// `Point`; also in liquid_reflect.wesl.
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

// What the points are.
const QUADS: u32 = 0u;
const RIBBON: u32 = 1u;
const TUBE: u32 = 2u;
const MESHES: u32 = 3u;
// A liquid's, for liquid_reflect.wesl to find its surface among.
const LIQUID: u32 = 4u;

@if(GATHER) {
struct Gathering {
    world_from_mesh: mat4x4<f32>,
    // the camera, w a pixel's size a metre from it, for sizes in pixels (0 for
    // sizes in metres)
    eye: vec4<f32>,
    // x how many to write, y what they are, z a ribbon's rows, w which emitter
    counts: vec4<u32>,
    // x how far a mesh reaches at size 1, or a liquid's particle at all; y the
    // radius of a liquid's balls
    reach: vec4<f32>,
};

// The box round all of an emitter's boxes, for mirror_tiles.wesl: the highest
// corner, and then the lowest negated, so that both are the highest of something.
struct Bounds {
    corners: array<atomic<u32>, 6>,
};

@group(0) @binding(0) var<uniform> gathering: Gathering;
@group(0) @binding(1) var<storage, read_write> bounds: array<Bounds>;
// Bits and not floats, for a box that is no box is one that starts at NaN, and
// a compiler may assume that arithmetic never makes one.
@group(1) @binding(0) var<storage, read_write> boxes: array<u32>;
@group(2) @binding(0) var<storage, read_write> points: array<Point>;

// This group's share of `bounds`, so that thousands of particles do not queue
// for the same six numbers.
var<workgroup> reached: array<atomic<u32>, 6>;

// A float as a number that sorts the same way, for there are no atomic floats.
// 0 is below them all.
fn ordered(x: f32) -> u32 {
    let bits = bitcast<u32>(x);
    return select(bits | 0x80000000u, ~bits, bits >= 0x80000000u);
}

fn finite(x: f32) -> bool {
    return (bitcast<u32>(x) & 0x7fffffffu) < 0x7f800000u;
}
}
@if(GATHER && !GPU_PARTICLES) @group(3) @binding(0) var<storage, read> given: array<Point>;

@if(GATHER && !GPU_PARTICLES)
fn point_at(item: u32, end: u32) -> Point {
    if gathering.counts.y == RIBBON || gathering.counts.y == TUBE {
        return given[item * 2u + end];
    }
    return given[item];
}

@if(GATHER && GPU_PARTICLES)
fn point_at(item: u32, end: u32) -> Point {
    if gathering.counts.y == LIQUID {
        // Straight from the pool: a liquid has no look for the fetch to go by.
        let p = particles[item];
        // Size Over Life thins it, as in liquid_splat.wesl. The test is not
        // `<=`, so a NaN is no particle either.
        let grown = select(0.0, clamp(p.size.x / max(p.base_size.x, 1e-6), 0.0, 1.0), p.lifetime > 0.0);
        let color = vec4<f32>(max(p.color.rgb, vec3<f32>(0.0)), clamp(p.color.a, 0.0, 1.0));
        return Point(vec4<f32>(p.position, gathering.reach.y * grown), vec4<f32>(0.0, 0.0, 0.0, grown), color, vec4<f32>(0.0));
    }
    var slot_corner = vec3<f32>(0.0, 0.0, f32(item));
    let ribbon = gathering.counts.y == RIBBON || gathering.counts.y == TUBE;
    if ribbon {
        // A trail is a strip to a slot; a ribbon through the particles has a
        // strip to each stretch (see the ribbon fetch).
        let rows = gathering.counts.z;
        slot_corner.y = f32(item % rows + end);
        slot_corner.z = f32(item / rows);
    }
    let p = fetch(Vertex(0u, slot_corner));
    let turn = select(p.size_rot_frame.z, p.corner.y, ribbon);
    return Point(
        vec4<f32>(p.center, p.size_rot_frame.x),
        vec4<f32>(p.axis, p.size_rot_frame.y),
        p.color,
        vec4<f32>(p.extra.x, p.extra.y, p.size_rot_frame.w, turn),
    );
}

@if(GATHER)
fn in_world(p: Point) -> Point {
    var out = p;
    let center = (gathering.world_from_mesh * vec4<f32>(p.center.xyz, 1.0)).xyz;
    var scale = 1.0;
    if gathering.eye.w > 0.0 {
        scale = gathering.eye.w * distance(center, gathering.eye.xyz);
    }
    out.center = vec4<f32>(center, p.center.w * scale);
    // A mesh turns in its own space, and only then with the entity.
    if gathering.counts.y != MESHES {
        out.axis = vec4<f32>((gathering.world_from_mesh * vec4<f32>(p.axis.xyz, 0.0)).xyz, 0.0);
    }
    out.axis.w = p.axis.w * scale;
    return out;
}

@if(GATHER)
fn write_box(item: u32, low: vec3<f32>, high: vec3<f32>, there: bool) {
    let at = item * 6u;
    boxes[at] = select(0x7fc00000u, bitcast<u32>(low.x), there);
    boxes[at + 1u] = bitcast<u32>(low.y);
    boxes[at + 2u] = bitcast<u32>(low.z);
    boxes[at + 3u] = bitcast<u32>(high.x);
    boxes[at + 4u] = bitcast<u32>(high.y);
    boxes[at + 5u] = bitcast<u32>(high.z);
    // One lost particle must not spoil the box round them all.
    if !there || !finite(low.x + low.y + low.z) || !finite(high.x + high.y + high.z) {
        return;
    }
    for (var i = 0u; i < 3u; i = i + 1u) {
        atomicMax(&reached[i], ordered(high[i]));
        atomicMax(&reached[i + 3u], ordered(-low[i]));
    }
}

@if(GATHER)
@compute @workgroup_size(64)
fn gather(@builtin(global_invocation_id) id: vec3<u32>, @builtin(local_invocation_index) index: u32) {
    gather_one(id.x);
    workgroupBarrier();
    if index < 6u {
        atomicMax(&bounds[gathering.counts.w].corners[index], atomicLoad(&reached[index]));
    }
}

@if(GATHER)
fn gather_one(item: u32) {
    if item >= gathering.counts.x {
        return;
    }
    let what = gathering.counts.y;
    let a = in_world(point_at(item, 0u));
    if what == RIBBON || what == TUBE {
        let b = in_world(point_at(item, 1u));
        points[item * 2u] = a;
        points[item * 2u + 1u] = b;
        let ra = 0.5 * abs(a.center.w);
        let rb = 0.5 * abs(b.center.w);
        let there = max(ra, rb) > 0.0 && distance(a.center.xyz, b.center.xyz) > 1e-7;
        write_box(item, min(a.center.xyz - ra, b.center.xyz - rb), max(a.center.xyz + ra, b.center.xyz + rb), there);
        return;
    }
    points[item] = a;
    let size = abs(vec2<f32>(a.center.w, a.axis.w));
    var r: f32;
    if what == MESHES {
        r = max(size.x, size.y) * gathering.reach.x;
    } else if what == LIQUID {
        r = gathering.reach.x;
    } else {
        // Whichever way it is turned.
        r = 0.5 * length(size);
    }
    var extent = vec3<f32>(r);
    let along = length(a.axis.xyz);
    if what == QUADS && along > 1e-6 && a.extra.w == 0.0 {
        // A long streak stays a thin box.
        extent = min(extent,0.5 * (abs(a.axis.xyz / along) * size.y + size.x));
    }
    write_box(item, a.center.xyz - extent, a.center.xyz + extent, max(size.x, size.y) > 0.0);
}

@if(!GATHER) {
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
}

@if(!GATHER && MESH_PARTICLES) {
struct Corner {
    position: vec3<f32>,
    u: f32,
    normal: vec3<f32>,
    v: f32,
};

// The one mesh every particle is a copy of.
@group(2) @binding(3) var one_mesh: acceleration_structure;
@group(2) @binding(4) var<storage, read> mesh_corners: array<Corner>;
@group(2) @binding(5) var<storage, read> mesh_indices: array<u32>;
}

@if(!GATHER) {
const PI: f32 = 3.14159265;
// Layers of blended particle kept in order. Any farther are blended together as
// they come, which is behind all of these and mostly hidden by them.
const LAYERS: u32 = 8u;

struct Layer {
    // premultiplied, exposed
    color: vec4<f32>,
    t: f32,
};

// Where a ray meets a particle.
struct Meeting {
    t: f32,
    corner: vec2<f32>,
    color: vec4<f32>,
    // seed, life, frame
    extra: vec3<f32>,
    normal: vec3<f32>,
    // across the particle, for the texture's mip
    size: vec2<f32>,
};

struct Ray {
    start: vec3<f32>,
    way: vec3<f32>,
    right: vec3<f32>,
    up: vec3<f32>,
    // to the first solid thing
    reach: f32,
    // from the eye to the mirror
    walked: f32,
};

var<private> ray: Ray;
var<private> layers: array<Layer, LAYERS>;
var<private> layer_count: u32;
var<private> behind: vec4<f32>;
var<private> added: vec3<f32>;
var<private> filtered: vec3<f32>;
// The nearest of the solid ones, before it is lit.
var<private> solid_t: f32;
var<private> solid_color: vec3<f32>;
var<private> solid_normal: vec3<f32>;
// The sun's shadow, asked once for all the blended layers: they are near each
// other, and a ray for each would cost more than the rest of this. -1 unasked.
var<private> sunlit: f32;

fn sun_reaches(at: vec3<f32>) -> f32 {
    if dot(look.sun.rgb, look.sun.rgb) <= 0.0 {
        return 0.0;
    }
    let hit = trace_ray(at, look.to_sun.xyz, 0.01, RAY_T_MAX, RAY_FLAG_TERMINATE_ON_FIRST_HIT);
    return select(0.0, 1.0, hit.kind == RAY_QUERY_INTERSECTION_NONE);
}

// A lit particle in the sun and the sky. The camera's has every light on it;
// this is a reflection of it.
fn lit(color: vec3<f32>, normal: vec3<f32>, sun: f32) -> vec3<f32> {
    let falls = look.sun.rgb * (max(dot(normal, look.to_sun.xyz), 0.0) * sun / PI) + look.sky.rgb;
    return color * falls * view.exposure;
}

fn keep_layer(new_layer: Layer) {
    var l = new_layer;
    for (var i = 0u; i < layer_count; i = i + 1u) {
        if l.t < layers[i].t {
            let farther = layers[i];
            layers[i] = l;
            l = farther;
        }
    }
    if layer_count < LAYERS {
        layers[layer_count] = l;
        layer_count = layer_count + 1u;
    } else {
        behind = l.color + behind * (1.0 - l.color.a);
    }
}

// Add what the ray meets to what it sees.
fn meet(m: Meeting) {
    if m.t <= RAY_T_MIN || m.t >= min(ray.reach, solid_t) {
        return;
    }
    let texels = vec2<f32>(textureDimensions(particle_texture)) / max(params.sheet.xy, vec2<f32>(1.0));
    let pixel = 2.0 * (ray.walked + m.t) / (view.clip_from_view[1][1] * max(viewport.w, 1.0));
    texel_mip = max(log2(pixel * max(texels.x / max(m.size.x, 1e-6), texels.y / max(m.size.y, 1e-6))), 0.0);

    var v: VertexOut;
    v.uv = sheet_uv(m.corner, m.extra.z);
    v.corner = m.corner;
    v.color = m.color * look.tint;
    v.extra = vec4<f32>(m.extra, 0.0);
    var c = particle_color(v);
    let blend = blend_mode();
    let shone_on = params.surface.x > 0.5;

    if blend == 3u || blend == 4u || blend == 6u {
        if blend != 3u && c.a < params.surface.w {
            return;
        }
        solid_t = m.t;
        solid_color = c.rgb;
        solid_normal = m.normal;
        return;
    }
    // Soft where it nears the solid thing behind it.
    if params.shading.z > 0.0 {
        let fade = clamp((ray.reach - m.t) / params.shading.z, 0.0, 1.0);
        if blend == 0u {
            c.a = c.a * fade;
        } else {
            c = c * fade;
        }
    }
    if blend == 1u {
        added = added + c.rgb;
        return;
    }
    if blend == 5u {
        filtered = filtered * max(1.0 - c.a + c.rgb, vec3<f32>(0.0));
        return;
    }
    if blend == 0u {
        c = vec4<f32>(c.rgb * c.a, c.a);
    }
    if max(c.a, max(c.r, max(c.g, c.b))) <= 0.0005 {
        return;
    }
    if shone_on {
        if sunlit < 0.0 {
            sunlit = sun_reaches(ray.start + ray.way * m.t);
        }
        c = vec4<f32>(lit(c.rgb, m.normal, sunlit), c.a);
    }
    keep_layer(Layer(c, m.t));
}

// Which way is sideways for something lying along `axis`, looked at down the ray.
fn sideways(axis: vec3<f32>) -> vec3<f32> {
    let side = cross(axis, -ray.way);
    let len = length(side);
    if len > 1e-4 * length(axis) && len > 0.0 {
        return side / len;
    }
    return ray.right;
}

fn meet_quad(p: Point) {
    let size = vec2<f32>(p.center.w, p.axis.w);
    var right = ray.right;
    var up = ray.up;
    let along = length(p.axis.xyz);
    if params.mode.y > 0.5 && along > 1e-6 {
        let axis = p.axis.xyz / along;
        let side = cross(axis, -ray.way);
        let len = length(side);
        // Straight down it there is no side to turn to, as in place_quad.
        if len > 1e-4 {
            right = side / len;
            up = axis;
        }
    }
    var normal = cross(right, up);
    if dot(normal, ray.way) > 0.0 {
        normal = -normal;
    }
    let to_it = p.center.xyz - ray.start;
    let t = dot(to_it, normal) / dot(ray.way, normal);
    let off = ray.way * t - to_it;
    let at = vec2<f32>(dot(off, right), dot(off, up));
    let c = cos(p.extra.w);
    let s = sin(p.extra.w);
    if size.x == 0.0 || size.y == 0.0 {
        return;
    }
    // Scaled and then not turned: place_quad turns the corner and then sizes it.
    let share = at / size;
    let corner = vec2<f32>(share.x * c + share.y * s, share.y * c - share.x * s);
    if any(abs(corner) > vec2<f32>(0.5)) {
        return;
    }
    meet(Meeting(t, corner, p.color, p.extra.xyz, normal, abs(size)));
}

fn turned(a: vec2<f32>, b: vec2<f32>) -> f32 {
    return a.x * b.y - a.y * b.x;
}

// One triangle of a ribbon looked at down the ray, so that the ray is a point at
// the middle. Its corners are places across and along, z how far off. Returns
// the weights of the corners, or all 0.
fn inside(a: vec3<f32>, b: vec3<f32>, c: vec3<f32>) -> vec3<f32> {
    let w = vec3<f32>(turned(b.xy, c.xy), turned(c.xy, a.xy), turned(a.xy, b.xy));
    let area = w.x + w.y + w.z;
    if area == 0.0 {
        return vec3<f32>(0.0);
    }
    let share = w / area;
    // Not both sides' edges, or the middle of a ribbon would be drawn twice.
    if share.x < 0.0 || share.y < 0.0 || share.z < 0.0 {
        return vec3<f32>(0.0);
    }
    return share;
}

fn seen_down_ray(p: vec3<f32>) -> vec3<f32> {
    let off = p - ray.start;
    return vec3<f32>(dot(off, ray.right), dot(off, ray.up), dot(off, ray.way));
}

fn meet_ribbon(a: Point, b: Point) {
    // The same edge for both stretches that meet at a point, as the camera's
    // strip has, so that a bend neither opens nor overlaps.
    let across_a = sideways(a.axis.xyz) * (0.5 * a.center.w);
    let across_b = sideways(b.axis.xyz) * (0.5 * b.center.w);
    let a0 = seen_down_ray(a.center.xyz - across_a);
    let a1 = seen_down_ray(a.center.xyz + across_a);
    let b0 = seen_down_ray(b.center.xyz - across_b);
    let b1 = seen_down_ray(b.center.xyz + across_b);
    // corner.x and the share of `b`
    var at: vec2<f32>;
    var t: f32;
    var w = inside(a0, a1, b1);
    if w.x + w.y + w.z > 0.0 {
        at = vec2<f32>(-0.5 * w.x + 0.5 * (w.y + w.z), w.z);
        t = dot(w, vec3<f32>(a0.z, a1.z, b1.z));
    } else {
        w = inside(a0, b1, b0);
        if w.x + w.y + w.z <= 0.0 {
            return;
        }
        at = vec2<f32>(0.5 * w.y - 0.5 * (w.x + w.z), w.y + w.z);
        t = dot(w, vec3<f32>(a0.z, b1.z, b0.z));
    }
    let extra = mix(a.extra, b.extra, at.y);
    let size = vec2<f32>(max(abs(a.center.w), abs(b.center.w)), ribbon_length(a, b));
    meet(Meeting(t, vec2<f32>(at.x, extra.w), mix(a.color, b.color, at.y), vec3<f32>(extra.xy, a.extra.z), -ray.way, size));
}

// How long the whole ribbon is, going by this stretch's share of it.
fn ribbon_length(a: Point, b: Point) -> f32 {
    return distance(a.center.xyz, b.center.xyz) / max(abs(b.extra.w - a.extra.w), 1e-4);
}

// A tube's stretch is a cone, cut where it bends by the plane that halves the
// bend. The camera draws a tube's near side and its far one, so both are met.
fn meet_tube(a: Point, b: Point) {
    let line = b.center.xyz - a.center.xyz;
    let long2 = dot(line, line);
    if long2 <= 0.0 {
        return;
    }
    // From beside the tube and not from the mirror, which may be far off.
    let near = dot(a.center.xyz - ray.start, ray.way);
    let from_a = ray.start + ray.way * near - a.center.xyz;
    let along_way = dot(ray.way, line) / long2;
    let along_from = dot(from_a, line) / long2;
    let d = ray.way - line * along_way;
    let o = from_a - line * along_from;
    let ra = 0.5 * abs(a.center.w);
    let widens = 0.5 * abs(b.center.w) - ra;
    let r0 = ra + widens * along_from;
    let r1 = widens * along_way;
    let qa = dot(d, d) - r1 * r1;
    let qb = dot(o, d) - r0 * r1;
    let qc = dot(o, o) - r0 * r0;
    let under = qb * qb - qa * qc;
    if under <= 0.0 || abs(qa) < 1e-9 {
        return;
    }
    let root = sqrt(under);
    var cut_a = a.axis.xyz;
    var cut_b = b.axis.xyz;
    if dot(cut_a, line) <= 0.0 { cut_a = line; }
    if dot(cut_b, line) <= 0.0 { cut_b = line; }
    for (var side = -1.0; side < 2.0; side = side + 2.0) {
        let s = (-qb + side * root) / qa;
        let place = from_a + ray.way * s;
        if dot(place, cut_a) < 0.0 || dot(place - line, cut_b) >= 0.0 || r0 + r1 * s < 0.0 {
            continue;
        }
        let share = clamp(along_from + along_way * s, 0.0, 1.0);
        let normal = normalize(o + d * s);
        // The way round, from the side as place_tube counts it.
        let over = sideways(line);
        let toward = cross(over, normalize(line));
        let way_round = fract(atan2(dot(normal, toward), dot(normal, over)) / (2.0 * PI));
        let extra = mix(a.extra, b.extra, share);
        let size = vec2<f32>(2.0 * PI * max(ra, 1e-6), ribbon_length(a, b));
        meet(Meeting(near + s, vec2<f32>(way_round - 0.5, extra.w), mix(a.color, b.color, share), vec3<f32>(extra.xy, a.extra.z), normal, size));
    }
}
}

@if(!GATHER && MESH_PARTICLES)
fn meet_mesh(p: Point) {
    let scale = vec3<f32>(p.center.w, p.axis.w, p.center.w);
    if any(scale == vec3<f32>(0.0)) {
        return;
    }
    let entity = mat3x3<f32>(look.turn[0].xyz, look.turn[1].xyz, look.turn[2].xyz);
    let turn = entity * mesh_orientation(p.axis.xyz, p.extra.x, p.extra.w);
    // The ray in the mesh's own space, and not made a unit there, so that a
    // step along it is still a step in the world.
    let start = ((ray.start - p.center.xyz) * turn) / scale;
    let way = (ray.way * turn) / scale;
    var rq: ray_query;
    rayQueryInitialize(&rq, one_mesh, RayDesc(RAY_FLAG_FORCE_NO_OPAQUE, 0xffu, RAY_T_MIN, min(ray.reach, solid_t), start, way));
    while rayQueryProceed(&rq) {
        let hit = rayQueryGetCandidateIntersection(&rq);
        let first = hit.primitive_index * 3u;
        let a = mesh_corners[mesh_indices[first]];
        let b = mesh_corners[mesh_indices[first + 1u]];
        let c = mesh_corners[mesh_indices[first + 2u]];
        let w = vec3<f32>(1.0 - hit.barycentrics.x - hit.barycentrics.y, hit.barycentrics);
        let uv = w.x * vec2<f32>(a.u, a.v) + w.y * vec2<f32>(b.u, b.v) + w.z * vec2<f32>(c.u, c.v);
        var normal = turn * ((w.x * a.normal + w.y * b.normal + w.z * c.normal) / abs(scale));
        normal = normal / max(length(normal), 1e-6);
        if dot(normal, ray.way) > 0.0 {
            normal = -normal;
        }
        meet(Meeting(hit.t, vec2<f32>(uv.x - 0.5, 0.5 - uv.y), p.color, p.extra.xyz, normal, abs(scale.xy)));
    }
}

@if(!GATHER) {
fn all_particles(farthest: f32) -> RayDesc {
    return RayDesc(RAY_FLAG_NONE, 0xffu, RAY_T_MIN, farthest, ray.start, ray.way);
}

@compute @workgroup_size(8, 8, 1)
fn reflect_particles(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_id) local: vec3<u32>) {
    // Only where mirror_tiles.wesl found this emitter may show: a quarter of a tile.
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
    ray.start = mirror.place;
    ray.way = mirror.way;
    ray.walked = distance(view.world_position, mirror.place);
    // The camera's way up, seen in the mirror, so that a card is the same way up
    // there as it is to the camera.
    let up = reflect(view.world_from_view[1].xyz, mirror.normal);
    var right = cross(ray.way, up);
    if dot(right, right) < 1e-8 {
        right = cross(ray.way, view.world_from_view[0].xyz);
    }
    ray.right = normalize(right);
    ray.up = cross(ray.right, ray.way);

    // Most mirrors see no particle, and those are not worth a ray through the
    // level to find how far they see.
    var any_there: ray_query;
    rayQueryInitialize(&any_there, particle_boxes, all_particles(RAY_T_MAX));
    if !rayQueryProceed(&any_there) {
        return;
    }
    ray.reach = RAY_T_MAX;
    let wall = trace_ray(ray.start, ray.way, RAY_T_MIN, RAY_T_MAX, RAY_FLAG_NONE);
    if wall.kind != RAY_QUERY_INTERSECTION_NONE {
        ray.reach = wall.t;
    }

    filtered = vec3<f32>(1.0);
    solid_t = RAY_T_MAX;
    sunlit = -1.0;
    var rq: ray_query;
    rayQueryInitialize(&rq, particle_boxes, all_particles(ray.reach));
    while rayQueryProceed(&rq) {
        let i = rayQueryGetCandidateIntersection(&rq).primitive_index;
        let was_solid = solid_t;
        @if(MESH_PARTICLES) {
            meet_mesh(points[i]);
        }
        @if(!MESH_PARTICLES) {
            if look.what.x == RIBBON {
                meet_ribbon(points[2u * i], points[2u * i + 1u]);
            } else if look.what.x == TUBE {
                meet_tube(points[2u * i], points[2u * i + 1u]);
            } else {
                meet_quad(points[i]);
            }
        }
        if solid_t < was_solid {
            // Nothing past it is worth looking at.
            rayQueryGenerateIntersection(&rq, solid_t);
        }
    }

    var light = added;
    var through = filtered;
    if solid_t < RAY_T_MAX {
        light = solid_color;
        if params.surface.x > 0.5 {
            light = lit(solid_color, solid_normal, sun_reaches(ray.start + ray.way * solid_t + solid_normal * 0.01));
        }
        through = vec3<f32>(0.0);
    }
    for (var i = 0u; i < layer_count; i = i + 1u) {
        light = light + through * layers[i].color.rgb;
        through = through * (1.0 - layers[i].color.a);
    }
    light = light + through * behind.rgb;
    through = through * (1.0 - behind.a);
    if all(light <= vec3<f32>(0.00001)) && all(through >= vec3<f32>(0.9995)) {
        return;
    }
    lay_over(mirror, id + corner, light, through);
}
}
