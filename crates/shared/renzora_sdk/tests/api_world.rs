//! Every path and example on docs/r1-alpha8/api/world.md, compiled. A failure here means the page needs the same change.
#![allow(unused_imports, dead_code, unused_variables)]

use renzora_sdk as renzora;
use renzora::bevy;

// World Environment.
use renzora::{FogSection, SsaoQuality, SsaoSection, WorldEnvironment, WorldEnvironmentSpawned};
// Wind.
use renzora::{WindSection, WindState, WindSway, REFERENCE_WIND_SPEED};
// Sun, moon, stars.
use renzora::{
    calendar_moon_age, default_contact_shadow_length, default_contact_shadow_steps, default_contact_shadow_thickness,
    horizon_factor, moon_factor, NightStarsData, Sun, CONTACT_SHADOW_STEPS, SYNODIC_MONTH_DAYS,
};
// Splines.
use renzora::SplinePath;
// Terrain tools.
use renzora::terrain_tools::{
    GroundHit, TerrainErode, TerrainGenerate, TerrainGraphBuild, TerrainLayerInfo, TerrainPaint, TerrainSculpt,
    TerrainTools,
};
// The same items through their modules.
use renzora::spline::SplinePath as _;
use renzora::sun::Sun as _;
use renzora::wind::WindState as _;
use renzora::world_environment::WorldEnvironment as _;

mod environment {
    use super::{bevy, renzora};
    use bevy::prelude::*;
    use renzora::{ScriptCtx, WorldEnvironment};

    fn foggy(ctx: &mut ScriptCtx) {
        let mut query = ctx.world().query::<&mut WorldEnvironment>();
        for mut env in query.iter_mut(ctx.world()) {
            env.fog.enabled = true;
            env.fog.mode = 1;
            env.fog.density = 0.02;
        }
    }
}

mod wind {
    use super::{bevy, renzora};
    use bevy::prelude::*;
    use renzora::{ScriptCtx, WindState};

    fn drift(ctx: &mut ScriptCtx) {
        let wind = ctx.get_resource::<WindState>().copied().unwrap_or_default();
        let dt = ctx.delta();
        if let Some(mut transform) = ctx.get_mut::<Transform>() {
            // A balloon carried by the wind.
            transform.translation += wind.velocity() * 0.2 * dt;
        }
    }
}

mod sun {
    use super::{bevy, renzora};
    use bevy::prelude::*;
    use renzora::{ScriptCtx, Sun};

    fn sunset(ctx: &mut ScriptCtx) {
        let dt = ctx.delta();
        let mut suns = ctx.world().query::<&mut Sun>();
        for mut sun in suns.iter_mut(ctx.world()) {
            // Sink a degree and a half a second, down to the lowest night.
            sun.elevation = (sun.elevation - dt * 1.5).max(-90.0);
            if sun.daylight() == 0.0 {
                info!("night, the moon is {:.0}% lit", sun.moon_lit_fraction() * 100.0);
            }
        }
    }
}

mod spline {
    use super::{bevy, renzora};
    use bevy::prelude::*;
    use renzora::SplinePath;

    fn lamp_positions(path: &SplinePath, transform: &GlobalTransform) -> Vec<Vec3> {
        path.sample_by_arc_length(5.0)
            .into_iter()
            .map(|local| transform.transform_point(local))
            .collect()
    }
}

mod terrain {
    use super::{bevy, renzora};
    use bevy::prelude::*;
    use renzora::terrain_tools::{TerrainSculpt, TerrainTools};

    fn raise_a_hill(world: &mut World) -> Result<String, String> {
        let Some(tools) = world.get_resource::<TerrainTools>().copied() else {
            return Err("no terrain editor in this build".into());
        };
        if let Some(ground) = (tools.ground)(world, Vec2::new(10.0, 20.0)) {
            info!("ground at {} ({:.0} degrees)", ground.point, ground.slope_degrees());
        }
        let stroke = TerrainSculpt {
            terrain: None,
            brush: "raise".into(),
            path: vec![Vec2::new(10.0, 20.0)],
            radius: 15.0,
            strength: 4.0,
            falloff: 0.6,
            target_height: None,
        };
        (tools.sculpt)(world, &stroke)
    }
}

// Names the page mentions in prose.
fn mentioned(world: &mut bevy::prelude::World, tools: TerrainTools, sun: Sun, wind: WindState, mut path: SplinePath) {
    use bevy::prelude::*;
    let _ = (SsaoQuality::LABELS, SsaoQuality::High.index(), SsaoQuality::from_index(9));
    let _ = (wind.strength01(), wind.gusting_strength01(), wind.direction_degrees());
    let _ = (sun.direction(), sun.moonrise(), sun.moon_age(), sun.moon_phase_angle(), sun.moon_direction());
    let _ = (SplinePath::new(), SplinePath::with_points([Vec3::ZERO]), path.is_empty(), path.segment_count());
    path.push(Vec3::ONE);
    let _ = (path.sample(0.5), path.sample_uniform(4));
    let _ = (tools.erode)(world, &TerrainErode::default());
    let _ = (tools.generate)(world, &TerrainGenerate::default());
    let _ = (tools.build_graph)(world, &TerrainGraphBuild::default());
    let _ = (tools.paint)(world, &TerrainPaint::default());
    let _ = (tools.set_material)(world, None, "");
    let _: Result<Vec<TerrainLayerInfo>, String> = (tools.layers)(world, None);
}

#[test]
fn every_documented_path_resolves() {}
