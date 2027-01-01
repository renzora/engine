# Screen-Space Indirect Lighting (SSIL)

SSIL adds light that bounces from one surface onto the surfaces beside it: sun
on a red wall tinting the floor in front of it, a lit street brightening the
underside of an awning. Direct lighting does not do this, and neither does the
environment map, which only knows the sky. SSIL gathers the bounce from the
previous frame's lit image, so it runs on any GPU at a fraction of the cost of
ray-traced GI, at the price of only knowing what is on screen.

It lives in `crates/renzora_ssil` (runtime) and `crates/renzora_ssil/editor`
(`renzora_ssil_editor`, the inspector section). The gather, edges and blur are
Intel's ASSAO (MIT licence) as converted to gather light, ported as it stands:
an earlier version that departed from it in the details came out an order of
magnitude too faint.

## Components

| Type | Where | Role |
|---|---|---|
| `SsilSettings` | World Environment or camera | The authored settings, reflected and saved in the scene. Routed to cameras through `EffectRouting` like every other camera effect. |
| `Ssil` | Camera (main world, extracted) | What one camera actually draws, resolved from its routed settings. Present exactly while the camera should draw the pass. |

A World Environment spawned from the level presets carries `SsilSettings`
enabled. That is safe because `sync_ssil` only lets it draw where it can.

### `SsilSettings`

| Field | Default | Inspector | Meaning |
|---|---|---|---|
| `enabled` | `true` | header switch | |
| `intensity` | `1.0` | Intensity, 0 to 8 | Strength of the bounce light. |
| `occlusion` | `0.5` | Occlusion, 0 to 2 | How much of the ambient (environment) light that neighbouring surfaces block is taken away. Kept separate from intensity because under a bright physical sky the dimming outweighs a bounce gathered from mostly shaded surfaces. SSAO stands down while SSIL draws, so this is the camera's only contact darkening; at 0 there is none. Scenes saved with the old default keep their `0.3`. |
| `radius` | `5.0` m | Radius, 0.1 to 50 | How far light travels between surfaces. Larger reaches further but spreads the same taps thinner. |
| `samples` | `12` | Quality > Samples, 3 to 32 | Taps per half-resolution pixel, each with a mirrored twin. Cost is linear. |
| `sharpness` | `0.98` | Quality > Sharpness, 0 to 1 | How firmly the blur stops at depth edges. |
| `normal_rejection` | `1.0` | Quality > Normal Rejection, 0 to 1 | How strictly a tap must face the pixel to send it light. At 0 the back of a wall lights what is in front of it. |
| `fade_start` | `50.0` m | Distance Fade > Fade Start | Where the bounce starts to fade. |
| `fade_end` | `300.0` m | Distance Fade > Fade End | Beyond this there is none: far away one pixel covers more than the radius and the result would be noise. |

`Ssil::from_settings` clamps every value again (samples to `SAMPLES`,
`3..=32`; radius to at least 0.05; sharpness and normal rejection to 0..1;
`fade_end` above `fade_start`), so a hand-edited scene cannot ask the shader for
more taps than its disk pattern holds. `occlusion` carries
`#[reflect(default)]` so scenes saved before it existed still load.

## When a camera draws it

`sync_ssil` runs in `Update`. For each routed camera it takes the first routed
source with `SsilSettings` and inserts `Ssil` only when all of these hold:

- the settings are enabled;
- `ResolvedGraphicsQuality` allows it: `GraphicsQuality::ssil()` is true only at
  **High**, since a half-resolution gather plus blur and a full-resolution
  composite every frame is the cost class Medium exists to shed;
- the camera has `DeferredPrepass` **and** the project's
  `ResolvedRenderingMode` is not forward. The composite reads diffuse colour and
  normal from the deferred G-buffer, and Bevy's PBR shader has no hook to add
  the light in a forward material. Both checks are needed: Solari adds the
  deferred prepass to a camera even in a forward project, but forward materials
  never write the G-buffer the composite reads;
- the camera is not `SolariLit`. Solari traces its own indirect light, and a
  screen-space bounce on top would count it twice.

`Ssil` is rewritten only when the answer changes, so a still scene does not
re-extract it every frame. Cameras that lose their routing lose `Ssil`.

