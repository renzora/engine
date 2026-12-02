# Material API

Reference for Renzora's material system — the `.material` node-graph format, material instances, the full node catalog, and the code-shader backends, all backed by the `renzora_shader` crate.

## How materials work

A Renzora material is a **node graph**, not a fixed list of PBR sliders. You build it in the [Material Editor](/docs/r1-alpha8/editor/materials) (the **Materials** workspace), and it is saved to disk as a `.material` file — JSON-serialized [`MaterialGraph`](#the-material-file-format). At runtime the `renzora_shader` crate's `MaterialResolverPlugin` watches every entity that has a `MaterialRef` component pointing at a `.material` (or `.shader`) file, compiles the graph, and applies the result to the mesh.

There are two compile paths, chosen automatically by the resolver:

- **Trivial graphs** — a texture/factor wired straight into a PBR output pin compile to a plain Bevy `StandardMaterial`. Most imported materials land here.
- **Procedural graphs** — anything with math, noise, animation, or custom logic compile to a `GraphMaterial` (an `ExtendedMaterial<StandardMaterial, SurfaceGraphExt>`) with a generated fragment shader, written in WESL. Pipeline-dependent reads (a prepass, the environment map, vertex tangents or colours) are gated with `@if(FLAG)` and fall back to a neutral value when the flag is off, so one shader serves every camera and mesh.

Compiled results are cached per file path in the `MaterialCache` resource, so editing one material in the editor invalidates and recompiles only that material.

> When you save through the editor, codegen bakes the generated WGSL into the `.material` file itself, under a `compiled` block alongside its binding metadata. The runtime reads that and skips codegen entirely. Materials written by an older editor — the ones with a `.wgsl` and `.wgsl.meta` beside them — still load, and move to the embedded form the next time you save.

### The base material a `GraphMaterial` carries

A `GraphMaterial`'s generated shader runs in the forward pass and, for most
Surface graphs, in the **deferred G-buffer pass** as well: it carries a second
branch, under `@if(PREPASS_PIPELINE)`, that writes the graph's result to the
G-buffer with Bevy's `deferred_output` instead of lighting it. So a node graph
looks the same in a project set to `deferred` (and under Solari, which shades
from the G-buffer) as it does forward.

A graph keeps the forward-only shader when it reads something the G-buffer pass
doesn't have: scene depth, scene normal or motion vectors (the targets that pass
is writing), the scene-colour/transmission texture, or the environment map.
Vegetation keeps it too, since that domain has its own vertex stage. Those
graphs' G-buffer pass falls back to the base below.

Bevy's depth prepass and shadow pass always shade from the *base*
`StandardMaterial`.

So the resolver fills that base in with as much of the graph as a plain
`StandardMaterial` can express — albedo and its alpha, normal map,
metallic-roughness, occlusion, emissive — via
`standard_build::apply_base_approximation`. Anything procedural is invisible
there and stays that way; the generated shader still overrides it in the forward
pass.

This matters more than it sounds. When the base was left empty, alpha-masked
foliage kept its `alpha_mode` but had no albedo texture to test against, so the
depth prepass wrote the *whole* leaf quad and the forward pass — which
depth-tests against that prepass — never shaded anything behind a leaf's
transparent region. Foliage and cut-out signage rendered as solid cards.
Shadows had the same gap, deferred rendered the scene white, and GI bounced
white light off every imported surface.

> Two separate greyscale maps on Metallic and Roughness can't ride
> `StandardMaterial`'s single `metallic_roughness_texture`, so the base keeps the
> factors in that case. Pack them into one glTF-style texture (G = roughness,
> B = metallic) if you want the other passes to see them.

> When Roughness is wired to something the base can't hold (a maths node, a
> second texture, noise), the base uses a roughness of 0.5 rather than the pin's
> own constant, which the generated shader never reads. The spec-gloss importer
> leaves that constant at `1 - glossinessFactor`, usually 0.0, and taking it made
> those surfaces perfect mirrors in every pass that reads the base.

The base is also what a ray tracer sees. While Solari is on, every mesh drawn
with a `GraphMaterial` carries a `TracedStandIn` component holding a copy of its
base, and Solari traces the mesh with that, so it casts shadows, bounces light
and shows up in reflections. See [Solari](../rendering/solari.md).

