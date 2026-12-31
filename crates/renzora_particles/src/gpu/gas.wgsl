// The gas solver, for gpu/gas.rs. What the settings mean is in gas.rs.
//
// Two grids fill the same box. The air's holds a speed on each face of its
// cells, so the pressure solve sees every cell and no checkerboard can hide
// from it. The gas's is `detail` times as fine and holds, at the middle of each
// cell: x temperature (1 is a full flame), y fuel, z smoke, w the fuel burnt in
// a second.
//
// Places are in cells of air from the box's lowest corner ("g" below); speeds
// are in the box's units a second.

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

// As in library.wgsl; tests/shaders.rs holds the two together.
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

// A grid of the pressure solve and the next coarser one: cells, and where the
// grid starts in the buffers.
struct Level {
    fine: vec4<u32>,
    coarse: vec4<u32>,
};

@group(0) @binding(0) var<uniform> gas: Gas;
@group(0) @binding(1) var<storage, read> particles: array<Particle>;
// Four words a cell of air: the amount, and the amount times the velocity.
@group(0) @binding(2) var<storage, read_write> deposits: array<atomic<i32>>;
@group(0) @binding(3) var<storage, read_write> pressure: array<f32>;
@group(0) @binding(4) var<storage, read_write> wanted: array<f32>;
@group(0) @binding(5) var smooth_sampler: sampler;
@group(0) @binding(6) var<uniform> level: Level;
// A word a block of BLOCK cells of air, twice over: which blocks have gas in
// them, then which are near enough to one that it could come there in a step.
// Most of a box is clear air, and this is how the kernels know to leave it.
@group(0) @binding(7) var<storage, read_write> busy: array<atomic<u32>>;

@group(1) @binding(0) var air_in: texture_3d<f32>;
@group(1) @binding(1) var gas_in: texture_3d<f32>;
@group(1) @binding(2) var extra_in: texture_3d<f32>;
@group(1) @binding(3) var source_in: texture_3d<f32>;
@group(1) @binding(4) var out: texture_storage_3d<rgba16float, write>;

// Cells of air a particle reaches each way at most, as MAX_SOURCE_REACH.
const REACH: f32 = 4.0;
// The deposits are fixed point.
const AMOUNT: f32 = 4096.0;
const PUSH: f32 = 256.0;
// Fuel burns where it is this hot.
const IGNITION: vec2<f32> = vec2<f32>(0.08, 0.2);
const HOTTEST: f32 = 2.0;
const MOST_GAS: f32 = 8.0;
// Cells of air the air may cross in a step.
const FASTEST: f32 = 6.0;
// How hard a full swirl pushes, per second.
const SWIRL: f32 = 14.0;
// How soon the air takes on the speed of what is in it, and of the wind.
const SOURCE_GRIP: f32 = 25.0;
const WIND_GRIP: f32 = 1.2;

// Cells of air a block of `busy` is wide, as in gas.rs.
const BLOCK: u32 = 4u;
// Blocks gas may come from in a step: FASTEST, and a cell for the blending.
const BLOCK_REACH: i32 = 2;
// Less than this of everything is clear air. A quarter of what the picture
// leaves out, or thin smoke would keep the whole box busy for minutes.
const CLEAR: f32 = 0.0005;

fn cells() -> vec3<f32> {
    return vec3<f32>(gas.air.xyz);
}

fn finite(v: vec4<f32>) -> bool {
    return all(abs(v) < vec4<f32>(1.0e30));
}

// ── Reading the grids ───────────────────────────────────────────────────

fn outside(g: vec3<f32>) -> bool {
    let n = cells();
    let below = g.y < 0.0 && gas.flags.x == 0u;
    return below || g.x < 0.0 || g.z < 0.0 || any(g > n);
}

// The air's speed anywhere in the box. Each part of it is on its own faces.
fn speed_at(g_in: vec3<f32>) -> vec3<f32> {
    let n = cells();
    let across = clamp(g_in, vec3<f32>(0.5), n - 0.5);
    let along = clamp(g_in, vec3<f32>(0.0), n) + 0.5;
    let texel = 1.0 / (n + 1.0);
    return vec3<f32>(
        textureSampleLevel(air_in, smooth_sampler, vec3<f32>(along.x, across.y, across.z) * texel, 0.0).x,
        textureSampleLevel(air_in, smooth_sampler, vec3<f32>(across.x, along.y, across.z) * texel, 0.0).y,
        textureSampleLevel(air_in, smooth_sampler, vec3<f32>(across.x, across.y, along.z) * texel, 0.0).z,
    );
}

