//! Pick the clusters to draw for one view.
//!
//! One thread per (instance, cluster) pair. A cluster survives when it is
//! part of the LOD cut at this distance (its own error projects under the
//! threshold and its group's simplified error does not) and its sphere is
//! inside the frustum. Survivors are appended to the visible list: single-
//! sided ones from the front, double-sided ones from the back, so one buffer
//! feeds two raster draws with different cull modes. Alpha-masked and
//! transparent ones go to buckets past both, one indirect draw each.
//!
//! What something nearer hides is left out in two steps (`render/occlusion.rs`
//! says why): `cull` tests against last frame's depth and lists what it hides,
//! and `cull_late` tests that list against this frame's.

import super::types::{VgInstance, VgCluster, VgCullParams, VG_OCCLUSION, VG_COUNT, VG_DOUBLE_SIDED, VG_MASKED, VG_TRANSPARENT, VG_SKINNED, VG_NO_GROUP};
import bevy_render::view::View;
import bevy_render::maths::affine3_to_square;

@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<uniform> params: VgCullParams;
@group(0) @binding(2) var<storage, read> instances: array<VgInstance>;
@group(0) @binding(3) var<storage, read> clusters: array<VgCluster>;
@group(0) @binding(4) var<storage, read_write> visible: array<vec2<u32>>;
/// Two indirect draws: [vertex_count, instance_count, first_vertex,
/// first_instance] for single-sided, then the same for double-sided. The late
/// pass has its own, whose first instance is where the early one stopped.
@group(0) @binding(5) var<storage, read_write> draws: array<atomic<u32>, 8>;
/// Per masked bucket: where its slots start, relative to `masked_offset`.
@group(0) @binding(6) var<storage, read> masked_bases: array<u32>;
/// Per masked bucket, an indirect draw like the two above.
@group(0) @binding(7) var<storage, read_write> masked_draws: array<atomic<u32>>;
/// One bit per group: its page is on the GPU.
@group(0) @binding(8) var<storage, read> resident: array<u32>;
/// One bit per group, set here and read back by the CPU (`streaming.rs`):
/// wanted but missing, and drawn this frame.
@group(0) @binding(9) var<storage, read_write> requests: array<atomic<u32>>;
@group(0) @binding(10) var<storage, read_write> drawn: array<atomic<u32>>;
/// The farthest depth under each texel, at every scale: last frame's in
/// `cull`, this frame's in `cull_late`.
@group(0) @binding(11) var pyramid: texture_2d<f32>;
@group(0) @binding(12) var<storage, read_write> retest: VgRetest;
/// The same buffer, as `cull_late` reads it.
@group(0) @binding(13) var<storage, read> retested: VgRetested;
@group(0) @binding(14) var<storage, read_write> counts: VgCounts;

/// The clusters `cull` hid: an indirect dispatch of `cull_late`, how many
/// there are, and each as (instance, cluster).
struct VgRetest {
    groups: atomic<u32>,
    groups_y: u32,
    groups_z: u32,
    count: atomic<u32>,
    pairs: array<vec2<u32>>,
}
struct VgRetested {
    groups: u32,
    groups_y: u32,
    groups_z: u32,
    count: u32,
    pairs: array<vec2<u32>>,
}
/// The most clusters one dispatch reaches. Any past it are drawn untested.
const MOST_RETESTED: u32 = 65535u * 64u;

/// What `render/counts.rs` reads back: instances with a cluster drawn, clusters
/// drawn and hidden, then a bit per instance already counted.
struct VgCounts {
    meshes: atomic<u32>,
    clusters: atomic<u32>,
    hidden: atomic<u32>,
    _pad: u32,
    seen: array<atomic<u32>>,
}

fn is_resident(group: u32) -> bool {
    return (resident[group >> 5u] & (1u << (group & 31u))) != 0u;
}

/// The error of a sphere-bounded patch of geometry, projected to pixels, the
/// way meshoptimizer's cluster LOD builder defines it: rotation-invariant and
/// measured from the sphere's nearest point, so a parent's projection is
/// never smaller than its children's.
fn projected_error(sphere: vec4<f32>, error: f32, world_from_local: mat4x4<f32>, scale: f32) -> f32 {
    if error >= 3.0e38 {
        return 3.0e38;
    }
    let center = (world_from_local * vec4(sphere.xyz, 1.0)).xyz;
    let radius = sphere.w * scale;
    let world_error = error * scale;
    let proj = view.clip_from_view[1][1];
    let height = view.viewport.w;
    if view.clip_from_view[3][3] == 1.0 {
        return world_error * proj * 0.5 * height;
    }
    let znear = view.clip_from_view[3][2];
    let distance = max(length(center - view.world_position) - radius, znear);
    return world_error / distance * proj * 0.5 * height;
}

