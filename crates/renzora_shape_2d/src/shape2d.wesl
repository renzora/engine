// A 2D shape's fill: its colour times its texture, the texture repeated across
// the shape in world units.
//
// The repeat is done here, with fract, and not by the sampler's address mode.
// A shape's texture is often the same image a sprite draws, and the asset
// server hands both the one image, so one sampler: the project's 2D filter with
// clamped edges, which `renzora_runtime::sprite_filter` keeps on every sprite
// image. A repeating sampler would have to fight that. The gradients are taken
// from the unwrapped coordinates so the seam where fract jumps back to 0 does
// not pick a tiny mip and flash a line.
//
// The output side (tonemapping, sRGB and Oklab output) is Bevy's own
// ColorMaterial's, so a shape in the default colour matches a sprite tinted the
// same.

import bevy_sprite_render::mesh2d::vertex_output::VertexOutput;
import bevy_sprite_render::mesh2d::view_bindings::view;

@if(TONEMAP_IN_SHADER)
import bevy_core_pipeline::tonemapping;
@if(SRGB_OUTPUT)
import bevy_render::color_operations::linear_to_srgb;
@if(OKLAB_OUTPUT)
import bevy_render::color_operations::linear_rgb_to_oklab;

struct ShapeParams {
    color: vec4<f32>,
};

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> params: ShapeParams;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var shape_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var shape_sampler: sampler;

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let uv = in.uv;
    var color = params.color * textureSampleGrad(shape_texture, shape_sampler, fract(uv), dpdx(uv), dpdy(uv));

@if(TONEMAP_IN_SHADER)
    color = tonemapping::tone_mapping(color, view.color_grading);
@if(SRGB_OUTPUT)
    color = vec4(linear_to_srgb(color.rgb), color.a);
@if(OKLAB_OUTPUT)
    color = vec4(linear_rgb_to_oklab(color.rgb), color.a);
    return color;
}
