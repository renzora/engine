//! The deck's data: one uniform block plus the two baked noise volumes.
//!
//! An asset rather than a resource so the sky probe and the sky pass can both
//! name it by handle, and so a deck that goes away takes its data with it. It
//! was the material of a camera-centred dome until the march moved to a
//! half-resolution pass (`render.rs`); the name stayed with it.

use bevy::prelude::*;
use bevy::render::render_resource::ShaderType;

/// Everything `clouds.wesl` reads, in the order its `CloudsUniform` declares.
///
/// Lengths are **kilometres**: at a 6371 km planet radius the shader's shell
/// intersections lose the entire cloud deck to f32 rounding if fed metres.
/// `CloudsData` keeps its heights in metres, because that is what a level
/// designer thinks in, and the conversion happens where the uniform is packed.
#[derive(Clone, Copy, Debug, PartialEq, ShaderType)]
pub struct CloudsUniform {
    pub sun_direction: Vec4,
    pub sun_color: Vec4,
    pub ambient_top: Vec4,
    pub ambient_bottom: Vec4,
    /// `rgb` = horizon haze in the sun's half of the sky, `a` = atmosphere
    /// strength.
    pub haze_sunward: Vec4,
    /// `rgb` = horizon haze opposite the sun, `w` unused.
    pub haze_away: Vec4,
    /// `xyz` = accumulated wind displacement in km.
    pub wind_offset: Vec4,
    /// `xy` = the warp field's scroll in km, `z` = the detail volume's phase in
    /// whole turns.
    pub morph_offset: Vec4,

    pub planet_radius: f32,
    pub bottom_height: f32,
    pub top_height: f32,
    pub base_scale: f32,
    pub detail_scale: f32,
    pub coverage: f32,
    /// Extinction per km at full density.
    pub extinction: f32,
    pub detail_strength: f32,
    pub edge_softness: f32,
    pub base_softness: f32,
    pub powder_strength: f32,
    pub min_transmittance: f32,
    pub forward_scattering: f32,
    pub backward_scattering: f32,
    pub scattering_blend: f32,
    pub view_steps: u32,
    pub shadow_steps: u32,
    /// 1 in daylight, 0 at night.
    pub day_factor: f32,
}

#[derive(Asset, TypePath, Debug, Clone)]
pub struct CloudMaterial {
    pub uniform: CloudsUniform,

    /// Weather/shape atlas, see [`crate::noise`].
    pub base_noise: Handle<Image>,

    /// High-frequency erosion volume.
    pub detail_noise: Handle<Image>,
}
