// Copies a baked shadow map into the live one, texel for texel, before what
// moves is drawn over it.
//
// A draw rather than a texture copy because the live map is Bevy's, and Bevy
// does not make it a copy destination.

@group(0) @binding(0) var baked: texture_depth_2d;

@fragment
fn fragment(@builtin(position) position: vec4<f32>) -> @builtin(frag_depth) f32 {
    return textureLoad(baked, vec2<i32>(position.xy), 0);
}
