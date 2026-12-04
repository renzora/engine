# Planar Reflections

`renzora_planar_reflection` turns a flat mesh into a true mirror: wall mirrors,
shop windows, polished floors, still water. Put a `PlanarReflection` component
on an entity with a `Mesh3d` and the scene is rendered a second time, from the
viewing camera reflected across the surface, and that image is blended over the
surface's own material.

It is a runtime plugin (`PlanarReflectionPlugin`, declared in the crate's
manifest). The inspector entry, the viewport gizmo and the **Mirror** entity
preset live in the nested `renzora_planar_reflection_editor` crate, linked only
by the editor bundle.

## Why a second render and not SSR

SSR reflects only what is already on screen, and only opaque geometry that wrote
depth: turn toward a mirror and the room behind you is missing, and particles,
glass and smoke never appear. Solari's ray-traced scene does not hold particles
or transparent objects either. A planar reflection is an ordinary render of the
scene, so it has all of those. The price is that render, which is why the plugin
spends most of its code deciding when *not* to make it.

| | Planar reflection | SSR |
|---|---|---|
| Off-screen and behind-camera content | Yes | No |
| Particles and transparent objects | Yes | No |
| Surface shape | Flat only | Any |
| Cost | One scene render per active (surface, camera) pair | One screen-space pass per view |

## The component

`PlanarReflection` is `Reflect + Serialize + Deserialize` with `#[serde(default)]`,
so it saves with the scene and a field added later loads as its default. It is
registered on every build, a dedicated server included, so a scene carrying a
mirror deserializes the same everywhere; without the `render_3d` feature (a lean
2D export strips `bevy_pbr`) the surface simply draws its own material.

| Field | Inspector | Default | Meaning |
|---|---|---|---|
| `enabled` | header toggle | `true` | Off keeps the settings but renders nothing. |
| `normal_axis` | Normal Axis | `Y` | Which local axis (`X`, `Y`, `Z`) is the surface normal. `Y` suits the engine's Plane primitive in any orientation; `Z` suits a mesh modelled facing +Z, as most imported mirrors and windows are. |
| `flip` | Flip | `false` | Reflect toward the other side of that axis. |
| `fit_to_mesh` | Fit to Mesh | `true` | Find the plane from the mesh's triangles instead of the entity's origin (see below). |
| `plane_offset` | Plane Offset | `0.0` | Moves the plane along its normal after fitting, in world units. |
| `resolution_scale` | Resolution Scale | `0.5` | Capture size as a fraction of the viewing camera's viewport, clamped to 0.25..1. The main cost knob: 0.5 is a quarter of the pixels. |
| `strength` | Strength | `1.0` | How much reflection is laid over the material, 0..1. |
| `tint` | Tint | white | Multiplied into the reflection: dark for smoked glass, coloured for metal. |
| `fresnel` | Fresnel | `0.5` | 0 reflects equally from every angle; 1 follows the Schlick curve, nearly transparent head on and a full mirror at grazing angles. |
| `blur` | Blur | `0.0` | Disc blur for frosted or rough surfaces, 0..1. |
| `clip_offset` | Clip Offset | `0.02` | How far in front of the plane the capture's near plane sits, in world units. Stops the surface reflecting itself; geometry touching the mirror loses that sliver. |
| `max_distance` | Max Distance | `100.0` | Beyond this distance from the camera the surface shows only its material. `0` means no limit. |
| `update_every` | Update Every | `1` | Re-render every N frames. |

Values arrive straight from scene files and inspector drags, so every reader goes
through the clamping accessors (`resolution_scale()`, `strength()`, `blur()`,
`max_distance()`, ...) rather than the raw fields; a non-finite value falls back
to a safe default instead of poisoning a projection matrix.

`PlanarReflection::mirror(axis)` is the wall-mirror preset: full strength,
`fresnel` 0. The editor's **Add Entity > Rendering > Mirror** spawns the engine's
`plane` primitive stood upright (rotated a quarter turn about X, one unit above
the ground), with a dark metallic material and `PlanarReflection::mirror(NormalAxis::Y)`.
The material is dark on purpose: where the capture is off (out of range, over
the cap) a dark mirror still reads as a mirror.

### Global settings

`PlanarReflectionSettings` is a resource with one field, `max_active` (default
`4`): how many (surface, camera) pairs may render at once. Each is a full extra
scene render, so this bounds the worst case. A game can change it at runtime.

