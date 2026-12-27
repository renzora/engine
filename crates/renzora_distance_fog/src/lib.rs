//! Distance fog — the slice-1 piece of the `WorldEnvironment` reconcile.
//!
//! Fog is mesh-view **binding 13** in PBR's shared layout, so toggling the
//! `DistanceFog` component's *presence* at runtime restructures that layout and
//! crashes wgpu. Instead, `DistanceFog` is attached **resident** at camera spawn
//! (see `renzora_engine::camera`), and [`reconcile_world_environment`] only ever
//! *updates* it from [`renzora::WorldEnvironment`]'s fog section — disabled = a
//! no-op falloff, never a removal.
//!
//! Bevy applies that fog to meshes only. [`sky`] draws the same fog over the
//! sky, and [`surfaces`] over the meshes Solari lights, which skip the pass
//! Bevy would have fogged them in.

mod sky;
mod surfaces;

use bevy::camera::{visibility::RenderLayers, Exposure};
use bevy::pbr::{DistanceFog, FogFalloff};
use bevy::prelude::*;
use renzora_world_api::{FogSection, WorldEnvironment};
use serde::{Deserialize, Serialize};

pub use sky::SkyFog;

/// Legacy per-effect fog settings. Superseded by [`WorldEnvironment::fog`]; kept
/// (registered, but no longer synced or shown in the inspector) so scenes saved
/// before the unification still deserialize. Migration to `WorldEnvironment`
/// lands with the later slices.
#[derive(Component, Clone, Debug, Reflect, Serialize, Deserialize)]
#[reflect(Component, Serialize, Deserialize)]
pub struct DistanceFogSettings {
    pub color_r: f32,
    pub color_g: f32,
    pub color_b: f32,
    pub directional_light_color_r: f32,
    pub directional_light_color_g: f32,
    pub directional_light_color_b: f32,
    pub directional_light_exponent: f32,
    pub mode: u32,
    pub start: f32,
    pub end: f32,
    pub density: f32,
    pub extinction_r: f32,
    pub extinction_g: f32,
    pub extinction_b: f32,
    pub inscattering_r: f32,
    pub inscattering_g: f32,
    pub inscattering_b: f32,
    pub enabled: bool,
}

impl Default for DistanceFogSettings {
    fn default() -> Self {
        Self {
            color_r: 0.72,
            color_g: 0.78,
            color_b: 0.9,
            directional_light_color_r: 1.0,
            directional_light_color_g: 0.92,
            directional_light_color_b: 0.75,
            directional_light_exponent: 12.0,
            mode: 3,
            start: 50.0,
            end: 800.0,
            density: 0.005,
            extinction_r: 0.006,
            extinction_g: 0.005,
            extinction_b: 0.004,
            inscattering_r: 0.008,
            inscattering_g: 0.01,
            inscattering_b: 0.014,
            enabled: true,
        }
    }
}

/// The resident "no fog" value: present in the layout (binding 13), produces
/// nothing. Density 0 → zero fog factor everywhere.
fn no_fog() -> DistanceFog {
    DistanceFog {
        color: Color::NONE,
        directional_light_color: Color::NONE,
        directional_light_exponent: 8.0,
        falloff: FogFalloff::Exponential { density: 0.0 },
    }
}

/// The density at which Atmospheric fog has exactly the extinction and
/// inscattering authored, and the default. Those two are per colour channel
/// and have no control of their own in the inspector, so `density` scales them:
/// it used to do nothing in this mode, which is the default one.
const ATMOSPHERIC_DENSITY: f32 = 0.005;

/// How bright fog is against a white surface lying flat in the same sun.
/// Chosen so the default colour meets the atmosphere's own sky at the horizon:
/// at half this, everything below the horizon was a darker band.
const FOG_BRIGHTNESS: f32 = 0.4;

/// How strong the glow toward the sun is, against the sunlight itself. Bevy
/// adds the light at full strength, which is around thirty times brighter than
/// the fog it should tint: everything on the sun's side turned solid tan.
const SUN_GLOW: f32 = 0.04;

/// The scene's sun, as the fog needs it.
#[derive(Clone, Copy, Debug)]
struct SunLight {
    toward: Vec3,
    /// Linear colour times illuminance in lux.
    light: Vec3,
}

impl SunLight {
    /// What fog under this sun multiplies its colour by, before exposure.
    ///
    /// Only how bright the light is, not its colour: away from the sun, fog is
    /// lit by the sky, and a warm sun turned blue haze grey-brown. The colour
    /// is in the glow toward the sun instead.
    ///
    /// The slope is held above zero because the sky goes on lighting the fog
    /// as the sun sets. `Sun` fades its light out at the horizon by itself.
    fn daylight(&self) -> f32 {
        let brightness = self.light.dot(Vec3::new(0.2126, 0.7152, 0.0722));
        brightness * self.toward.y.max(0.05) * FOG_BRIGHTNESS / std::f32::consts::PI
    }
}

