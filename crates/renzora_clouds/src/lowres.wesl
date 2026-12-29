// The sky pass's compute entry: marches the cloud deck for one camera at half
// resolution, one texel per 2x2 block of screen pixels.
//
// Not a module of its own. `lib.rs` appends this to `clouds.wesl`, so the march
// here is the very function the sky probe uses. The deck is group 0; this
// camera's inputs are group 1.
//
// The march was a fragment shader on a camera-centred dome, run for every sky
// pixel at full resolution. Up to 42 view steps, each with a sun march, made
// it the most expensive thing on screen whenever the camera looked up: a
// sky-filling view took the frame from about 8 ms to 20. Clouds are soft
// enough that a quarter of the samples, filtered back up and averaged over
// frames by the temporal AA, reads the same. Where the camera has a depth
// prepass, texels hidden behind the scene are not marched at all.

struct CloudView {
    // Clip space to world axes centred on the eye, without the TAA jitter. The
    // eye's position is left out on purpose: see `ray_from_clip` in `render.rs`.
    ray_from_clip: mat4x4<f32>,
    // xyz = the eye in world metres, w = the camera's exposure.
    eye: vec4<f32>,
    // xy = the size the main pass draws at in pixels, z = the frame number for
    // the dither, w unused.
    viewport: vec4<f32>,
    // xy = the viewport's origin in the prepass depth texture, z = 1 when
    // `scene_depth` holds this camera's prepass depth, 0 when it is a
    // stand-in and must not be read.
    depth: vec4<f32>,
}

@group(1) @binding(0) var<uniform> cloud_view: CloudView;
@group(1) @binding(1) var clouds_out: texture_storage_2d<rgba16float, write>;
@group(1) @binding(2) var scene_depth: texture_depth_2d;

// Whether the composite can show any of this texel: true unless every screen
// pixel whose bilinear lookup reads it is covered by the scene.
//
// The composite maps screen pixel `p` to texel coordinate `p / 2 - 0.25` and
// filters between the two texels either side, so texel `x` is read by pixels
// `2x - 1` to `2x + 2` along each axis: a 4x4 block. The composite draws only
// where the depth is clear (the far plane, 0 under reverse-Z), and the
// prepass depth is already complete here, so a texel whose 4x4 block is all
// scene is never seen. In a street view that is most of the screen, and each
// of those texels was a full march of up to 42 steps, each with its own march
// toward the sun.
fn sky_visible(id: vec2<u32>) -> bool {
    if cloud_view.depth.z < 0.5 {
        return true;
    }
    let last = vec2<i32>(textureDimensions(scene_depth)) - 1;
    let origin = vec2<i32>(cloud_view.depth.xy) + vec2<i32>(id) * 2 - 1;
    for (var y = 0; y < 4; y++) {
        for (var x = 0; x < 4; x++) {
            let at = clamp(origin + vec2(x, y), vec2(0), last);
            if textureLoad(scene_depth, at, 0) <= 0.0 {
                return true;
            }
        }
    }
    return false;
}

@compute @workgroup_size(8, 8, 1)
fn lowres_main(@builtin(global_invocation_id) id: vec3<u32>) {
    let dims = textureDimensions(clouds_out);
    if id.x >= dims.x || id.y >= dims.y {
        return;
    }
    if !sky_visible(id.xy) {
        // No screen pixel shows this texel, but the composite's filter
        // reaches it from sky pixels nearby, so it is marked with a negative
        // coverage for the filter to leave out. Written every frame, so
        // nothing left from an earlier one can ever reach the screen.
        textureStore(clouds_out, id.xy, vec4<f32>(0.0, 0.0, 0.0, -1.0));
        return;
    }

    // The centre of this texel's 2x2 block of screen pixels. The composite
    // maps a screen pixel back with the same factor of two, so the two agree
    // even when the viewport has an odd width and the last block is half off
    // the edge.
    let pixel = vec2<f32>(id.xy) * 2.0 + 1.0;
    let uv = pixel / cloud_view.viewport.xy;
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);

    // A point on the near plane (z = 1 under reverse-Z), measured from the eye,
    // is the view ray. The far plane is at infinity, where `w` is zero.
    let near = cloud_view.ray_from_clip * vec4<f32>(ndc, 1.0, 1.0);
    let dir = normalize(near.xyz / near.w);

    // Dither the ray start so the step boundaries do not read as concentric
    // bands, and move the dither every frame so the temporal AA averages the
    // steps away. A dither that stays still is passed straight through by TAA,
    // as a fixed grain over every cloud. Interleaved gradient noise over the
    // texel, shifted by the frame number.
    let frame = cloud_view.viewport.z;
    let noise_at = vec2<f32>(id.xy) + frame * 5.588238;
    let dither = fract(52.9829189 * fract(dot(noise_at, vec2<f32>(0.06711056, 0.00583715))));

    // The camera's exposure applies here as it does to the sky behind. The
    // authored colours were tuned at `REFERENCE_EXPOSURE`, so only the ratio
    // is applied: at that exposure nothing changes.
    let c = march_clouds(cloud_view.eye.xyz, dir, dither);
    textureStore(clouds_out, id.xy, vec4<f32>(c.rgb * (cloud_view.eye.w / REFERENCE_EXPOSURE), c.a));
}