/// The slopes from the eye to both edges of a circle, `c` to the side and `z`
/// ahead: the two tangents to it.
fn tangents(c: f32, z: f32, radius: f32) -> vec2<f32> {
    let t = sqrt(max(c * c + z * z - radius * radius, 0.0));
    return vec2((c * t - z * radius) / (z * t + c * radius), (c * t + z * radius) / (z * t - c * radius));
}

/// Whether everything the sphere could cover on screen is behind what the
/// pyramid holds. Errs on the side of no: it compares the sphere's nearest
/// point with the farthest depth anywhere in the square around it.
fn is_hidden(center: vec3<f32>, sphere_radius: f32, clip_from_view: mat4x4<f32>, viewport: vec4<f32>) -> bool {
    let z = -center.z;
    // A little over, for the rounding in all this.
    let radius = sphere_radius * 1.001 + z * 1e-5;
    let nearest = z - radius;
    // Around or behind the eye it has no outline to test. An orthographic
    // view (an editor's) is not tested either.
    if nearest <= 1e-3 || clip_from_view[3][3] == 1.0 {
        return false;
    }
    let x = tangents(center.x, z, radius) * clip_from_view[0][0] - clip_from_view[2][0];
    let y = tangents(center.y, z, radius) * clip_from_view[1][1] - clip_from_view[2][1];
    let low = viewport.xy + (vec2(x.x, -y.y) * 0.5 + 0.5) * viewport.zw;
    let high = viewport.xy + (vec2(x.y, -y.x) * 0.5 + 0.5) * viewport.zw;
    let end = viewport.xy + viewport.zw - 1.0;
    // Nothing is known about what lies past the edge.
    if any(high < viewport.xy) || any(low > end + 1.0) {
        return false;
    }
    let first = vec2<u32>(clamp(floor(low), viewport.xy, end));
    let last = vec2<u32>(clamp(floor(high), viewport.xy, end));
    // The finest level at which the square spans at most two texels a side.
    let across = max(last.x - first.x, last.y - first.y);
    let level = min(select(firstLeadingBit(across), 0u, across == 0u), textureNumLevels(pyramid) - 1u);
    let a = first >> vec2(level + 1u);
    let b = last >> vec2(level + 1u);
    let farthest = min(
        min(textureLoad(pyramid, a, level).r, textureLoad(pyramid, vec2(b.x, a.y), level).r),
        min(textureLoad(pyramid, vec2(a.x, b.y), level).r, textureLoad(pyramid, b, level).r),
    );
    // Reversed depth: nearer is larger.
    return (clip_from_view[3][2] - clip_from_view[2][2] * nearest) / nearest < farthest;
}

/// Append a cluster to the draw it belongs in.
fn draw(index: u32, cluster: u32) {
    let instance = instances[index];
    var slot: u32;
    if (instance.material & (VG_MASKED | VG_TRANSPARENT)) != 0u {
        // Each bucket was given room for every cluster of every instance in
        // it, so the count can never run into the next bucket. A transparent
        // instance's bucket is its alone, drawn as one sorted item.
        let bucket = instance.masked_bucket;
        slot = params.masked_offset + masked_bases[bucket]
            + atomicLoad(&masked_draws[bucket * 4u + 3u])
            + atomicAdd(&masked_draws[bucket * 4u + 1u], 1u);
    } else if (instance.material & VG_DOUBLE_SIDED) != 0u {
        slot = params.visible_capacity - 1u - atomicLoad(&draws[7]) - atomicAdd(&draws[5], 1u);
    } else {
        slot = atomicLoad(&draws[3]) + atomicAdd(&draws[1], 1u);
    }
    visible[slot] = vec2(index, cluster);
    if (params.flags & VG_COUNT) != 0u {
        atomicAdd(&counts.clusters, 1u);
        let bit = 1u << (index & 31u);
        if (atomicOr(&counts.seen[index >> 5u], bit) & bit) == 0u {
            atomicAdd(&counts.meshes, 1u);
        }
    }
}

