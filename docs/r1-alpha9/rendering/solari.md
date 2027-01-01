# Solari: hardware ray-traced lighting

Solari is the engine's global illumination, and its only one. It is Bevy's
experimental `bevy_solari` (`SolariPlugins`: real-time ray-traced direct and
indirect lighting against a BVH of the scene, fully dynamic, nothing baked),
wrapped by Renzora so it is safe to have in every build and practical to use
in the editor.

| Crate | Role |
|---|---|
| `crates/api/renzora_solari_api` | The contract: `SolariGi` and its enums, `DlssSupport`, the Ray Tracing panel's request and results. Its own layer because it changes far more often than the rest of rendering. |
| `crates/api/renzora_render_api` (`gi.rs`) | The small vocabulary many crates need: `GpuRaytracing`, `GpuIsIntegrated`, `SolariLit`, `TracedStandIn`, `SolariShadedTransparent`, `TracedGeometry` and the `*Wanted` resources. |
| `crates/renzora_solari` | `SolariPlugin` (runtime scope), the mesh mirror, light proxies, shadow-map suppression, DLSS wiring (`dlss.rs`), diagnostics bridge (`diagnostics.rs`). |
| `crates/renzora_solari/editor` | `renzora_solari_editor`: the **Solari Ray-Traced GI** inspector section, Install DLSS, and the **Ray Tracing** panel. |
| `bevy/crates/bevy_solari` | Bevy's Solari, carrying Renzora's patches (see [Patches](#renzoras-patches-to-bevy_solari)). |

`renzora_solari` sits behind `renzora_runtime`'s `solari` feature. The export
capability `solari` (**Raytraced Lighting (Solari)**, off by default) strips it
together with `bevy/bevy_solari`, and is switched on when a scene carries
`SolariGi` or a `bevy_solari::` type. See [Export system](/docs/r1-alpha9/packaging/export-system).

## The GPU capability gate

Solari needs the wgpu ray-tracing features (`EXPERIMENTAL_RAY_QUERY` and
acceleration structures) enabled when the `RenderDevice` is created. That
happens before any plugin's `build()`, and Bevy ORs requested features into the
required set without checking the adapter, so requesting them on a GPU that
lacks them fails device creation. No plugin can make this decision in time, so
the host does:

1. `renzora_runtime::raytracing_supported()` creates a throwaway wgpu instance
   on the same backends the renderer will use (`requested_backends()`), asks for
   a high-performance adapter, and checks it reports
   `SolariPlugins::required_wgpu_features()`. GL is never probed. The answer is
   cached in a `OnceLock`. It is always `false` on Android, wasm, or a build
   without the `solari` feature.
2. When true, the runtime requests those features and inserts
   `GpuRaytracing { enabled: true }` before the plugin list is installed. The VR
   boot inserts `GpuRaytracing { enabled: false }`.
3. `SolariPlugin::build` reads `GpuRaytracing`. If false it registers
   `SolariGi` (so a scene authored on a ray-tracing machine still loads and
   saves anywhere), reports `DlssSupport` (Super Resolution needs no ray
   tracing), warns once, and returns. Otherwise it adds `SolariPlugins`.

`SolariPlugins::build` flips `DefaultOpaqueRendererMethod` to deferred
globally. In Renzora that would crash every camera without a deferred prepass
(previews, thumbnails, extra viewports) in `queue_prepass_material_meshes`, so
`SolariPlugin` puts back whatever method the runtime had set (the project's
rendering mode), and only switches to deferred while Solari is actually lighting
a camera.

## `SolariGi`

Authored on a non-camera source (normally the World Environment) and routed to
cameras through `EffectRouting`; the first routed source carrying it wins. The
World Environment from the level presets carries it **disabled**: one switch
away in the Inspector, and inert on a GPU that cannot ray trace.

| Field | Default | Inspector | Meaning |
|---|---|---|---|
| `enabled` | `true` (`Default`) | header switch | |
| `quality` | `High` | Quality | Preset, see [Quality](#quality). |
| `restir` | `None` | ReSTIR | Override of the preset's ReSTIR choice. Picking a preset resets it to `None`. Read through `restir_enabled()`. |
| `glass_reflections` | `true` | Glass Reflections | Ray trace blended materials (see [See-through surfaces](#see-through-surfaces)). |
| `particle_reflections` | `true` | Particle Reflections | Show particles, liquids, fire and smoke in polished surfaces (see [Particles in reflections](#particles-in-reflections)). |
| `trace_swaying` | `true` | Trace Swaying Meshes | Trace foliage, flags and other meshes the wind moves (see [Meshes that move](#meshes-that-move)). |
| `trace_animated` | `true` | Trace Characters | Trace skinned meshes (see [Meshes that move](#meshes-that-move)). |
| `denoiser` | `Auto` | Denoiser | `Auto` (DLSS if available), `BuiltIn`, `Off`. Read through `denoiser_choice()`. |
| `dlss_mode` | `Balanced` | DLSS Mode | Shown only while DLSS Ray Reconstruction is running. See [DLSS](/docs/r1-alpha9/rendering/dlss). |
| `resolution` | `Quality` | Resolution | Lighting scale under the built-in denoiser, see [Resolution](#resolution). Shown only while the built-in denoiser runs. |
| `suppress_shadow_maps` | `true` | Advanced > Suppress Shadow Maps | See [Shadow maps](#shadow-maps). |
| `light_proxies` | `true` | Advanced > Point/Spot Light Proxies | See [Lights](#lights). |
| `denoise`, `dlss` | `true` | (none) | Superseded by `denoiser`; kept so older scenes load with the meaning they had. `set_denoiser()` resets both. |

Every field added after the first release carries `#[serde(default)]` and
`#[reflect(default)]` (with a named default function where `false` or the
type's default would be wrong), so old scenes reconstruct by reflection.

The inspector also has **Install DLSS**, a read-only **DLSS** progress row and
**Restart Editor** (see [DLSS](/docs/r1-alpha9/rendering/dlss)), and a **Reset
Temporal History** button that sets `SolariLighting::reset` on every lit camera.
`clear_solari_reset` clears it in `First` the next frame, after extraction has
seen it.

## Turning a camera on

`sync_solari_cameras` (in `Update`) gives each routed camera Bevy's
`SolariLighting` while its `SolariGi` is enabled, built from the preset plus
`restir`, `denoise` (the built-in denoiser wanted), `see_through` and
`lighting_scale`. On an existing camera it rewrites the component only when a
preset field differs, so a still scene does not churn it; a real change sets
`reset`, so the old preset's history is dropped.

Observers do the per-camera setup the instant the component lands, whoever
inserted it (the sync, a scene load, the Play clone). A one-frame gap here used
to crash: a camera rendered deferred without its prepass or storage texture.

- `on_solari_lighting_inserted` adds `Msaa::Off`, a main texture with
  `STORAGE_BINDING`, and `SolariLit`.
- `on_solari_lighting_removed` removes `SolariLit` and re-inserts the camera's
  `AtmosphereEnvironmentMapLight` with `filtered: true`. Bevy's Solari switches
  that probe to unfiltered (it reads the raw cube) and never switches it back;
  left so, rough surfaces mirrored the raw sky once Solari was off.
  `restore_filtered_sky_probe` repeats the check per frame, because the
  observer can lose the race against Solari's queued command.
- `on_camera3d_inserted`: while Solari is active, any new `Camera3d` without a
  deferred prepass gets `DeferredPrepass`, `Msaa::Off` and the
  `SolariForcedDeferred` marker. Viewport overlay cameras are left out; they
  never draw a deferred material.

`manage_solari_render_mode` makes the global switch. When the first camera is
lit it stores the current `DefaultOpaqueRendererMethod`, sets deferred, gives
every existing 3D camera the same prepass treatment, marks every
`StandardMaterial` changed (Bevy caches the forward/deferred choice per prepared
material and does not revisit it), and inserts `TracedStandInsWanted` and
`TracedGeometryWanted`. Material types it cannot see re-prepare themselves when
the method changes: `follow_render_method` in `renzora_shader` for node graphs,
and one of the same name in `renzora_terrain` for the terrain grid. When the last goes it restores the method, removes the
prepass only from cameras it marked, restores `Msaa`, and removes both
resources. While Solari is on, the whole editor renders deferred: that is how
Bevy's Solari works, scoped here to "while active".

`SolariLit` is how other crates stand aside without linking Solari:
[SSIL](/docs/r1-alpha9/rendering/ssil), SSAO and SSR all stand down on a lit
camera, because Solari traces its own bounce light, occlusion and reflections
and a screen-space pass on top counts them twice.

## What goes into the ray-traced scene

Bevy's ray-tracing scene is global and unfiltered: every entity with
`RaytracingMesh3d` goes into the TLAS, regardless of `Visibility` or
`RenderLayers`. The editor keeps thumbnail rigs, the material viewer, the
animation preview and gizmo meshes in the same `World`, at or near the origin,
on layers 1 and up. Mirrored blindly, they become invisible occluders in the
middle of the level. So Renzora mirrors meshes itself, in `PostUpdate` after
`VisibilitySystems::VisibilityPropagate` (an `Update` system would read a
frame-stale, and on a fresh scene load all-hidden, `InheritedVisibility`).

A mesh is eligible (`in_raytraced_scene`) when:

| Requirement | Why |
|---|---|
| `InheritedVisibility` is visible | The hierarchy eye and the drag-and-drop ghost must not cast shadows. `ViewVisibility` (frustum culling) is deliberately not used: off-screen geometry must stay in the BVH, since shadow and bounce from outside the view is the point. |
| On render layer 0 (or no `RenderLayers`) | Layer 0 is the scene; everything else is editor staging. |
| `MeshMaterial3d<StandardMaterial>`, or a `TracedStandIn` | Solari shades hits from `StandardMaterial` data only. |

These are re-checked every frame, so unhiding an object or editing its material
updates the scene immediately (`unmirror_out_of_scene_meshes` handles the other
direction). Bevy's Solari applies the same layer-0 rule to lights.

Every alpha mode is traced. `blas_kind` asks for an opaque BLAS for most
materials and a non-opaque one, whose hits are alpha tested, for `Mask` and
`AlphaToCoverage`. Blended materials are traced with their own ray mask (next
section). A blended material that is **emissive** is traced as solid, because an
emissive mesh is an area light and must stay where rays reach it.

### Making a mesh BLAS-compatible

Solari's BLAS builder takes an indexed `TriangleList` with 32-bit indices and
**exactly** the attributes `POSITION, NORMAL, UV_0, TANGENT`
(`BLAS_ATTRIBUTES`). The comparison is over the whole id-ordered attribute list,
so anything extra (`UV_1`, colours, joint weights) disqualifies a mesh silently:
no BLAS, nothing logged, every instance missing. `traceable_mesh` repairs it:

- **In place** when the mesh only lacks tangents or has 16-bit indices
  (`conform`): tangents are generated (from the normals where the UVs are
  degenerate) and indices promoted. This is what most imported GLBs need and
  costs no memory. The work runs on `AsyncComputeTaskPool`
  (`conform_in_background`), and the result is swapped in on a later frame.
- **Through a stripped copy** (`build_raytracing_proxy`) when extra attributes
  are the problem, since those cannot be removed from the shared asset without
  breaking the raster draw. The copy holds just the four attributes, with
  smooth normals, zero UVs or normal-derived tangents made up where missing. It
  is cached per source in `RaytracingProxies`, shared by every instance, and
  freed when Solari goes idle.
- Geometry that is not an indexed triangle list gets `SolariMeshSkip`, so it is
  not re-inspected every frame.

`mirror_raytracing_meshes` and `sync_traced_twins` each spend at most 3 ms a
frame (`PREPARE_BUDGET`) on this, checked before each mesh starts, so turning
Solari on in a large scene fills the traced scene over a few seconds instead
of freezing the editor.

### Stand-ins and full-detail geometry

Two contracts in `renzora_render_api` let other crates feed the tracer without
depending on it:

- **`TracedStandIn`**: `renzora_shader` puts a `StandardMaterial` approximation
  of a node-graph material on its meshes while `TracedStandInsWanted` exists.
  Adding `RaytracingMesh3d` and that material to the mesh itself would make the
  rasterizer draw it twice, so `sync_traced_twins` spawns a separate root entity
  (`SolariTracedTwin`) with `RaytracingMesh3d` and the stand-in but no `Mesh3d`.
  Reflections and bounce light see the approximation; the camera sees the real
  graph through the G-buffer. A twin is respawned, not edited, when its mesh or
  stand-in handle changes, because Solari reads an instance's material once.
  Twins and light proxies have no `Name`, so they carry `HideInHierarchy`: a
  running game despawns any other unnamed entity with a transform.
- **`TracedGeometry`**: a mesh drawn as [virtual geometry](/docs/r1-alpha9/rendering/virtual-geometry)
  has a coarser `Mesh3d`. Traced, it would sit slightly off the drawn surface
  and shade it with black patches. Virtual geometry marks such meshes
  `TracedGeometry(None)` (leave out) and fills in the full-detail mesh while
  `TracedGeometryWanted` exists; `retrace_changed_geometry` re-traces when it
  arrives or the `Mesh3d` changes.

### Meshes that move

Skinning and wind move vertices in shaders, after the ray tracer has built its
copy of the mesh, so it has both as they were modelled: a character in its bind
pose, a tree on a still day. Their shadows and reflections do not follow the
movement. The *Not traced* view marks both.

The drawn surface also passes inside its own traced copy, where every ray would
be blocked at once and leave a black patch. Such a copy therefore carries
`RaytracingAtRest`: a ray leaving a surface that is not where it is traced passes
through these copies for its first metre (`AT_REST_REACH` in
`scene/bindings.wesl`). A ray leaving the ground or a wall does not, so a shadow
still meets the feet. The price is that leaves within a metre of each other cast
no traced shadow on one another.

`trace_swaying` and `trace_animated` leave either kind out of the traced scene
(`movers.rs`), with no traced shadows or reflections of it. A
material that moves its mesh is recognised by `TracedAtRest`, which its plugin
puts on with a `TracedStandIn`; without the stand-in the mesh is not traced.

### Procedural materials

A stand-in can copy a constant, a parameter or a plain texture out of a node
graph. A value the graph computes (noise, maths, custom code) it cannot, so
those are measured on the GPU (`renzora_shader`'s `surface_probe`):

- `standard_build::computed_pins` lists which of base colour, roughness,
  metallic and emissive a graph computes, and the alpha of one that blends. Only those are replaced; the rest
  keep their constant or texture.
- `codegen::probe_shader` turns the graph's compiled shader into one that
  writes those values instead of lighting them. Up to 32 materials at a time
  are drawn with it, each on a 2 m cube seen corner-on (a floor and two walls),
  by an offscreen camera on `SURFACE_PROBE_LAYER`.
- The image is read back, averaged per material, and put on the stand-ins.
  Until then a computed colour stands in as middle grey.

A material is measured again when its shader, parameters or textures change, at
most twice a second. Nothing is drawn while Solari is off. An average is enough
for bounced light, but a sharp reflection of a procedural surface shows its mean
colour, not its pattern, and an animated graph is measured at one moment.

### No BLAS while idle

Bevy gives every `Mesh` `raytracing: OPAQUE` by default, Solari builds a BLAS
for every compatible mesh that asks, and frees a retired one only after two TLAS
builds, which happen only while something is traced. So with Solari installed
but off, every BLAS ever retired stayed allocated, and a scene reload leaked GPU
memory. `withhold_blas_while_idle` (in `Last`) clears `Mesh::raytracing` on new
or modified meshes with an untracked write while nothing is traced (no lit
camera, no enabled `SolariGi`, no `Pathtracer`). When Solari comes on,
`traceable_mesh` sets the flag again, tracked, on exactly the meshes it mirrors.
`unmirror_when_idle` drops the mirror and the copies when Solari goes off.

## See-through surfaces

Solari's G-buffer holds only the nearest opaque surface, so a blended surface
cannot be lit there. With `glass_reflections` on (`SolariLighting::see_through`),
Renzora's copy of `bevy_solari` gives blended instances their own TLAS ray mask,
which shadow and bounce rays ignore, and lights them in a separate pass
(`realtime/transparent.wesl`) over the finished, denoised opaque image:

- the camera ray is traced for see-through surfaces in front of the opaque
  one, nearest first, up to four layers (`MAX_LAYERS`), stopping once almost
  nothing behind can show;
- each layer gets a mirror reflection ray (four rays spread over the lobe above
  perceptual roughness 0.15), lit from the world cache or the sky; highlights of
  the scene's lights; for a tinted material (`DIFFUSE_GATHER_MIN`, set above what
  dirt on a clear window comes to), eight gather rays over the side
  facing the camera plus four light samples, and half as much from the far
  side; and a clear coat when the material has one;
- each layer is blended with its own alpha mode, as Bevy's forward pass would,
  and a face the material culls is skipped here too;
- nothing cleans this picture up afterwards, so it draws as little as it can at
  random. A reflected surface whose world cache cell has few samples yet, or any at
  Low quality, where cells are too noisy, is lit by the sky, the sun and two lamp
  samples instead, no one sample may be brighter
  than four times white, and each directional light's highlight is worked out;
- surfaces with nothing opaque behind them (a window against the sky) are drawn
  in a second pass after the sky.

`sync_see_through_markers` puts `SolariShadedTransparent` on a mesh once its
traced copy is in the scene; its component hook drops `Mesh3d` from the mesh's
`VisibilityClass` so Bevy's raster passes (and virtual geometry's transparent
draw) skip it. A mesh still waiting for its BLAS is drawn the ordinary way, and so
is every one until the pass's shaders have compiled (`glass_ready.rs`), which takes
a while the first time on a machine.

Limits: no refraction; four layers; the reflection is not denoised; reflected
surfaces are lit from the coarser world cache, which this pass only reads.

## Particles in reflections

Solari traces meshes, and [particles](particle-system.md) are not meshes in its
scene. `renzora_particles` adds them to the reflections itself, in compute passes
after the opaque image is lit and before anything transparent is drawn. Each
polished pixel looks along its mirror ray for particles, up to the first traced
surface in the way, and lays what it sees over Solari's reflection. The passes
bind Solari's own scene bind group and change nothing in it. They run on cameras
with the `ReflectsParticles` marker, which `sync_solari_cameras` keeps in step with
`particle_reflections`; off, they cost nothing.

| What | Where | In the profiler |
|---|---|---|
| Simulated fire and smoke | `gpu/gas_reflect.rs`, `shaders/gas_reflect.wesl` | `gas_reflect` |
| Sprites, ribbons, tubes and mesh particles, on either backend | `gpu/particle_reflect.rs`, `shaders/particle_reflect.wesl` | `particle_reflect_build`, `particle_reflect` (which includes `particle_reflect_find`) |
| Liquids | `gpu/particle_reflect.rs`, `shaders/liquid_reflect.wesl` | the same |

A gas is one box, which a ray is marched through. Everything else is written out
before the cameras draw, with a box round each particle, and the GPU builds a ray
tracing structure of those boxes for each emitter. What a ray meets in a box is
worked out in the shader and not taken from triangles, since a sprite turns to
face whoever looks at it, and a mirror looks from somewhere else than the camera.

The same pass finds the box round all of each emitter's particles. The picture is
then gone over once (`shaders/mirror_tiles.wesl`): every shiny pixel's mirror ray
is tested against those boxes, and each emitter is given a list of the 16 by 16
pixel tiles it may show in and looked for only there. So an effect costs by how
much of the mirrors it may show in. Past 256 emitters, the rest are looked for in
every shiny tile.

On an RTX 3060 at 1280 by 720, with a mirror across nearly half the picture,
`particle_reflect` took:

| In the scene | Time |
|---|---|
| One emitter | 0.10 ms |
| Thirty, all in the mirror | 0.80 ms |
| Thirty, one of them in the mirror | 0.44 ms |
| Thirty, nothing shiny in view | 0.14 ms |
| A liquid of 8000 particles | 1.1 ms |

`particle_reflect_build` took another 0.24 ms for thirty emitters.

Limits:

- The reflection is sharp, and fades out between perceptual roughness 0.12 and
  0.35 instead of blurring.
- Glass, clear coats on see-through shells and reflections inside reflections do
  not show particles.
- A lit particle or a liquid is lit there by the sun and the sky only, not by
  point and spot lights.
- A particle wearing a project material shows the material's base colour and
  texture, not what its graph works out.
- What is seen through a liquid is tinted but not bent.
- Only the first 131,072 particles of an emitter are reflected.
- Sizes in pixels follow the first camera that reflects.

## Quality

`solari_lighting_for` maps `SolariQuality` onto `SolariLighting` (Bevy's own
defaults are `primary_local_light_samples: 8`, `secondary_local_light_samples: 4`,
`max_bounces: 3`, `world_cache_local_light_sample_count: 32`,
`world_cache_max_cell_updates_per_frame: 40000`, with `restir: false`). The
sample counts are for local lights (point, spot, rect and emissive meshes);
each directional light gets one sample of its own on top:

| Preset | ReSTIR | Bounces | Local light samples (primary / secondary) | World cache light samples | Cell updates per frame |
|---|---|---|---|---|---|
| Low | off | 1 | 2 / 1 | 8 | 10,000 |
| Medium | on | 2 | 4 / 2 | 16 | 20,000 |
| High (default) | on | 3 | 8 / 4 | 32 | 40,000 |
| Ultra | on | 4 | 16 / 8 | 64 | 80,000 (and 64 temporal samples) |

ReSTIR is the setting that matters most: it reuses light samples across
neighbouring pixels and past frames, so the denoiser starts from far less noise.
Bevy 0.20 made it optional and off by default (expecting DLSS to denoise),
which is why every preset above Low turns it on explicitly.

## Lights

Bevy's Solari samples directional lights, point lights, spot lights (with their
cone), rect lights and emissive meshes, plus the sky. Only lights that are
visible and on render layer 0 light the traced scene (a Renzora patch in
`scene/extract.rs`), so the editor's thumbnail and preview rigs do not light the
level.

- **Sky.** A ray that leaves the scene samples the camera's environment map:
  `GeneratedEnvironmentMapLight` if present, else `EnvironmentMapLight`, scaled
  by its intensity. In Renzora that is the World Environment's baked
  atmosphere (see [Atmosphere](/docs/r1-alpha9/rendering/atmosphere)).
  `warn_missing_sky_light` warns when a lit camera has none, or has it at zero
  intensity, for 30 frames in a row, except while every `Sun` is below the
  horizon (a night sky is black by design).
- **`AmbientLight`** is ignored: it is applied in the deferred lighting pass,
  which a Solari camera's `SkipDeferredLighting` removes. The plugin warns once.
- **Emissive meshes** over 65,535 triangles still glow where rays hit them but
  are not sampled as lights (light samples pack the triangle index in 16 bits).
- **Light proxies.** With `light_proxies` on, `sync_light_proxies` also gives
  every point and spot light a traced-only emissive sphere: a root entity with
  `RaytracingMesh3d` and no `Mesh3d` and no `Name`, so it is invisible to the
  rasterizer and never saved. Its radiance is `L = P / (4 pi^2 r^2)` from the
  light's lumens, with `r` the light's radius clamped to at least 2 cm
  (`MIN_PROXY_RADIUS`). The proxies predate Bevy's Solari sampling point and
  spot lights itself; with the current Bevy both apply, so a point or spot light
  contributes twice while proxies are on. Their material has an alpha of 0, which
  is how a reflection in glass knows to look past one: it would show as a white
  ball where the lamp is.

`reset_history_on_sun_change` sets `reset` on every lit camera when a
directional light in the traced scene appears or disappears, rotates more than
about three degrees (`SUN_RESET_ANGLE`, 0.05 rad), or changes illuminance or
colour by more than a fifth (`SUN_RESET_LUX_FRACTION`). Solari's world cache
does not age stale light out on a useful timescale, so without this a sunset
left the street lit by a sun that was gone.

## Shadow maps

A Solari camera traces visibility and carries `SkipDeferredLighting`, which
removes the only pass that would read a shadow map, so every cascade and cube
map would be rendered and discarded. While a camera is lit and any enabled
`SolariGi` has `suppress_shadow_maps`, `suppress_shadow_maps` clears
`shadow_maps_enabled` on the **extracted** lights in the render world
(`RenderSystems::CreateViews`, before `prepare_lights`). The main-world light
components are never written, so a scene saved while Solari is on does not
persist shadows-off. When suppression ends every light is marked changed, so it
re-extracts with its own setting.

Suppression is global, like the deferred switch. One exception: a light with
`VolumetricLight` keeps its shadow map while some view has `VolumetricFog`,
because Bevy's fog pass reads it to find shade (see
[Volumetric fog](/docs/r1-alpha9/rendering/volumetric-fog)).

## Denoiser

Renzora's copy of `bevy_solari` carries a vendor-neutral denoiser
(`realtime/denoise.wesl`, `denoise.rs`), so the image is clean on any GPU that
can ray trace, not only where DLSS runs. Bevy's Solari runs it when
`SolariLighting::denoise` is set and no `Dlss<DlssRayReconstructionFeature>` is
on the camera. It is written from the published research (SVGF and the
edge-avoiding a-trous filter):

1. **Split and demodulate.** The lighting passes write diffuse and specular
   separately, each divided by its material factor, so texture detail is not
   blurred and reflections are not blurred like matte walls.
2. **Temporal accumulation**, reprojected through motion vectors, with history
   rejected where the plane or normal changed. Diffuse keeps up to 32 frames;
   specular down to 4 for mirror-like surfaces (perceptual roughness 0.089).
   While the camera moves, history is resampled with a Catmull-Rom filter rather
   than bilinear, which would soften it every frame.
3. **A-trous blur**, five passes at steps 1, 2, 4, 8 and 16 pixels
   (`ATROUS_STEPS`), stopping at planes, normals and luminance edges, with
   strength driven by the remaining noise estimate.
4. **Composite**: material factors multiplied back and emissive added; below
   native resolution, also the edge-aware upsample.

The editor viewport normally stops redrawing 20 frames after a change; while
the built-in denoiser runs on a lit editor camera, `diagnostics.rs` keeps it
going for 48 (`DENOISER_SETTLE_FRAMES`), enough to reach full history.

### Resolution

Under the built-in denoiser, `SolariResolution` sets `lighting_scale`, the
fraction of the view's width and height the lighting is traced at; the
composite upsamples the rest. Geometry and textures stay at full resolution, so
what softens is lighting detail finer than a cell. Each cell lights the same
pixel of its block every frame; moving it around the block made the value swing
where lighting differs inside the block, which the denoiser blurred as noise.

| Resolution | Scale |
|---|---|
| Native | 1.0 |
| Quality (default) | 2/3 |
| Balanced | 0.58 |
| Performance | 0.5 |

The fractions match the DLSS modes of the same names, so switching denoisers
keeps the cost about the same. The fork refuses scales below 0.25
(`MIN_LIGHTING_SCALE`). Under DLSS or with the denoiser off every pixel is traced.

### Measuring it

`crates/renzora_solari/tests/denoise_quality.rs` renders a sunlit room on a
ray-tracing GPU with the denoiser, without it, and with Solari's offline path
tracer run to convergence, and scores each against the reference. It also holds
the glass, world cache and diagnostics GPU tests. Opt-in like the other GPU
tests:

```sh
RENZORA_GPU_TESTS=1 cargo test --profile dist -p renzora_solari --test denoise_quality -- --nocapture
```

| Variable | Effect |
|---|---|
| `RENZORA_GPU_TEST_OUT=<dir>` | Write every image. |
| `RENZORA_SOLARI_TEST_SIZE=<w>x<h>` | Render at a real viewport size (width a multiple of 32). |
| `RENZORA_BENCH_POSE=<n>` | `denoiser_benchmark`: run one camera. |
| `RENZORA_BENCH_RAW=1` | Score the raw estimate. |
| `RENZORA_BENCH_SCALE=<0.25..1>` | Trace at a lighting scale below native. |
| `RENZORA_BENCH_DLSS=1` | Score DLSS Ray Reconstruction instead. |

Built with `--features dlss`, `switching_dlss_off_hands_back_to_the_denoiser`
checks the hand-over. See [Testing](/docs/r1-alpha9/contributing/testing).

## Ray Tracing panel

**Ray Tracing** (in the Debug group, `renzora_solari_editor::panel`) writes a
`SolariDiagnosticsRequest`; `diagnostics.rs` puts the matching `SolariDebug` on
the first `EditorCamera` with `SolariLighting` and turns the results into
`SolariDiagnostics`. Both are contract types, so the editor needs nothing from
the renderer. A game has a request only if its own script inserts one, for a
debug overlay; with no `EditorCamera` it goes to the first camera Solari lights.

**Show** (`SolariDebugMode`) replaces the viewport image: Final image,
Raw | Denoised (with a **Divider**), History length, Rejected history, Noise
estimate, ReSTIR confidence, World cache, Not in ray-traced scene, Path-traced
reference, Error vs reference. DLSS steps aside while a view shows, since it
would take the view for the image.

**Reference**: **Accumulate** runs a path tracer beside the live image, one
sample per pixel per frame, restarting when the camera moves; **Start over**
restarts it after a change the camera cannot see.

While the panel is visible it measures every frame (the `diagnostics` pass, so
it costs GPU time) and shows: rays per frame and per pixel split into first
paths, ReSTIR reuse and world cache (with shadow rays); the denoiser's history,
short-history and rejected shares and grain before and after; mean ReSTIR
confidence; brightness histograms; the coverage tally (traced, through stripped
copies, with stand-ins, cannot be traced, held back) and world cache cells; and
the GPU time of each pass. Measurement stops when the panel is hidden. While it
measures or a reference accumulates, the viewport renders every frame.

GPU timings come from Bevy's render diagnostics under
`render/solari_lighting/<pass>/elapsed_gpu`: `presample_light_tiles`,
`world_cache`, `initial`, `temporal`, `spatial_and_shade`, `denoise_temporal`,
`denoise_atrous`, `denoise_composite`, `see_through`, `diagnostics`.

## Diagnosing a dark scene

`log_solari_coverage` logs whenever the tally changes:

```text
[solari] ray-tracing scene: 1482 meshes mirrored (12 via stripped copies, 3 via material stand-ins), 6 skipped, 34 excluded (hidden / off-layer)
```

- Many **skipped**: geometry the BLAS builder cannot take; the BVH is
  under-populated and the view goes dark.
- **excluded** rising while the editor works offscreen (thumbnails) is
  expected; those are held back on purpose.
- If nothing is mirrored the plugin warns that the scene is **EMPTY**. With no
  instances Bevy never builds the scene bind group, `solari_lighting` returns
  early, and `SkipDeferredLighting` means nothing else lights the G-buffer:
  every opaque surface is black while forward geometry (blended foliage, glass,
  sky) still looks lit.
- `warn_unsupported_lights` warns when the scene has no directional light.

## Renzora's patches to `bevy_solari`

`bevy/` is Bevy's `main` as a subtree and only the maintainer edits it; every
Renzora change in `bevy/crates/bevy_solari` is marked `RENZORA PATCH` and must
survive each Bevy pull (check them after one). The larger additions:

- the built-in denoiser (`denoise.wesl`, `denoise.rs`, `denoise_input.wesl`,
  `denoise_utils.wesl`, and the diffuse/specular split in the lighting passes);
- the lighting grid behind [Resolution](#resolution) (`lighting_grid.wesl`, and
  the cell mapping in `restir.wesl` and `no_restir.wesl`);
- the diagnostics (`debug.wesl`, `debug_layout.wesl`, `debug.rs`, ray counters
  in `trace_ray`);
- the see-through pass (`transparent.wesl`, per-instance ray masks in the
  binder and TLAS setup, material blend modes);
- meshes traced at rest (`RaytracingAtRest`, a ray mask bit and shader table
  offset of their own, `trace_ray_masked`).

Smaller behavioural fixes:

- Roughness floored like Bevy's raster path (`MIN_PERCEPTUAL_ROUGHNESS`), so a
  perfectly smooth pixel is a mirror rather than black.
- A directly visible emissive surface is added after exposure, as raster does,
  instead of being scaled down with it.
- Rays leave a G-buffer surface lifted by up to two pixels' footprint
  (`SURFACE_LIFT_PIXELS` in `gbuffer_utils.wesl`), so a virtual geometry level
  drawn up to a pixel off the traced full detail does not self-shadow.
- DLSS Ray Reconstruction's guide textures follow the component every frame
  (`realtime/prepare.rs`).
- A removed directional light's slot is zeroed, since the see-through pass
  walks that buffer.
- Emissive meshes over 65,535 triangles are kept out of light sampling instead
  of panicking mid-prepare.
- Lights and meshes honour `RenderLayers` and visibility.
- As the world cache fills from 40% to 60% of capacity
  (`CROWDED_FILL_START`/`END`), bounce rays are eased out of creating cells or
  extending their life, so a large enclosed scene cannot keep it full and starve
  newly seen surfaces of cells.

## Limits

- Needs a ray-tracing GPU on Vulkan, DX12 or Metal; never GL, wasm or Android.
- Ray hits are shaded from `StandardMaterial` data only. Node-graph materials
  are traced through their stand-in, so a procedural pattern reflects as its
  average (see [Procedural materials](#procedural-materials)); a custom material with no
  `StandardMaterial` behind it is not traced.
- While Solari is on, every 3D camera renders deferred and no camera renders
  suppressed shadow maps.
- Glass: no refraction, four layers.
