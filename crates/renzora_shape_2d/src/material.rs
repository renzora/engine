//! The material a shape is drawn with: a colour, times a texture repeated in
//! world units (see `shape2d.wesl` for why the repeat is in the shader).

use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;
use bevy::sprite_render::{AlphaMode2d, Material2d};

pub const SHADER: &str = "embedded://renzora_shape_2d/shape2d.wesl";

#[derive(Clone, Copy, Debug, Default, ShaderType)]
pub struct ShapeParams {
    /// Linear RGBA, alpha straight.
    pub color: Vec4,
}

#[derive(Asset, TypePath, AsBindGroup, Clone, Debug, Default)]
pub struct ShapeMaterial {
    #[uniform(0)]
    pub params: ShapeParams,
    /// `None` binds Bevy's white fallback, so an untextured shape is its colour.
    #[texture(1)]
    #[sampler(2)]
    pub texture: Option<Handle<Image>>,
}

impl Material2d for ShapeMaterial {
    fn fragment_shader() -> ShaderRef {
        SHADER.into()
    }

    /// Always blended, never the opaque phase. Only the transparent 2D phase is
    /// sorted by the hierarchy's draw order (`renzora_engine::sprite_order`);
    /// an opaque shape would draw in its own phase, before every sprite and
    /// regardless of where it sits in the Hierarchy.
    fn alpha_mode(&self) -> AlphaMode2d {
        AlphaMode2d::Blend
    }
}