## Finding the plane

Every consumer (the capture camera, the visibility test, the gizmo) asks
`ReflectionPlane::for_surface` for the plane, so all three agree:

1. Start from the entity's origin and `normal_axis`, transformed by the inverse
   transpose so non-uniform scale keeps the normal correct.
2. If `fit_to_mesh` is on and a fit exists for this mesh and axis, use the fitted
   sheet's point and normal. If no fit was found, move the point to the middle of
   the mesh's local bounds.
3. Negate the normal for `flip`, then move along it by `plane_offset`.

The fit (`fit::fit_mesh`, cached as a `MeshPlaneFit` component and recomputed
only when the mesh or axis changes) exists because imported meshes rarely put
their origin on the glass. A window from a merged model keeps its vertices where
they sat in the building and its origin at the model's origin, and a facade can
be turned well off the mesh's axes. So the fit reads the triangles:

- Faces whose normal is within 60 degrees of the chosen axis count as candidate
  glass. Normals are folded onto the axis's side first, so both faces of
  double-sided glass vote for one direction.
- Pass one bins those normals and takes the most common direction by area.
- Pass two bins faces along that direction and takes the biggest sheet (panes
  within about 2 cm of each other are one sheet). For a merged facade that is
  the wall with the most glass.
- The sheet's faces decide which way it faces, by signed area.
- `flat` is set when that one sheet holds at least 90% of the mesh's area.

Both passes use hash bins, so the fit stays linear in triangle count for
building meshes with hundreds of thousands of triangles. It needs the mesh's
positions on the CPU; when they are not readable, the bounds fallback applies.

### The gizmo

With the surface selected, the editor draws the plane and an arrow toward the
reflecting side. It turns red when the entity has no mesh, and amber when the fit
is not `flat` (the mesh is several sheets, such as glass on several walls); both
cases also post a warning to the editor Console. Only the dominant sheet reflects
correctly, so the fix is a mesh holding just the one surface, or a Mirror plane
laid over the glass you want reflecting.

## Per frame

The plugin runs three chained systems in the `PlanarReflectionSystems` set in
`PostUpdate`, plus `fit::update_plane_fits` before the set so a surface whose
mesh just loaded is planned against its fitted sheet. The set runs after
transform propagation (a mirror camera is posed from the viewing camera's final
transform), and before `CameraUpdateSystems`, `UpdateFrusta` and
`VisibilityPropagate`, so the projection, frustum and overlay visibility written
here take effect this frame.

### `plan_reflections`: what renders

For every (surface, viewing camera) pair, `select::evaluate` rejects it as:

- **FacingAway**: the camera is behind the plane or within 0.01 units of it. The
  surface is one-sided.
- **TooFar**: beyond `max_distance`, measured to the nearest point of the
  surface's oriented bounds, so a large floor you stand on counts as near.
- **OffScreen**: outside the camera frustum, or the mesh has not loaded yet.

Only perspective cameras are considered. The survivors are sorted by distance
(ties broken on entity bits, so the chosen set cannot flicker as query order
shuffles) and truncated to `max_active`. `update_every` is applied per rig with a
stagger, so ten surfaces at "every 2nd frame" cost five renders a frame rather
than ten and then none.

The viewing cameras are, in the editor, the active `ViewportCamera`s (each docked
viewport is its own view, and play mode drives those same cameras). In a shipped
game they are the active `DefaultCamera`, else the first active `SceneCamera`,
else the first active plain `Camera3d`. Mirror cameras and `ReflectionCamera`s
are never viewing cameras.

### `maintain_rigs` and `drive_rigs`: the capture

Each active pair owns a rig:

- A **mirror camera** rendering into its own `Rgba16Float` image with `Hdr`,
  `Tonemapping::None`, `DebandDither::Disabled` and `Msaa::Off`. The viewing
  camera tonemaps once, after the overlay has blended the capture in, so bloom,
  exposure and grading treat the reflection like everything else. Its `order` is
  the viewing camera's minus one, so the capture is finished before the main
  pass samples it in the same frame.
- An **overlay**, a child of the surface drawing the same mesh with
  `ReflectionOverlayMaterial`, which samples the capture in screen space.

