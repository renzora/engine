//! `CloudsData`: the authored volumetric-cloud settings.
//!
//! Defined here, with the renderer, so the engine core knows nothing about
//! clouds. A World Environment gets its clouds from this crate's observer on
//! `renzora::WorldEnvironmentSpawned`, not from the preset naming this type;
//! a build without this crate gets the same sky with no clouds.
//!
//! A scene saved while the type lived in the contract crate stored it as
//! `renzora::clouds::CloudsData`. The scene loader matches a moved type by its
//! short name, so those scenes load into this one.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// Volumetric cloud settings.
///
/// Heights are metres above the world's ground plane; the shader works in km
/// and converts on the way in.
#[derive(Component, Clone, Debug, Reflect, Serialize, Deserialize)]
#[serde(default)]
#[reflect(Component, Default, Serialize, Deserialize)]
pub struct CloudsData {
    pub enabled: bool,

    // ── Deck geometry ──
    /// Altitude of the base of the cloud deck, in metres.
    pub bottom_height: f32,
    /// Altitude of the top of the cloud deck, in metres.
    pub top_height: f32,
    /// Radius of the virtual planet the deck wraps, in metres. This is what sets
    /// how sharply clouds compress toward the horizon: shrink it for a small,
    /// storybook world, leave it at Earth's radius for a realistic sky.
    pub planet_radius: f32,

    // ── Shape ──
    /// 0 = clear sky, 1 = solid overcast.
    pub coverage: f32,
    /// How opaque the cloud material is, 0..1.
    ///
    /// Not linear: the extinction goes with its square root, so the low end of
    /// the slider, where clouds go from haze to solid, has room to be tuned in.
    pub density: f32,
    /// Size of the cloud formations: smaller means larger, broader systems.
    pub scale: f32,
    /// Frequency of the erosion detail relative to the base shape.
    pub detail_scale: f32,
    /// How much the detail volume eats into the base silhouette.
    pub detail_strength: f32,
    /// Width of the coverage threshold. Low values give crisp cauliflower edges,
    /// high values give soft haze.
    pub edge_softness: f32,
    /// Fraction of the deck's depth over which density fades in from the base.
    pub base_softness: f32,
    /// How tall clouds build: 0 is low flat sheets, 1 is clouds that fill the
    /// deck's whole depth. 0.6 is the deck as it was before there were kinds.
    #[reflect(default = "default_cloud_type")]
    pub cloud_type: f32,
    /// How far the kind wanders from [`cloud_type`](Self::cloud_type) across
    /// the sky, so one bank is low and flat and the next has built upward. 0
    /// makes every cloud the same kind.
    #[reflect(default = "default_type_variation")]
    pub type_variation: f32,

    // ── High cloud ──
    /// How much of the sky the high layer covers, 0 to 1. 0 draws none of it.
    ///
    /// This is the thin ice cloud far above the deck: cirrus, cirrostratus,
    /// altocumulus. It is one sheet, not a volume, and costs two texture reads
    /// a pixel.
    #[reflect(default = "default_high_coverage")]
    pub high_coverage: f32,
    /// Altitude of the high layer, in metres.
    #[reflect(default = "default_high_altitude")]
    pub high_altitude: f32,
    /// What the high layer looks like: 0 is long streaks (cirrus), 0.5 soft
    /// veils (cirrostratus), 1 fields of small round cells (altocumulus).
    #[reflect(default = "default_high_type")]
    pub high_type: f32,
    /// How much the high layer hides of the sky behind it, 0 to 1.
    #[reflect(default = "default_high_opacity")]
    pub high_opacity: f32,
    /// Size of the high layer's features: smaller means broader.
    #[reflect(default = "default_high_scale")]
    pub high_scale: f32,

    // ── Wind ──
    /// Wind speed in metres per second. Cloud features are kilometres across, so
    /// this has to be weather-system fast: a literal 2 m/s breeze moves the
    /// deck by a thousandth of a cloud per second and reads as a still image.
    pub speed: f32,
    /// Wind direction in degrees (0 to 360). Ignored while
    /// [`follow_world_wind`](Self::follow_world_wind) is set.
    pub wind_direction: f32,
    /// Take heading and drift from the world wind (`renzora::WindState`)
    /// instead of the two fields above.
    ///
    /// On by default, because a deck sliding one way over grass leaning the
    /// other is the single most obvious way a sky reads as fake. `speed` still
    /// matters when this is on: it is the drift the deck reaches at reference
    /// wind, so the authored value keeps its meaning and the world wind scales
    /// it. Turn this off for a deliberately decoupled sky (a stylised level, or
    /// a cutscene where the ground wind is scripted and the sky must not be).
    ///
    /// Note the deck ignores gusts entirely: cloud features are kilometres
    /// across and a two-second gust does not move them.
    pub follow_world_wind: bool,
    /// How fast cloud shapes evolve, in metres per second, independently of the
    /// wind that carries them. Wind alone only translates the deck, and a cloud
    /// whose silhouette never changes reads as a cutout sliding across the sky
    /// however fast it goes. 0 freezes the shapes and leaves pure drift.
    pub morph_speed: f32,
    /// How far the top of the deck is carried downwind of its base, in metres.
    /// Wind is faster aloft, so a tall cloud leans the way it is moving.
    #[reflect(default = "default_wind_shear")]
    pub wind_shear: f32,