/// The clusters `cull` hid, tested against what this frame has drawn so far.
/// What it finds in the open after all is drawn by the second raster.
@compute @workgroup_size(64)
fn cull_late(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= min(retested.count, arrayLength(&retested.pairs)) {
        return;
    }
    let pair = retested.pairs[id.x];
    let instance = instances[pair.x];
    let sphere = clusters[pair.y].culling;
    let world = (affine3_to_square(instance.world_from_local) * vec4(sphere.xyz, 1.0)).xyz;
    let center = (view.view_from_world * vec4(world, 1.0)).xyz;
    if is_hidden(center, sphere.w * instance.max_scale, view.clip_from_view, view.main_pass_viewport) {
        if (params.flags & VG_COUNT) != 0u {
            atomicAdd(&counts.hidden, 1u);
        }
        return;
    }
    draw(pair.x, pair.y);
}

@compute @workgroup_size(64)
fn cull(@builtin(global_invocation_id) id: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let pair = id.x + id.y * groups.x * 64u;
    if pair >= params.pair_count {
        return;
    }

    // The last instance whose pairs start at or before this one.
    var lo = 0u;
    var hi = params.instance_count;
    while lo + 1u < hi {
        let mid = (lo + hi) / 2u;
        if instances[mid].pair_offset <= pair {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let instance = instances[lo];
    // A thumbnail's model on its own layer must not appear in the main
    // viewport, and the viewport's scene must not appear in the thumbnail.
    if !any((instance.layers & params.view_layers) != vec2(0u)) {
        return;
    }
    let cluster_index = instance.first_cluster + (pair - instance.pair_offset);
    let cluster = clusters[cluster_index];
    let world_from_local = affine3_to_square(instance.world_from_local);

    // The LOD cut, with streaming (`renzora_rvg::GroupGraph` has the rule
    // and why it never leaves a hole): a cluster is drawn when its own error
    // is small enough and its group's simplified one is not, or, past its own
    // error, as the stand-in for finer clusters whose page is not resident
    // yet. Those it asks for.
    if !is_resident(cluster.group) {
        return;
    }
    let threshold = params.lod_threshold;
    if projected_error(cluster.parent, cluster.parent_error, world_from_local, instance.max_scale) <= threshold {
        return;
    }
    let finer_missing = cluster.refined != VG_NO_GROUP && !is_resident(cluster.refined);
    let too_coarse = projected_error(cluster.lod, cluster.lod_error, world_from_local, instance.max_scale) > threshold;
    if too_coarse && !finer_missing {
        return;
    }

    // Left, right, top, bottom, near. The far plane of an infinite reversed-z
    // projection culls nothing. A skinned cluster's sphere is around its rest
    // pose, and an arm raised over the head leaves it entirely: culling by it
    // would cut the arm off, so skinned clusters are only culled per instance,
    // by Bevy's own visibility test, exactly as an ordinary skinned mesh is.
    if (instance.flags & VG_SKINNED) == 0u {
        let center = (world_from_local * vec4(cluster.culling.xyz, 1.0)).xyz;
        let radius = cluster.culling.w * instance.max_scale;
        for (var i = 0u; i < 5u; i++) {
            let plane = view.frustum[i];
            if dot(plane.xyz, center) + plane.w + radius <= 0.0 {
                return;
            }
        }
    }

    // Only what is on screen asks for detail or counts as used.
    // Written out rather than through a helper: WGSL takes no pointer to a
    // storage buffer as a function argument.
    if too_coarse {
        atomicOr(&requests[cluster.refined >> 5u], 1u << (cluster.refined & 31u));
    }
    atomicOr(&drawn[cluster.group >> 5u], 1u << (cluster.group & 31u));

    // Hidden last frame, so most likely still. A skinned cluster's sphere is no
    // more use here than above, and a transparent instance is drawn much later,
    // from the early draw alone.
    if (params.flags & VG_OCCLUSION) != 0u
        && (instance.flags & VG_SKINNED) == 0u
        && (instance.material & VG_TRANSPARENT) == 0u
    {
        let world = (affine3_to_square(instance.previous_world_from_local) * vec4(cluster.culling.xyz, 1.0)).xyz;
        let center = (params.previous_view_from_world * vec4(world, 1.0)).xyz;
        if is_hidden(center, cluster.culling.w * instance.max_scale, params.previous_clip_from_view, params.previous_viewport) {
            let at = atomicAdd(&retest.count, 1u);
            if at < min(arrayLength(&retest.pairs), MOST_RETESTED) {
                if (at & 63u) == 0u {
                    atomicAdd(&retest.groups, 1u);
                }
                retest.pairs[at] = vec2(lo, cluster_index);
                return;
            }
        }
    }
    draw(lo, cluster_index);
}
