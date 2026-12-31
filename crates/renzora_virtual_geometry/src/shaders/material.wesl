//! The vertex half of every material pass: the tiles of the screen the
//! material is on (`tiles.wesl`), placed at that material's id as depth. The
//! fragment half is the material's own shader, compiled with
//! `MESHLET_MESH_MATERIAL_PASS` so it reads its surface from
//! `resolve_vertex_output` instead of a vertex stage.

import super::types::VgTiles;

@group(constants::VG_GROUP) @binding(8) var<uniform> vg_tiles: VgTiles;
@group(constants::VG_GROUP) @binding(9) var<storage, read> vg_listed: array<vec2<u32>>;

/// A block of 32 tiles, two triangles each.
const BLOCK_VERTICES: u32 = 192u;

@vertex
fn vertex(
    @builtin(vertex_index) vertex_input: u32,
    @builtin(instance_index) instance: u32,
) -> @builtin(position) vec4<f32> {
    let material_id = vertex_input / BLOCK_VERTICES;
    let index = vertex_input % BLOCK_VERTICES;
    let entry = vg_listed[material_id * vg_tiles.blocks + instance];
    let bit = index / 6u;
    if (entry.y & (1u << bit)) == 0u {
        // Every corner of a tile without the material in one place, which
        // draws nothing.
        return vec4(0.0, 0.0, 0.0, 1.0);
    }
    // Two triangles: 0 1 2, 3 2 1.
    let step = index % 6u;
    let corner = select(step, 6u - step, step > 2u);
    let block = vec2(entry.x % vg_tiles.across, entry.x / vg_tiles.across);
    let tile = block * vec2(8u, 4u) + vec2(bit % 8u, bit / 8u) + vec2(corner & 1u, corner >> 1u);
    // Whole pixels, so neighbouring tiles share an edge exactly.
    let pixel = min(tile * vg_tiles.tile, vg_tiles.viewport.zw);
    let at = vec2<f32>(pixel) / vec2<f32>(vg_tiles.viewport.zw);
    return vec4(at.x * 2.0 - 1.0, 1.0 - at.y * 2.0, f32(material_id) / 65535.0, 1.0);
}
