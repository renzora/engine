//! The material the render-scale blit draws the game's picture with: an
//! edge-aware upscale in place of a sprite's bilinear one. See `upscale.wesl`.

use bevy::prelude::*;
use bevy::render::render_resource::AsBindGroup;
use bevy::shader::ShaderRef;
use bevy::sprite_render::{Material2d, Material2dPlugin};

#[derive(Asset, TypePath, AsBindGroup, Clone, Debug)]
pub(crate) struct UpscaleMaterial {
    #[texture(0)]
    #[sampler(1)]
    pub picture: Handle<Image>,
}

impl Material2d for UpscaleMaterial {
    fn fragment_shader() -> ShaderRef {
        "embedded://renzora_runtime/upscale.wesl".into()
    }
}

pub(crate) fn plugin(app: &mut App) {
    bevy::asset::embedded_asset!(app, "upscale.wesl");
    app.add_plugins(Material2dPlugin::<UpscaleMaterial>::default());
}