The generated shader is baked into the `.material` with the codegen version that
wrote it. A shader baked by an older codegen is ignored and the graph compiled
live instead, so a codegen change reaches materials saved before it without
re-saving them.

## Attaching a material to an entity

Materials are assigned with the `MaterialRef` component (re-exported as `renzora::MaterialRef`). Its single field is the asset-relative path to a `.material` or `.shader` file. Scenes serialize this component, so a material assignment survives save/load.

Per-entity tweaks use the `MaterialOverrides` component, a map of parameter name → `ParamValue` applied on top of the material's defaults:

```rust
ParamValue::Float(f32)
ParamValue::Vec2([f32; 2])
ParamValue::Vec3([f32; 3])
ParamValue::Vec4([f32; 4])
ParamValue::Color([f32; 4])
ParamValue::Int(i32)
ParamValue::Bool(bool)
```

### Overriding the alpha mode per entity

`MaterialAlphaOverride` (also `renzora::MaterialAlphaOverride`) makes one entity render a shared material at a different transparency than the `.material` file declares:

```rust
commands.entity(mesh).insert(MaterialAlphaOverride::BLEND);
// or: MaterialAlphaOverride { mode: PbrAlphaMode::Mask, cutoff: 0.5 }
```

This is for **overlays**, such as a decal mesh laid over the ground. An overlay wears the same rock or water material a cliff or a lake does, but fades out at its edges through per-vertex alpha, so it needs blending whether or not the material was authored transparent. Editing the material would change it everywhere; this changes it here.

The resolver honours the override by **cloning** the compiled material and setting the alpha mode on the clone. Every handle inside is shared with the master (textures, the compiled shader, the parameter block), so a variant costs one asset entry and no recompile, and one variant is shared by every entity asking for the same material at the same mode. Editing and saving the material re-derives it.

### Meshes whose material belongs to their system

`MaterialOwned` (also `renzora::MaterialOwned`) marks a mesh whose material is set by the system that spawned it, such as a particle effect's draw mesh. The resolver never resolves a `MaterialRef` onto such a mesh, and tools that put a material on every mesh under a group pass it by. A plugin that spawns meshes with its own Bevy material should add it, because a mesh with two materials at once crashes the renderer.

```rust
commands.entity(draw).insert((MeshMaterial3d(my_material), MaterialOwned));
```

### Vertex colors

A mesh with a `COLOR` attribute has its vertex color multiplied into `base_color`, the same as Bevy's `StandardMaterial` — including when the graph wires the `base_color` pin itself. This is what lets an overlay mesh carry its coverage in vertex alpha.

## The `.material` file format

A master `.material` file is a JSON-serialized `MaterialGraph`:

| Field | Type | Notes |
|-------|------|-------|
| `name` | string | Display name |
| `domain` | enum | `Surface`, `TerrainLayer`, `Vegetation`, `Unlit`, or `Sprite` |
| `nodes` | array | The graph's nodes (see below) |
| `connections` | array | Wires between pins |
| `next_id` | u64 | Next node id the editor will allocate |
| `alpha_mode` | enum | `Opaque` (default), `{ "Mask": { "cutoff": 0.5 } }`, `Blend`, `Premultiplied` (Glass), or `{ "Dithered": { "low": 0.1, "high": 0.5 } }` |
| `double_sided` | bool | Render back faces too (default `false`) |
| `compiled` | object | The compiled shader, written on save (omitted when absent) |
| `wgsl_path` | string | Legacy — link to a precompiled `.wgsl` beside the material. Read-only; never written (omitted when absent) |

`compiled` is a `CompiledArtifact`, and it's what the renderer actually loads — with it present, the graph is never parsed for rendering at all:

| Field | Type | Notes |
|-------|------|-------|
| `wgsl` | string | The fragment shader codegen emitted: WESL since r1-alpha8, the old `#import` dialect before that (translated on load). The field keeps its name so older files still read |
| `meta.domain` | enum | Domain the shader was compiled for |
| `meta.alpha_mode` | enum | Copied from the graph at compile time |
| `meta.double_sided` | bool | Copied from the graph at compile time |
| `meta.requires_transmission` | bool | Enables Bevy's transmission pipeline on the base material |
| `meta.texture_bindings` | array | `{ name, binding, asset_path, kind }` per sampled texture |
| `meta.parameters` | array | `{ name, kind, default }` per `param/*` node — what a `.material_instance` may override |
| `meta.graph_hash` | u64 | A fingerprint of the graph the shader was compiled from |