fn linear(srgb: [f32; 3]) -> Vec3 {
    Color::srgb(srgb[0], srgb[1], srgb[2]).to_linear().to_vec3()
}

fn color(linear: Vec3) -> Color {
    Color::linear_rgb(linear.x, linear.y, linear.z)
}

/// The fog an enabled section gives a camera with this `exposure`: on the
/// scene's meshes, and over its sky.
///
/// Bevy's fog colour is what reaches the screen, not a tint: it is added after
/// lighting and exposure. Passed through as authored, a colour between 0 and 1
/// was about a tenth as bright as sunlit ground, so fog darkened the distance
/// instead of hazing it, and glowed at night. It is lit by the sun here. With
/// no sun in the scene there is nothing to measure by, and the colour is used
/// as it is.
fn fog_from(section: &FogSection, sun: Option<SunLight>, exposure: f32) -> (DistanceFog, SkyFog) {
    let tint = linear(section.color);
    let glow_tint = linear(section.directional_light_color);
    let (lit, glow_tint) = match sun {
        Some(sun) => (tint * sun.daylight() * exposure, glow_tint * SUN_GLOW),
        None => (tint, glow_tint),
    };
    let (falloff, extinction, inscattering) = match section.mode {
        1 => (
            FogFalloff::Exponential { density: section.density },
            Vec3::splat(section.density),
            Vec3::splat(section.density),
        ),
        2 => (
            FogFalloff::ExponentialSquared { density: section.density },
            Vec3::splat(section.density),
            Vec3::splat(section.density),
        ),
        3 => {
            let amount = section.density / ATMOSPHERIC_DENSITY;
            let extinction = Vec3::from_array(section.extinction) * amount;
            let inscattering = Vec3::from_array(section.inscattering) * amount;
            (FogFalloff::Atmospheric { extinction, inscattering }, extinction, inscattering)
        }
        // Linear fog has no density. This one is as good as solid at `end`.
        _ => {
            let density = Vec3::splat(3.0 / section.end.max(1.0));
            (FogFalloff::Linear { start: section.start, end: section.end }, density, density)
        }
    };
    let fog = DistanceFog {
        color: color(lit),
        directional_light_color: color(glow_tint),
        directional_light_exponent: section.directional_light_exponent,
        falloff,
    };
    let sky = SkyFog {
        color: lit,
        // Bevy multiplies the scene's glow by the light and the exposure in
        // the shader; the sky's has to arrive already multiplied.
        glow: sun.map_or(Vec3::ZERO, |s| glow_tint * s.light * exposure),
        glow_exponent: section.directional_light_exponent,
        toward_sun: sun.map_or(Vec3::Y, |s| s.toward),
        extinction,
        inscattering,
        // An unknown mode is Linear, as in the match above.
        falloff: Vec3::new(
            if section.mode <= 3 { section.mode as f32 } else { 0.0 },
            section.start,
            section.end,
        ),
    };
    (fog, sky)
}

/// Whether two fogs draw the same. Written out because Bevy's types have no
/// `PartialEq`, and writing an unchanged fog would tell the editor's viewport
/// there is something new to draw.
fn same(a: &DistanceFog, b: &DistanceFog) -> bool {
    let falloff = match (&a.falloff, &b.falloff) {
        (FogFalloff::Linear { start: a0, end: a1 }, FogFalloff::Linear { start: b0, end: b1 }) => a0 == b0 && a1 == b1,
        (FogFalloff::Exponential { density: a }, FogFalloff::Exponential { density: b })
        | (FogFalloff::ExponentialSquared { density: a }, FogFalloff::ExponentialSquared { density: b }) => a == b,
        (
            FogFalloff::Atmospheric { extinction: a0, inscattering: a1 },
            FogFalloff::Atmospheric { extinction: b0, inscattering: b1 },
        ) => a0 == b0 && a1 == b1,
        _ => false,
    };
    falloff
        && a.color == b.color
        && a.directional_light_color == b.directional_light_color
        && a.directional_light_exponent == b.directional_light_exponent
}

