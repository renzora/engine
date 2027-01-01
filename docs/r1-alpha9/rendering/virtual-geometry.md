# Virtual Geometry

Virtual geometry draws a model as clusters of at most 128 triangles, each at
the level of detail its distance from the camera calls for, chosen, culled and
rasterized on the GPU every frame for every view. A cluster is simplified only
as far as it stays within `lod_error_pixels` (default 1.0) of the full-detail
surface on screen, so the triangle count on screen stays roughly even however
much detail the source mesh carries.

It is on by default for every model in a project. The code lives in three
crates:

| Crate | What it holds |
|---|---|
| `crates/renzora_rvg` | The `.rvg` file format, the builder (`bake`, on meshoptimizer's cluster LOD builder) and the model loader (`model`) |
| `crates/renzora_virtual_geometry` | The renderer: which meshes convert (`attach.rs`, `material.rs`), the GPU scene, streaming and the passes (`render/`), and the WESL shaders (`shaders/`) |
| `crates/renzora_virtual_geometry/editor` | The background converter for `.glb` models, the `.glb` to `.rvg` migration, and the **Standard Geometry** inspector entry |

## The `.rvg` file

An import stores a model as one `.rvg` file. It holds the model's clusters and,
since format version 4, the model's scene: the GLB it was built from, with each
converted primitive's triangles replaced by a coarser **proxy**. Textures stay
separate (`.rmip` files beside the model).

The header is 20 uncompressed bytes so staleness can be checked from a file's
first bytes (`renzora_rvg::Header::read`); the body is one zstd frame:

```text
"RVG1"            magic
u32               format version (VERSION, currently 4)
u32               builder version (BUILDER_VERSION, currently 5)
u64               source hash: FNV-1a of the .glb it was built from
u64               length of the body once decompressed
zstd frame        per mesh: glTF mesh and primitive index, attribute flags,
                  vertex arrays, clusters, cluster vertices (delta coded),
                  cluster triangles, groups, DAG nodes, proxy threshold;
                  then, optionally, the model's scene as a GLB
```

The full layout, including which arrays are byte-shuffled for compression, is
the module doc of `crates/renzora_rvg/src/lib.rs`. An `.rvg` is *current* when
its header records the hash of the source it was built from and this
`BUILDER_VERSION` (`Header::is_current`). Bumping `BUILDER_VERSION` is how a
change to the simplifier reaches every project: every older file is rebuilt.

### Loading

`renzora_rvg::model::RvgModelPlugin` registers an `.rvg` loader that hands the
embedded GLB to Bevy's own `GltfLoader`, built the same way `GltfPlugin`
builds it, with the `.rvg`'s load context. The root asset of `x.rvg` is
therefore a `Gltf` with the usual labels (`x.rvg#Scene0`,
`x.rvg#Mesh0/Primitive0`), and the clusters are the labeled sub-asset
`x.rvg#Clusters` (`renzora_rvg::CLUSTERS_LABEL`). Everything that places,
binds, animates or inspects a `Handle<Gltf>` takes an `.rvg` model unchanged.

### Building

`renzora_rvg::bake::build_model(glb)` clusterizes every triangle primitive,
groups neighbouring clusters, simplifies each group with its outer border
locked, splits the result into the clusters of the next coarser level, and
repeats until nothing simplifies further. Every cluster records its own error
and its group's simplified error, each with a bounding sphere. Because errors
only grow up the DAG and every cluster of a group shares the group's bound,
picking each cluster on its own (draw it when its own error is under the
threshold and its group's is not, `Cluster::selected`) always gives a
crack-free surface, whatever mix of levels that is.

Two inputs change how a mesh is simplified:

- **Alpha-masked primitives** (`MeshInput::cutout`, from a glTF `MASK`
  material) never fall back to sloppy simplification. A canopy of separate
  cards keeps its outline at a distance instead of thinning out; the cost is
  that such a mesh reaches its coarsest level early and keeps most of its
  triangles far away. It still gains the culling.
- **Skinned primitives** are simplified with regularization, which keeps
  triangle density even so coarser levels still bend cleanly at the joints.

`MeshInput::lock_open_borders` keeps every open edge at full detail at every
level. Terrain chunks use it: each chunk is built separately, and two chunks
simplifying their shared edge independently would open pinholes along the seam.

### The proxy

Each converted primitive in the scene keeps a coarser proxy: the full mesh up
to `PROXY_FULL_DETAIL` (1,024) triangles, otherwise about a quarter of the
original triangles (`PROXY_RATIO`), never fewer than 1,024. The proxy is the
entity's `Mesh3d`, and it is what shadow maps, physics and picking read while
the clusters draw the detail. Full-detail geometry is stored once, in the
clusters.

`renzora_rvg::bake::full_detail_glb` rebuilds the original GLB, every proxy
swapped back for the full-detail triangles. Tools that edit a model's geometry
work on that and turn the result back into an `.rvg` with `build_model`. Code
that cannot link the builder (a native plugin writing models of its own) gets
it through `renzora_project_api::install_model_file_builder`, which the editor
installs.

## Which meshes convert

A mesh converts when all of these hold (`attach.rs`):

- it was loaded as a primitive of a model that has an `.rvg` (the model is an
  `.rvg`, or a `.glb`/`.gltf` with an `.rvg` of the same name beside it), and
  that file has an entry for the primitive;
- its material type is registered for virtual geometry and classifies the
  material as drawable;
- it has no `MeshMorphWeights` (blend shapes move vertices the clusters have no
  record of) and no `VisibilityRange` (a mesh in a distance-LOD band belongs to
  that older system, and converting it would draw it at every distance on top
  of its siblings);
- neither it nor any ancestor carries `StandardGeometry`;
- `VirtualGeometrySettings::enabled` is true.

Points and lines have no entry in the file. A model is converted mesh by mesh,
so a character with a blend-shape face converts everything but the face. For a
model that has an `.rvg`, the Console says which of its meshes stayed ordinary
geometry and why, one line per model and reason.

### What conversion changes

The entity keeps its `Mesh3d`. Adding `VirtualGeometry { file, mesh, source }`
swaps `Mesh3d` for `VirtualGeometry` in the entity's `VisibilityClass` (an
`on_add` hook), which takes it out of Bevy's camera passes (opaque, prepass,
deferred) while physics, picking and shadow passes still see the mesh.
Removing the component swaps the class back, so falling back is one `remove`.
`detach` does that when the mesh or material changes under it, an ancestor
gains `StandardGeometry`, or the setting turns off.