// A grid of values at the middles of cells. Clear air is all there is outside.
fn held_at(grid: texture_3d<f32>, g: vec3<f32>) -> vec4<f32> {
    if outside(g) {
        return vec4<f32>(0.0);
    }
    return textureSampleLevel(grid, smooth_sampler, g / cells(), 0.0);
}

// Where a place was in the box a step ago. The gas stays where it is in the
// world when the box is carried off.
fn before(g: vec3<f32>) -> vec3<f32> {
    if gas.flags.z == 0u {
        return g;
    }
    let at = gas.was_from_box * vec4<f32>(gas.origin.xyz + g * gas.origin.w, 1.0);
    return (at.xyz - gas.origin.xyz) / gas.origin.w;
}

fn cells_a_step() -> f32 {
    return gas.size.w / gas.origin.w;
}

// Where what is now at `g` came from.
fn came_from(g: vec3<f32>) -> vec3<f32> {
    let r = cells_a_step();
    let was = before(g);
    let half = was - 0.5 * r * speed_at(was);
    return was - r * speed_at(half);
}

// ── What pushes it ──────────────────────────────────────────────────────

// As MAX_PUSHERS in pusher.rs.
const MAX_PUSHERS: u32 = 8u;

// The spheres at a place: xyz how they move, w how far in one it is, 0 outside
// and 1 inside with a cell between. Over the way each came this frame, or a
// fast one would leave gas standing between the places it was.
fn pusher_at(g: vec3<f32>) -> vec4<f32> {
    if gas.flags.w == 0u {
        return vec4<f32>(0.0);
    }
    let at = gas.origin.xyz + g * gas.origin.w;
    var most = vec4<f32>(0.0);
    for (var i = 0u; i < MAX_PUSHERS; i = i + 1u) {
        let sphere = gas.pushers[2u * i];
        if !(sphere.w > 0.0) {
            continue;
        }
        let moving = gas.pushers[2u * i + 1u].xyz;
        let came = moving * max(gas.pushers[2u * i + 1u].w, gas.size.w);
        let from_center = at - sphere.xyz;
        let back = clamp(-dot(from_center, came) / max(dot(came, came), 1e-12), 0.0, 1.0);
        let inside = clamp((sphere.w - length(from_center + came * back)) / gas.origin.w + 0.5, 0.0, 1.0);
        if inside > most.w {
            most = vec4<f32>(moving, inside);
        }
    }
    return most;
}

// ── Sources ─────────────────────────────────────────────────────────────

fn deposit_index(c: vec3<u32>) -> u32 {
    return 4u * (c.x + gas.air.x * (c.y + gas.air.y * c.z));
}

@compute @workgroup_size(64)
fn scatter(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= gas.flags.y {
        return;
    }
    let p = particles[id.x];
    if p.lifetime < 0.0 || !finite(vec4<f32>(p.position, p.size.x + p.size.y)) {
        return;
    }
    let place = (gas.box_from_sim * vec4<f32>(p.position, 1.0)).xyz;
    let g = (place - gas.origin.xyz) / gas.origin.w;
    let scale = length(gas.box_from_sim[0].xyz);
    let wide = 0.25 * (abs(p.size.x) + abs(p.size.y)) * scale / gas.origin.w;
    // One that falls between the cells still has to be found by one, but gives
    // less for being small.
    let radius = clamp(wide, 1.0, REACH);
    let amount = clamp(p.color.w, 0.0, 1.0) * min(wide, 1.0);
    if !(amount > 0.0) || any(g < vec3<f32>(-REACH)) || any(g > cells() + REACH) {
        return;
    }
    var velocity = (gas.box_from_sim * vec4<f32>(p.velocity, 0.0)).xyz;
    if !finite(vec4<f32>(velocity, 0.0)) {
        velocity = vec3<f32>(0.0);
    }
    velocity = clamp(velocity, vec3<f32>(-200.0), vec3<f32>(200.0));
    let low = vec3<i32>(max(floor(g - radius), vec3<f32>(0.0)));
    let high = min(vec3<i32>(floor(g + radius)), vec3<i32>(gas.air.xyz) - 1);
    for (var z = low.z; z <= high.z; z = z + 1) {
        for (var y = low.y; y <= high.y; y = y + 1) {
            for (var x = low.x; x <= high.x; x = x + 1) {
                let c = vec3<i32>(x, y, z);
                let away = (vec3<f32>(c) + 0.5 - g) / radius;
                let near = 1.0 - dot(away, away);
                if near <= 0.0 {
                    continue;
                }
                let w = amount * near * near * (3.0 - 2.0 * near);
                let i = deposit_index(vec3<u32>(c));
                atomicAdd(&deposits[i], i32(w * AMOUNT));
                atomicAdd(&deposits[i + 1u], i32(w * velocity.x * PUSH));
                atomicAdd(&deposits[i + 2u], i32(w * velocity.y * PUSH));
                atomicAdd(&deposits[i + 3u], i32(w * velocity.z * PUSH));
            }
        }
    }
}

