//! Pulls fog in as the entity moves away from the world origin: a cheap way to
//! build dread or focus around a landmark. The fog is only rewritten when its
//! start distance actually changes, not every frame.
//!
//! The Lua version called `set_fog`, which did nothing. This switches on the
//! World Environment's fog and sets its linear range; the fog colour is the
//! one the environment already has.
//!
//! Setup: attach to the player. The scene needs a World Environment.

use bevy::prelude::*;
use renzora::{ScriptCtx, WorldEnvironment};

/// `FogSection::mode` for a linear falloff.
const FOG_LINEAR: u32 = 0;

/// Fog start distance when standing at the origin.
const NEAR: f32 = 5.0;
/// Fog end distance.
const FAR: f32 = 40.0;
/// The start never closes in nearer than this.
const MIN_START: f32 = 0.5;

#[derive(Component)]
struct FogBand {
    /// The start distance last written; negative before the first write.
    last_start: f32,
}

fn update(ctx: &mut ScriptCtx) {
    if !ctx.has::<FogBand>() {
        ctx.insert(FogBand { last_start: -1.0 });
    }
    let Some(pos) = ctx.get::<Transform>().map(|t| t.translation) else { return };
    let Some(last_start) = ctx.get::<FogBand>().map(|f| f.last_start) else { return };

    // Farther from the origin: the fog start shrinks toward the player.
    let dist = Vec2::new(pos.x, pos.z).length();
    let start = (NEAR - dist * 0.1).clamp(MIN_START, NEAR);
    if (start - last_start).abs() <= 0.05 {
        return;
    }

    // Through the World Environment, which the engine applies to every camera
    // it lights. Writing a camera's `DistanceFog` directly kept the engine's
    // transparent "fog off" colour, so nothing showed.
    let world = ctx.world();
    let mut envs = world.query::<&mut WorldEnvironment>();
    for mut env in envs.iter_mut(world) {
        env.fog.enabled = true;
        env.fog.mode = FOG_LINEAR;
        env.fog.start = start;
        env.fog.end = FAR;
    }

    if let Some(mut band) = ctx.get_mut::<FogBand>() {
        band.last_start = start;
    }
}

renzora::script!(update);
