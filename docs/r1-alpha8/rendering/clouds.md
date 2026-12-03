# Clouds

Volumetric clouds, raymarched through a spherical deck that follows the camera.
A tileable noise map sets where clouds form, a 3D noise volume erodes their
edges, a height profile gives them flat bases and billowing tops, and a second
march toward the sun gives every sample its own shadow.

The deck reads the scene's atmosphere, so it relights with the sky and turns
warm as the sun goes down. It drifts with the world [wind](./wind.md) unless
told not to.

## Adding clouds

- A **World Environment** (from **+ Add Entity**, or the **New Environment**
  starter) comes with clouds already on it.
- On any other entity, **Add Component > Clouds** in the Inspector.

Only the first enabled Clouds component in the scene draws. The toggle in the
section header switches the deck off without losing its settings.

The **Low** graphics quality tier switches clouds off entirely: the two
per-pixel marches are the largest fixed raster cost on a weak GPU. If the sky
is empty and the Clouds header shows an amber warning, that is the tier, not a
fault (**Settings > Project > Rendering**). Below **High**, the march takes
fewer steps.

The march runs at half resolution, one ray for every 2x2 block of screen
pixels, and is filtered back up over the sky. The temporal anti-aliasing fills
in the detail, and edges against buildings and terrain stay at full
resolution. The profiler's GPU passes list its cost as `clouds`, which grows
with how much of the screen is sky. On a camera with a depth prepass (every
deferred camera has one), rays behind buildings and terrain are skipped, so a
view with little sky in it costs little. A forward camera without a prepass
marches the whole screen.

The clouds follow the camera's exposure (**EV100** in its Camera section)
the same way the sky does, so changing the exposure brightens or dims both
together. Their colours are tuned for a 40,000 lux sun at EV100 9.7, and they
also follow the sun's illuminance, so a brighter sun lights them more.

## Reflections and sky light

The deck is also drawn into the camera's environment map, the picture of the
sky that reflections and sky lighting read. Shiny surfaces reflect the clouds,
and an overcast sky lights the scene less than a clear one. With
[Solari](./solari.md) on, its traced reflections and bounced light see the
clouds the same way.

With Solari on, that copy is refreshed one cube face per frame, so it trails
the sky by a few frames, which reflections and soft sky light never show. With
Solari off it is rewritten whole only while the filtered sky lighting made from
it is being refreshed, which happens when the sky changes, not as each cloud
drifts. Between those moments it costs nothing.

Clouds do not cast shadows on the ground.

## The controls

The first three are on the card itself; the rest are in folded groups, named
in the first column. **Atmosphere Lighting** is a group whose switch is in its
own row.

| Group | Field | What it does |
|---|---|---|
| | **Coverage** | 0 is a clear sky, 1 is solid overcast. |
| | **Density** | How opaque the cloud material is. |
| | **Scale** | Size of the formations: lower means larger, broader systems. |
| Detail | **Detail Scale**, **Detail Strength** | How fine the eroding detail is, and how much of the outline it eats. |
| | **Edge Softness** | Low gives crisp, cauliflower edges; high gives soft haze. |
| | **Base Softness** | How far up from the base the density fades in. |
| Deck | **Bottom Height**, **Top Height** | Altitude of the deck, in metres. |
| | **Planet Radius** | How sharply the deck curves toward the horizon. Earth's radius for a realistic sky, smaller for a storybook one. |
| Wind | **Wind Speed**, **Wind Direction** | Drift of the deck, used when it does not follow the world wind. Cloud features are kilometres across, so this is weather-system fast. |
| | **Morph Speed** | How fast the shapes change as they drift. 0 freezes them. |
| Lighting | **Color**, **Brightness** | Tint and level of the sunlit cloud, relative to the scene's sun. |
| | **Ambient Color**, **Shadow Color**, **Ambient** | Skylight on the top and the underside of the deck. Keep the shadow colour saturated: a grey sky under cloud is almost always a hue problem, not a brightness one. |
| | **Absorption** | How hard the contrast between the sunlit and shadowed sides is. |
| | **Forward Scattering**, **Backward Scattering**, **Scattering Blend** | The silver lining toward the sun, and the glow of clouds seen against it. |
| | **Powder Effect** | Darkens thin sunlit edges, which otherwise look like cut paper. |
| Atmosphere Lighting | (the switch) | Light the deck from the scene's atmosphere. With it on, every colour above is a noon value that the sky's state modulates. |
| | **Horizon Color**, **Atmosphere** | The haze distant cloud fades into, and how strongly. |
| Quality | **Raymarch Steps**, **Shadow Steps** | Samples per view ray and per shadow ray. The main cost controls. |

## In exported games

Clouds are an engine crate, `renzora_clouds`, behind the runtime's `clouds`
feature. A game export keeps them when a scene uses clouds and leaves them out
otherwise; the **Clouds** toggle in the export's Sky section overrides that.