// The deposits as a texture: xyz the sources' speed, w how full of them the
// cell is. Leaves the deposits empty.
@compute @workgroup_size(4, 4, 4)
fn gather(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id >= gas.air.xyz) {
        return;
    }
    let i = deposit_index(id);
    let amount = f32(atomicExchange(&deposits[i], 0)) / AMOUNT;
    let push = vec3<f32>(
        f32(atomicExchange(&deposits[i + 1u], 0)),
        f32(atomicExchange(&deposits[i + 2u], 0)),
        f32(atomicExchange(&deposits[i + 3u], 0)),
    ) / PUSH;
    let speed = select(vec3<f32>(0.0), push / max(amount, 1e-6), amount > 1e-3);
    textureStore(out, id, vec4<f32>(speed, clamp(amount, 0.0, 1.0)));
}

// ── Where there is gas ──────────────────────────────────────────────────

fn block_index(c: vec3<u32>) -> u32 {
    let n = gas.air.xyz / BLOCK;
    return c.x + n.x * (c.y + n.y * c.z);
}

fn block_count() -> u32 {
    let n = gas.air.xyz / BLOCK;
    return n.x * n.y * n.z;
}

// Whether gas could be in this cell of air, or beside it.
fn near_gas(c: vec3<u32>) -> bool {
    return atomicLoad(&busy[block_count() + block_index(c / BLOCK)]) != 0u;
}

@compute @workgroup_size(4, 4, 4)
fn reach(@builtin(global_invocation_id) id: vec3<u32>) {
    let n = gas.air.xyz / BLOCK;
    if any(id >= n) {
        return;
    }
    let low = max(vec3<i32>(id) - BLOCK_REACH, vec3<i32>(0));
    let high = min(vec3<i32>(id) + BLOCK_REACH, vec3<i32>(n) - 1);
    var found = 0u;
    for (var z = low.z; z <= high.z; z = z + 1) {
        for (var y = low.y; y <= high.y; y = y + 1) {
            for (var x = low.x; x <= high.x; x = x + 1) {
                found = found | atomicLoad(&busy[block_index(vec3<u32>(vec3<i32>(x, y, z)))]);
            }
        }
    }
    atomicStore(&busy[block_count() + block_index(id)], found);
}

// Forget where the gas is, for `react` to say again.
@compute @workgroup_size(4, 4, 4)
fn forget(@builtin(global_invocation_id) id: vec3<u32>) {
    if all(id < gas.air.xyz / BLOCK) {
        atomicStore(&busy[block_index(id)], 0u);
    }
}

// ── The gas ─────────────────────────────────────────────────────────────

fn gas_cell(id: vec3<u32>) -> vec3<f32> {
    return (vec3<f32>(id) + 0.5) / f32(gas.air.w);
}

@compute @workgroup_size(4, 4, 4)
fn carry(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id >= gas.air.xyz * gas.air.w) {
        return;
    }
    // A box that moved may bring gas from anywhere in it.
    if gas.flags.z == 0u && !near_gas(id / gas.air.w) {
        textureStore(out, id, vec4<f32>(0.0));
        return;
    }
    textureStore(out, id, held_at(gas_in, came_from(gas_cell(id))));
}

