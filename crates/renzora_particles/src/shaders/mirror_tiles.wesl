// Lists, for each emitter, the parts of the picture whose shiny surfaces may
// show it, for gpu/particle_reflect.rs. Every emitter used to be looked for in
// every mirror, which took 5 ms of a street with a few dozen of them about, most
// nowhere near what the mirror showed. So the G-buffer is read once, each mirror
// ray is tested against the box round each emitter's particles, which costs next
// to nothing beside tracing it, and an emitter visits only the tiles listed for
// it.

import super::mirror::mirror_at;

struct Found {
    // The indirect dispatch: x is how many tiles to visit. y stays 4, the groups
    // of 8 by 8 pixels to a tile (as one group of 16 by 16 the rays took half as
    // long again), and z 1.
    visit: atomic<u32>,
    quarters: u32,
    one: u32,
    found: atomic<u32>,
};

// What `gather` in particle_reflect.wesl leaves: the highest corner, and the
// lowest negated, as `ordered` made them. All 0 for an emitter with no
// particles.
struct Bounds {
    high: array<u32, 3>,
    low: array<u32, 3>,
};

// A list for each emitter, one after another, each with room for every tile.
@group(0) @binding(0) var<storage, read_write> tiles: array<u32>;
@group(0) @binding(1) var<storage, read_write> args: array<Found>;
@group(0) @binding(2) var<storage, read> bounds: array<Bounds>;
@group(1) @binding(5) var<uniform> viewport: vec4<f32>;

// Pixels to a side: TILE in gpu/particle_reflect.rs.
const TILE: u32 = 16u;
// The most groups one dispatch may have, which only a mirror filling a picture
// larger than 5K reaches.
const MOST: u32 = 65535u;
// Emitters that are told apart, 32 to a word: TOLD_APART in
// gpu/particle_reflect.rs. Any more share the list after theirs, of every shiny
// tile.
const WORDS: u32 = 8u;

var<workgroup> shiny: atomic<u32>;
var<workgroup> shown: array<atomic<u32>, WORDS>;

// Back from `ordered`.
fn disordered(key: u32) -> f32 {
    return bitcast<f32>(select(~key, key & 0x7fffffffu, key >= 0x80000000u));
}

fn may_meet(b: Bounds, start: vec3<f32>, one_over: vec3<f32>) -> bool {
    let high = vec3<f32>(disordered(b.high[0]), disordered(b.high[1]), disordered(b.high[2]));
    let low = -vec3<f32>(disordered(b.low[0]), disordered(b.low[1]), disordered(b.low[2]));
    let a = (low - start) * one_over;
    let c = (high - start) * one_over;
    let near = min(a, c);
    let far = max(a, c);
    return max(max(near.x, near.y), max(near.z, 0.0)) <= min(far.x, min(far.y, far.z));
}

@compute @workgroup_size(16, 16, 1)
fn find_mirrors(
    @builtin(workgroup_id) tile: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(local_invocation_index) index: u32,
) {
    let id = tile.xy * TILE + local.xy;
    let size = vec2<u32>(viewport.zw);
    let emitters = arrayLength(&bounds);
    if all(id < size) {
        let mirror = mirror_at(id, vec2<u32>(viewport.xy), size);
        if mirror.shown > 0.0 {
            atomicStore(&shiny, 1u);
            // Never quite 0: 0 over 0 is no answer for a ray along a box's side.
            let way = select(mirror.way, vec3<f32>(1e-20), abs(mirror.way) < vec3<f32>(1e-20));
            let one_over = 1.0 / way;
            for (var i = 0u; i < min(emitters, 32u * WORDS); i = i + 1u) {
                if bounds[i].high[0] != 0u && may_meet(bounds[i], mirror.place, one_over) {
                    atomicOr(&shown[i / 32u], 1u << (i % 32u));
                }
            }
        }
    }
    workgroupBarrier();
    if index != 0u || atomicLoad(&shiny) == 0u {
        return;
    }
    let across = (size + TILE - 1u) / TILE;
    let room = across.x * across.y;
    for (var i = 0u; i < emitters; i = i + 1u) {
        if i < 32u * WORDS && (atomicLoad(&shown[i / 32u]) & (1u << (i % 32u))) == 0u {
            continue;
        }
        let at = atomicAdd(&args[i].found, 1u);
        if at < MOST {
            tiles[i * room + at] = tile.x | (tile.y << 16u);
            atomicAdd(&args[i].visit, 1u);
        }
    }
}
