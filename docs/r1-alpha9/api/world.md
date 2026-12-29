# World API

The world layer holds the shared state of the world a scene takes place in: the World Environment (fog, ambient occlusion, wind), the one global wind every swaying, drifting thing reads, the sun and moon, the night sky's stars, spline paths, and the terrain editor's operations for tools that drive it from code. Scripts read and change these to set the time of day or the weather; plugins read them so grass, cloth, water and clouds all agree.

**Crate:** `renzora_world_api` · **Plugins and scripts:** at the root of `renzora` (`renzora::Sun`, `renzora::WindState`, ...), except the terrain tools, which are `renzora::terrain_tools`

Every item is also reachable through its module (`renzora::sun::Sun`, `renzora::wind::WindState`, `renzora::world_environment::WorldEnvironment`, `renzora::spline::SplinePath`); the root path is the usual one. In the editor these are set in the Inspector; see [Environment](/docs/r1-alpha9/world/environment) and [Lighting](/docs/r1-alpha9/world/lighting).

## World Environment

One entity in a scene, usually named "World Environment", carries `WorldEnvironment`: the scene-wide look that is not a light or a material. Each section has its own `enabled` switch.

| Name | Kind | What it is |
|---|---|---|
| `renzora::WorldEnvironment` | component | The scene's environment: `fog`, `ssao` and `wind` sections. Saved in scenes |
| `renzora::FogSection` | struct | Distance fog. Off by default |
| `renzora::SsaoSection` | struct | Screen-space ambient occlusion. On by default |
| `renzora::SsaoQuality` | enum | SSAO sample preset: `Low` (4 samples a pixel), `Medium` (8), `High` (18, the default), `Ultra` (54), `Custom` (uses the section's own counts). `LABELS`, `index()` and `from_index(i)` map it to a dropdown; an index out of range gives the default |
| `renzora::WorldEnvironmentSpawned` | entity event | Triggered when the editor creates a new World Environment, after the engine's own sky is on it. Carries `entity` and `outdoor_daylight` (the New Environment starter's daylight look rather than neutral defaults). A plugin observes it to add its own part of the sky |