/// Slice-1 of the single `reconcile_world_environment` writer: drive the
/// **resident** `DistanceFog` on every routed camera from `WorldEnvironment`'s
/// fog section. Never inserts/removes `DistanceFog` — disabled is a no-op
/// falloff, so toggling fog can't restructure PBR's mesh-view layout (the wgpu
/// crash class). Cameras without a `DistanceFog` (non-viewport utility cameras)
/// are simply skipped.
///
/// The sky's half, [`SkyFog`], is in no shared layout, so it is inserted and
/// removed freely.
fn reconcile_world_environment(
    mut commands: Commands,
    mut fogs: Query<(Entity, &mut DistanceFog, Option<&Exposure>, Option<&SkyFog>)>,
    sources: Query<&WorldEnvironment>,
    suns: Query<(&GlobalTransform, &DirectionalLight, Option<&RenderLayers>)>,
    routing: Res<renzora_scene_api::EffectRouting>,
    mut removed: RemovedComponents<WorldEnvironment>,
) {
    // The brightest light on the scene's own layer. The editor's preview rigs
    // have key lights too, on layers of their own.
    let scene = RenderLayers::default();
    let sun = suns
        .iter()
        .filter(|(_, _, layers)| layers.is_none_or(|l| l.intersects(&scene)))
        .max_by(|(_, a, _), (_, b, _)| a.illuminance.total_cmp(&b.illuminance))
        .map(|(transform, light, _)| SunLight {
            toward: -transform.forward().as_vec3(),
            light: light.color.to_linear().to_vec3() * light.illuminance,
        });

    // A World Environment deleted (or its component removed) has to take its
    // fog with it. Before this, a camera with no source left was skipped, so
    // the last fog stayed on it for the rest of the session: an empty scene
    // rendered in the deleted environment's fog.
    let lost_source = removed.read().count() > 0;
    let routing_changed = routing.is_changed() || lost_source;
    for (target, source_list) in routing.iter() {
        // First routed source carrying a WorldEnvironment wins.
        let Some(env) = source_list.iter().find_map(|&s| sources.get(s).ok()) else {
            if routing_changed {
                if let Ok((camera, mut fog, _, _)) = fogs.get_mut(*target) {
                    *fog = no_fog();
                    commands.entity(camera).remove::<SkyFog>();
                }
            }
            continue;
        };
        let Ok((camera, mut fog, exposure, sky)) = fogs.get_mut(*target) else {
            continue;
        };
        let (wanted, wanted_sky) = if env.fog.enabled {
            let exposure = exposure.copied().unwrap_or_default().exposure();
            let (fog, sky) = fog_from(&env.fog, sun, exposure);
            (fog, Some(sky))
        } else {
            (no_fog(), None)
        };
        if !same(&fog, &wanted) {
            *fog = wanted;
        }
        if sky != wanted_sky.as_ref() {
            match wanted_sky {
                Some(sky) => commands.entity(camera).insert(sky),
                None => commands.entity(camera).remove::<SkyFog>(),
            };
        }
    }
    // A camera that dropped out of the routing altogether (its last source
    // gone) is not in the loop above; clear it too. Utility cameras carry the
    // resident no-op already, so for them this changes nothing.
    if routing_changed {
        for (camera, mut fog, _, _) in &mut fogs {
            // Checked before writing, so clearing cameras that are already
            // clear does not mark them changed.
            if !routing.iter().any(|(target, _)| *target == camera) && !is_no_fog(&fog) {
                *fog = no_fog();
                commands.entity(camera).remove::<SkyFog>();
            }
        }
    }
}