The mirror camera's pose is the viewing camera's reflected across the plane,
written to both `Transform` and `GlobalTransform` because propagation has already
run. Its projection is `math::ObliqueProjection`: the viewing camera's
perspective with an oblique near plane (Lengyel's technique) set to the mirror,
pushed out by `clip_offset`. Nothing behind the mirror is drawn, and frustum
culling drops it before it costs a draw call.

Several things must be present on the mirror camera from the frame it spawns,
because Bevy fixes a camera's prepass attachments and mesh-view bind group layout
the first time it renders:

- `NormalPrepass`, `DepthPrepass`, `MotionVectorPrepass`, plus `DeferredPrepass`
  in a Deferred project (inserted before `Camera3d`, so Solari's insert observer
  does not claim it as a prepass it forced).
- An `EnvironmentMapLight`, a 1x1 placeholder cube until the viewing camera's
  real maps are copied over.
- Distance fog, copied from the viewing camera every frame (the web build attaches
  no fog to any camera, so there it copies nothing).

It also carries `IsolatedCamera`, which keeps routed per-camera effects (bloom,
AO, anti-aliasing, Solari, tonemapping settings) off it, and `HideInHierarchy` +
`EditorLocked`, which keep it out of the hierarchy, scene saves and editing. Its
`RenderLayers` are the viewing camera's minus the editor chrome layers (layer 1,
the per-viewport 2D grid layers and the per-viewport 3D gizmo layers), so a
gizmo or light icon never appears as an object in the reflected level.

A mirror camera cannot carry an `Atmosphere`: a second atmosphere camera is a
second bake, which crashes wgpu. It borrows the viewing camera's `Skybox`, or the
primary editor camera's baked atmosphere cubemap, the way the editor's secondary
viewports do.

When the viewing camera's viewport changes size, the rig gets a new image rather
than a resize in place, because the overlay's bind group holds the old texture
view and is rebuilt only when the material asset changes. The overlay stays
hidden until the capture has rendered once.

### Why reflections cannot recurse

A mirror camera never draws any overlay. Its own surface's overlay lies on the
plane, which the oblique near plane clips. Every other overlay discards in any
view but the one it was captured for: the overlay's uniform carries its viewing
camera's origin and forward direction, and the shader compares them with the
current view. So a mirror seen in another mirror shows its material, and no
capture depends on another made the same frame.

The per-view discard was chosen over a dedicated render layer because a layer
only works if every viewing camera renders it, and a game camera's
`RenderLayers` belong to the game. The overlay inherits the surface's own layers
instead.

### Change detection

The editor redraws a viewport only while something in it changes. Every write to
an overlay is guarded by a comparison, and nothing on an overlay is touched while
its viewing camera is idle; an unconditional write would keep the viewport awake
forever. Keep that rule if you extend `drive_rigs`.

## The overlay material

`ReflectionOverlayMaterial` (`embedded://renzora_planar_reflection/shaders/reflection_overlay.wesl`)
binds an `OverlayParams` uniform at 0 and the capture texture and sampler at 1
and 2. It is `AlphaMode::Blend` with prepass, shadows and OIT disabled: it adds
light and occupies no space, and as a transparent material it goes to the
forward transparent pass even on a deferred camera. Its `specialize` binds the
position attribute only, so it works on any mesh with or without normals or UVs.

An overlay rather than a replacement material, because the surface's own
material must keep working: a window is glass with a reflection on it, a car door
is paint with one. Blur is a single pass of twelve taps on a Vogel spiral.

## Cost

Per active pair, every `update_every` frames: one scene render at
`resolution_scale` of the viewing camera's resolution, including the prepass and
its own directional-light shadow cascades (Bevy fits cascades per view; point and
spot shadow maps are per light and shared). The overlay is one transparent pass
over the surface's pixels, plus twelve taps where `blur > 0`. A pair that is
off screen, facing away, out of range, over the cap or disabled costs nothing.

## Limitations

- Flat surfaces only. A curved mesh reflects about its fitted (or axis) plane.
- Perspective cameras only.
- The reflection is lit by ordinary rasterized lighting; it does not carry
  Solari's ray-traced GI.
- The sky in the reflection is a baked cubemap, not the live atmosphere pass.

See also [Solari](/docs/r1-alpha8/rendering/solari) and the
[render pipeline](/docs/r1-alpha8/rendering/pipeline).