`SsilLit` (in `renzora_render_api`) goes on and off with `Ssil`, and
`renzora_ssao` removes SSAO from any camera carrying it. SSIL's occlusion term
already takes away the ambient light neighbours block, so SSAO on top darkened
every corner twice and cost a second full-resolution pass (0.6 ms of GPU a
frame on the Bistro). The SSAO section keeps its value, so SSAO returns when
SSIL stops drawing.

The inspector reflects the same gates: while Solari lights a routed camera, or
the project renders forward, the switch reads off and cannot be turned on, and a
read-only line says why. The stored `enabled` is untouched, so SSIL comes back
when Solari goes off or the project moves to deferred.

`Ssil` also carries the camera's `EnvironmentMapLight` (diffuse map, intensity,
rotation) as `SsilAmbient`, which the composite needs to know how much ambient
light the occlusion term removes. Without one the bounce is still added but
nothing is dimmed.

## The passes

SSIL registers one pass, `ssil`, in `RenderPhase::Gi` through
`add_render_pass` (see [the render pipeline](/docs/r1-alpha9/rendering/pipeline)).
`Gi` sits in `Core3dSystems::EarlyPostProcess`, before TAA and DLSS, so the
bounce is part of what they accumulate. Under DLSS the frame is drawn small, into
a corner of its textures, and every step works at that size. Inside it:

| Step | Resolution | What it does |
|---|---|---|
| `ssil_prepare` | half | View-space z (`R32Float`) and normal (`Rgb10a2Unorm`) of every pixel a tap can land on, so taps read a packed texture instead of scattered full-resolution depth and G-buffer texels. Z is full float because a 16-bit z is off by centimetres at the fade distance, which the obscurance test reads as geometry. |
| `ssil_gather` | half | ASSAO's mirrored disk taps, rotated per pixel. Each tap reads **last frame's** colour, reprojected, from the history mip at 1/32 of the screen, compressed by `c / (1 + luma)` before averaging. A tap counts by its obscurance and sends light only if its normal passes the facing test. Writes light, obscurance and packed depth edges (`R8Unorm`). |
| `ssil_blur` | half | Four edge-aware passes, two wide then two narrow. |
| `ssil_composite` | full | The blurred result read bilinearly; the blocked ambient light taken off and the bounce put on, both on the G-buffer's diffuse colour. |
| `ssil_history` | half | The finished frame averaged into a half-resolution texture and downsampled through its mips to 1x1, for the next frame. |

Each step has its own GPU timing span, so a profile shows which one costs.

Reading the history rather than the current frame is what makes it work: the
history already holds last frame's bounce, so light keeps bouncing over a few
frames, and a 1/32 mip stands for an area rather than a pixel, which keeps the
taps from noise. A camera cut starts from nothing for one frame. The 1x1 mip
is the frame's average brightness, used to scale the luma compression so it
behaves the same under physical light units as in a scene lit near 1.

## Debug views

The viewport's Visualization menu has an SSIL group (`VisualizationMode::SsilLight`,
`SsilOcclusion`, `SsilHistory`, shown as **Light**, **Occlusion** and
**History**). The mode is extracted from `ViewportSettings`, not from the
component, so it only reaches editor viewport cameras, never a game camera, a
thumbnail or the Play window. A game that wants one puts a
[`DebugView`](/docs/r1-alpha9/api/viewport) on its own camera.

| View | Shows |
|---|---|
| Light | The gathered bounce before it is multiplied by surface colour. |
| Occlusion | How much ambient light each pixel loses. |
| History | Last frame as the taps read it, reprojected. If this is black or misaligned, nothing else can work. |

While a debug view is on, the history keeps the lit frame from before SSIL
rather than the debug image, so the view is never fed back into the taps.

## Limits

- Only what is on screen contributes. A bright wall behind the camera, or
  hidden behind a pillar, sends nothing.
- Metals receive no bounce (no diffuse colour); unlit materials receive none
  either.
- 3D only: `Gi` is not configured on `Core2d`.

## Export

SSIL is the `ssil` export capability (label **SSIL**, post-processing group,
on by default), which maps to `renzora_runtime`'s `ssil` feature. It is
detected from scenes that carry a `renzora_ssil::` type.