The shader is used only while the graph still matches `meta.graph_hash`, so a value changed in the file by hand or by a tool (an MCP `edit_file`, a script) takes effect on the next load: the graph is compiled live until the material is saved again. A file written before the fingerprint existed is compiled live in the same way.

The field is absent on a graph that has never been saved and on one whose last compile failed; both fall back to compiling the graph at load time so the material still renders while you work on it. Materials written before `compiled` existed keep their `.wgsl` + `.wgsl.meta` pair and load through `wgsl_path`, until the next save folds the shader in and deletes those files.

Each entry in `nodes` is a `MaterialNode`:

| Field | Type | Notes |
|-------|------|-------|
| `id` | u64 | Unique within the graph |
| `node_type` | string | A registered node type, e.g. `"math/multiply"` |
| `position` | `[f32; 2]` | Editor canvas position |
| `input_values` | object | Per-input-pin constant overrides, keyed by pin name |

Each entry in `connections` is a `Connection` with `from_node`, `from_pin`, `to_node`, `to_pin`. An input pin accepts **one** connection; reconnecting it replaces the previous wire.

Pin constants in `input_values` are `PinValue`s, serialized externally tagged — `{ "Float": 0.5 }`, `{ "Color": [1.0, 0.0, 0.0, 1.0] }`, `{ "Vec3": [0,0,0] }`, `{ "TexturePath": "textures/brick.png" }`, `{ "String": "BaseColor" }`, etc.

```json
{
  "name": "Brick",
  "domain": "Surface",
  "nodes": [
    {
      "id": 1,
      "node_type": "output/surface",
      "position": [300.0, 0.0],
      "input_values": {}
    },
    {
      "id": 2,
      "node_type": "param/color",
      "position": [0.0, 0.0],
      "input_values": {
        "name":    { "String": "BaseColor" },
        "default": { "Color": [0.6, 0.2, 0.15, 1.0] }
      }
    }
  ],
  "connections": [
    { "from_node": 2, "from_pin": "value", "to_node": 1, "to_pin": "base_color" }
  ],
  "next_id": 3,
  "alpha_mode": "Opaque",
  "double_sided": false
}
```

### Pin types

Every pin has a `PinType`. Numeric, vector, and color types are freely inter-connectable — the codegen inserts the right WGSL coercion (widening copies the scalar across components; narrowing takes the leading components).

| PinType | WGSL type | Notes |
|---------|-----------|-------|
| `Float` | `f32` | |
| `Vec2` | `vec2<f32>` | |
| `Vec3` | `vec3<f32>` | |
| `Vec4` | `vec4<f32>` | |
| `Color` | `vec4<f32>` | Treated as Vec4 for casting |
| `Bool` | `bool` | |
| `Texture2D` | `texture_2d<f32>` | Texture asset path |
| `Sampler` | `sampler` | |
| `String` | — | Editor-only (e.g. parameter names); never reaches WGSL |

## Material domains and output nodes

Every graph has exactly one output node, fixed by its `domain`. The output node cannot be deleted. Its input pins are the channels you drive.

### `output/surface` — Surface

Full PBR surface that maps 1:1 onto Bevy's `StandardMaterial`. Disconnected pins keep `StandardMaterial` defaults until you set one, at which point the value is stored in the node's `input_values` and takes over.

Two of those stored constants can't be expressed as `StandardMaterial` fields — `ao` (occlusion is texture-only there) and `reflectance` (a `Vec3` in the graph against an `f32` on the material) — so a graph that sets either is classified as procedural and compiled through codegen instead of taking the trivial fast path. A wired `displacement` pin does the same, for a different reason: `StandardMaterial::depth_map` is a *depth* (white = bottom) while `displacement` is a *height* (white = peak), and Bevy has no invert, so routing it through would render every material's relief inside-out. Codegen owns the height convention and every displacement graph goes there.