When virtual geometry does not draw a mesh of an `.rvg` model (switched off,
opted out, a material it cannot shade, no renderer at all, the web),
`full_detail` swaps its `Mesh3d` for a full-detail mesh rebuilt from the
clusters (cached per file and mesh) and puts the proxy back when virtual
geometry takes the mesh again. A `.glb` model needs no swap: its own mesh is
the full detail.

While any mesh is virtual geometry, `disable_msaa` sets `Msaa::Off` on every
`Camera3d`: the visibility buffer holds one sample per pixel, so a
multisampled view would be missing the converted meshes. Editor viewports and
game cameras already run without MSAA; this catches preview and thumbnail
cameras.

### Materials

The renderer is generic over material types. A type opts in with
`VirtualGeometryAppExt::add_virtual_geometry_material`, giving a classifier
that returns `None` (stay ordinary geometry) or a `VgSurface`:

```rust
use renzora_virtual_geometry::{VgSurface, VirtualGeometryAppExt};

app.add_virtual_geometry_material::<MyMaterial>(|material| {
    Some(VgSurface { masked: false, double_sided: false, transparent: false })
});
```

| Field | Meaning |
|---|---|
| `masked` | Rasterized by the pass that cuts out by alpha |
| `double_sided` | Rasterized without back-face culling |
| `transparent` | Drawn in Bevy's transparent pass, sorted with every other transparent object, instead of through the visibility buffer |

A system per registered type keeps a type-erased `VgMaterial` on each mesh
using that type; everything downstream reads only that. Three types are
registered by the engine:

| Material | Registered by | Classification |
|---|---|---|
| `StandardMaterial` | `renzora_virtual_geometry` | `classify_standard` |
| `GraphMaterial` (node graphs) | `renzora_runtime` | Only when its compiled shader has the visibility buffer branch, then `classify_standard` on its base |
| `TerrainSurfaceMaterial` | `renzora_runtime` (`terrain_vg.rs`) | Always opaque and single-sided |

The last two are registered in `renzora_runtime`, where both crates are
linked, so neither depends on the other.

`classify_standard` returns:

| Alpha mode | Result |
|---|---|
| `Opaque` | drawn |
| `Mask` | drawn, `masked` |
| `Blend`, `Premultiplied`, `Add`, `Multiply` | drawn, `transparent` |
| `AlphaToCoverage` | not drawn: it needs MSAA |

and refuses any material with `specular_transmission` or
`diffuse_transmission` above zero, because Bevy renders refraction in a phase
of its own that reads a copy of the opaque scene. `double_sided` is set from
`double_sided` or a `cull_mode` of `None`.

A node graph lacks the visibility buffer branch when it reads particle inputs
(those come from the particle pipeline's own vertex stage) or when its shader
was saved by a codegen older than version 2; the resolver compiles those live,
so the second case heals itself. See
[Material API](/docs/r1-alpha9/rendering/material-api).

A registered type's shaders must handle `MESHLET_MESH_MATERIAL_PASS` the way
Bevy's PBR shaders do, reading `VertexOutput` from
`bevy_pbr::meshlet::visibility_buffer_resolve` (this crate supplies that
module, `shaders/resolve.wesl`), and its bind group must start with
`StandardMaterial`'s bindings, which the masked raster pass and the prepass
read for base colour, cutoff and flags. A `transparent` material is shaded by
its ordinary forward pipeline with the vertex stage swapped, so it needs
neither.

Texture reads in a node graph use explicit gradients from the resolve pass
(codegen version 4), so a texture on virtual geometry picks its mip from the
surface's true UV derivatives rather than from screen quads that span
unrelated micro-triangles.

## A frame, per view

Before any view, the instance list is brought up to date
(`render/scene/instances.rs`). While the same instances are in sight it is
kept, and only the ones that moved are written again; it is rebuilt when one
comes into or goes out of sight, or changes material or mesh.

"In sight" there includes what only a shadow map sees, such as a building
behind the camera whose shadow falls in front of it. So each view then tests
the instances' bounds against its own frustum, and draws only the materials,
masked buckets and transparent instances with something inside. Skinned meshes
and ones with `NoFrustumCulling` always count as inside, because their bounds
may not hold all of them.

The passes run in this order (`render/passes.rs`, `shaders/`):

1. **Skin** (`skin.wesl`, only when something is skinned). One compute
   thread per output vertex deforms every skinned instance with Bevy's own
   joint matrices, current and previous frame, into a shared buffer in world
   space. The later passes read a skinned instance's vertices from there.
   Doing it once here, rather than in the raster vertex shader, avoids
   repeating the same matrix reads for every triangle that shares a vertex.
2. **Cull** (`cull.wesl`). One thread per (instance, cluster) pair projects
   both errors to pixels and keeps the clusters that are part of the cut,
   inside the frustum and not hidden by something nearer (see
   [Occlusion culling](#occlusion-culling)). Single-sided survivors are appended from the front of
   one list and double-sided ones from the back, feeding two indirect draws
   with different cull modes; masked clusters go to buckets (one per material
   bind group and cull mode; bindless materials share one), transparent ones
   to a bucket per instance. Skinned clusters are not frustum-culled one by
   one, because a joint can carry a cluster far from its rest-pose sphere; the
   instance as a whole is culled by Bevy's visibility test, as an ordinary
   skinned mesh is.
3. **Raster** (`raster.wesl`, `raster_masked.wesl`). Hardware rasterization
   into the visibility buffer (which cluster and triangle covers each pixel)
   and the view's own depth buffer. This runs first in Bevy's prepass, before
   any ordinary mesh, so it is what clears the depth; ordinary meshes then
   load and test against it, and the two kinds occlude each other with no
   extra work. Occlusion culling's second test and draw follow it.
4. **Material depth** (`material_depth.wesl`). Writes each covered pixel's
   material id as depth. Then `tiles.wesl` cuts the screen into tiles of 32
   pixels and lists, for each material, the ones it is on.
5. **Prepass and main opaque** (`material.wesl`, `resolve.wesl`). Each
   material's own Bevy shader, compiled with `MESHLET_MESH_MATERIAL_PASS`,
   runs once over its tiles at its material depth, so the depth test leaves
   it only its own pixels. A material out of view costs an empty draw. It reads position, normal, UV and its
   derivatives and tangent from the resolve module instead of a vertex stage,
   and writes what an ordinary mesh would: normals, motion vectors and the
   G-buffer in the prepass, lit colour in the forward pass ahead of Bevy's
   own opaque pass.

Because step 5 writes the same targets an ordinary mesh does, deferred
lighting, SSAO, SSR, TAA, DLSS and Solari need no knowledge of virtual
geometry. Motion vectors of a skinned instance come from the previous frame's
pose, so TAA, DLSS and motion blur see the animation.

**Transparent instances** skip steps 3 to 5. Each is queued as an item of
Bevy's `Transparent3d` phase, drawn by its material's forward pipeline with
the vertex stage swapped for `transparent.wesl`, which reads the instance's
bucket of clusters. Being an item there is what sorts it back to front against
every other transparent object, by the centre of its bounds. Clusters within
one instance are not sorted, as Bevy does not sort the triangles of one mesh.

## Streaming

Only the detail the views need is kept on the GPU, within a budget set per
project in `project.toml`:

```toml
[rendering]
virtual_geometry = true            # default
virtual_geometry_budget_mb = 512   # default
```

Clusters are loaded and evicted a DAG group at a time, each loaded group a
self-contained page in a pool: the vertices its clusters use, their vertex
lists and their triangle bytes. Every cluster's record (bounds, errors) stays
on the GPU whether its group is resident or not, because the cull pass needs
it to know what to ask for. The loop (`render/streaming.rs`):

1. The cull pass marks two bits per group: *requested* (finer clusters wanted
   but missing) and *drawn*.
2. After the frame is submitted, both bitsets are copied to a staging buffer,
   cleared, and mapped; they reach the CPU a frame or two later.
3. `Streaming::update` loads requested groups, coarse ones first and each
   after the groups above it, within an upload budget of 16 MB per frame, and
   makes room within the memory budget by evicting the groups drawn least
   recently that nothing resident depends on.

The cut rule gains one case for a partly resident mesh: a cluster whose own
error is too large is still drawn while the finer clusters that would replace
it are not resident, as their stand-in. That leaves no hole as long as
residency is closed upward (a group is resident only while the groups its
simplification fed are), which the manager keeps by loading parents before
children and evicting children before parents. `renzora_rvg::GroupGraph`
holds the rule; its tests check that every cut over random resident sets is
watertight and that breaking the closure opens a crack.

Roots are pinned, as the stand-in of last resort. Skinned meshes are pinned
whole, as one page, because the skin pass deforms a mesh's vertices as one
contiguous run.

The budget caps memory; it is not a target. Lowering it costs detail that
stays coarse up close, never a hole. The whole `.rvg` is held in system memory
while its model is loaded; streaming decides only what is on the GPU.

## Ray tracing

The proxy sits slightly off the drawn surface, so a ray tracer must not trace
it. A converted mesh of an `.rvg` model carries
`renzora_render_api::TracedGeometry`: empty, it tells the tracer to skip the
proxy. While `TracedGeometryWanted` exists (Solari inserts it when switched
on), `traced_geometry` fills it with the full-detail mesh, which the tracer
traces in place of `Mesh3d`, and empties it again afterwards. The full detail
is built only on request because it costs what the model's ordinary meshes
would have, in system and GPU memory.

While `TracedGeometryWanted` exists, the renderer also uses an LOD threshold
of 0: it draws the finest resident clusters, which are exactly the triangles
the traced surface is built from. Even the sub-pixel gap between a simplified
level and the full detail shows as black patches or light leaks once rays
start from the drawn surface and meet the traced one. Clusters still stream
and cull per view, so this costs triangles drawn, not memory.

## Opting out

- **One model:** add the `StandardGeometry` component (inspector: **Standard
  Geometry**, under rendering) to the model or any ancestor. Removing it
  converts the meshes again (`follow_opt_out`).
- **The whole project:** `[rendering] virtual_geometry = false`.
  `follow_project` reads it into `VirtualGeometrySettings::enabled`; turning
  it back on converts again without a reload. `.rvg` models still load and
  draw at full detail as ordinary geometry.
- **The web:** the renderer needs storage buffers in every stage it uses,
  which WebGL2 does not have, so on `wasm32` it is never installed and every
  model draws through the full-detail fallback.

## Projects with `.glb` models

A project from before imports were stored as `.rvg` keeps each model as a
`.glb` plus a sidecar `.rvg` holding only its clusters. The editor's converter
(`editor/src/converter.rs`) keeps that sidecar current in the background: when
a project opens every model is checked, and after that a model added or
re-imported is checked again when the file watcher reports it. Models are
built one at a time, on the async compute pool or in the companion process
when one is running, because a build holds a model's whole vertex data and
cluster hierarchy in memory. When a file lands, `RvgUpdated` tells the
renderer, and the model switches over without a reload.

When a project with `.glb` models opens, the Console says so.
**Convert Models to RVG...** in the command palette (`Ctrl+P`) turns them into
`.rvg` models after a confirmation (`editor/src/migrate.rs`): each `.glb` is
built into an `.rvg` of the same name, an `AssetPathChanged` from the `.glb`
to the `.rvg` rewrites every scene, material and script that names it (the
open scene included), and only then is the `.glb` deleted, so a model that
fails to convert is left exactly as it was. The sidecar converter pauses while
this runs.

The asset browser hides a sidecar `.rvg` beside a `.glb` of the same name; a
model stored as `.rvg` shows as itself.

## Debug views

The viewport's Visualization menu has a **Virtual Geometry** submenu. Each
view colours what virtual geometry drew and greys out everything else, so
ordinary geometry stands out. The menu reaches editor viewport cameras only
(`render/debug.rs`). A game that wants one, for a developer overlay, puts a
[`DebugView`](/docs/r1-alpha9/api/viewport) on its own camera.

| View | Colours by |
|---|---|
| **Clusters** | cluster |
| **Triangles** | triangle |
| **LOD Level** | level of detail |
| **Instances** | converted mesh |
| **Residency** | whether the detail the camera wants is resident |

Transparent instances never reach the visibility buffer these views read, so
they show grey.

## Occlusion culling

A cluster behind something nearer is not drawn. What hides it is only known
once the depth is drawn, so a view is culled twice (`render/occlusion.rs`):

1. `cull` tests each cluster against **last frame's** depth, from where the
   camera and the cluster were then. The ones in the open are drawn, the others
   put on a list.
2. `pyramid.wesl` reduces the depth just drawn to a pyramid: each texel of each
   level holds the farthest depth of the pixels under it.
3. `cull_late` tests the list against that pyramid, from where everything is
   now, and a second raster draws what is not hidden after all.

The first test is only a guess. Whatever it leaves out is tested again against
what the same frame drew, so a camera cut or a wall that disappears shows no
gap, not even for one frame. The GPU tests `occlusion_changes_nothing_*` compare
every frame of such changes with culling on and off, pixel for pixel.

Skinned clusters are not tested, for the same reason they are not frustum-culled
one by one. Transparent instances and orthographic views are not tested either.
Ordinary meshes neither hide virtual geometry nor are hidden by this. A hidden
cluster still counts as wanted for streaming, so its detail is there when it
comes into the open.

It needs a device that can start an indirect draw at any instance
(`INDIRECT_FIRST_INSTANCE`) and is off on others.
`VirtualGeometrySettings::occlusion` turns it off, and so does starting the
engine with `RENZORA_VG_OCCLUSION=0`, to compare.

### Counting what was drawn

`renzora::DrawnMeshes` says how many of the scene's meshes the camera really
drew, for a performance overlay. `ViewVisibility` cannot: meshes are culled on
the GPU, so on the CPU it is true of every mesh that is not switched off.
See [render](/docs/r1-alpha9/api/render#drawn-meshes).

## Terrain

Terrain chunks are virtual geometry too. A terrain with `TerrainClusters`
loads a `chunk_<x>_<z>.rvg` per chunk from its clusters folder, and a chunk is
handed to the renderer for as long as that file was built from the mesh the
chunk has now (`renzora_terrain::clusters::mesh_hash`). While a brush is
changing the ground, or the file is missing or stale, the chunk draws the
ordinary way with its distance levels; the editor builds new clusters once the
ground stops changing. See `crates/renzora_runtime/src/terrain_vg.rs`.

## Exporting

The lean export's **Virtual Geometry** capability (3D rendering section) is
detected when the project has `.rvg` files. Untick it to leave the renderer
out of the game, which then draws every model through the full-detail
fallback.

## Current limits

- Shadow maps draw each mesh's proxy, so they do not benefit from the level of
  detail, and a shadow's edge can differ slightly from the drawn surface.
- While Solari is on, an `.rvg` model's full detail is in memory a second time
  as the traced mesh.
- A page of streamed detail stands alone, so vertices shared between groups
  are stored once in each page.
- The whole `.rvg` stays in system memory while its model is loaded; pages are
  not read from disk on demand.
