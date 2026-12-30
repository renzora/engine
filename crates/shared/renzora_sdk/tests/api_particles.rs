//! Every path and example on docs/r1-alpha9/api/particles.md, compiled. A failure here means the page needs the same change.
#![allow(unused_imports, dead_code, unused_variables)]

use renzora_sdk as renzora;
use renzora::bevy;

use renzora::particles::{
    OneShot, ParticleParams, ParticlePlayback, ParticleStats, ParticleSystem, PlayState, DEFAULT_EFFECT,
};
use renzora::particles::{DrawFlat, FlatUnitScale, FLAT_PX_PER_METRE};

mod placing {
    use super::{bevy, renzora};
    use bevy::prelude::*;
    use renzora::particles::{ParticlePlayback, ParticleSystem};
    use renzora::ScriptCtx;

    fn hit_spark(ctx: &mut ScriptCtx, position: Vec3) {
        ctx.world().spawn((
            Name::new("hit_sparks"),
            Transform::from_translation(position),
            ParticleSystem::from_path("particles/hit_sparks.vfx"),
            // Plays once, then despawns the entity.
            ParticlePlayback::one_shot(),
        ));
    }
}

mod playing {
    use super::{bevy, renzora};
    use renzora::particles::ParticlePlayback;
    use renzora::ScriptCtx;

    fn explode(ctx: &mut ScriptCtx) {
        if let Some(mut playback) = ctx.get_mut::<ParticlePlayback>() {
            playback.restart();
            playback.burst(200);
        }
    }
}

mod params {
    use super::{bevy, renzora};
    use bevy::prelude::*;
    use renzora::particles::{ParticleParams, ParticleStats};
    use renzora::ScriptCtx;

    fn fire_intensity(ctx: &mut ScriptCtx, heat: f32) {
        let me = ctx.entity();
        let mut params = ctx.get::<ParticleParams>().cloned().unwrap_or_default();
        params.set_float("intensity", heat);
        params.set_color("tint", Vec4::new(1.0, 0.4 * heat, 0.1, 1.0));
        ctx.world().entity_mut(me).insert(params);

        if let Some(stats) = ctx.get::<ParticleStats>() {
            info!("{} particles alive", stats.alive);
        }
    }
}

mod pushing {
    use super::{bevy, renzora};
    use bevy::prelude::*;
    use renzora::particles::ParticlePusher;
    use renzora::ScriptCtx;

    fn part_the_smoke(ctx: &mut ScriptCtx) {
        let me = ctx.entity();
        ctx.world().entity_mut(me).insert(ParticlePusher { radius: 0.8, ..default() });
    }
}

// Names the page mentions in prose.
fn mentioned(mut playback: ParticlePlayback, mut params: ParticleParams, stats: ParticleStats) {
    use bevy::prelude::*;
    let _ = (ParticleSystem::default().path, DEFAULT_EFFECT, PlayState::Paused, OneShot::Deactivate);
    playback.play();
    playback.pause();
    playback.stop();
    playback.seek(1.0);
    let _ = (playback.has_requests(), playback.take_restart(), playback.take_bursts(), playback.take_seek());
    let _ = (playback.state, playback.time_scale, playback.one_shot, playback.editor_clock);
    params.set("a", Vec4::ONE);
    params.set_vec3("b", Vec3::ONE);
    params.clear("a");
    let _ = (params.values, stats.dropped, stats.time);
}

#[test]
fn every_documented_path_resolves() {}
