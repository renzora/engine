# Particle System (`.vfx`)

`renzora_particles` is the engine's particle system, for 2D and 3D. An effect is
a `.vfx` file: a list of emitters, each with a node graph for its behaviour and
a block of render settings. The graph compiles to a small backend-neutral IR
that runs either on a CPU interpreter, which works everywhere including WebGL2,
or as generated compute shaders on the GPU. Both backends draw through the same
shaders, so an effect looks the same wherever it simulates.

This page is the engine-side reference: the file format, the compiler, the two
backends, the renderer and the Rust API. Using the effect editor is covered in
[Particles](/docs/r1-alpha9/world/particles).

## Crates and features

| Crate | Holds |
|---|---|
| `renzora_particles` | Asset, compiler, IR, CPU and GPU simulation, renderers, lights, script extension, legacy conversion. One runtime plugin, `ParticlesPlugin`. |
| `renzora_particles_api` | The authored components (`ParticleSystem`, `ParticlePlayback`, `ParticleParams`, `ParticleStats`), so scripts and plugins can spawn and drive effects without linking the runtime crate. |
| `renzora_particles_editor` (`crates/renzora_particles/editor`) | The effect editor (preview, graph, emitter settings, templates, timeline keys), the Add Entity preset, inspector and viewport gizmo. Editor bundle only. |

`renzora_particles` features, all on by default:

| Feature | Gates | Why it is separate |
|---|---|---|
| `render_3d` | `ParticleMaterial3d`, lights, mesh particles | A lean 2D export strips `bevy_pbr`. |
| `render_2d` | `ParticleMaterial2d` | A lean 3D export strips `bevy_sprite_render`. |
| `material_graph` | `render::surface`: project `.material` files on particles | Needs `renzora_shader`; an export without the node-graph material system draws those particles with the particle shader instead. |

The asset format, compiler and simulation are always compiled, so a scene that
references an effect of a stripped dimension still loads; it draws nothing and
says so once. On a dedicated server the plugin registers the asset, loader and
components (so scenes deserialize identically) and then returns: particles are
visual only, and a server neither simulates nor renders them.

## Architecture

```text
.vfx (RON) ── VfxAssetLoader ──> VfxAsset
                                    │  compile_graph_with_params (per emitter)
                                    v
                           CompiledEmitter { spawn, init, update, curves, gradients, colliders }
                                    │
              ┌─────────────────────┴─────────────────────┐
              v                                           v
   CPU: sim::EffectSim (interpreter,           GPU: gpu::codegen -> compute kernels,
        structure-of-arrays buffers)                pool + state buffers per emitter
              │                                           │
              v                                           v
   render::write_meshes: one dynamic mesh       one quad (or strip, or mesh copy) per
   per emitter, rebuilt in place                pool slot, vertex shader fetches the
                                                particle from the storage buffer
              └──────────── same WESL vertex + fragment shaders ──────────┘
```

Render settings sit beside the graph, not in it, because they select a pipeline
or a texture rather than computing a value per particle.

## The `.vfx` file

A `.vfx` is RON. Almost every field is `#[serde(default)]`, so a file states
only what differs from the defaults; this is a complete, valid effect:

```ron
(emitters: [(graph: (nodes: [(id: 1, node_type: "output/particle")]))])
```

A fuller example, a fountain of white dots:

```ron
(
  version: 1,
  name: "Fountain",
  dimension: ThreeD,
  duration: 2.0,
  looping: true,
  emitters: [
    (
      name: "drops",
      capacity: 300,
      graph: (
        nodes: [
          (id: 1, node_type: "output/particle", input_values: {
            "spawn_rate": Float(50.0),
            "lifetime": Float(1.5),
            "gravity": Vec3((0.0, -9.81, 0.0)),
          }),
          (id: 2, node_type: "random/vec3_range", input_values: {
            "min": Vec3((-1.0, 4.0, -1.0)),
            "max": Vec3((1.0, 6.0, 1.0)),
          }),
        ],
        connections: [
          (from_node: 2, from_pin: "value", to_node: 1, to_pin: "velocity"),
        ],
      ),
      render: (blend: Alpha),
    ),
  ],
)
```

`asset::write_vfx` writes the canonical form (pretty RON, two-space indent, no
struct names). Fields added after the first release are skipped while they hold
their default, so an effect that uses none of them re-saves byte for byte, and
node input values are a `BTreeMap` so a re-save of an unchanged effect produces
no diff.

### Versions

`VFX_VERSION` is `1`. `parse_vfx` reads `version` on its own first, through a
probe that ignores every other field. A file from a newer engine is refused
with `VfxLoadError::TooNew` rather than parsed, because serde would otherwise
drop the fields it does not know and hand back an effect that silently lost
them. Older files go through `asset::MIGRATIONS` on the typed asset. Additive
changes need no migration (the new field defaults); a step exists only when the
meaning of a field changed. The one step today upgrades version 0 (no `version`
field) by treating a zero capacity as `DEFAULT_CAPACITY`.

### `VfxAsset`

