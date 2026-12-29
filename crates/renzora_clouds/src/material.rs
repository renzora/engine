//! The deck's data: one uniform block plus the four baked noise fields.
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
    /// `xyz` = unit vector toward the light the deck is lit by: the sun by
    /// day, the moon at night.
    pub sun_direction: Vec4,
    pub sun_color: Vec4,
    pub ambient_top: Vec4,
    pub ambient_bottom: Vec4,
    /// `rgb` = horizon haze in the sun's half of the sky, `a` = atmosphere
    /// strength.
    pub haze_sunward: Vec4,
    /// `rgb` = horizon haze opposite the sun, `w` unused.
    pub haze_away: Vec4,
    /// `xyz` = accumulated wind displacement in km, `w` = how far the top of
    /// the deck leads its base, km.
    pub wind_offset: Vec4,
    /// `xy` = the warp field's scroll in km, `z` = the detail volume's phase in
    /// whole turns.
    pub morph_offset: Vec4,
    /// `xy` = unit wind direction over world xz.
    pub wind_direction: Vec4,
    /// The droplet phase function: `x` = eccentricity of the forward peak,
    /// `y` = eccentricity of the Draine lobe, `z` = its alpha, `w` = its
    /// weight. See [`crate::droplet_phase`].
    pub phase: Vec4,
    /// The high layer: `x` = altitude in km, `y` = coverage, `z` = kind,
    /// `w` = opacity.
    pub high: Vec4,
    /// `xy` = the high layer's scroll in km, `z` = its scale.
    pub high_offset: Vec4,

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
    pub backward_scattering: f32,
    pub scattering_blend: f32,
    pub cloud_type: f32,
    pub type_variation: f32,
    pub view_steps: u32,
    pub shadow_steps: u32,
    pub _pad0: u32,
    pub _pad1: u32,
}

#[derive(Asset, TypePath, Debug, Clone)]
pub struct CloudMaterial {
    pub uniform: CloudsUniform,

    /// Weather atlas, see [`crate::noise`].
    pub base_noise: Handle<Image>,

    /// High-frequency erosion volume.
    pub detail_noise: Handle<Image>,

    /// The high layer's looks.
    pub cirrus_noise: Handle<Image>,
}
