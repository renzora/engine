//! Build the depth pyramid occlusion culling tests against: each level holds,
//! per texel, the farthest depth of the pixels under it (the smallest value:
//! depth is reversed). Something nearer than none of them is hidden.
//!
//! The first level covers two pixels a side and is a power of two wide and
//! high, so every texel of every level covers exactly the four below it and a
//! pixel is found at any level with a shift. Its texels past the edge of what
//! the view drew hold the nearest depth there is, which never changes a
//! minimum.

import super::types::VgCullParams;

@group(0) @binding(0) var<uniform> params: VgCullParams;
@group(0) @binding(1) var depth: texture_depth_2d;
@group(0) @binding(2) var finer: texture_2d<f32>;
@group(0) @binding(3) var coarser: texture_storage_2d<r32float, write>;

@compute @workgroup_size(8, 8)
fn from_depth(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= textureDimensions(coarser)) {
        return;
    }
    let first = id.xy * 2u;
    // One past the last pixel drawn: the view can be a corner of the texture.
    let end = params.drawn;
    if any(first >= end) {
        textureStore(coarser, id.xy, vec4(1.0));
        return;
    }
    let last = min(first + 1u, end - 1u);
    let farthest = min(
        min(textureLoad(depth, first, 0), textureLoad(depth, vec2(last.x, first.y), 0)),
        min(textureLoad(depth, vec2(first.x, last.y), 0), textureLoad(depth, last, 0)),
    );
    textureStore(coarser, id.xy, vec4(farthest));
}

@compute @workgroup_size(8, 8)
fn from_finer(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= textureDimensions(coarser)) {
        return;
    }
    let first = id.xy * 2u;
    // A level one texel wide stays one texel wide below it.
    let last = min(first + 1u, textureDimensions(finer) - 1u);
    let farthest = min(
        min(textureLoad(finer, first, 0).r, textureLoad(finer, vec2(last.x, first.y), 0).r),
        min(textureLoad(finer, vec2(first.x, last.y), 0).r, textureLoad(finer, last, 0).r),
    );
    textureStore(coarser, id.xy, vec4(farthest));
}