/// Whether `fog` already draws nothing: the [`no_fog`] value, or any falloff
/// of zero density. (Bevy's `DistanceFog` has no `PartialEq` to compare with.)
fn is_no_fog(fog: &DistanceFog) -> bool {
    matches!(
        fog.falloff,
        FogFalloff::Exponential { density } | FogFalloff::ExponentialSquared { density } if density == 0.0
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> (App, Entity, Entity) {
        let mut app = App::new();
        app.add_systems(Update, reconcile_world_environment);
        let mut env = WorldEnvironment::default();
        env.fog.enabled = true;
        let source = app.world_mut().spawn(env).id();
        let camera = app.world_mut().spawn(no_fog()).id();
        app.insert_resource(renzora_scene_api::EffectRouting { routes: vec![(camera, vec![source])] });
        (app, source, camera)
    }

    fn fogged(app: &App, camera: Entity) -> bool {
        !is_no_fog(app.world().get::<DistanceFog>(camera).unwrap())
    }

    #[test]
    fn an_enabled_environment_fogs_its_cameras() {
        let (mut app, _, camera) = app();
        app.update();
        assert!(fogged(&app, camera));
    }

    /// Deleting the World Environment takes its fog with it, whether the
    /// camera stays routed or drops out of the routing.
    #[test]
    fn deleting_the_environment_clears_its_fog() {
        let (mut app, source, camera) = app();
        app.update();
        app.world_mut().despawn(source);
        app.update();
        assert!(!fogged(&app, camera));

        let (mut app, source, camera) = self::app();
        app.update();
        app.world_mut().despawn(source);
        app.insert_resource(renzora_scene_api::EffectRouting::default());
        app.update();
        assert!(!fogged(&app, camera));
        assert!(app.world().get::<SkyFog>(camera).is_none());
    }

    #[test]
    fn switching_fog_off_clears_the_sky_too() {
        let (mut app, source, camera) = app();
        app.update();
        assert!(app.world().get::<SkyFog>(camera).is_some());
        app.world_mut().get_mut::<WorldEnvironment>(source).unwrap().fog.enabled = false;
        app.update();
        assert!(!fogged(&app, camera));
        assert!(app.world().get::<SkyFog>(camera).is_none());
    }

    fn section() -> FogSection {
        FogSection { enabled: true, ..default() }
    }

    fn sun(degrees: f32, lux: f32) -> Option<SunLight> {
        let up = degrees.to_radians();
        Some(SunLight { toward: Vec3::new(up.cos(), up.sin(), 0.0), light: Vec3::splat(lux) })
    }

    /// Fog has to be about as bright as the land it hides, or it darkens the
    /// distance rather than hazing it. Ground here reflects a fifth of the sun.
    #[test]
    fn fog_is_about_as_bright_as_the_ground_under_the_same_sun() {
        let exposure = Exposure::default().exposure();
        for (degrees, lux) in [(60.0, 120_000.0), (38.5, 120_000.0), (38.5, 20_000.0)] {
            let (_, sky) = fog_from(&section(), sun(degrees, lux), exposure);
            let ground = 0.2 * lux * degrees.to_radians().sin() * exposure / std::f32::consts::PI;
            let ratio = sky.color.element_sum() / 3.0 / ground;
            assert!((0.4..1.5).contains(&ratio), "{degrees} deg, {lux} lux: {ratio}");
        }
    }

    #[test]
    fn a_warm_sun_leaves_the_hue_of_the_fog_alone() {
        let warm = Some(SunLight { toward: Vec3::Y, light: Vec3::new(1.0, 0.9, 0.7) * 100_000.0 });
        let lit = fog_from(&section(), warm, 0.001).1.color.normalize();
        assert!(lit.abs_diff_eq(linear(section().color).normalize(), 1e-4));
    }

    #[test]
    fn fog_goes_dark_with_the_sun_and_keeps_its_colour_without_one() {
        assert_eq!(fog_from(&section(), sun(10.0, 0.0), 0.001).1.color, Vec3::ZERO);
        assert_eq!(fog_from(&section(), None, 0.001).1.color, linear(section().color));
    }

    #[test]
    fn density_thins_the_default_fog() {
        let thick = fog_from(&section(), None, 1.0).1;
        assert_eq!(thick.extinction, Vec3::from_array(section().extinction));
        let thin = fog_from(&FogSection { density: 0.0005, ..section() }, None, 1.0).1;
        assert!(thin.extinction.abs_diff_eq(thick.extinction * 0.1, 1e-6));
        assert!(thin.inscattering.abs_diff_eq(thick.inscattering * 0.1, 1e-6));
    }
}

#[derive(Default)]
pub struct DistanceFogPlugin;

impl Plugin for DistanceFogPlugin {
    fn build(&self, app: &mut App) {
        info!("[runtime] DistanceFogPlugin");
        app.register_type::<DistanceFogSettings>();
        sky::build(app);
        surfaces::build(app);
        // Work comes only from the routing changing, an environment changing
        // or being removed, or what lights the fog changing: a sun moved,
        // dimmed or deleted, or a camera's exposure. The removal gates run
        // eagerly every frame, so the system runs on any frame its own reader
        // has something to read.
        app.add_systems(
            Update,
            reconcile_world_environment.run_if(
                resource_changed::<renzora_scene_api::EffectRouting>
                    .or_eager(any_match_filter::<Changed<WorldEnvironment>>)
                    .or_eager(any_component_removed::<WorldEnvironment>)
                    .or_eager(any_match_filter::<LightChanged>)
                    .or_eager(any_component_removed::<DirectionalLight>)
                    .or_eager(any_match_filter::<(With<DistanceFog>, Changed<Exposure>)>),
            ),
        );
    }

    fn finish(&self, app: &mut App) {
        sky::finish(app);
        surfaces::finish(app);
    }
}

type LightChanged = (With<DirectionalLight>, Or<(Changed<DirectionalLight>, Changed<GlobalTransform>)>);