// MacCormack: carried forward and back again, the gas should be where it was,
// and half of how far off it is is what `carry` blurred away. Where that goes
// past the values round where the gas came from, it is ringing and not detail,
// and the blurred value stands: held at the limit instead, every other column
// of cells kept it, and a flame came out with teeth.
@compute @workgroup_size(4, 4, 4)
fn sharpen(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id >= gas.air.xyz * gas.air.w) {
        return;
    }
    let carried = textureLoad(extra_in, id, 0);
    // Clear air came from clear air, which there is nothing to sharpen in.
    if all(carried == vec4<f32>(0.0)) {
        textureStore(out, id, carried);
        return;
    }
    let g = gas_cell(id);
    let r = cells_a_step();
    let half = g + 0.5 * r * speed_at(g);
    let onward = g + r * speed_at(half);
    let start = came_from(g);
    // With the box moving there is no one place to compare.
    if gas.flags.z != 0u || outside(start) || outside(onward) {
        textureStore(out, id, carried);
        return;
    }
    let back = held_at(extra_in, onward);
    let better = carried + 0.5 * (textureLoad(gas_in, id, 0) - back);
    let last = vec3<i32>(gas.air.xyz * gas.air.w) - 1;
    let corner = vec3<i32>(floor(start * f32(gas.air.w) - 0.5));
    var low = vec4<f32>(1.0e30);
    var high = vec4<f32>(-1.0e30);
    for (var i = 0; i < 8; i = i + 1) {
        let at = clamp(corner + vec3<i32>(i & 1, (i >> 1u) & 1, i >> 2u), vec3<i32>(0), last);
        let v = textureLoad(gas_in, at, 0);
        low = min(low, v);
        high = max(high, v);
    }
    let rings = (better < low) | (better > high);
    textureStore(out, id, select(better, carried, rings));
}

@compute @workgroup_size(4, 4, 4)
fn react(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id >= gas.air.xyz * gas.air.w) {
        return;
    }
    let dt = gas.size.w;
    var held = max(textureLoad(gas_in, id, 0), vec4<f32>(0.0));
    if !finite(held) {
        held = vec4<f32>(0.0);
    }
    // A source fills its cells rather than adding to them, so how much gas
    // there is does not follow the frame rate or how many particles overlap.
    var full = held_at(source_in, gas_cell(id)).w;
    if full <= 0.0 && all(held == vec4<f32>(0.0)) {
        textureStore(out, id, held);
        return;
    }
    let clear = 1.0 - pusher_at(gas_cell(id)).w;
    held = held * clear;
    full = full * clear;
    var heat = max(held.x, gas.feed.y * full);
    var fuel = max(held.y, gas.feed.x * full);
    var smoke = max(held.z, gas.feed.z * full);

    let lit = smoothstep(IGNITION.x, IGNITION.y, heat);
    let burnt = fuel * lit * (1.0 - exp(-gas.decay.z * dt));
    fuel = fuel - burnt;
    heat = heat + burnt;
    smoke = smoke + burnt * gas.feed.w;

    // Hot gas shines its heat away by the fourth power of its temperature, so
    // a flame has an end while warm smoke goes on rising. Solved exactly: a
    // step of it cannot overshoot.
    let cooled = 1.0 + 3.0 * gas.decay.y * dt * heat * heat * heat;
    let thin = exp(-gas.decay.x * dt);
    heat = heat * pow(cooled, -1.0 / 3.0) * thin;
    let most = vec4<f32>(HOTTEST, MOST_GAS, MOST_GAS, 60.0);
    // Fuel that never met a flame thins out as smoke does.
    let left = min(vec4<f32>(heat, fuel * thin, smoke * thin, burnt / dt), most);
    if all(left < vec4<f32>(CLEAR)) {
        textureStore(out, id, vec4<f32>(0.0));
        return;
    }
    atomicStore(&busy[block_index(id / gas.air.w / BLOCK)], 1u);
    textureStore(out, id, left);
}

// ── The air ─────────────────────────────────────────────────────────────

fn middle_speed(c_in: vec3<i32>) -> vec3<f32> {
    let c = clamp(c_in, vec3<i32>(0), vec3<i32>(gas.air.xyz) - 1);
    let low = textureLoad(air_in, c, 0).xyz;
    let high = vec3<f32>(
        textureLoad(air_in, c + vec3<i32>(1, 0, 0), 0).x,
        textureLoad(air_in, c + vec3<i32>(0, 1, 0), 0).y,
        textureLoad(air_in, c + vec3<i32>(0, 0, 1), 0).z,
    );
    return 0.5 * (low + high);
}