| Field | Default | Meaning |
|---|---|---|
| `version` | `1` | See above. |
| `name` | `""` | Shown in the editor. |
| `dimension` | `ThreeD` | `ThreeD` or `TwoD`. Per effect, not per emitter, because it decides the camera the effect is seen through. |
| `duration` | `2.0` | Seconds in one cycle. |
| `looping` | `true` | Repeat the cycle. |
| `emitters` | `[]` | The emitters. |
| `tracks` | `[]` | Keyed parameters; see [Keyed tracks](#keyed-tracks-and-parameters). Omitted when empty. |

### `Emitter`

| Field | Default | Meaning |
|---|---|---|
| `name` | `"emitter"` | |
| `enabled` | `true` | |
| `capacity` | `256` | Pool size. Spawns past it are dropped and counted in `ParticleStats::dropped`. |
| `space` | `Local` | `Local` keeps particles in the entity's space, so they follow it. `World` transforms each particle to world space at birth and never again. |
| `seed` | `1` | Seeds every random. |
| `graph` | | `VfxGraph`: `nodes`, `connections`, and the editor's `comments` (never read by the compiler). |
| `render` | | `RenderSettings`, below. |
| `light` | off | `ParticleLight`; see [Lights](#lights). |
| `sub_emitters` | `[]` | `SubEmitter` rules; see [Sub-emitters](#sub-emitters). |
| `backend` | `Auto` | `Auto`, `Cpu` or `Gpu`; see [Choosing a backend](#choosing-a-backend). |
| `inherit_velocity` | `0.0` | `World` emitters only: the share of the entity's world velocity each particle adds at birth. Ignored (read as 0) on a `Local` emitter, whose particles already move with the entity. |
| `fluid` | off | `Fluid`; see [Fluids](#fluids). Omitted when untouched. |
| `gas` | off | `Gas`; see [Gas](#gas). Omitted when untouched. |

A node is `(id, node_type, position, input_values)`; `node_type` is a catalog
key such as `"math/multiply"`, `position` is canvas-only, and `input_values`
holds inline values for unconnected pins plus the node's properties. Node ids
are `u64`, the same as the material graph, so the editor shares its id
allocator. `PinValue` is `Float`, `Vec2`, `Vec3`, `Color` (linear RGBA),
`Bool`, `Curve`, `Gradient` or `Text`.

### `RenderSettings`

| Field | Default | Meaning |
|---|---|---|
| `texture` | `None` | Project-relative image. `None` draws a soft round dot. |
| `sprite_sheet` | 1 x 1 | `(columns, rows, mode)`; `mode` is `OverLifetime` (once per life) or `Fps(f32)` (looping). |
| `blend` | `Alpha` | `Alpha`, `Additive`, `Premultiplied`, `AlphaMask`, `Opaque`, `Multiply`, `AlphaToCoverage`. |
| `alpha_cutoff` | `0.5` | Read by `AlphaMask` and `AlphaToCoverage`, and where a blended particle's shadow is cut with `shadows: On`. |
| `facing` | `CameraBillboard` | `CameraBillboard`, `VelocityAligned`, `FixedAxis([f32; 3])` (emitter space) or `Ribbon`. |
| `z_order` | `0.0` | 2D only: added to the entity's z. |
| `shading` | `Sprite` | `Sprite`, `ProceduralFlame` or `ProceduralSmoke`. The procedural modes draw from per-particle noise in the fragment shader and need no texture. |
| `stretch` | `0.0` | Velocity-aligned quads and velocity-oriented meshes: seconds of travel added to the height. |
| `frame_blend` | `false` | Crossfade sprite-sheet frames by the fractional frame. |
| `erosion` | `0.0` | 0..1: dissolve with scrolling noise as the particle ages. |
| `soft_distance` | `0.0` | 3D only, metres: fade near the opaque scene behind. Reads the camera's depth prepass; a camera without one draws hard edges. |
| `ribbon` | | `Ribbon` facing only; see [Ribbons](#ribbons). |
| `draw_order` | `Index` | `Index`, `OldestFirst`, `YoungestFirst` or `ViewDepth`. |
| `sort` | `false` | Older spelling of `draw_order: ViewDepth`, still read; `set_draw_order` keeps both in step so an older engine still sorts. |
| `mesh` | `None` | 3D only: `Cube`, `Sphere`, `Cylinder`, `Capsule`, `Cone`, `Torus`, `Tetrahedron`, `Quad` or `Asset(path)`. |
| `orient` | `Tumble` | Mesh particles: `Tumble`, `Velocity` or `Axis([f32; 3])`. |
| `lighting` | `(lit: false, roughness: 0.7, metallic: 0.0)` | 3D only: shade with the scene's lights. |
| `material` | `None` | 3D only: a project `.material` the particles wear. |
| `screen_space_size` | `false` | `size` is in screen pixels instead of world units. |
| `shadows` | `Auto` | 3D only: `Auto` (depth-written blends cast), `On`, `Off`. |
| `render_method` | `Auto` | 3D, depth-written blends only: `Auto`, `Forward`, `Deferred`. |

Several settings only make sense in combination, and the renderer always reads
them through the `RenderSettings` helpers rather than the raw fields:

- `draw_order(dimension)` returns `Index` wherever an order cannot show:
  additive and multiply blending are order independent, the depth-written blends
  (`Opaque`, `AlphaMask`, `AlphaToCoverage`) are ordered by the depth buffer, a
  ribbon is drawn along its strip, and `ViewDepth` needs 3D.
- `draws_mesh` is true only in 3D; a 2D effect ignores `mesh`. A mesh wins over
  `facing: Ribbon`, and `effective_facing` maps `orient` onto the facing the
  vertex data already carries (`Tumble` to billboard, `Velocity` to
  velocity-aligned, `Axis` to fixed-axis), which is why mesh particles need no
  per-particle data of their own.
- `effective_render_method` is `Forward` for every transparent blend, which no
  G-buffer can hold.
- `casts_shadows(dimension)` is 3D only and follows `shadows`.
- `material_path(dimension)` is `None` in 2D: a 2D effect draws through
  `Material2d`, which a 3D `.material` cannot run in.

## The graph and the compiler

### The node catalog

`nodes::NODES` is the catalog: data only (typed pins, defaults, properties,
display names and add-node categories). What a node computes is its lowering in
`compile.rs`. Keeping the two apart lets the editor list nodes without linking
the compiler's internals.

Pins are `Float`, `Vec2`, `Vec3` or `Color`. A generic pin accepts any of them,
and a generic output takes the unified type of the node's generic inputs, which
is how one `math/multiply` serves floats, vectors and colours. A `Float` wired
into a vector pin is splatted; any other mismatch is a compile error, on
purpose, because silently dropping a colour's alpha to fit a `Vec3` is the kind
of conversion nobody notices until the effect looks wrong.

| Category | Node types |
|---|---|
| Output | `output/particle` |
| Shape | `shape/point`, `shape/sphere`, `shape/box`, `shape/cone`, `shape/circle`, `shape/rect` |
| Input | `input/age`, `input/life`, `input/lifetime`, `input/position`, `input/velocity`, `input/index`, `input/particle_random`, `input/delta_time`, `input/emitter_time`, `input/emitter_velocity`, `input/wind`, `input/parameter` |
| Random | `random/range`, `random/vec3_range`, `random/unit_vector`, `random/color_between` |
| Math | `math/float`, `math/vec3`, `math/color`, `math/add`, `math/subtract`, `math/multiply`, `math/divide`, `math/negate`, `math/abs`, `math/min`, `math/max`, `math/sin`, `math/cos`, `math/dot`, `math/length`, `math/normalize`, `math/lerp`, `math/clamp`, `math/smoothstep`, `math/remap`, `math/compose_vec3`, `math/split_vec3` |
| Curve | `curve/curve`, `curve/gradient` |
| Force | `force/curl_noise`, `force/speed_limit`, `force/drag`, `force/attractor`, `force/vortex`, `force/wind`, `force/gravity_well`, `force/orbit`, `force/conform_sphere` |
| Collision | `collide/plane`, `collide/sphere`, `collide/box`, `collide/scene` |
| Color | `color/blackbody` |

Collision nodes are sinks like the output: they act by being in the graph and
are not wired out of.

### The output node and its three contexts

Every graph has exactly one `output/particle`. Its pins are the `SinkPin`s, and
each is evaluated in a fixed context:

| Context | When | Pins (default) |
|---|---|---|
| Spawn | once per step for the emitter | `spawn_rate` (10), `burst_count` (0), `burst_interval` (1), `burst_cycles` (1) |
| Init | once per particle, at birth | `lifetime` (1), `position` (0), `velocity` (0), `size` (0.1, 0.1), `rotation` (0), `angular_velocity` (0), `color` (white) |
| Update | every step, every particle | `acceleration` (0), `gravity` (0), `drag` (0), `size_over_life` (1, 1), `color_over_life` (white), `max_speed` (0 is no cap), `emission` (1) |

`emission` multiplies the colour's rgb (not alpha) after `color_over_life`, so a
curve there can push a spark past white into bloom without the gradient stops
carrying values above 1.

An attribute that means nothing in a context reads as zero
(`Attribute::available_in`): a particle at birth has no age, and the spawn
context is not about any particle. Emitter-wide inputs (`emitter_time`,
`delta_time`, `emitter_velocity`, the wind) are available everywhere; `index`
everywhere but spawn.

### The IR

`compile_graph` (or `compile_graph_with_params`, for keyed pins) walks back from
the output one context at a time and produces a `CompiledEmitter`: three
`Program`s (`spawn`, `init`, `update`), the curve and gradient tables, and the
colliders. A `Program` is a list of instructions in SSA form: instruction `i`
writes register `i` and reads only lower registers. Both backends lean on that:

- the CPU interpreter runs one instruction over a whole batch of particles
  (`sim::BATCH` = 1024) before the next, which bounds scratch memory and is the
  shape a SIMD pass wants;
- the GPU code generator emits one WGSL `let` per instruction in the same order
  and gets a valid shader with no scheduling of its own.

Every op is something a shader can do in a line or two: no allocation, no
data-dependent loops, no callbacks into the world. Curve and gradient ops carry
an index into the emitter's tables, not the table. Values are four lanes wide in
storage, and the interpreter zeroes unused lanes after every instruction so a
`length` never picks up a stray lane and a NaN in an unread lane cannot leak.

The compiler guarantees:

- **Determinism**: the same graph gives the same program, instruction for
  instruction (hash maps for lookup only; every walk is in pin or node-list
  order).
- **Shared subexpressions**: instructions are hash-consed, so two outputs of
  one shape node cost one evaluation.
- **Cycles are rejected** anywhere in the graph, reachable or not.
- **Every node is type-checked**, reachable or not, and every error is
  reported, each carrying the id of the node at fault. That is what lets the
  editor outline a broken node before it is wired in.

`CompileErrorKind` covers `MissingOutput`, `MultipleOutputs`,
`DuplicateNodeId`, `UnknownNodeType`, `DanglingConnection`, `UnknownPin`,
`MultipleConnections`, `Cycle`, `TypeMismatch` and `BadValue`.

### Randomness

Every random is a stateless hash of (seed, spawn index, salt, stream), on both
backends. Nothing else carries state between steps except the particles
themselves, which is what makes seeking exact.

## CPU simulation

`sim::EffectSim` owns one `EmitterSim` per emitter, each with structure-of-arrays
particle storage (`ParticleBuffer`). The CPU keeps columns because its
interpreter reads one attribute of a thousand particles at a time.

**Time is explicit.** `step(dt)` advances by exactly `dt`; `advance` splits a
frame into steps of at most `MAX_PLAY_STEP` (1/30 s), because large steps make
drag and forces overshoot, and ignores any frame delta past `MAX_FRAME_DELTA`
(0.25 s) so a hitch does not dump seconds of particles at once.
`simulate_to(t)` replays from zero in fixed `SEEK_STEP`s (1/60 s), at most
`MAX_SEEK_STEPS` (1200) of them; a longer seek uses proportionally longer steps,
trading accuracy for a bounded cost. Stepping `n` times by `SEEK_STEP` and
seeking to `n * SEEK_STEP` give identical particles, which is what the editor's
timeline scrubs on.

**After integration**, in order: `max_speed` caps the velocity (before the
move, so the step obeys it), collision nodes push particles back out of what
they hit, and a `Trail` ribbon records the new position in a per-particle ring.
Then every sub-emitter event the step raised is delivered in a fixed order.

**Wind** is an input, not state. The runtime fills `FrameInput::wind` from
`renzora_world_api::wind::WindState` (the instantaneous value, gust included;
dead calm without the resource), transformed into each emitter's simulation
space. The `input/wind` and `force/wind` nodes turn it into drag through moving
air. A seek replays with the wind of now, because no wind history is kept, so a
seek is exact in calm air and approximate in gusting air.

### Scene collisions

`collide/scene` bounces particles off the scene's physics colliders through
`renzora_physics_api::scene_query`, so the crate links no physics engine;
without a physics backend there is no `SceneQueries` resource and the node does
nothing. A query needs the world, so it cannot run inside a step:
`scene::collide_with_scene` is an exclusive system after the frame's steps that
casts every particle's motion since it was last checked in one batch, at most
`MAX_SCENE_RAYS_PER_FRAME` (4096) rays a frame. Past that, particles take turns,
and a particle that waited is swept over its whole path, so waiting never lets
it through a wall. The costs: a hit lands at the end of the frame rather than of
the step, a seek replays without scene hits, and the GPU backend cannot use it,
except for a [fluid](#fluids-in-the-level), which does it another way.

### Sub-emitters

A `SubEmitter` rule spawns particles of another emitter of the same effect from
this one's particles:

| Field | Default | Meaning |
|---|---|---|
| `trigger` | `OnDeath` | `OnBirth`, `OnDeath` (lifetime ran out, or a collider killed it), or `Interval(seconds)` |
| `target` | `0` | Index into `emitters` |
| `count` | `8` | Particles per trigger |
| `inherit_velocity` | `0.0` | Share of the parent's velocity each child adds |
| `inherit_color` | `false` | Multiply each child's colour by the parent's |

A targeted emitter stops using its own spawn pins and emits only what its
parents ask for; its init program still runs, and the parent's position is added
to whatever position it computes, so a shape node spreads children around the
parent. Events are sorted by source emitter, rule, parent id and event index
before delivery, so the same parent event always gives the same children.
A rule that would close a loop is refused when the effect is built (the rule
that closes it, in file order, is dropped with a warning), a particle
`MAX_SUB_DEPTH` (4) generations down spawns no more, and one particle raises at
most 16 interval events per step.

## GPU backend

`crate::gpu` runs the same `CompiledEmitter` as compute shaders, for emitters of
a hundred thousand particles and more. The runtime half is not compiled on wasm
at all.

### What runs where

- **CPU, per emitter, per step**: the clock, keyed tracks and the spawn program.
  Cheap, and it keeps bursts, keyed bursts and the spawn accumulator exactly the
  CPU's. Instead of touching particles, the step records a `GpuStepPlan` (how
  long, how many to spawn, which spawn indices, the parameter values) for the
  render world to execute.
- **GPU, per particle**: the init program at birth (`spawn` kernel) and the
  update program every step (`update` kernel): ageing and death, forces, the
  speed cap, integration, colliders, over-life multipliers, trail history, and
  sub-emitter events, which a parent appends to its target's inbox and the
  target's `deliver` kernel spawns in the same step. `codegen` generates the
  kernels from the IR against `library.wgsl`, which transliterates the CPU's
  hash, noise, curves and collisions.
- **GPU, per frame**: a reduction read back a frame late (live count, drops, a
  `PerEmitter` light's sums, culling bounds), and a bitonic sort of the live
  particles when the emitter has a draw order or a `Connect` ribbon.
- **Drawing**: straight from the particle buffer. The emitter's render child is
  an ordinary mesh with one quad per pool slot, and the particle material's
  vertex shader, under the `GPU_PARTICLES` shader def, pulls each quad's
  particle from the storage buffer instead of from vertex attributes.
  Everything after that fetch is the shader the CPU path uses, so the two cannot
  drift.

### Memory layout

Per emitter (`gpu::layout`): the particle pool, one 96-byte `Particle` struct
per slot (a struct rather than columns because every kernel and the vertex
shader read nearly the whole particle, and because ten column bindings would
pass the eight storage buffers a vertex stage is guaranteed); a `u32` state
buffer of 64 header words (counters, the frame's light and bounds, the
simulation-to-mesh transform) followed by the dead list, the alive list and the
sort scratch; a data table of constants, curve keys and gradient stops; and one
shared dynamic uniform of step records per frame. A `Trail` ribbon appends its
history to the state buffer, which the vertex shader already binds, so a trail
costs the material no extra binding. Sub-emitter events between GPU emitters
share one storage buffer per effect, an inbox per target holding at most
`MAX_GPU_EVENTS` (8192) events a step; the rest are dropped and counted.

### Choosing a backend

`gpu::select::choose` decides per emitter and returns its reason as text, which
the editor shows and an explicit `Gpu` that cannot run prints to the Console.
An emitter can run on the GPU when the device has compute support, the build has
a renderer for the effect's dimension, and the emitter uses none of:

- a `BrightestN` light (it follows single particles, which would need positions
  read back; `PerEmitter` needs only a sum and is supported),
- a `collide/scene` node, unless it is a fluid,
- more keyed pins and parameters than a step record carries
  (`MAX_GPU_PARAMS` = 16),
- a capacity past the device's storage binding or `MAX_GPU_CAPACITY`
  (1,048,576), or a trail history that would pass the binding limit,
- a `Connect` ribbon with more strips than `MAX_GPU_RIBBON_GROUPS` (32), or on a
  sub-emitter's target (children's spawn indices are hashed from the parent's on
  the GPU, so spawn order means nothing there),
- a sub-emitter chain whose generations straddle the depth cap.

A project material is not a blocker. A sub-emitter rule joins its two emitters:
`link_backends` moves every emitter that shares rules with a CPU emitter onto
the CPU too. Then `Auto` takes the GPU only from `AUTO_GPU_MIN_CAPACITY` (2048)
particles up, where it pays for its dispatches; `Gpu` takes it at any size;
`Cpu` never does.

`GpuSupport` holds the device's `GpuCaps`. The render world fills it once it has
a device, which may be frames after startup; until then every emitter runs on
the CPU, and the runtime rebuilds effects when it first becomes available so an
effect loaded early still moves to the GPU.

### Seeking and determinism

A GPU seek resets the emitter and replays it in `SEEK_STEP`s inside one frame,
at most `GPU_MAX_SEEK_STEPS` (600, ten seconds); a longer seek takes longer
steps rather than spreading over frames, so a scrub never shows a time the
playhead is not at.

The backends share every random, so a particle with a given spawn index is born
with the same values on both. They differ in float rounding of transcendental
functions and noise, in which slot a particle lands in, in which spawn indices
are dropped once the pool is full, and in the spawn indices of sub-emitter
children (hashed from the parent's event on the GPU, counted on the CPU).

## Fluids

With `fluid: (enabled: true)` an emitter's particles push on each other like a
liquid, by position based fluids. It is a GPU solver for 3D effects, drawn as
one [liquid surface](#liquid-surface).

| Field | Default | Meaning |
|---|---|---|
| `enabled` | `false` | |
| `radius` | `0.05` | Half the distance particles settle at, in simulation units. It sets the density: a litre holds `0.001 / (2 * radius)^3` particles. |
| `stiffness` | `0.9` | 0..1: how firmly crowding is corrected. |
| `viscosity` | `0.05` | 0..1: the share of its difference from its neighbours' velocity a particle loses in a 60th of a second. |
| `surface_tension` | `4.0` | How hard neighbours pull together, roughly m/s². |
| `iterations` | `4` | Solver passes per substep, 1 to 16. |
| `substeps` | `2` | Substeps per 60th of a second, 1 to 8. |
| `surface` | on | `LiquidSurface`; see below. Omitted when untouched. |

`fluid::split_steps` cuts each planned step into substeps of one fixed length, a
60th of a second over `substeps`, and carries what is left over to a later
frame. The length does not follow the frame rate because how far a pool gives
under its own weight depends on it: with uneven frames, a deep one would bob.
Slow motion halves the length as often as it takes to stay smooth. Liquid that
is almost still is slowed further, so a pool comes to rest. In each substep the
emitter's ordinary `spawn` and `update` run first, so forces, drag and noise work
as on any emitter. Then `gpu/fluid.wgsl` sorts the particles into a grid of
cells, moves crowded ones apart over `iterations` passes, and turns the
correction into velocity. The grid repeats in space, so a fluid needs no box
around it and may go anywhere.

The emitter's `collide/*` nodes are applied after every pass by a generated
kernel, `fluid_apply`. They also count as liquid (`gpu/fluid_walls.wgsl`):
without that, particles pack against a wall, having no neighbours behind it, and
a small pool loses a third of its depth. A collider set to `kill` only kills.

A fluid runs on the GPU at any capacity, whatever `Auto` would pick. It plays as
ordinary particles on the CPU, with a line in the Console, when the backend is
`Cpu`, the effect is 2D, the capacity is past `MAX_FLUID_CAPACITY` (262,144), the
emitter has a sub-emitter rule or is the target of one, it is drawn as a ribbon,
or the device cannot bind eight storage buffers in a compute kernel.

Two things differ from other GPU emitters. A seek is worked off over several
frames, because running hundreds of solver steps in one frame could make the
driver reset the GPU. And a replay is not identical to the last one, because
the order particles land in within a cell is not.

### Fluids in the level

A fluid with a `collide/scene` node runs into the level without leaving the GPU
(`gpu/level.rs`, `gpu/fluid_level.wgsl`). The `ResolvedCollider`s near the liquid
become triangles in a hashed grid, built on a worker thread and uploaded. That
happens again when a collider there changes, or when the liquid nears the edge of
what was gathered. The emitter waits for the first grid, so nothing falls through
a floor that has not arrived. Every move is swept from the particle's last good
place, so even a wall of no thickness stops a fast jet.

Its limits:

- Only what does not move: a collider on a `RigidBody` or `KinematicBody` is left
  out, and so are sensors.
- Only within 48 m of the emitter on each axis (`LEVEL_REACH`). Beyond that the
  liquid falls freely.
- A small part of a mesh with more than 256 triangles in one grid cell can be
  missed; the largest triangles are kept.
- A `Local` fluid is carried along by its entity, and that motion is not swept.
  Use `World` space for an emitter that moves.
- The device must bind nine storage buffers in a compute kernel, or the emitter
  runs on the CPU as ordinary particles.

The editor's effect preview is not in the scene. A fluid with this node meets a
flat floor at y = 0 there (`scene::FlatGround`).

### Liquid surface

A fluid is drawn as one surface instead of as its particles (`gpu/liquid.rs`).
Its colour is the particles' own colour, and Size Over Life thins it. The
emitter's other render settings (blend, texture, facing, and so on) apply only
with `surface.enabled` off, which draws the particles.

| Field | Default | Meaning |
|---|---|---|
| `enabled` | `true` | |
| `clarity` | `0.6` | Metres light travels in the liquid before it has taken on the liquid's colour. |
| `cloudiness` | `0.15` | 0..1: how much light the liquid scatters back. 1 hides what is behind it. |
| `refraction` | `1.0` | 0..1: how much what is behind bends; 1 is water. |
| `roughness` | `0.08` | 0..1: how blurred its reflections are. |
| `smoothing` | `0.5` | 0..1: how far the particles are blended together. |

It works in screen space, per camera, between the opaque and the transparent
pass: the particles are drawn as balls into a half-size distance map and a
quarter-size thickness map, compute passes smooth the distances into a sheet,
and a fullscreen draw rebuilds the normals and shades it over a copy of the
scene. That last draw is Bevy's deferred lighting pipeline with another shader,
so the liquid has the scene's lights, shadows, environment map and fog.

It writes depth, so glass and smoke sort against it. Its limits:

- Transparent things behind the liquid are not seen through it.
- It casts no shadow, and ray traced lighting does not see it. It does show in
  polished surfaces under [Solari](solari.md#particles-in-reflections).
- Screen space reflections do not show in it, only the environment map.
- Without a depth prepass, something standing in front of the liquid can show at
  the edge of its refraction.

An edit to these five values alone is applied while the effect plays on. Any
other edit replays it. The profiler shows the cost as `liquid_surface`.

## Gas

With `gas: (enabled: true)` an emitter's particles are not drawn. They feed a
grid of smoke and fire that fills a box around the effect, so the graph shapes
the gas: where a particle is, its size, its alpha (how much it lets in) and its
velocity (which pushes the air). Its colour does not matter to the gas, only to
the emitter's light. An emitter that is a fluid as well is a fluid.

For flames that sit on something, keep the particles still on its surface and let
the gas do the rising: a particle that flies up carries a ball of fire with it.

| Field | Default | Meaning |
|---|---|---|
| `size`, `center` | `(2, 4, 2)`, `(0, 2, 0)` | The box, in the effect's space. There is no gas outside it, and it thins out near the open sides. |
| `resolution` | `64` | Cells of air along the longest side, 16 to 160. The cost grows with its cube. |
| `detail` | `2` | Cells of gas to one of air each way, 1 or 2. |
| `cycles` | `2` | Rounds of the pressure solve a step, 1 to 8. |
| `floor` | `true` | The bottom of the box is solid. |
| `fuel`, `heat`, `smoke` | `1`, `1`, `0` | What a particle fills the gas with at full alpha. Fuel only burns where there is heat, and below about 0.8 the foot of a flame does not glow. |
| `burn_rate` | `2` | How fast fuel burns. High is a short, fierce flame. |
| `soot` | `0.35` | Smoke left by a unit of burnt fuel. |
| `expansion` | `0.5` | How much burning gas swells. High is an explosion. |
| `cooling` | `1.5` | How fast hot gas cools. High is a short flame. |
| `fade` | `0.2` | How fast smoke and warmth thin away, as a share a second. |
| `lift`, `weight` | `10`, `0.5` | How hard full heat lifts and smoke pulls down, in m/s². |
| `swirl` | `0.4` | 0..1: how much of the small swirls lost to the grid is put back. |
| `turbulence` | `5` | How hard the gas is stirred, in m/s². |
| `wind` | `0.25` | 0..1: how much of the world's wind it feels. At 1 an ordinary breeze lays a small fire flat. |
| `smoke_color`, `density` | grey, `6` | The smoke's colour, and how much light a metre of it stops. |
| `flame_color`, `flame_brightness` | orange, `220000` | A tint over the black body colour of hot gas, and its brightness in cd/m². Brighter than a real flame, to show in daylight; turn it down for a dark scene. |

The solver (`gpu/gas.wgsl`, run by `gpu/gas.rs`) steps in sixtieths of a second,
or thirtieths where the frames are that long, and two a frame at most. Each step carries the gas along with a sharpened
(MacCormack) advection, burns and cools it, pushes the air (heat, weight,
swirl, stirring, wind, the particles), and solves the pressure by multigrid on
a staggered grid. Then once a frame it works out how much sun and sky reach each
part of the smoke, and how far the fire lights it.

Clear air costs little: the kernels that move the gas skip the parts of the box
with none in or near them. A gas no camera has in view costs less still. One in a
looping effect stops after its first eight seconds and goes on from there when it
is looked at again. One in an effect that ends, such as an explosion, runs on in
coarse steps, fifteen a second, so that it is as far along as it should be. So does
a looping one within 30 m of a camera with Particle Reflections on, since a mirror
may show it.

When the gases in view add up to more than four million cells (an air strike, say),
one in an effect that ends steps twenty times a second once it is a second and a
half old. Looping effects and a fresh blast keep to the full rate.

A `World` gas stays where it is when the effect moves, so a carried torch trails
its smoke. A `Local` one is carried along.

It is drawn by walking each pixel's ray through the box
(`shaders/gas_draw.wesl`), as one of the scene's transparent things: after the sky
and any liquid, and sorted with glass and other particles by the middle of its box.
Only the part of the screen the box covers is drawn, so a small or distant fire is
cheap and one the camera stands in is not. The ray skips clear air, and takes
longer steps in smoke than in flame. The profiler shows `gas_solve` and `gas_draw`.

It is a GPU solver for 3D effects, at any capacity. Where it cannot run (2D, no
compute, or `backend: Cpu`), the emitter plays as ordinary particles, with a
Console line saying why. Limits:

- It passes through the level; only the floor of its box and a
  [Particle Pusher](#pushers) are solid.
- It casts no shadow and gives no light. Give the emitter a `PerEmitter` light for
  a fire that lights its surroundings.
- With [Solari](solari.md#particles-in-reflections) on, it shows in polished
  opaque surfaces. It does not show in glass, in a mirror seen in another mirror,
  or in any reflection without Solari.
- It is lit by the brightest directional light, a sky guessed from it, and its own
  fire, not by other lights. In a scene with an atmosphere a low sun is dimmer and
  redder on it. The level shades it: through the light's shadow maps, or with
  Solari on by a ray from each part of the smoke (`shaders/gas_sun.wesl`, `gas_sun`
  in the profiler).
- Without a depth prepass, something standing inside the box does not cut into it.
- A seek, or an edit that replays the effect, starts it from clear air. Changing
  any gas setting but the box, `resolution` and `detail` applies while it burns.

### Setting a gas from code

A value named `gas.` and a field in `ParticleParams` replaces that setting while
it is there: `gas.lift`, `gas.flame_brightness`, `gas.smoke_color`. All of them
work but the box, `resolution`, `detail`, `cycles` and `floor`, which would start
the gas again. It applies to every gas in the effect.

## Pushers

A `ParticlePusher { enabled, radius }` on any entity is a sphere that effects
give way to, at most the eight nearest per effect. `pusher::gather_pushers` finds
them each frame, with their speed from where they were the frame before, and
`FrameInput::pushers` carries them to the simulations. The way a sphere came over
the frame counts, so a fast one leaves no gaps; past 100 m/s it is taken to have
been put somewhere else.

- **Particles** (`Pushers::push_out`, and `push_out` in `gpu/library.wgsl`) are
  moved out of the sphere, and those within 1.6 radii are dragged along with it.
  It is applied after the graph's colliders.
- **Gas** (`pusher_at` in `gpu/gas.wgsl`) is cleared from the sphere, whose
  inside moves at its speed both before and after the pressure solve. The
  particles that feed a gas are not moved, or a sphere would carry the fire off.

The editor's effect preview does not feel the scene's pushers.

## Rendering

### One mesh per emitter

Only a [liquid surface](#liquid-surface) and a [gas](#gas) have render passes of their own. Any other emitter gets a hidden child entity holding
an ordinary `Mesh3d` + `ParticleMaterial3d` (or `Mesh2d` + `ParticleMaterial2d`),
so particles are culled, sorted against the scene and drawn by Bevy's own mesh
pipelines. On the CPU path each particle is four vertices that all carry its
centre plus its corner, size, rotation, colour, sprite frame, seed and life
fraction; the vertex shader does the expansion, so the CPU never needs the
camera and one mesh is correct in every viewport and preview at once.

- The mesh asset is created once per emitter and mutated in place (attribute
  vectors are taken out, refilled and put back), so allocations are reused and
  no handle is ever replaced. A paused effect writes nothing.
- A `World` emitter's particles are brought into mesh space with the inverse of
  the renderer's world transform, computed after transform propagation in the
  same frame, so a moving emitter's trail does not lag.
- Each renderer carries `NoAutoAabb` and gets an AABB padded by each particle's
  radius, because one derived from particle centres is too small.
- Bevy does not propagate `RenderLayers` down a hierarchy, so each renderer
  copies its effect's layers when spawned; that is how the editor's offscreen
  preview stays out of the scene viewport.

| Shader | Path | Used by |
|---|---|---|
| `particle3d.wesl` | `embedded://renzora_particles/shaders/particle3d.wesl` | `ParticleMaterial3d` (and the GPU variant) |
| `particle2d.wesl` | `embedded://renzora_particles/shaders/particle2d.wesl` | `ParticleMaterial2d` |
| `particle_surface.wesl` | `embedded://renzora_particles/shaders/particle_surface.wesl` | Project materials on particles |

### Blending

3D takes every mode from Bevy's own pipeline key (`AlphaMode::Blend`, `Add`,
`Premultiplied`, `Multiply`, `AlphaToCoverage`), and the fragment shader
branches on the blend code to output what each pipeline expects (alpha 0 for
`Add`, premultiplied colour for `Multiply`). 2D has only `AlphaMode2d::Blend`,
so the other modes change the blend state in `specialize`, keyed through
`bind_group_data` so each variant gets its own pipeline. `AlphaToCoverage` is a
plain mask in 2D.

`Opaque`, `AlphaMask` and `AlphaToCoverage` write depth and draw in the opaque
and alpha-mask phases, so the depth buffer orders them and they never need a
sort. On a deferred camera they go through the G-buffer (the material's deferred
vertex and fragment shaders are the same file, packing the particle with Bevy's
`deferred_gbuffer_from_pbr_input`), so a solid particle is lit by the deferred
pass and seen by SSR, SSAO and Solari like any other surface. Every transparent
blend draws forward.

A renderer carries `NotShadowCaster` unless `casts_shadows` says otherwise, and
a `ParticleMotion` holding the playback rate its material's motion vectors last
saw, kept in step by `sync_motion_rate`.

### Ribbons

`facing: Ribbon` writes strips instead of quads into the same mesh, with the
same vertex layout and material. UVs run head to tail, so a procedural flame
licks back along the trail and a texture stretches down it.

| `Ribbon` field | Default | Meaning |
|---|---|---|
| `kind` | `Trail` | `Trail`: one strip per particle through its own last positions. `Connect`: one strip through the live particles in spawn order, oldest at the tail, dealt round-robin into `groups` strips. |
| `points` | `16` | `Trail`: positions kept per particle (the live one not counted), clamped to `MAX_TRAIL_POINTS` (64). |
| `min_distance` | `0.05` | `Trail`: metres (pixels in 2D) a particle must move before its next position is kept; 0 keeps one every step. |
| `groups` | `1` | `Connect` only: number of strips. |
| `tail_width` | `0.0` | Width at the tail as a fraction of the head's (the particle's size x). |
| `tail_alpha` | `0.0` | Alpha at the tail as a fraction of the head's. |
| `shape` | `Flat` | `Flat` or `Tube` (3D only). |
| `radial_segments` | `8` | Tube ring, 3 to 32. |

### Mesh particles

With `mesh` set (3D), each particle is a copy of that mesh instead of a quad,
written into the emitter's mesh with two extra vertex columns, and the vertex
shader turns and sizes each copy. A model template may have at most
`MAX_TEMPLATE_VERTICES` (65,536) vertices, and a GPU pool mesh at most
`MAX_GPU_POOL_VERTICES` (4 Mi); past that the pool draws only the particles that
fit and says so.

### Project materials

With `material_graph` enabled, a 3D emitter can wear a project `.material` on
quads, ribbons and meshes, on either backend (`render::surface`). The material
keeps its compiled fragment shader, texture slots and parameters, and with them
full PBR, IBL, fog and received shadows; what it cannot keep is its vertex
shader, which knows nothing of particles. So the particle wears an
`ExtendedMaterial<StandardMaterial, _>` of its own (`ParticleGraphMaterial`, or
`GpuParticleGraphMaterial` on the GPU backend) whose extension carries the
material's slots at the bindings the generated shader declares (100 to 118), the
particle uniform at 119 and, on the GPU, the pool at 120 and 121. Its vertex
shader is `particle_surface.wesl`, which expands quads, ribbons and mesh copies
exactly as `particle3d.wesl` does.

It is a separate extension type rather than a particle mode on the engine's
graph material because an extension's bind group layout belongs to its type:
the particle uniform and vertex-stage storage buffers would otherwise sit in the
layout of every graph material in the scene, and WebGL2, which has no vertex
storage buffers, could not build any of them.

Inside the material graph, the `input/particle_color`, `input/particle_age`,
`input/particle_random` and `input/particle_velocity` nodes read the particle;
see [Material Nodes Reference](/docs/r1-alpha9/rendering/material-nodes-reference).

The built-in look stays a plain `Material` rather than a default `.material` on
the same pipeline: its bind group is one uniform, one texture and a sampler (the
extended one carries all of `StandardMaterial` per emitter), its fragment shader
is shared with 2D, and additive output and soft-particle depth reads are things
the PBR fragment does not do.

## Lights

Particles themselves emit no light onto the scene, so an emitter can carry real
Bevy `PointLight`s whose colour and brightness follow its live particles. They
are hidden children of the effect, never saved.

| `ParticleLight` field | Default | Meaning |
|---|---|---|
| `mode` | `Off` | `Off`, `PerEmitter` (one light, average colour, summed brightness) or `BrightestN(n)` (one light per brightest particle, `n` clamped to 1..16) |
| `color` | white | Linear RGB tint over the particles' average colour |
| `intensity` | `50.0` | Lumens per fully bright particle (luminance 1, alpha 1); the light sums over live particles |
| `range` | `6.0` | Metres |
| `radius` | `0.1` | Light size in metres |
| `shadows` | `false` | A shadow map costs a cube render per light per frame |
| `smoothing` | `0.12` | Seconds to settle, so a fire spawning and killing particles every frame does not strobe |
| `flicker` | `0.0` | 0..1 noise dimming |
| `flicker_rate` | `6.0` | Hz |
| `offset` | `(0, 0, 0)` | `PerEmitter` only: light position in the entity's local space |

`light::aggregate` weights each particle by its colour's luminance times its
alpha. `LightRig` eases toward the targets and matches each light to the nearest
target frame to frame, so a `BrightestN` light follows a particle instead of
jumping to whichever is now third brightest. Everything runs on the
simulation's own clock: a paused effect's light holds still.

Solari ignores `PointLight`s, but `renzora_solari` stands every visible point
light in as an emissive sphere, so particle lights reach a Solari scene with
nothing done here. `MAX_PARTICLE_LIGHTS` (16) caps what a typo in an effect file
can cost.

## Keyed tracks and parameters

`VfxAsset::tracks` keys values over the effect's own time. They live in the
effect, not in an animation clip, because they are part of what the effect is:
a `.vfx` spawned by a script plays its keys with no animator anywhere.

A `ParamTrack` is `(emitter, target, keys)`. `ParamTarget` is one of:

- `Pin { node, pin }`: an inline input value. A wired pin is not overridden.
- `Enabled`: whether the emitter spawns. `Bool` keys that always step.
- `Burst`: each key spawns `Float(count)` particles at its time, every cycle.

A `ParamKey` is `(time, value, interp)` with `interp` one of `Linear` (default),
`Smooth` or `Step`.

The compiler is told which pins are keyed and lowers each to a parameter op
reading a slot instead of a constant. Every step, before any program runs, the
emitter fills its slots from the tracks. The program is never recompiled while
the effect plays, and the GPU reads the same slots as a small uniform array. The
init context reads slot values at the particle's birth and keeps them, while
spawn and update read the current time, so `simulate_to` replays tracks exactly.

An `input/parameter` node with a `name` property is the hook game code sets.
Values go through the `ParticleParams` component (four lanes per name), which
the runtime copies into the simulation every frame. A component rather than a
write into the running simulation, because the simulation is rebuilt on hot
reload and must not drop what the game set. A removed value lets the parameter
fall back to its keys or its inline value. `params::parameter_names` lists the
names an effect exposes.

## Runtime and scheduling

`ParticlesPlugin` registers `VfxAsset` and `VfxAssetLoader`, the components,
the built-in presets as embedded assets, the legacy loader, and the script
extension. `ParticleSystem` requires `ParticleAsset` (the runtime handle) and a
`PickProxy` with radius 0.3, which is what makes an effect clickable in the
viewport, since nothing about it can be hit by a mesh raycast.

Everything runs in `PostUpdate` in the `ParticleSystems` set, after
`TransformSystems::Propagate` and before `VisibilitySystems::CheckVisibility`:

1. `resolve_handles`: each `ParticleSystem`'s saved path becomes a handle, which
   is what brings a loaded scene's effects back.
2. `sync_instances`: compiles an effect when its asset is ready and again on hot
   reload, keeping the current time so an edit does not visibly restart a
   long-running effect.
3. `step_effects`: applies playback requests and advances by the scaled frame
   delta in this frame's `WindState`.
4. `scene::collide_with_scene` (exclusive, only while any effect exists),
   `update_lights` and `resolve_mesh_particles`, between the step and the mesh
   write.
5. `write_meshes`.

`sync_motion_rate` runs after the step, and `resolve_render_routes` after the
set, so a deferred material request is settled before extraction.

### Built-in effects

`presets::PRESETS` are embedded in the binary, so they exist in every build and
export without copying files:

| Name | Path |
|---|---|
| Campfire | `embedded://renzora_particles/presets/campfire.vfx` (`DEFAULT_EFFECT`) |
| Sparks Burst | `embedded://renzora_particles/presets/sparks.vfx` |
| Smoke | `embedded://renzora_particles/presets/smoke.vfx` |
| Confetti | `embedded://renzora_particles/presets/confetti.vfx` |
| Magic Sparkles | `embedded://renzora_particles/presets/sparkles.vfx` |
| Realistic Fire | `embedded://renzora_particles/presets/realistic_fire.vfx` |
| Water | `embedded://renzora_particles/presets/water.vfx` |
| Pouring Water | `embedded://renzora_particles/presets/water_pour.vfx` |
| Gas Fire | `embedded://renzora_particles/presets/gas_fire.vfx` |
| Gas Smoke | `embedded://renzora_particles/presets/gas_smoke.vfx` |
| Wind Dust | `embedded://renzora_particles/presets/wind_dust.vfx` |

New presets are appended, so existing indices stay stable.

## Using effects from Rust

A scene stores only `ParticleSystem { path }`. It requires `Transform`,
`Visibility` and `ParticlePlayback`, so spawning it alone plays the effect:

```rust
use bevy::prelude::*;
use renzora_particles_api::{OneShot, ParticleParams, ParticlePlayback, ParticleSystem};

fn spawn_explosion(mut commands: Commands) {
    commands.spawn((
        ParticleSystem::from_path("effects/explosion.vfx"),
        // Plays once, then despawns its entity.
        ParticlePlayback::one_shot(),
        Transform::from_xyz(0.0, 1.0, 0.0),
    ));
}

fn on_hit(mut effects: Query<(&mut ParticlePlayback, &mut ParticleParams)>) {
    for (mut playback, mut params) in &mut effects {
        playback.restart();
        playback.burst(30);
        // Every `input/parameter` node named "intensity", in every emitter.
        params.set_float("intensity", 2.0);
    }
}
```

| `ParticlePlayback` | |
|---|---|
| `state` | `PlayState::Playing` (default), `Paused` (frozen, particles stay) or `Stopped` (cleared) |
| `time_scale` | Multiplies the frame delta; default 1 |
| `one_shot` | What a non-looping effect does when finished: `Keep` (default), `Deactivate` or `Despawn` |
| `play()`, `pause()`, `stop()`, `restart()`, `burst(count)`, `seek(seconds)` | Requests the runtime takes on its next update; transient and never saved |
| `editor_clock` | Set by the editor's timeline to drive the effect's time without touching what the scene stores |

The queued requests are private fields, so `..default()` struct-update syntax
does not compile outside the API crate; build one with `default()` or
`one_shot()` and set the public fields. `ParticleStats` on the same entity
reports `alive`, `dropped` (since the last restart) and `time`.

To build an effect in memory instead of loading a file, add the `VfxAsset` to
`Assets<VfxAsset>` and spawn `renzora_particles::from_handle(handle)`, which
leaves the path empty.

`ParticleSystem`, `ParticlePlayback`, `PlayState` and `OneShot` keep the type
path `renzora_particles::component` even though they live in the API crate,
because saved scenes name them by it.

### Script extension

`script::ParticleScriptExtension` declares the `vfx_*` functions for language
backends (see [Script Extensions](/docs/r1-alpha9/scripting/script-extensions)):
`vfx_play`, `vfx_pause`, `vfx_stop`, `vfx_restart`, `vfx_burst(count)`,
`vfx_set_time_scale(scale)`, `vfx_set_param(name, value)`,
`vfx_set_param_vec3(name, value)`, `vfx_set_param_color(name, r, g, b, a)`,
`vfx_clear_param(name)`, `vfx_set_effect(effect)`, each with an `_on(entity, ...)`
form, and `vfx_spawn(effect, position)`, which plays an effect at a place and
removes it when it has finished.
Each fires a `ScriptAction` that `handle_script_actions` observes. A call acts on
the script's own entity when it has a `ParticlePlayback`, otherwise on its
direct children that do; the `_on` forms name the entity as the hierarchy shows
it. A [Rust script](/docs/r1-alpha9/scripting/rust-scripts) has `&mut World` and
uses the components above directly.

## Hot reload

The asset server reloads a changed `.vfx` and emits `AssetEvent::Modified`;
`sync_instances` rebuilds every instance from it while keeping its time. Because
a scene stores the path and never the effect, every entity using the file
follows the edit.

## Legacy `.particle` effects

Effects from the retired GPU particle integration are `.particle` files, and old
scenes carry its `HanabiEffect` component. Both still play, in the editor and in
an exported game:

- `legacy::ParticleFileLoader` claims `.particle` and converts it in memory
  (`convert::convert_text` / `convert_definition`) into the same `VfxAsset`.
  The user's file is read and never written, and a `ParticleSystem` may point at
  one directly.
- The scene loader falls back to a type's short name when its full path no longer
  resolves, so an old `renzora_hanabi::data::HanabiEffect` line deserializes into
  this crate's `HanabiEffect`, and an observer swaps it for a `ParticleSystem` the
  moment it is inserted. The next save writes the new component.

The conversion builds the graph the old fields describe, lays it out for the
graph view, and reports everything it could not carry over as a `Warning`, which
`convert::vfx_text` also writes as comments at the head of the `.vfx`. It lives
in the runtime crate rather than the editor because a game exported from a
project nobody reopened still holds `.particle` files, and this is the only
thing left that can play them.

The editor goes one step further and writes a `.vfx` beside each `.particle`
that has none when a project opens, so the effects become editable. For a whole
tree at once:

```sh
cargo run --profile dist -p renzora_particles_editor --example convert_particles -- <dir>
```

It skips any `.particle` whose `.vfx` already exists and exits non-zero if any
file failed.

## Effect library generator

```sh
cargo run --profile dist -p renzora_particles_editor --example make_effect_library -- <out_dir> [--force] [--only <category>]
```

Writes a curated library to `<out_dir>/<category>/<name>.vfx`. Every effect is
built through the public API, compiled with the real compiler and simulated on
the CPU for three seconds, once in calm air and once in a breeze. If any effect
fails (an emitter does not compile, goes NaN, never has live particles, drops a
spawn for lack of capacity, or does not survive a RON round trip), nothing at
all is written, so a library is never left half generated. An
existing file is skipped unless `--force` is given, and `--only` restricts the
run to one category.

## Tests

The crate's tests compile the WESL shaders against Bevy's shader libraries with
the material validator's compiler, validate every generated compute shader with
naga and measure the WGSL struct layouts against the Rust sizes, check that the
GPU library's hash and noise match the CPU's, and load an old scene line through the real scene parser. Run them
per crate:

```sh
cargo test --profile dist -p renzora_particles
```

The fluid solver's own tests need a GPU, and pass without running unless
`RENZORA_GPU_TESTS=1` is set. `fluid_frame_times` among them prints what a frame
costs at 20,000, 50,000 and 100,000 particles, and `liquid_frame_times` what the
surface costs at 1080p. Set `RENZORA_LIQUID_PICTURES` to a folder to have the
surface's tests, and the gas's, save what they drew there.
