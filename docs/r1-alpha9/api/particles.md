# Particles API

The particles layer holds the components that put a particle effect in a scene and drive it: which effect an entity plays, how it plays (pause, restart, bursts, seeking, despawning when done), the values a game sets on the effect's parameters, and the live numbers it reports back. A Rust script uses it to spawn a hit spark or an explosion, or to feed a value into an effect. The effect files themselves are made in the editor; see [Particles](/docs/r1-alpha9/world/particles) and [Particle System](/docs/r1-alpha9/rendering/particle-system).

**Crate:** `renzora_particles_api` · **Plugins and scripts:** `renzora::particles`

## Placing an effect

| Name | Kind | What it is |
|---|---|---|
| `renzora::particles::ParticleSystem` | component | The effect on this entity, by `path`: the project-relative path of its `.vfx` (an older `.particle` file works too). Brings `Transform`, `Visibility` and a `ParticlePlayback` with it, so spawning it alone plays the effect. Saved in scenes |
| `renzora::particles::DEFAULT_EFFECT` | constant | The built-in campfire, what `ParticleSystem::default()` plays |

`ParticleSystem::from_path(path)` builds one for a file.

```rust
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
```

## Playing it

`ParticlePlayback` holds how the effect plays. Its settings are saved; the requests (restart, burst, seek) are queued on it and taken by the particle system on its next update.

| Name | Kind | What it is |
|---|---|---|
| `renzora::particles::ParticlePlayback` | component | Public fields `state`, `time_scale` (multiplies time: 0 freezes, 2 is double speed) and `one_shot`. Saved in scenes |
| `renzora::particles::PlayState` | enum | `Playing` (default), `Paused` (frozen, particles stay on screen), `Stopped` (cleared, not emitting) |
| `renzora::particles::OneShot` | enum | What a non-looping effect does once it has finished: `Keep` (default, stays finished until restarted), `Deactivate` (switches to `Stopped`), `Despawn` (despawns the entity) |

Build one with `ParticlePlayback::default()` or `ParticlePlayback::one_shot()` (plays, then despawns its entity: the usual choice for an effect spawned by gameplay), then set its public fields. Struct-update syntax (`..default()`) does not work on it, because the queued requests are private.

| Method | What it does |
|---|---|
| `play()` | Resume, or start from the beginning after a stop |
| `pause()` | Freeze where it is |
| `stop()` | Clear every particle and stop emitting |
| `restart()` | Clear every particle and play from the beginning |
| `burst(count)` | Spawn `count` extra particles from every emitter next frame |
| `seek(seconds)` | Jump to a time, by replaying from the start |
| `has_requests()` | Whether a restart, burst or seek is waiting |
| `take_restart()`, `take_bursts()`, `take_seek()` | For the particle runtime: take a request, clearing it. A script does not call these |

`editor_clock` is set by the editor while its timeline drives the effect; it is never saved and a game leaves it alone.

```rust
use renzora::particles::ParticlePlayback;
use renzora::ScriptCtx;

fn explode(ctx: &mut ScriptCtx) {
    if let Some(mut playback) = ctx.get_mut::<ParticlePlayback>() {
        playback.restart();
        playback.burst(200);
    }
}
```

## Parameters and stats

An effect's Parameter nodes can be set by name from code. Each value has four lanes: a float fills all four, a `Vec3` gets 1 in the fourth, a colour is linear RGBA. The particle system copies these into the running effect every frame, so the latest value always wins, and a hot reload of the effect file keeps them. Removing a value lets the parameter fall back to what the effect file says. Neither component is saved.

| Name | Kind | What it is |
|---|---|---|
| `renzora::particles::ParticleParams` | component | Values for the effect's parameters, in `values` by name. `set(name, Vec4)`, `set_float(name, f32)`, `set_vec3(name, Vec3)`, `set_color(name, Vec4)`, `clear(name)` |
| `renzora::particles::ParticleStats` | component | Live numbers, refreshed every frame: `alive` (particles now), `dropped` (spawns refused because an emitter was full, since the last restart), `time` (seconds since the effect started) |

```rust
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
```

A value named `gas.` and a setting changes a simulated fire or smoke instead of a Parameter node: `gas.lift`, `gas.heat`, `gas.smoke_color`. See [Gas](/docs/r1-alpha9/rendering/particle-system) for the settings.

## Pushing particles aside

| Name | Kind | What it is |
|---|---|---|
| `renzora::particles::ParticlePusher` | component | A sphere that particles, smoke and flames get out of the way of as it moves. `enabled`, and `radius` in metres at a scale of 1 (default 0.5). An effect feels the eight nearest. Saved in scenes |

```rust
use bevy::prelude::*;
use renzora::particles::ParticlePusher;
use renzora::ScriptCtx;

fn part_the_smoke(ctx: &mut ScriptCtx) {
    let me = ctx.entity();
    ctx.world().entity_mut(me).insert(ParticlePusher { radius: 0.8, ..default() });
}
```

## Drawing an effect flat

An effect drawn by a 2D camera that is not the scene's, such as an effect in game UI, is marked so the 2D renderer draws it whatever it was made as. Neither component is saved.

| Name | Kind | What it is |
|---|---|---|
| `renzora::particles::DrawFlat` | component | Draw this effect with the 2D renderer. A 3D effect plays as flat quads in its own colours and texture; a mesh or project material it names is not drawn. The transform's scale sizes each particle as well as placing it, so the whole effect scales together (an ordinary effect's particle sizes ignore the scale) |
| `renzora::particles::FlatUnitScale` | component | Written by the runtime on a `DrawFlat` effect once its file has loaded: how many pixels one of its units is. Scale the effect's transform by it |
| `renzora::particles::FLAT_PX_PER_METRE` | constant | `64.0`: the pixels one metre of a 3D effect becomes when drawn flat. A 2D effect's units are pixels already, so its scale is 1 |

## For engine crates

Engine crates depend on the layer directly, `renzora_particles_api = { path = "../api/renzora_particles_api" }`, and write `renzora_particles_api::ParticleSystem` and so on, at the crate root (there are no modules in it). See [The renzora Namespace](/docs/r1-alpha9/api/namespace).
