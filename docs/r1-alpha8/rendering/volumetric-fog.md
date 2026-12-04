# Volumetric Fog

Volumetric fog is Bevy's raymarched fog (`bevy::light::VolumetricFog`): light
scatters inside it, so a shadowed light cuts shafts through it and a lamp
glows in a halo. `renzora_volumetric_fog` adds no renderer of its own. It
exists to make Bevy's fog work from one entity, because Bevy needs three
things to meet and renders nothing, silently, when any one is missing:

| Piece | Bevy type | Where Renzora gets it |
|---|---|---|
| The fog's extent | `FogVolume` on an entity whose `Transform` scales a unit cube | **Add Entity > Fog Volume** (the `fog_volume` preset in `renzora_volumetric_fog_editor`) |
| The camera pass | `VolumetricFog` on the camera | `sync_volumetric_fog`, automatically while a Fog Volume exists |
| Lights that scatter | `VolumetricLight` marker on a light | On the World Environment's sun by default; **Add Component > Volumetric Light** for others |

Ordinary distance fog (no shafts, a fade with distance) is a different system,
driven from the World Environment: see
[Sky and Atmosphere](/docs/r1-alpha8/rendering/atmosphere) (its Distance fog section).

## `VolumetricFogSettings`

The camera-side settings, converted one-to-one into Bevy's `VolumetricFog`:

| Field | Default | Notes |
|---|---|---|
| `ambient_color` | (0.72, 0.78, 0.88) | sRGB; the sky light the fog picks up |
| `ambient_intensity` | 0.4 | Added after exposure by Bevy, so it is in on-screen units: about 1 is white whatever the scene's brightness |
| `step_count` | 64 | Samples per view ray (Bevy's default) |
| `jitter` | 0.5 | Per-frame sample offset for TAA to average out banding |
| `enabled` | true | Off removes `VolumetricFog` from the routed cameras |

The ambient defaults are deliberately bright. At low ambient the fog has
little light of its own and reads as a dark veil over everything outside the
shafts; at 0.4 with a pale colour its glow sits near the scene's average, so
the shafts stand out of bright haze.

The component registers `ReflectDefault`, so tools and scripts can add it by
reflection.

## How a camera gets the pass

`sync_volumetric_fog` runs in `Update` but does work only when the
`EffectRouting`, a settings component, or the set of `FogVolume`s changed. For
each routed camera it picks the settings:

1. The first routed source (a World Environment or the camera itself) that
   carries `VolumetricFogSettings`.
2. Otherwise the settings on the **oldest** Fog Volume (lowest entity id, so
   the choice is stable when there are several).
3. Otherwise, if any Fog Volume exists, `VolumetricFogSettings::default()`.
4. Otherwise nothing.

Settings with `enabled` false mean nothing, too. "Nothing" removes
`VolumetricFog` from the camera. The pass costs a few milliseconds of GPU time
whether or not anything is in a volume, which is why it is only present while
the scene holds a Fog Volume or someone asked for it explicitly. Routed
settings take priority over the Fog Volume's, so a scene saved with a
`VolumetricFogSettings` on its World Environment keeps behaving as it did.

## The Fog Volume preset

The editor's preset spawns a "Fog Volume" entity with:

- `Transform` scaled to 40 x 20 x 40 m and raised by half its height, so it
  sits on the ground rather than half below it.
- A `FogVolume` from `outdoor_fog_volume()`: `density_factor` 0.02,
  `absorption` 0.1, `scattering` 0.3, `scattering_asymmetry` 0.6, the rest at
  Bevy's defaults. Bevy's own default density (0.1) is sized for a box a few
  metres across; over a street-sized box it absorbs most of the light and
  darkens the frame. These values lean on scattering over absorption, so the
  fog brightens where the light reaches it instead of only dimming what is
  behind it.
- A `VolumetricFogSettings::default()`, so the camera pass is configured from
  the same card.

The Fog Volume inspector has no add or remove action: its box is its
`Transform`, so it is created from Add Entity and removed by deleting the
entity. Its card shows a read-only "Light Shafts" warning while no entity in
the world carries `VolumetricLight`.

## Shadows and Solari

Bevy's fog pass reads each volumetric light's shadow map to know which parts
of the fog are in shade. `renzora_solari` normally suppresses shadow maps
while Solari lights the scene, but keeps them for lights with
`VolumetricLight` while any view carries `VolumetricFog`. Without that, fog
inside a building is lit as if the walls were not there. The test is
`VolumetricFog` and not `VolumetricLight` alone, because the sun carries the
marker by default and keeping its cascades for no reader cost GPU time for
nothing. See [Solari](/docs/r1-alpha8/rendering/solari) and
[Shadows](/docs/r1-alpha8/rendering/shadows).

## Exporting

`renzora_volumetric_fog` is an optional dependency of `renzora_runtime` behind
the `volumetric_fog` feature, and an export capability detected from
`renzora_volumetric_fog::` type paths or a `FogVolume` in the scene. See
[Export System](/docs/r1-alpha8/packaging/export-system).
