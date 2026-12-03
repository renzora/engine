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
// frames by the temporal AA, reads the same.

struct CloudView {
    // Clip space to world space, without the TAA jitter.
    world_from_clip: mat4x4<f32>,
    // xyz = the eye in world metres, w = the camera's exposure.
    eye: vec4<f32>,
    // xy = the viewport's size in physical pixels, z = the frame number for
    // the dither, w unused.
    viewport: vec4<f32>,
}

@group(1) @binding(0) var<uniform> cloud_view: CloudView;
@group(1) @binding(1) var clouds_out: texture_storage_2d<rgba16float, write>;

@compute @workgroup_size(8, 8, 1)
fn lowres_main(@builtin(global_invocation_id) id: vec3<u32>) {
    let dims = textureDimensions(clouds_out);
    if id.x >= dims.x || id.y >= dims.y {
        return;
    }

    // The centre of this texel's 2x2 block of screen pixels. The composite
    // maps a screen pixel back with the same factor of two, so the two agree
    // even when the viewport has an odd width and the last block is half off
    // the edge.
    let pixel = vec2<f32>(id.xy) * 2.0 + 1.0;
    let uv = pixel / cloud_view.viewport.xy;
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);

    // A point on the near plane (z = 1 under reverse-Z) and the eye give the
    // view ray. The far plane is at infinity, where `w` is zero.
    let near = cloud_view.world_from_clip * vec4<f32>(ndc, 1.0, 1.0);
    let dir = normalize(near.xyz / near.w - cloud_view.eye.xyz);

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