`FogSection` fields: `enabled`, `color` (linear RGB), `directional_light_color` and `directional_light_exponent` (the sun's tint scattered into the fog), `mode` (`0` linear, `1` exponential, `2` exponential squared, `3` atmospheric, the default), `start` and `end` (linear fog), `density` (the exponential modes), `extinction` and `inscattering` (atmospheric fog, per RGB channel).

`SsaoSection` fields: `enabled`, `quality`, `slice_count` and `samples_per_slice_side` (used only by `Custom`), and `constant_object_thickness` (how thick the geometry behind the depth buffer is assumed to be, in world units: raise it to darken thin objects, lower it to thin out halos).

`WorldEnvironmentSpawned` only fires for a freshly created environment, never for one loaded from a scene. Commands your observer queues apply after the preset finishes, so read the entity back afterwards, not inside the observer.

```rust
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
```

## Wind

There is one wind for the whole world. You author it in the World Environment's `wind` section; the engine evaluates it every frame, gusts included, into the `WindState` resource that foliage, cloth, particles, water and clouds all read.

| Name | Kind | What it is |
|---|---|---|
| `renzora::WindSection` | struct | The authored wind, inside `WorldEnvironment::wind` |
| `renzora::WindState` | resource | This frame's evaluated wind. Read it; the wind plugin writes it |
| `renzora::WindSway` | component | Makes a mesh sway in the wind. Put it on the model's root |
| `renzora::REFERENCE_WIND_SPEED` | constant | `12.0` m/s, the speed at which foliage bends fully (`strength01()` reaches 1) |

`WindSection` fields: `enabled` (on by default, a light breeze; off makes `WindState` dead calm), `direction` (compass bearing in degrees the wind blows **toward**, not from: 0 is +X, 90 is +Z), `speed` (sustained, m/s), `gust_strength` (0 to 1; 0.5 means gusts peak at 1.5 times `speed`), `gust_frequency` (gusts a second; about 0.15 reads as natural) and `turbulence` (0 to 1, sideways wobble).

`WindState` fields: `direction` (unit vector on the XZ plane), `speed`, `gust_strength`, `gust_frequency`, `turbulence`, `gust` (this frame's gust, 0 to 1) and `sea_state_speed` (speed smoothed over minutes, for ocean waves). Methods: `strength01()` (sustained speed over `REFERENCE_WIND_SPEED`), `gusting_strength01()` (the same with this frame's gust), `velocity()` (the wind as a horizontal world vector in m/s, the force input for cloth, hair and particles) and `direction_degrees()` (the bearing back as an angle). Read it as `Option<Res<WindState>>` and fall back to `WindState::default()`, which is dead calm, for builds without the wind plugin.

`WindSway` fields: `enabled`, `response` (multiplies the world wind: a stiff shrub about 0.4, a willow about 1.6), `flutter` (leaf flutter, 0 on woody parts), `amplitude` (metres the floppiest vertex moves at the reference speed) and `pivot_height` (for meshes without sway weights in their second UV set: the height at which the mesh is fully flexible).

```rust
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
```

## The sun and the moon

`Sun` is the scene's directional light described by angles instead of a rotation; the engine keeps the light and its `Transform` in step every frame. Once the sun sets, its light becomes moonlight from the opposite side of the sky.

| Name | Kind | What it is |
|---|---|---|
| `renzora::Sun` | component | The sun (and moon). Saved in scenes |
| `renzora::NightStarsData` | component | A procedural starfield on a sky dome |
| `renzora::SYNODIC_MONTH_DAYS` | constant | `29.530588`, the length of the lunar month in days |
| `renzora::CONTACT_SHADOW_STEPS` | constant | `4..=64`, the allowed range of `Sun::contact_shadow_steps`; values outside it are clamped before they reach the GPU |
| `renzora::calendar_moon_age` | function | Days since the last new moon from the system clock, or `None` where there is no clock (the web build) |
| `renzora::horizon_factor` | function | `horizon_factor(elevation_deg)`: how much of the sun is up, 0 to 1, for a bare elevation (what `Sun::daylight` uses) |
| `renzora::moon_factor` | function | `moon_factor(elevation_deg)`: how far the moon has risen, 0 to 1 (what `Sun::moonrise` uses) |
| `renzora::default_contact_shadow_length`, `renzora::default_contact_shadow_thickness`, `renzora::default_contact_shadow_steps` | functions | The defaults of the three contact shadow fields (0.8 m, 0.1 m, 32 steps) |

`Sun` fields:

| Field | What it does |
|---|---|
| `azimuth`, `elevation` | Compass direction (0 to 360) and height above the horizon (-90 to 90), in degrees |
| `color`, `illuminance` | Light colour (RGB 0 to 1) and brightness in lux (default 120,000) |
| `shadows_enabled` | Shadow maps |
| `baked_shadows` | Keep the shadows of still objects instead of drawing them every frame (off by default) |
| `contact_shadows`, `contact_shadow_length`, `contact_shadow_thickness`, `contact_shadow_steps` | Small screen-space shadows where objects meet surfaces |
| `angular_diameter`, `sun_disk_intensity` | The sun disc's size in degrees and brightness (0 hides it) |
| `glare_intensity`, `glare_size` | The haze around the sun when it is in view (0 turns it off) and its spread in degrees |
| `moon_illuminance`, `moon_color` | Moonlight in lux after sunset (0 keeps nights unlit) and its colour |
| `moon_follows_calendar`, `moon_day` | Take the moon's phase from today's date, or from `moon_day` (0 new, 14.8 full) |
| `moon_tint`, `moon_eclipse`, `moon_glow`, `moon_size` | The moon face's colour, a lunar eclipse (0 to 1, 1 is a full blood moon), its glow, and its apparent size in degrees |

`Sun` methods: `direction()` (the direction sunlight travels), `daylight()` (0 to 1: full above 5 degrees, nothing below -1), `moonrise()` (0 to 1, starting where daylight ends, so sun and moon never light the scene together), `moon_age()` (days into the lunar month), `moon_phase_angle()` (radians, 0 full, positive while waxing), `moon_lit_fraction()` (0 new to 1 full) and `moon_direction()` (the direction moonlight travels).

`NightStarsData` fields: `density` (0 to 1), `brightness`, `star_size`, `twinkle_speed`, `twinkle_amount`, `horizon_fade`, `color` (an RGB tuple) and `enabled` (off removes the sky dome but keeps the settings).

```rust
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
```

## Spline paths

| Name | Kind | What it is |
|---|---|---|
| `renzora::SplinePath` | component | A smooth path through control points: `control_points` (in the entity's local space) and `closed` (loops back to the first point). Saved in scenes |

The curve is a centripetal Catmull-Rom spline through every control point. Methods: `SplinePath::new()`, `SplinePath::with_points(points)`, `push(point)`, `is_empty()`, `segment_count()` (points minus one, or points when closed), `sample(t)` (a point at `t` from 0 to `segment_count()`: the whole part picks the segment, the fraction moves along it), `sample_uniform(count)` (evenly spaced in `t`) and `sample_by_arc_length(spacing)` (evenly spaced in distance, which is what to use for placing fence posts or lamps). Points come back in local space: transform them by the entity's `GlobalTransform` for world positions.

```rust
use bevy::prelude::*;
use renzora::SplinePath;

fn lamp_positions(path: &SplinePath, transform: &GlobalTransform) -> Vec<Vec3> {
    path.sample_by_arc_length(5.0)
        .into_iter()
        .map(|local| transform.transform_point(local))
        .collect()
}
```

## Terrain tools

`renzora::terrain_tools` lets code do what a person does with the terrain brushes: find the ground under a point, sculpt, generate, erode, paint layers and build terrain graphs. The terrain editor installs a `TerrainTools` resource of functions; it exists only in the editor, so a game or a build without terrain has none, and a caller should say so rather than guess. Each function takes `&mut World`, so call it from an exclusive system or a script's world. Units are world metres and degrees; ground points are world `x`/`z`.

| Name | Kind | What it is |
|---|---|---|
| `renzora::terrain_tools::TerrainTools` | resource | The operations, as function fields: `ground`, `sculpt`, `generate`, `erode`, `build_graph`, `paint`, `set_material`, `layers`. Each edit is one undo step and answers with a one-line summary, or an error message |
| `renzora::terrain_tools::GroundHit` | struct | What `ground` finds under a world `x`/`z`: the `terrain` entity, the surface `point` and `normal`. `slope_degrees()` gives the steepness (0 level, 90 a wall) |
| `renzora::terrain_tools::TerrainSculpt` | struct | One brush stroke: `terrain` (`None` is the one under the first point), `brush` (raise, lower, smooth, flatten, set_height, noise, terrace, erosion, hydro, relax, pinch, ramp, retop, erase), `path`, `radius`, `strength`, `falloff`, `target_height` |
| `renzora::terrain_tools::TerrainGenerate` | struct | One generator run. Every field is optional: `terrain`, `noise` (eroded, fbm, ridged, billow, warped, hybrid), `scale`, `height`, `base`, `octaves`, `exponent`, `seed`, `blend` (replace, add, subtract, max, min), `region`, `feather` |
| `renzora::terrain_tools::TerrainErode` | struct | One erosion pass: `terrain`, `droplets` (hydraulic, default 60,000), `thermal_iterations` (default 8), `repose_degrees` (default 38), `area` (a disc, or `None` for all), `seed` |
| `renzora::terrain_tools::TerrainGraphBuild` | struct | Build a `.tgraph` into a terrain: `terrain`, `graph` (project-relative; `None` keeps the current one), `seed`. Replaces the generated layer and keeps hand sculpting |
| `renzora::terrain_tools::TerrainPaint` | struct | One stroke of the layer brush: `terrain`, `layer` (by name), `mode` (paint, erase, smooth, fill), `path`, `radius`, `strength`, `target`, `falloff`, and optional `slope_range` and `height_range` limits |
| `renzora::terrain_tools::TerrainLayerInfo` | struct | One layer as `layers` reports it: `name`, `blend` (Weight, Height or Alpha) and `coverage` (0 to 1) |

`set_material(world, terrain, path)` gives a terrain a landscape `.material`; an empty path is the engine's default landscape. See [Terrain](/docs/r1-alpha9/world/terrain) for what each brush does.

```rust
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
```

## For engine crates

Engine crates depend on the layer directly, `renzora_world_api = { path = "../api/renzora_world_api" }`, and write `renzora_world_api::Sun`, `renzora_world_api::WindState`, `renzora_world_api::terrain_tools::TerrainTools` and so on. See [The renzora Namespace](/docs/r1-alpha9/api/namespace).
