//! Which parts of the screen each material is on.
//!
//! `mark` reads the visibility buffer and sets a bit per (material, tile);
//! `list` turns each material's bits into a list and an indirect draw. The
//! screen is cut into tiles, and tiles into blocks of 8 by 4, so one word of
//! bits is one block and one instance of the draw. See `render/tiles.rs`.

import super::types::{VgInstance, VgTiles, VG_NOTHING};

@group(0) @binding(0) var<uniform> tiles: VgTiles;
@group(0) @binding(1) var visibility: texture_2d<u32>;
@group(0) @binding(2) var<storage, read> visible: array<vec2<u32>>;
@group(0) @binding(3) var<storage, read> instances: array<VgInstance>;
/// `tiles.blocks` words per material id.
@group(0) @binding(4) var<storage, read_write> marks: array<atomic<u32>>;
/// `tiles.blocks` entries per material id: (block, its bits).
@group(0) @binding(5) var<storage, read_write> listed: array<vec2<u32>>;
/// An indirect draw per material id.
@group(0) @binding(6) var<storage, read_write> draws: array<atomic<u32>>;

/// The material of each pixel in the workgroup, 0 for none.
var<workgroup> material: array<u32, 256>;

@compute @workgroup_size(16, 16)
fn mark(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(local_invocation_index) index: u32,
) {
    var here = 0u;
    if all(id.xy < tiles.viewport.zw) {
        let stored = textureLoad(visibility, tiles.viewport.xy + id.xy, 0).r;
        if stored != VG_NOTHING {
            here = instances[visible[(stored - 1u) >> 7u].x].material & 0xffffu;
        }
    }
    material[index] = here;
    workgroupBarrier();

    // Only the first pixel of each patch speaks for it: neighbours mostly
    // share a material, and every pixel writing the same bit would queue up
    // on one word. Any patch has a pixel with neither its left nor its upper
    // neighbour in it, so none goes unmarked.
    if here == 0u
        || (local.x > 0u && material[index - 1u] == here)
        || (local.y > 0u && material[index - 16u] == here) {
        return;
    }
    let tile = id.xy / tiles.tile;
    let block = tile / vec2(8u, 4u);
    let within = tile % vec2(8u, 4u);
    atomicOr(
        &marks[here * tiles.blocks + block.y * tiles.across + block.x],
        1u << (within.y * 8u + within.x),
    );
}

@compute @workgroup_size(64)
fn list(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let word = id.x + id.y * groups.x * 64u;
    if word >= tiles.materials * tiles.blocks {
        return;
    }
    let bits = atomicLoad(&marks[word]);
    if bits == 0u {
        return;
    }
    let id_of = word / tiles.blocks;
    let at = atomicAdd(&draws[id_of * 4u + 1u], 1u);
    listed[id_of * tiles.blocks + at] = vec2(word % tiles.blocks, bits);
}