| Pin | Type | Default | Purpose |
|-----|------|---------|---------|
| `base_color` | Color | `[0.8, 0.8, 0.8, 1.0]` | Albedo |
| `metallic` | Float | `0.0` | Dielectric ↔ metal |
| `roughness` | Float | `0.5` | Smooth ↔ matte |
| `normal` | Vec3 | — | Tangent-space normal |
| `displacement` | Float | `0.0` | Height for parallax occlusion mapping (white = peak). Only a *connection* does anything |
| `displacement_scale` | Float | `0.05` | Parallax depth. Read as a literal, not an expression — it is a loop constant |
| `emissive` | Vec3 | `[0,0,0]` | Self-illumination |
| `ao` | Float | `1.0` | Ambient occlusion |
| `alpha` | Float | `1.0` | Opacity |
| `reflectance` | Vec3 | `[0.5,0.5,0.5]` | Specular reflectance |
| `specular_transmission` | Float | `0.0` | Refraction (glass, water) |
| `diffuse_transmission` | Float | `0.0` | Foliage / skin |
| `thickness` | Float | `0.0` | Volume thickness |
| `ior` | Float | `1.5` | Index of refraction |
| `attenuation_distance` | Float | `1.0e37` | Volume attenuation |
| `attenuation_color` | Vec3 | `[1,1,1]` | Colour light attenuates toward over that distance |
| `clearcoat` | Float | `0.0` | Second specular layer (car paint) |
| `clearcoat_roughness` | Float | `0.5` | Clearcoat roughness |
| `anisotropy_strength` | Float | `0.0` | Directional specular (brushed metal, hair) |
| `anisotropy_rotation` | Float | `0.0` | Anisotropy direction |

### Other output nodes

| Node type | Domain | Input pins |
|-----------|--------|------------|
| `output/vegetation` | PBR + vertex displacement | `base_color`, `metallic`, `roughness`, `normal`, `emissive`, `ao`, `alpha`, `vertex_offset` |
| `output/unlit` | Unlit (no lighting) | `color`, `alpha` |
| `output/sprite` | Sprite (2D) | `color`, `alpha` |

## Sprite materials

A Sprite material is a material graph for a 2D sprite. Make one with **Add ▸ Sprite Material** in the Assets panel, edit it in the Material Editor like any other, and drag it onto a sprite in the Hierarchy, or onto the sprite itself in the 2D view; it is stored as the sprite's `MaterialRef`, the same component a 3D mesh uses.

It compiles to a fragment shader for Bevy's `SpriteMaterial`, so the sprite renderer still draws the sprite and the graph only decides its colour:

- An unwired **Color** pin is the sprite's own texture, so an empty graph draws the sprite unchanged. The **Sprite Color** node reads the same texture at any UV, for waves, wobble or dissolve masks.
- The sprite's tint, flip, tiling, slicing and alpha mode still apply, on top of the graph. The graph's own alpha mode is not used on a sprite.
- Textures, parameters, noise, time, maths and Custom nodes work as they do in 3D. The scene nodes that read the 3D view (scene depth and normal, motion vectors, scene colour, the environment map) are left out of a Sprite material's add-node menu, and one that gets in anyway is marked red and is a compile error that names the node.
- The Material Preview shows a Sprite material on a sample sprite over a checkerboard, live as you edit.
- A sprite only wears a Sprite material, and a 3D mesh never does. Dragging one over something that cannot wear it shows a "not allowed" cursor and the drop does nothing; a mismatch that arrives another way is refused with a Console line rather than drawn wrong.

Material instances of a Sprite master are not supported yet.

## Material instances

A material **instance** is a *derived* `.material` file: instead of a full graph it carries a `master` path and an `overrides` map. Many visually distinct materials can share one compiled master shader — the same idea as Unreal's material instances.

Masters and instances share the `.material` extension; the resolver content-detects which is which (a derived file has a non-empty `master`). Legacy `.material_instance` files still load.

```json
{
  "master": "models/Wood/materials/Wood.material",
  "overrides": {
    "BaseColor": { "Color": [0.45, 0.22, 0.10, 1.0] },
    "Roughness": { "Float": 0.85 }
  }
}
```

- `overrides` keys are the **names authored on the master's `param/*` nodes** (an unnamed node falls back to `FloatParam`, `ColorParam`, …).
- Unknown keys are ignored at resolve time, so renaming a master parameter won't hard-fail every instance.
- For a trivial master the override values are spliced into the matching `param/*` defaults and re-classified into a fresh `StandardMaterial`. For a procedural master the master compiles once and each instance only overwrites the relevant slots of the parameter uniform buffer, so wgpu reuses the same specialized pipeline.

