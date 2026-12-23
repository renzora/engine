import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;

// The picture so far, before tonemapping: values can be above 1.
@group(0) @binding(0) var screen_texture: texture_2d<f32>;
@group(0) @binding(1) var screen_sampler: sampler;

// The same fields, in the same order, as `Effect` in lib.rs.
struct Settings {
    strength: f32,
    time: f32,
}
@group(0) @binding(2) var<uniform> settings: Settings;

@fragment
fn fragment(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let color = textureSample(screen_texture, screen_sampler, in.uv);
    // Fades the picture to black and white, breathing slowly.
    let gray = dot(color.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    let amount = settings.strength * (0.75 + 0.25 * sin(settings.time));
    return vec4<f32>(mix(color.rgb, vec3<f32>(gray), amount), color.a);
}