// xyz how the air turns, w how fast.
@compute @workgroup_size(4, 4, 4)
fn turning(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id >= gas.air.xyz) {
        return;
    }
    let c = vec3<i32>(id);
    let x = middle_speed(c + vec3<i32>(1, 0, 0)) - middle_speed(c - vec3<i32>(1, 0, 0));
    let y = middle_speed(c + vec3<i32>(0, 1, 0)) - middle_speed(c - vec3<i32>(0, 1, 0));
    let z = middle_speed(c + vec3<i32>(0, 0, 1)) - middle_speed(c - vec3<i32>(0, 0, 1));
    let curl = vec3<f32>(y.z - z.y, z.x - x.z, x.y - y.x) / (2.0 * gas.origin.w);
    textureStore(out, id, vec4<f32>(curl, length(curl)));
}

fn turn_rate(c: vec3<i32>) -> f32 {
    return textureLoad(extra_in, clamp(c, vec3<i32>(0), vec3<i32>(gas.air.xyz) - 1), 0).w;
}

// Stirring that never gathers or thins the air: each octave is an ABC flow,
// which has no divergence, turned and bent by the one before so that no
// pattern shows.
fn stirring(p_in: vec3<f32>, time: f32) -> vec3<f32> {
    let turn = mat3x3<f32>(vec3<f32>(0.0, 0.8, 0.6), vec3<f32>(-0.8, 0.36, -0.48), vec3<f32>(-0.6, -0.48, 0.64));
    var p = p_in;
    var out_speed = vec3<f32>(0.0);
    // Together about 1 at their strongest.
    var strength = 0.25;
    var bend = vec3<f32>(0.0);
    for (var i = 0; i < 3; i = i + 1) {
        let q = p + bend + time * vec3<f32>(0.9, -1.3, 1.1) * (1.0 + f32(i) * 0.7);
        bend = vec3<f32>(sin(q.z) + cos(q.y), sin(q.x) + cos(q.z), sin(q.y) + cos(q.x));
        out_speed = out_speed + strength * bend;
        p = turn * p * 1.93;
        strength = strength * 0.6;
    }
    return out_speed;
}

// Everything that pushes the air, at the middles of its cells.
@compute @workgroup_size(4, 4, 4)
fn force(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id >= gas.air.xyz) {
        return;
    }
    let c = vec3<i32>(id);
    let g = vec3<f32>(id) + 0.5;
    let held = held_at(gas_in, g);
    var push = gas.up.xyz * (gas.motion.x * held.x - gas.motion.y * held.z);

    // Vorticity confinement: towards the middle of each swirl, crossed with
    // the way it turns, is round it.
    let curl = textureLoad(extra_in, c, 0);
    let slope = vec3<f32>(
        turn_rate(c + vec3<i32>(1, 0, 0)) - turn_rate(c - vec3<i32>(1, 0, 0)),
        turn_rate(c + vec3<i32>(0, 1, 0)) - turn_rate(c - vec3<i32>(0, 1, 0)),
        turn_rate(c + vec3<i32>(0, 0, 1)) - turn_rate(c - vec3<i32>(0, 0, 1)),
    );
    let steep = length(slope);
    if steep > 1e-4 {
        push = push + gas.motion.z * SWIRL * gas.origin.w * cross(slope / steep, curl.xyz);
    }

    if gas.motion.w > 0.0 && held.x + held.z > 0.0 {
        // Waves a few to the box's width, whatever its size, and only where
        // there is gas: stirring clear air moves nothing that is seen.
        let width = min(gas.size.x, min(gas.size.y, gas.size.z));
        let p = (gas.origin.xyz + g * gas.origin.w) * (12.0 / width);
        let here = clamp(held.x * 1.5 + held.z, 0.0, 1.0);
        push = push + gas.motion.w * here * stirring(p, gas.up.w);
    }
    textureStore(out, id, vec4<f32>(push, 0.0));
}