> Expose a value for instances (or for `MaterialOverrides`) by adding a **Parameter** node (`param/float`, `param/color`, …) and giving its `name` pin a stable identifier. Anything wired from a parameter becomes overridable by name.

## Node catalog

Node types are identified by a `category/name` string. Categories appear in the editor's node menu in the order below.

> For the **per-node reference** — every node's inputs, outputs, and exactly what it computes — see [Material Node Reference](/docs/r1-alpha8/api/material-node-reference). The tables below are the quick index.

### Input

| Node type | Name | Description |
|-----------|------|-------------|
| `input/uv` | UV | Texture coordinates (0–1); also `u`, `v` |
| `input/uv_scale` | UV Scale | Scale/offset UVs for tiling |
| `input/uv_polar` | Polar UV | Cartesian → polar (angle, radius) |
| `input/uv_rotator` | UV Rotator | Rotate UVs around a center |
| `input/uv_panner` | UV Panner | Time-driven UV pan |
| `input/world_position` | World Position | Fragment world-space position |
| `input/world_normal` | World Normal | Fragment world-space normal |
| `input/view_direction` | View Direction | Fragment → camera direction |
| `input/time` | Time | `time`, `sin_time`, `cos_time` |
| `input/vertex_color` | Vertex Color | Per-vertex color attribute |
| `input/camera_position` | Camera Position | World-space camera position |
| `input/object_position` | Object Position | Object pivot world position |
| `input/particle_color` | Particle Color | A particle's colour (white off particles) |
| `input/particle_age` | Particle Age | A particle's age over its lifetime, 0 to 1 (0 off particles) |
| `input/particle_random` | Particle Random | A 0 to 1 random fixed per particle (0 off particles) |
| `input/particle_velocity` | Particle Velocity | A particle's velocity, speed and direction (zero off particles) |

