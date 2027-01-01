# Shadows

Shadows are Bevy's: shadow maps on directional, point and spot lights, cascades on directional lights, soft shadows through Bevy's PCSS, and screen-space contact shadows. Renzora's part is deciding a few things Bevy leaves to the application (the shadow map resolution, the filtering mode soft shadows need, which cameras carry contact shadows), letting the scene's `Sun` drive its light, and exposing the light fields in the Inspector without letting an edit panic Bevy's builders.

## Who owns what

| Setting | Lives on | Set by |
|---|---|---|
| Shadow map on/off, biases, near plane, softness | The light (`DirectionalLight`, `PointLight`, `SpotLight`) | Inspector, or `sync_sun` for a Sun's light |
| Cascade layout | `CascadeShadowConfig` on the directional light | Inspector |
| Shadow map resolution | `DirectionalLightShadowMap` (one global resource) | The graphics quality tier |
| Filtering method | `ShadowFilteringMethod` on each 3D camera | `renzora_lighting`, automatically |
| Baked shadows on/off | The Sun (`baked_shadows`) | Inspector |
| Contact shadow switch | The light (`contact_shadows_enabled`) | Inspector, or the Sun |
| Contact shadow reach, thickness, steps | `ContactShadows` on each camera | Copied from the Sun by `renzora_lighting` |

## The Sun's light

A scene's sun is a `Sun` component (`renzora_world_api`) on an entity that also has a `DirectionalLight`. `renzora_lighting::sync_sun` rewrites that light whenever the `Sun` changes: colour, illuminance, direction, and

```rust
light.shadow_maps_enabled = sun.shadows_enabled && state.lit;
light.contact_shadows_enabled = sun.contact_shadows && state.lit;
```

where `lit` is whether the sun or, after sunset, the moon is lighting the scene at all. A light with nothing to cast does not pay for a shadow map. `Sun` defaults to `shadows_enabled: true` and `contact_shadows: true`. See [Sky and Atmosphere](/docs/r1-alpha9/rendering/atmosphere) for the rest of `Sun`.

Because `sync_sun` would overwrite an edit made to the light's own flag, the Inspector's directional light card writes both: toggling **Shadows** on a Sun's light sets `DirectionalLight::shadow_maps_enabled` and `Sun::shadows_enabled`. On a Sun entity the card shows Shadows as a plain group header and omits Contact Shadows, because those switches are the Sun card's.

## Light fields

The Inspector cards are built in `renzora_editor_framework::bevy_inspectors`. Defaults are Bevy's.

| Field | Lights | Default | Notes |
|---|---|---|---|
| **Shadows** | all | off (on for a Sun) | A shadowed spot light is one extra scene render; a point light six, one per cube face. |
| **Shadow Depth Bias** | all | 0.02 directional and spot, 0.08 point | Pushes the stored depth away from the light. Raise against acne, lower if shadows detach. |
| **Shadow Normal Bias** | all | 1.8 directional and spot, 0.6 point | Pushes along the normal, scaled to the shadow map texel size. |
| **Shadow Near Plane** | point, spot | 0.1 | `shadow_map_near_z`: nothing nearer the light casts. |
| **Soft Shadow Size** | directional | 0 | One field for Bevy's `Option<f32>`: 0 is `None` (hard shadows), above 0 is the light's size. |
| **Soft Shadows** | point, spot | off | `soft_shadows_enabled`; the light's **Radius** sets how soft. |
| **Contact Shadows** | all | off (on for a Sun) | Screen-space; see below. |

### Cascades