fn stepped(g: vec3<f32>) -> vec3<f32> {
    let dt = gas.size.w;
    let was = before(g);
    let start = was - cells_a_step() * speed_at(was);
    var speed = gas.wind.xyz;
    if !outside(start) {
        speed = speed_at(start);
        if gas.flags.z != 0u {
            // Said in the box as it was; the same way in the box as it is.
            let turned = vec4<f32>(speed, 0.0) * gas.was_from_box;
            speed = turned.xyz;
        }
    }
    speed = speed + dt * held_at(extra_in, g).xyz;
    speed = speed + (gas.wind.xyz - speed) * (1.0 - exp(-WIND_GRIP * dt)) * f32(any(gas.wind.xyz != vec3<f32>(0.0)));
    let source = held_at(source_in, g);
    // The speed is the sources' own where there are any, but the texture blends
    // it with the nothing beside them, as it does the amount.
    speed = speed + (source.xyz - speed) * source.w * (1.0 - exp(-SOURCE_GRIP * dt));
    let pusher = pusher_at(g);
    speed = mix(speed, pusher.xyz, pusher.w);
    if !finite(vec4<f32>(speed, 0.0)) {
        speed = vec3<f32>(0.0);
    }
    let limit = FASTEST / cells_a_step();
    return clamp(speed, vec3<f32>(-limit), vec3<f32>(limit));
}

@compute @workgroup_size(4, 4, 4)
fn move_air(@builtin(global_invocation_id) id: vec3<u32>) {
    let n = gas.air.xyz;
    if any(id > n) {
        return;
    }
    // The grid is a cell larger than the box, for the far faces. A face of one
    // direction has no place in the last layer of the others.
    let low = vec3<f32>(id);
    let mid = low + 0.5;
    let in_box = id < n;
    var speed = vec3<f32>(0.0);
    if in_box.y && in_box.z {
        speed.x = stepped(vec3<f32>(low.x, mid.y, mid.z)).x;
    }
    if in_box.x && in_box.z && (id.y > 0u || gas.flags.x == 0u) {
        speed.y = stepped(vec3<f32>(mid.x, low.y, mid.z)).y;
    }
    if in_box.x && in_box.y {
        speed.z = stepped(vec3<f32>(mid.x, mid.y, low.z)).z;
    }
    textureStore(out, id, vec4<f32>(speed, 0.0));
}

// ── Pressure ────────────────────────────────────────────────────────────
//
// The air may not gather anywhere, beyond what burning gas swells. In units
// where a cell is 1, the pressure `p` that sees to it solves
//     sum over the six neighbours of (p_there - p_here) = wanted.
// Open sides are at pressure 0, half a cell out, so the neighbour there is
// -p_here; a floor lets nothing through, so it is p_here. Solved by multigrid,
// which takes the same few rounds at any size where plain relaxation takes as
// many as the grid is wide.

fn cell_index(c: vec3<i32>, grid: vec4<u32>) -> u32 {
    let u = vec3<u32>(c);
    return grid.w + u.x + grid.x * (u.y + grid.y * u.z);
}

// The neighbours' part of the sum, and how often `p_here` is taken from it.
fn around(c: vec3<i32>, grid: vec4<u32>) -> vec2<f32> {
    let n = vec3<i32>(grid.xyz);
    var sum = 0.0;
    var own = 0.0;
    for (var axis = 0u; axis < 3u; axis = axis + 1u) {
        for (var side = -1; side <= 1; side = side + 2) {
            var at = c;
            at[axis] = at[axis] + side;
            if at[axis] >= 0 && at[axis] < n[axis] {
                sum = sum + pressure[cell_index(at, grid)];
                own = own + 1.0;
            } else if !(axis == 1u && side < 0 && gas.flags.x == 1u) {
                own = own + 2.0;
            }
        }
    }
    return vec2<f32>(sum, own);
}

@compute @workgroup_size(4, 4, 4)
fn gathering(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id >= gas.air.xyz) {
        return;
    }
    let c = vec3<i32>(id);
    let low = textureLoad(air_in, c, 0).xyz;
    let leaving = textureLoad(air_in, c + vec3<i32>(1, 0, 0), 0).x - low.x
        + textureLoad(air_in, c + vec3<i32>(0, 1, 0), 0).y - low.y
        + textureLoad(air_in, c + vec3<i32>(0, 0, 1), 0).z - low.z;
    let swelling = gas.decay.w * held_at(gas_in, vec3<f32>(id) + 0.5).w * gas.origin.w;
    wanted[cell_index(c, level.fine)] = leaving - swelling;
}

// Half the cells at once, those whose neighbours are all in the other half.
fn relax(id: vec3<u32>, colour: u32) {
    let c = vec3<u32>(id.x * 2u + ((id.y + id.z + colour) & 1u), id.y, id.z);
    if any(c >= level.fine.xyz) {
        return;
    }
    let near = around(vec3<i32>(c), level.fine);
    let i = cell_index(vec3<i32>(c), level.fine);
    pressure[i] = (near.x - wanted[i]) / max(near.y, 1.0);
}