The Particle nodes read what a [particle wearing the
material](../rendering/particle-system.md#project-materials) knows about
itself; on anything else they are the constants shown.

### Parameter

Named graph-boundary inputs that material instances and `MaterialOverrides` can replace by name.

| Node type | Name |
|-----------|------|
| `param/float` | Float Parameter |
| `param/color` | Color Parameter |
| `param/vec2` | Vec2 Parameter |
| `param/vec3` | Vec3 Parameter |
| `param/vec4` | Vec4 Parameter |
| `param/bool` | Bool Parameter |

### Texture

| Node type | Name | Description |
|-----------|------|-------------|
| `texture/sample` | Sample Texture | Sample a 2D texture; outputs `color`, `rgb`, `r`, `g`, `b`, `a` |
| `texture/sample_normal` | Sample Normal Map | Sample + decode a normal map (with `strength`). Decoding assumes the OpenGL convention; `flip_green` handles a DirectX map |
| `texture/triplanar` | Triplanar Sample | World-projected sampling, no UV seams |
| `texture/sample_lod` | Sample Texture LOD | Sample at an explicit mip (`textureSampleLevel`) |
| `texture/sample_grad` | Sample Texture Grad | Sample with explicit UV derivatives |
| `texture/sample_cubemap` | Sample Cubemap | Material-local cubemap along a direction |
| `texture/sample_2d_array` | Sample 2D Array | Layered array; `layer` picks the slice |
| `texture/sample_3d` | Sample 3D Texture | Volumetric (UVW) sampling |

> **All texture slots in a graph material share one sampler.** Every slot — 2D, cubemap, array, and 3D — samples with the first 2D texture's sampler settings (or a default linear sampler when there is none). Per-image filter and wrap modes on the other textures are not honored. This keeps the fragment stage under the 16-samplers-per-stage limit that Metal and baseline WebGPU/Vulkan impose; per-slot samplers made graph materials fail pipeline creation on macOS.

### Math

All operate component-wise on the inferred type. Each has a `result` output.

| Node type | Op | Node type | Op |
|-----------|----|-----------|----|
| `math/add` | A + B | `math/saturate` | clamp 0–1 |
| `math/subtract` | A − B | `math/modulo` | A mod B |
| `math/multiply` | A × B | `math/sign` | −1 / 0 / +1 |
| `math/divide` | A / B | `math/atan2` | atan2(y, x) |
| `math/power` | base ^ exp | `math/trunc` | truncate toward zero |
| `math/abs` | absolute value | `math/round` | round to nearest |
| `math/negate` | −value | `math/exp` | e^x |
| `math/one_minus` | 1 − value | `math/log` | ln(x) |
| `math/fract` | fractional part | `math/sqrt` | square root |
| `math/floor` | round down | `math/reciprocal` | 1 / value |
| `math/ceil` | round up | `math/tan` | tangent |
| `math/min` | min(A, B) | `math/asin` | arcsine |
| `math/max` | max(A, B) | `math/acos` | arccosine |
| `math/clamp` | clamp(value, min, max) | `math/radians` | degrees → radians |
| `math/lerp` | mix(A, B, T) | `math/degrees` | radians → degrees |
| `math/smoothstep` | Hermite(edge0, edge1, x) | `math/sin` | sine |
| `math/step` | 0 / 1 step | `math/cos` | cosine |
| `math/remap` | remap range | | |

### Vector

| Node type | Name | Description |
|-----------|------|-------------|
| `vector/split_vec2` | Split Vec2 | Vec2 → `x`, `y` |
| `vector/split_vec3` | Split Vec3 | Vec3 → `x`, `y`, `z` |
| `vector/combine_vec2` | Combine Vec2 | Components → Vec2 |
| `vector/combine_vec3` | Combine Vec3 | Components → Vec3 |
| `vector/combine_vec4` | Combine Vec4 | Components → Vec4 |
| `vector/dot` | Dot Product | Scalar |
| `vector/cross` | Cross Product | Vec3 |
| `vector/normalize` | Normalize | Unit vector |
| `vector/distance` | Distance | Distance between points |
| `vector/length` | Length | Magnitude |
| `vector/reflect` | Reflect | Reflect about a normal |
| `vector/refract` | Refract | Refract with IOR ratio |
| `vector/swizzle` | Swizzle | Reorder vec4 channels (0=X … 4=zero, 5=one) |

### Color

| Node type | Name | Description |
|-----------|------|-------------|
| `color/constant` | Color | Constant color (`color`, `rgb`, `r`, `g`, `b`) |
| `color/float` | Float | Constant scalar |
| `color/vec2` | Vec2 | Constant Vec2 |
| `color/vec3` | Vec3 | Constant Vec3 |
| `color/lerp` | Color Lerp | Blend two colors |
| `color/cosine_palette` | Cosine Palette | IQ-style procedural palette |
| `color/fresnel` | Fresnel | View-angle rim factor |
| `color/srgb_to_linear` | sRGB → Linear | Color space convert |
| `color/linear_to_srgb` | Linear → sRGB | Color space convert |
| `color/rgb_to_hsv` | RGB → HSV | |
| `color/hsv_to_rgb` | HSV → RGB | |
| `color/hue_shift` | Hue Shift | Rotate hue |
| `color/luminance` | Luminance | Perceptual brightness |
| `color/gamma` | Gamma | Gamma curve |
| `color/brightness_contrast` | Brightness/Contrast | |
| `color/saturation` | Saturation | Adjust saturation |
| `color/blend` | Blend | Photoshop-style blend modes |

### Procedural

| Node type | Name | Node type | Name |
|-----------|------|-----------|------|
| `procedural/noise_perlin` | Perlin Noise | `procedural/gradient_radial` | Radial Gradient |
| `procedural/noise_simplex` | Simplex Noise | `procedural/gradient_linear` | Linear Gradient |
| `procedural/noise_voronoi` | Voronoi | `procedural/gradient_angular` | Angular Gradient |
| `procedural/noise_fbm` | FBM | `procedural/gradient_diamond` | Diamond Gradient |
| `procedural/checkerboard` | Checkerboard | `procedural/bump_offset` | Bump Offset (parallax) |
| `procedural/gradient` | Gradient | `procedural/noise_ridged` | Ridged Noise |
| `procedural/brick` | Brick | `procedural/noise_turbulence` | Turbulence |
| `procedural/normal_from_height` | Normal from Height | `procedural/noise_billow` | Billow Noise |
| `procedural/world_normal_from_height` | World Normal from Height | `procedural/noise_white` | White Noise |
| `procedural/domain_warp` | Domain Warp | `procedural/noise_curl` | Curl Noise |
| `procedural/hex_tile` | Hex Tile | | |
| `procedural/noise_triplanar_fbm` | Triplanar FBM | `procedural/noise_triplanar_billow` | Triplanar Billow |
| `procedural/noise_triplanar_ridged` | Triplanar Ridged | `procedural/noise_triplanar_voronoi` | Triplanar Voronoi |
| `procedural/noise_triplanar_turbulence` | Triplanar Turbulence | | |

### Animation

| Node type | Name | Description |
|-----------|------|-------------|
| `animation/uv_scroll` | UV Scroll | Time-driven UV scroll |
| `animation/flow_map` | Flow Map | Flow-map distortion |
| `animation/sine_wave` | Sine Wave | Animated sine |
| `animation/ping_pong` | Ping Pong | Back-and-forth oscillation |
| `animation/wind` | Wind | Vertex sway for vegetation |
| `animation/flipbook_uv` | Flipbook UV | Sprite-sheet frame UVs |

### Utility

| Node type | Name | Description |
|-----------|------|-------------|
| `utility/world_pos_mask` | World Position Mask | Mask by world position |
| `utility/slope_mask` | Slope Mask | Mask by surface slope |
| `utility/depth_fade` | Depth Fade | Distance-based fade |
| `utility/dpdx` | DDX | Screen-space x derivative |
| `utility/dpdy` | DDY | Screen-space y derivative |
| `utility/fwidth` | Fwidth | abs(ddx) + abs(ddy) |
| `utility/dither` | Dither | Ordered dithering |
| `utility/hash` | Hash | Deterministic pseudo-random |

### Control

| Node type | Name | Description |
|-----------|------|-------------|
| `control/if` | If | Select A/B on a condition |
| `control/static_switch` | Static Switch | Compile-time branch |
| `control/component_mask` | Component Mask | Pick vector channels |
| `control/greater_than` | Greater Than | Comparison → bool |
| `control/less_than` | Less Than | Comparison → bool |
| `control/equal` | Equal | Comparison → bool |
| `control/not_equal` | Not Equal | Comparison → bool |
| `control/and` | And | Boolean and |
| `control/or` | Or | Boolean or |
| `control/not` | Not | Boolean not |

### Scene

These read Bevy prepass buffers, so the camera must have the matching prepass enabled.

| Node type | Name | Description |
|-----------|------|-------------|
| `scene/pixel_depth` | Pixel Depth | Linear view-space depth of this fragment |
| `scene/scene_depth` | Scene Depth | Opaque depth buffer (needs `DepthPrepass`) |
| `scene/depth_fade` | Scene Depth Fade | Proximity fade to nearest surface (foam, soft intersection) |
| `scene/scene_normal` | Scene Normal | World normal from the normal prepass |
| `scene/motion_vector` | Motion Vector | Screen-space velocity (needs `MotionVectorPrepass`) |
| `scene/refraction_uv_offset` | Refraction UV Offset | Screen-UV offset for refraction |
| `scene/screen_uv` | Screen UV | Fragment screen-space UV |
| `scene/scene_color` | Scene Color | **Not implemented** — returns magenta (no grab-pass) |
| `scene/env_map_sample` | Environment Map Sample | Sample the scene env cubemap along a direction |
| `scene/env_map_reflect` | Environment Map Reflect | Mirror/glossy reflection off the env cubemap |

> `scene/scene_color` is a placeholder: Bevy doesn't expose a grab-pass texture to custom-material shaders without a dedicated render-graph node, so this node currently outputs magenta.

### Custom

| Node type | Name | Description |
|-----------|------|-------------|
| `custom/code` | Custom Code | Inline WGSL escape hatch — write shader logic the node library can't express |

`custom/code` takes four `vec4` inputs (`a`, `b`, `c`, `d`) plus a `code` string pin, and exposes `result` (`vec4`) and its `rgb`/`x`/`y`/`z`/`w` channels. The snippet runs in a generated helper function with the inputs in scope and assigns the `result` (pre-seeded to opaque black):

```wgsl
result = a * b + vec4<f32>(sin(c.x), 0.0, 0.0, 1.0);
```

It's the in-graph counterpart to a full [code shader](#code-shaders): reach for it when you only need a few lines of WGSL inside an otherwise node-based material.

## Material functions (subgraphs)

A reusable subgraph is stored as a `.material_function` JSON file (a `MaterialFunction`: a `name` plus a `MaterialGraph`). The resolver loads `*.material_function` files sibling to a material. Inside a function graph you use the bracket nodes instead of an output node:

| Node type | Role |
|-----------|------|
| `function/input_point` | Outputs the call site's four `Vec4` inputs (`in_0`…`in_3`) |
| `function/output_point` | Receives the four `Vec4` returns (`out_0`…`out_3`) |
| `function/call` | Invokes a function by name; set `input_values["function"]` to the function name |

At compile time each `function/call` inlines the function's WGSL helper at module scope and invokes it at the call site, so functions compose like ordinary nodes while staying visually encapsulated.

## Code shaders

Besides node graphs, `MaterialRef` can point at a `.shader` file, or straight at a `.wgsl` / `.wesl` file: a hand-written shader. `renzora_shader` ships five backends, all producing what Bevy's pipeline compiles (WGSL or WESL):

| Backend (`language`) | Handles | Notes |
|----------------------|---------|-------|
| `WESL` | WESL (`.wesl`) | `import bevy_pbr::render::...;`, `@if(FLAG)`; the default since Bevy 0.20 |
| `Bevy` | the pre-0.20 dialect using `#import` / `#ifdef` | translated to WESL as it loads, so old shaders keep working |
| `WGSL` | raw WGSL | `@fragment`, `var<uniform>`, … |
| `GLSL` | `.glsl`, `.frag`, `.vert` | `#version`, `void main()`, `uniform`/`varying` |
| `ShaderToy` | ShaderToy-style fragment code | `mainImage`, `iTime`, `iResolution` |

A `.shader` file is a JSON `ShaderFile`:

| Field | Type | Notes |
|-------|------|-------|
| `language` | string | One of the backend names above |
| `shader_type` | enum | `Fragment` (default), `Material`, or `PostProcess` |
| `shader_source` | string | Raw source code |
| `params` | object | Parameters parsed from `@param` annotations |

The compiler transpiles to WGSL, injects a `ShaderUniforms` bind group (`time`, `delta_time`, `resolution`, `mouse`, `frame`) at `@group(3) @binding(0)` when the source references `uniforms.*`, and turns `@param` comment annotations into WGSL `const` declarations so parameter names resolve as variables. A `Fragment` shader previews on a mesh via `CodeShaderMaterial`; `Material` and `PostProcess` types are compile-checked.

```wgsl
import bevy_pbr::render::forward_io::VertexOutput;

// @param speed float 1.0 0.1 5.0 Animation speed
// @param tint  color 1.0 0.8 0.6 1.0

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let t = uniforms.time * speed;
    let r = 0.5 + 0.5 * cos(t + in.uv.x * 6.283);
    let g = 0.5 + 0.5 * cos(t + in.uv.y * 6.283 + 2.094);
    let b = 0.5 + 0.5 * cos(t + (in.uv.x + in.uv.y) * 3.141 + 4.189);
    return vec4<f32>(r * tint.r, g * tint.g, b * tint.b, 1.0);
}
```

`@param` syntax is `// @param <name> <type> <default> [min max] [description]`, where `<type>` is `float`, `vec2`, `vec3`, `vec4`, `color`, `int`, or `bool`. Author and preview code shaders in the **Shader Editor** (the asset browser routes `.wgsl`/`.glsl`/`.vert`/`.frag` there). The example is WESL; the same shader written with `#import bevy_pbr::forward_io::VertexOutput` still works, because the engine translates the old dialect (see [Shaders](../rendering/shaders.md)).

## Scripting

Material authoring is done in the graph, not in scripts. Lua registers exactly one material-related global:

```lua
-- Set the base color of the material on this entity. r, g, b, a are 0.0–1.0
-- floats; a is optional and defaults to 1.0.
set_material_color(1.0, 0.0, 0.0)        -- red
set_material_color(0.0, 0.4, 1.0, 0.5)   -- semi-transparent blue
```

> There are **no** `set_material_property`, `set_material_emissive`, or `swap_material` functions. In this release `set_material_color` emits a script action that the renderer does not yet consume, so for reliable runtime variation use **material instances** / `MaterialOverrides` or edit the graph directly.

To add your own node types to the graph, see [Custom Material Nodes](/docs/r1-alpha8/extending/material-nodes).
