// Lists the parts of the picture that have a shiny surface in them, for
// gpu/particle_reflect.rs. Every emitter is looked for in every mirror, and
// thirty of them each reading the whole G-buffer took 2.7 ms to find that there
// was none. So it is read once, and each emitter visits only what is listed.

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

@group(0) @binding(0) var<storage, read_write> tiles: array<u32>;
@group(0) @binding(1) var<storage, read_write> args: Found;
@group(1) @binding(5) var<uniform> viewport: vec4<f32>;

// Pixels to a side: TILE in gpu/particle_reflect.rs.
const TILE: u32 = 16u;
// The most groups one dispatch may have, which only a mirror filling a picture
// larger than 5K reaches.
const MOST: u32 = 65535u;

var<workgroup> shiny: atomic<u32>;

@compute @workgroup_size(16, 16, 1)
fn find_mirrors(
    @builtin(workgroup_id) tile: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(local_invocation_index) index: u32,
) {
    let id = tile.xy * TILE + local.xy;
    let size = vec2<u32>(viewport.zw);
    if all(id < size) && mirror_at(id, vec2<u32>(viewport.xy), size).shown > 0.0 {
        atomicStore(&shiny, 1u);
    }
    workgroupBarrier();
    if index == 0u && atomicLoad(&shiny) == 1u {
        let at = atomicAdd(&args.found, 1u);
        if at < MOST {
            tiles[at] = tile.x | (tile.y << 16u);
            atomicAdd(&args.visit, 1u);
        }
    }
}