Bevy stores only the result of `CascadeShadowConfigBuilder` (each cascade's far bound), not the builder. The Inspector's **Cascades** group reads the settings back out of the bounds (`CascadeLayout::read`), changes one, and builds the whole config again:

| Field | Builder field | Default | Range |
|---|---|---|---|
| **Shadow Cascades** | `num_cascades` | 4 (1 on WebGL2) | 1 to 4 |
| **Shadow Distance** | `maximum_distance` | 150 | 1 to 10,000 |
| **First Cascade Distance** | `first_cascade_far_bound` | 10 | clamped above the minimum distance and below the maximum |
| **Cascade Blend** | `overlap_proportion` | 0.2 | 0 to 0.95 |

`CascadeLayout::build` clamps every value before calling the builder, because the builder asserts on an inconsistent layout and a drag that pushed the first cascade past the shadow distance would otherwise panic the editor. With one cascade the first bound is gone from the stored config, so reading it falls back to Bevy's default first bound; raising the count again then spreads the cascades sensibly instead of stacking them at the far end.

## Resolution: the quality tier

`DirectionalLightShadowMap` is a single resource shared by every cascade of every directional light. `renzora_engine::graphics_quality` sets it from the tier: 2048 on High, 1024 on Medium, 512 on Low. Every cascade allocates and clears a target that size every frame regardless of what is in it, which is pure bandwidth, so halving the size quarters the per-cascade cost. See [Render Pipeline](/docs/r1-alpha9/rendering/pipeline).

## What is left out

A cascade's shadow map is a square facing the sun, sized for the camera to turn any way, so most of what is in it stands beside or behind the view. Each cascade is therefore handed only the casters whose shadow can land in the slice of the view it covers (`renzora_lighting::baked::seen`). A building behind the camera still counts when the sun throws its shadow forward into the picture. Nothing visible changes, and there is no setting: it applies to the Sun with baked shadows on or off.

Meshes marked `NoFrustumCulling` are always kept. It is not used on the web, or for cameras marked `IsolatedCamera`. To rule it out when a shadow is missing, or to compare its cost, start the engine with the environment variable `RENZORA_SHADOW_CULLING=0`.

## Baked shadows

By default every cascade is drawn from nothing every frame, still objects included. Turn on **Baked Shadows** on the Sun and the shadows of things that stand still are drawn once and kept; each frame then draws only what moves on top of them. It helps most in a scene with many still objects, and does nothing while ray-traced lighting (Solari) replaces shadow maps.

There is no bake button, no UV unwrapping and no file: it happens while the game or the viewport runs (`renzora_lighting::baked`). It works with every material, with virtual geometry, and with forward and deferred cameras.

How each part of the sun's shadow is drawn:

| Part | Drawn |
|---|---|
| First cascade | Live every frame, with only the casters that shade the view |
| Later cascades, still casters | Once, into a box around the camera, seen or not; again when the camera nears its edge |
| Later cascades, moving casters | Live every frame, over the bake, when they shade the view |

A caster is baked after holding still for 3 seconds. One that moves, changes shape (cloth), is hidden or is removed goes back to being drawn live at once, and its old shadow is cleared within about half a second. Skinned and morphed meshes are always live.

What to know when using it:

- **Shadows past the first cascade are a little softer**, because a box that has to serve every direction the camera could turn is wider than one fitted to the current view. Raise **First Cascade Distance** to keep more of the scene sharp.
- **A mesh that only its shader moves keeps a still shadow** past the first cascade. `WindSway` foliage is the usual case.
- **A sun that keeps moving is never baked.** Its shadows are drawn live, so a day and night cycle looks right but gains only the cheaper first cascade. Baking starts half a second after the sun stops.
- **Memory:** one extra shadow map per baked cascade, plus one spare: about 64 MB on High, 16 MB on Medium.
- It is not used on the web, or for cameras marked `IsolatedCamera`.

The profiler lists the cost of putting the bakes in place as `baked_shadows`; what is still drawn live stays under `per_view_shadow_pass`.

## Soft shadows need temporal filtering

Bevy's soft shadows sample the shadow map with a sparse, rotating pattern, so one frame of them is stippled. Only `ShadowFilteringMethod::Temporal` varies that pattern between frames, which is what lets TAA average it into a smooth penumbra; under the default filter the stipple is fixed and TAA has nothing to work with.

`renzora_lighting::shadows::match_shadow_filtering` owns `ShadowFilteringMethod`: every frame it checks whether any shadow-casting light is soft (a directional light with `soft_shadow_size` set, or a point or spot light with `soft_shadows_enabled`) and sets every `Camera3d` to `Temporal` if so, back to Bevy's default if not. It writes only when the wanted value differs, so a steady scene costs a scan of its lights and no change-detection churn. Nothing else in the engine sets this component.

Soft shadows therefore look right only with TAA on (the default anti-aliasing; see [Camera](/docs/r1-alpha9/rendering/camera)).

## Contact shadows

Contact shadows are Bevy's screen-space shadows for the small gaps a shadow map is too coarse to resolve. The per-light switch is on the light; the ray settings are a `ContactShadows` component on the camera.

**Which cameras carry `ContactShadows`** is decided by `renzora_engine::ensure_contact_shadows_on_cameras`: every `Camera3d` except an `IsolatedCamera`, on the web not a deferred one, and on Android none at all, because the ray march crashes the Mali graphics driver while it compiles the shader. The isolated utility cameras (thumbnails, previews, bakes) render through paths that specialize without the contact-shadows key, so `ContactShadows` there would expose a bind group entry the pipeline does not have, which wgpu rejects. On the web, a deferred camera's mesh view layout has no uniform slot left for it.

**What values they carry** comes from the Sun. Bevy keeps the settings on the camera, but they are about the light, and the editor's viewport cameras cannot even be selected. `renzora_lighting::shadows::sync_contact_shadow_settings` copies the first `Sun`'s values onto every camera's `ContactShadows`, only when they differ so a still scene does not re-specialize:

| Sun field | Inspector | Default | Notes |
|---|---|---|---|
| `contact_shadow_length` | **Length** | 0.8 m | Longer than Bevy's 0.3, which only darkened the very edges of sills. Kept above 0.01: a zero-length ray divides by zero in the march. |
| `contact_shadow_thickness` | **Thickness** | 0.1 m | Bevy's default. Kept above 0.001. |
| `contact_shadow_steps` | **Steps** | 32 | Clamped to `CONTACT_SHADOW_STEPS` (4 to 64). Doubled from Bevy's 16 to match the longer reach. |

It runs only when a `Sun` changed or was removed, or a camera's `ContactShadows` changed (an added one counts), so a camera spawned later still gets the Sun's values on its first frame.

These settings apply to contact shadows from every light, since the renderer traces them once per view.

## Related

- [Render Pipeline](/docs/r1-alpha9/rendering/pipeline): the quality tier and why camera components are fixed at spawn.
- [Sky and Atmosphere](/docs/r1-alpha9/rendering/atmosphere): the `Sun` component.
- [Solari](/docs/r1-alpha9/rendering/solari): ray-traced lighting.