@compute @workgroup_size(4, 4, 4)
fn relax_red(@builtin(global_invocation_id) id: vec3<u32>) {
    relax(id, 0u);
}

@compute @workgroup_size(4, 4, 4)
fn relax_black(@builtin(global_invocation_id) id: vec3<u32>) {
    relax(id, 1u);
}

// What the fine grid still gets wrong, for the coarse one to correct. Its cells
// are two wide, so its sum counts four times as much.
@compute @workgroup_size(4, 4, 4)
fn coarsen(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id >= level.coarse.xyz) {
        return;
    }
    var sum = 0.0;
    for (var i = 0; i < 8; i = i + 1) {
        let c = vec3<i32>(id) * 2 + vec3<i32>(i & 1, (i >> 1u) & 1, i >> 2u);
        let near = around(c, level.fine);
        let at = cell_index(c, level.fine);
        sum = sum + wanted[at] - (near.x - near.y * pressure[at]);
    }
    let at = cell_index(vec3<i32>(id), level.coarse);
    wanted[at] = 0.5 * sum;
    pressure[at] = 0.0;
}

fn coarse_pressure(c_in: vec3<i32>) -> f32 {
    let n = vec3<i32>(level.coarse.xyz);
    let c = clamp(c_in, vec3<i32>(0), n - 1);
    var sign = 1.0;
    for (var axis = 0u; axis < 3u; axis = axis + 1u) {
        let floor_side = axis == 1u && c_in.y < 0 && gas.flags.x == 1u;
        if c[axis] != c_in[axis] && !floor_side {
            sign = -sign;
        }
    }
    return sign * pressure[cell_index(c, level.coarse)];
}

@compute @workgroup_size(4, 4, 4)
fn refine(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id >= level.fine.xyz) {
        return;
    }
    // A fine cell's middle is a quarter of a coarse cell from the nearest
    // coarse middle, on the side its number says.
    let home = vec3<i32>(id / 2u);
    let side = vec3<i32>(id & vec3<u32>(1u)) * 2 - 1;
    var sum = 0.0;
    for (var i = 0; i < 8; i = i + 1) {
        let far = vec3<i32>(i & 1, (i >> 1u) & 1, i >> 2u);
        let w = select(vec3<f32>(0.75), vec3<f32>(0.25), far == vec3<i32>(1));
        sum = sum + w.x * w.y * w.z * coarse_pressure(home + far * side);
    }
    let at = cell_index(vec3<i32>(id), level.fine);
    pressure[at] = pressure[at] + sum;
}

// Take the pressure's push off the air, after which it gathers nowhere.
@compute @workgroup_size(4, 4, 4)
fn settle(@builtin(global_invocation_id) id: vec3<u32>) {
    let n = gas.air.xyz;
    if any(id > n) {
        return;
    }
    var speed = textureLoad(air_in, id, 0).xyz;
    for (var axis = 0u; axis < 3u; axis = axis + 1u) {
        let a = (axis + 1u) % 3u;
        let b = (axis + 2u) % 3u;
        if id[a] >= n[a] || id[b] >= n[b] {
            speed[axis] = 0.0;
            continue;
        }
        var under = vec3<i32>(id);
        under[axis] = under[axis] - 1;
        if id[axis] == 0u {
            if axis == 1u && gas.flags.x == 1u {
                speed[axis] = 0.0;
            } else {
                speed[axis] = speed[axis] - 2.0 * pressure[cell_index(vec3<i32>(id), level.fine)];
            }
        } else if id[axis] == n[axis] {
            speed[axis] = speed[axis] + 2.0 * pressure[cell_index(under, level.fine)];
        } else {
            let here = pressure[cell_index(vec3<i32>(id), level.fine)];
            speed[axis] = speed[axis] - here + pressure[cell_index(under, level.fine)];
        }
        // Again, now the pressure has had its say: it does not know a sphere is
        // solid, and would let the air through one that stands still.
        if gas.flags.w != 0u {
            var face = vec3<f32>(id) + 0.5;
            face[axis] = f32(id[axis]);
            let pusher = pusher_at(face);
            speed[axis] = mix(speed[axis], pusher[axis], pusher.w);
        }
    }
    textureStore(out, id, vec4<f32>(speed, 0.0));
}