    // ── Lighting ──
    /// Tint of the sunlight scattering out of the cloud.
    pub color: (f32, f32, f32),
    /// Overall brightness of the deck.
    ///
    /// This is a *trim* on the scene sun, not a substitute for it: the sunlight
    /// and the skylight both scale with the `Sun` component's illuminance
    /// first, so dimming the scene's sun dims the clouds with everything else,
    /// and this only says how bright the deck sits within that.
    pub brightness: f32,
    /// Skylight filling the top of the deck.
    pub ambient_color: (f32, f32, f32),
    /// Skylight filling the base of the deck. This is what actually lights a
    /// real cloud's underside: scattered blue sky, not darkness.
    ///
    /// Keep it *saturated*, not merely dark. Grey cloud is almost never a
    /// brightness problem: a warm direct term summed with a near-neutral fill
    /// lands on neutral across most of a cloud whatever the levels are, and the
    /// only way out is for the two to disagree about hue.
    pub shadow_color: (f32, f32, f32),
    /// Multiplier on both ambient colours.
    pub ambient_brightness: f32,
    /// Extinction multiplier: how fast light is absorbed inside the cloud, and
    /// therefore how hard the sun-facing/shadowed contrast is.
    pub absorption: f32,
    /// How tight the silver lining is: the ceiling on the eccentricity of the
    /// forward peak. A real droplet's peak is tighter than any screen can
    /// show, so this is how much of it survives; the broad body of the
    /// scattering under it is a fit to real water droplets and is not tuned.
    pub forward_scattering: f32,
    /// Eccentricity of the backward lobe, which lights clouds seen with the
    /// sun behind the viewer. Negative by convention.
    pub backward_scattering: f32,
    /// Mix between the two lobes, 0 = all forward, 1 = all backward.
    pub scattering_blend: f32,
    /// Darkening of thin sunlit edges, which have scattered little light back
    /// toward the eye yet. Without it, rims look like cut paper.
    pub powder_strength: f32,

    // ── March ──
    /// Samples along each view ray. The dominant cost knob. Past the default
    /// it also takes finer steps inside cloud, up to about 100, which is what
    /// steadies crisp edges on a deep deck.
    pub raymarch_steps: u32,
    /// Samples along each sun-shadow ray.
    pub shadow_steps: u32,

    // ── Atmosphere ──
    /// Drive the cloud lighting from the scene's atmosphere: sunlight reddens
    /// and dims as it does in the sky, and the haze follows the real horizon.
    /// Every authored colour below is then a *noon* value that the atmosphere
    /// modulates. Turn it off for a stylised sky that ignores the sun's height.
    pub atmosphere_lighting: bool,
    /// Colour distant cloud fades into.
    pub horizon_color: (f32, f32, f32),
    /// How strongly that haze takes over toward the horizon.
    pub atmosphere_strength: f32,
}

// A scene saved before a field existed has no value for it, and the scene
// loader fills it from these: the same values a new deck starts with, so an
// old scene gains the high layer and the cloud kinds without being edited.
fn default_cloud_type() -> f32 {
    CloudsData::default().cloud_type
}
fn default_type_variation() -> f32 {
    CloudsData::default().type_variation
}
fn default_high_coverage() -> f32 {
    CloudsData::default().high_coverage
}
fn default_high_altitude() -> f32 {
    CloudsData::default().high_altitude
}
fn default_high_type() -> f32 {
    CloudsData::default().high_type
}
fn default_high_opacity() -> f32 {
    CloudsData::default().high_opacity
}
fn default_high_scale() -> f32 {
    CloudsData::default().high_scale
}
fn default_wind_shear() -> f32 {
    CloudsData::default().wind_shear
}

impl Default for CloudsData {
    fn default() -> Self {
        Self {
            enabled: true,

            bottom_height: 1690.0,
            top_height: 2960.0,
            planet_radius: 6_371_000.0,

            cloud_type: 0.6,
            type_variation: 0.5,

            high_coverage: 0.45,
            high_altitude: 9000.0,
            high_type: 0.2,
            high_opacity: 0.5,
            high_scale: 1.0,

            wind_shear: 500.0,

            coverage: 0.45,
            density: 0.021,
            scale: 1.5,
            detail_scale: 30.5,
            detail_strength: 0.27,
            edge_softness: 0.1,
            base_softness: 0.3,

            speed: 40.0,
            wind_direction: 220.0,
            follow_world_wind: true,
            morph_speed: 50.0,

            // Near white: the atmosphere already warms the light as the sun
            // gets low, and a warm tint on top of it made noon cloud beige.
            color: (1.0, 0.96, 0.90),
            // Fair-weather cumulus is white, and auto exposure meters on the
            // clouds, so they need this much light to come out white rather
            // than the grey they were at 3.2.
            brightness: 5.5,
            // Both fills lean cyan rather than violet: mixed with the warm
            // sunlight, a purple-blue fill turned every cloud shadow lavender.
            ambient_color: (0.55, 0.76, 0.96),
            // Undersides a light blue-grey rather than slate: real cloud bases
            // are lit by the sky and the ground as well as through the cloud.
            shadow_color: (0.55, 0.66, 0.80),
            ambient_brightness: 2.5,
            absorption: 1.0,
            forward_scattering: 0.85,
            // A stronger back lobe, given more of the blend, so the side of a
            // cloud facing the sun is white. With -0.2 at 0.3 the sunlight
            // scattered back toward a viewer with the sun behind them came to
            // a third of the skylight, and every cloud seen from that side
            // was a grey-mauve.
            backward_scattering: -0.35,
            scattering_blend: 0.5,
            powder_strength: 0.3,

            raymarch_steps: 42,
            shadow_steps: 6,

            atmosphere_lighting: true,
            horizon_color: (0.72, 0.83, 0.96),
            atmosphere_strength: 0.8,
        }
    }
}