// ── Light ───────────────────────────────────────────────────────────────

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

// The share of light that gets through the smoke from `g` along `way`.
fn clear_way(g: vec3<f32>, way: vec3<f32>, steps: i32, stride_in: f32) -> f32 {
    var stride = stride_in;
    var at = g;
    var depth = 0.0;
    for (var i = 0; i < steps; i = i + 1) {
        at = at + way * stride;
        if outside(at) || at.y < 0.0 {
            break;
        }
        depth = depth + held_at(gas_in, at).z * stride;
        stride = stride * 1.15;
    }
    return exp(-depth * gas.origin.w * gas.smoke.w);
}

// At half the air's resolution: x the sun's light that arrives, y the sky's,
// z how brightly the fire there shines, w 1 in a block with gas in or near it
// and 0 in clear air, which a ray through the box skips (gas_march.wesl).
@compute @workgroup_size(4, 4, 4)
fn light(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id >= gas.air.xyz / 2u) {
        return;
    }
    // Nobody asks what light falls where there is no smoke for it to fall on.
    if !near_gas(id * 2u) {
        textureStore(out, id, vec4<f32>(1.0, 1.0, 0.0, 0.0));
        return;
    }
    let g = (vec3<f32>(id) + 0.5) * 2.0;
    var sun = 1.0;
    if any(gas.to_sun.xyz != vec3<f32>(0.0)) {
        sun = clear_way(g, gas.to_sun.xyz, 18, 1.2);
    }
    let up = gas.up.xyz;
    let side = normalize(cross(up, select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), abs(up.x) > 0.7)));
    let other = cross(up, side);
    var sky = clear_way(g, up, 6, 2.0);
    for (var i = 0; i < 4; i = i + 1) {
        let around_way = select(side, other, (i & 1) == 1) * select(1.0, -1.0, i > 1);
        sky = sky + clear_way(g, normalize(0.5 * up + around_way), 6, 2.0);
    }
    var glow = 0.0;
    for (var i = 0; i < 8; i = i + 1) {
        let at = g + vec3<f32>(vec3<i32>(i & 1, (i >> 1u) & 1, i >> 2u)) - 0.5;
        let heat = held_at(gas_in, at).x;
        glow = glow + 0.125 * flame_light(heat) * flame_thickness(heat);
    }
    textureStore(out, id, vec4<f32>(sun, sky / 5.0, glow, 1.0));
}

// The shadows a little softer, and the fire's light spread far, one way at a
// time.
fn spread(id: vec3<u32>, way: vec3<i32>) {
    let size = vec3<i32>(gas.air.xyz / 2u);
    let c = vec3<i32>(id);
    if any(c >= size) {
        return;
    }
    var shade = vec2<f32>(0.0);
    var glow = 0.0;
    var total = 0.0;
    for (var i = -9; i <= 9; i = i + 1) {
        let at = c + way * i;
        let held = textureLoad(extra_in, clamp(at, vec3<i32>(0), size - 1), 0);
        if abs(i) <= 1 {
            shade = shade + held.xy * select(0.25, 0.5, i == 0);
        }
        let w = exp(-abs(f32(i)) / 3.0);
        total = total + w;
        // Nothing burns outside the box.
        if all(at >= vec3<i32>(0)) && all(at < size) {
            glow = glow + w * held.z;
        }
    }
    let near = textureLoad(extra_in, c, 0).w;
    textureStore(out, id, vec4<f32>(shade, glow / total, near));
}

@compute @workgroup_size(4, 4, 4)
fn spread_x(@builtin(global_invocation_id) id: vec3<u32>) {
    spread(id, vec3<i32>(1, 0, 0));
}

@compute @workgroup_size(4, 4, 4)
fn spread_y(@builtin(global_invocation_id) id: vec3<u32>) {
    spread(id, vec3<i32>(0, 1, 0));
}

@compute @workgroup_size(4, 4, 4)
fn spread_z(@builtin(global_invocation_id) id: vec3<u32>) {
    spread(id, vec3<i32>(0, 0, 1));
}

// Clear a texture, for a gas that starts again.
@compute @workgroup_size(4, 4, 4)
fn empty(@builtin(global_invocation_id) id: vec3<u32>) {
    if all(id < textureDimensions(out)) {
        textureStore(out, id, vec4<f32>(0.0));
    }
}
