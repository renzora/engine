# Render API

The render layer is the shared vocabulary of rendering: the GPU capability flags the engine decides at startup, the markers that say which kind of lighting a camera uses, the contracts between materials, geometry and the ray tracer, auto-exposure, shader-file post effects, the blockout grid texture, the ground grid, and the render-pass framework a plugin uses to add a pass of its own. Scripts use it to add post effects or tune exposure; plugin authors use it to fit their rendering in with the engine's.

**Crate:** `renzora_render_api` · **Plugins and scripts:** at the root of `renzora` (`renzora::SolariLit`, `renzora::PostEffects`, ...), plus the modules `renzora::postprocess` and `renzora::grid`

Every root item is also reachable through its module: `renzora::gi`, `renzora::auto_exposure`, `renzora::post_effects`, `renzora::blockout_grid` and `renzora::environment_suppressed`. The last two are also under `renzora::core`. `renzora::gi` holds this layer's ray tracing vocabulary together with all of [Solari's settings](/docs/r1-alpha9/api/solari), so either half can be reached through it.

Some parts are compiled only when the build turns a feature of this layer on:

| Feature | What it adds |
|---|---|
| `postprocess` | The `renzora::postprocess` module (render phases and custom passes) |
| `grid` | `InfiniteGrid` and `InfiniteGridSettings` in `renzora::grid` |
| `render_3d` | `TracedStandIn` and `SolariShadedTransparent` (they are built on the 3D material) |
| `antialiasing` | Orders the render phases against anti-aliasing; adds no names |

Desktop and editor builds turn all four on, through the engine's rendering crates, so a native plugin or Rust script there sees everything on this page. A plugin compiled into a lean export can ask for one with the same feature name on its `renzora` dependency (`features = ["postprocess"]`).

## GPU and lighting markers

| Name | Kind | What it is |
|---|---|---|
| `renzora::GpuRaytracing` | resource | `enabled`: whether the GPU can ray trace. Decided once at startup, before any plugin builds; Solari stays off when it is false |
| `renzora::GpuIsIntegrated` | resource | `yes`: whether the GPU is integrated (or a software fallback) rather than a discrete card. Only a hint, for suggesting a lower graphics quality tier; nothing changes on its own |
| `renzora::SolariLit` | component | On a camera that Solari is lighting right now, added and removed by the Solari plugin. Never on a camera where ray tracing fell back. Use it to stand aside for Solari, as SSAO does |
| `renzora::ReflectsParticles` | component | On a `SolariLit` camera whose reflections show particles, added and removed by the Solari plugin from `SolariGi::particle_reflections` |
| `renzora::SsilLit` | component | On a camera drawing screen-space indirect lighting right now |

```rust
use bevy::prelude::*;
use renzora::{GpuRaytracing, SolariLit};

fn ray_traced_cameras(gpu: Option<Res<GpuRaytracing>>, cameras: Query<Entity, (With<Camera>, With<SolariLit>)>) {
    if gpu.is_some_and(|g| g.enabled) {
        info!("{} cameras are ray traced", cameras.iter().count());
    }
}
```

## Contracts with the ray tracer

The ray tracer can only trace meshes that use the standard material, and only the geometry in `Mesh3d`. These types let a material crate or a geometry crate hand it something it can trace without either side depending on the other. They matter to plugin authors who draw meshes in unusual ways.

| Name | Kind | What it is |
|---|---|---|
| `renzora::TracedStandIn` | component | `TracedStandIn(Handle<StandardMaterial>)`: a plain material standing in for a mesh's real one (such as a node-graph material) when the mesh is traced. Needs `render_3d` |
| `renzora::TracedAtRest` | component | Beside a `TracedStandIn`, on a mesh whose material moves its vertices (wind): it is traced where it stands at rest, and `SolariGi::trace_swaying` can leave it out |
| `renzora::TracedStandInsWanted` | resource | Present while a ray tracer wants stand-ins kept. Only maintain `TracedStandIn` while it exists |
| `renzora::SolariShadedTransparent` | component | On a see-through mesh the ray tracer lights itself; while it is on, the mesh is taken out of the ordinary mesh passes so it is not drawn twice. Inserted and removed by the Solari plugin. Needs `render_3d` |
| `renzora::TracedGeometry` | component | `TracedGeometry(Option<Handle<Mesh>>)`: on a mesh whose `Mesh3d` is only a coarse copy, the full-detail mesh to trace instead. `None` tells the ray tracer to leave the mesh out |
| `renzora::TracedGeometryWanted` | resource | Present while a ray tracer wants `TracedGeometry` filled in, so full-detail meshes are only built while something traces them |

## Drawn meshes

| Name | Kind | What it is |
|---|---|---|
| `renzora::DrawnMeshes` | resource | How many of the scene's meshes the camera really drew. Set `wanted` to have it kept up to date |

Fields: `wanted`, `total` (every mesh in the scene), `drawn`, and for virtual geometry `clusters_drawn` and `clusters_hidden` (in view, but behind something nearer). A virtual geometry mesh counts as drawn when any part of it was; an ordinary mesh when it is in the camera's view. The figures are those of the camera covering the most pixels, a few times a second. The resource is absent from a build without virtual geometry.

```rust
use renzora::{DrawnMeshes, ScriptCtx};

fn show_meshes(ctx: &mut ScriptCtx) {
    if let Some(mut meshes) = ctx.world().get_resource_mut::<DrawnMeshes>() {
        meshes.wanted = true;
        renzora::console_log::console_info("Meshes", format!("{} of {} drawn", meshes.drawn, meshes.total));
    }
}
```

## Virtual geometry settings

| Name | Kind | What it is |
|---|---|---|
| `renzora::VirtualGeometrySettings` | resource | How virtual geometry is drawn. Read every frame, so a change shows at once |
| `renzora::DEFAULT_BUDGET_MB` | constant | `512`, the memory budget when the project sets none |

Fields: `enabled` (off draws every model the ordinary way), `lod_error_pixels` (how far a simpler version of a model may be off, in pixels; 1 cannot be seen, more is faster and coarser), `budget_mb`, and `occlusion` (leave out what stands behind something nearer; it never changes the picture). `enabled` and `budget_mb` start as the project's `[rendering]` settings. The resource is absent from a build without virtual geometry.

```rust
use renzora::{ScriptCtx, VirtualGeometrySettings};

fn coarser_models(ctx: &mut ScriptCtx) {
    if let Some(mut settings) = ctx.world().get_resource_mut::<VirtualGeometrySettings>() {
        settings.lod_error_pixels = 2.0;
    }
}
```

## Auto exposure

| Name | Kind | What it is |
|---|---|---|
| `renzora::AutoExposureSettings` | component | How the camera adapts its exposure to the scene's brightness. On by default |

Fields: `enabled`, `speed_brighten` and `speed_darken` (F-stops a second), `range_min` and `range_max` (the EV range metering may reach, default -10 to 16), `filter_low` and `filter_high` (the darkest and brightest fractions of the image left out of metering, default 0.10 and 0.90), `exponential_transition_distance` (the small-change band, in F-stops, that eases smoothly), `keep_dark_strength` (0 lifts night scenes to mid grey, 1 keeps night as dark as metered; default 0.55) and `keep_dark_pivot_ev` (the metered EV below which keeping dark starts; default 2).

```rust
use renzora::{AutoExposureSettings, ScriptCtx};

fn darker_nights(ctx: &mut ScriptCtx) {
    let mut cameras = ctx.world().query::<&mut AutoExposureSettings>();
    for mut exposure in cameras.iter_mut(ctx.world()) {
        exposure.keep_dark_strength = 0.8;
    }
}
```

## Post effects

A post effect is a `.wesl` shader file that declares its own sliders (see [Post-Processing Effects](/docs/r1-alpha9/extending/post-processing)). `PostEffects` is the ordered list of them on a camera, or on the World Environment to apply to every camera. Each effect reads what the one before it wrote.

| Name | Kind | What it is |
|---|---|---|
| `renzora::PostEffects` | component | `effects`, the list in order. `push(shader)` appends one. Saved in scenes |
| `renzora::PostEffect` | struct | One effect: `shader` (asset path), `enabled`, and `values` (the sliders set so far). `PostEffect::new(shader)`, `value(name)`, `set_value(name, value)` |
| `renzora::PostEffectValue` | struct | One slider by `name` with its `value`. A slider with no entry uses the default its shader declares |
| `renzora::is_effect_source` | function | Whether shader text is a post effect (it has the `// @effect` header) |
| `renzora::is_effect_file` | function | The same for a `.wesl` or `.wgsl` file on disk |

Slider values are stored by name, so editing the shader (adding, removing or reordering fields) keeps every value that still has a field to go to.

```rust
use renzora::{PostEffects, ScriptCtx};

fn add_crt(ctx: &mut ScriptCtx) {
    if let Some(mut post) = ctx.get_mut::<PostEffects>() {
        post.push("shaders/crt.wesl");
        if let Some(crt) = post.effects.last_mut() {
            crt.set_value("curvature", 0.25);
        }
    }
}
```

## Viewport environment

| Name | Kind | What it is |
|---|---|---|
| `renzora::EnvironmentSuppressed` | resource | `active`: hide the skybox and atmosphere (the Wireframe and Solid viewport modes set it), and `clear`: the colour the camera clears to instead. Default is not suppressed |

A sky that rebuilds itself every frame cannot be removed by taking its components away; setting this is how anything asks every sky to stand down.

## Blockout grid

The checker texture a primitive wears before it has a material: generated at startup, with one cell per 25 cm and a heavier line every metre.

| Name | Kind | What it is |
|---|---|---|
| `renzora::GridTexture` | resource | Handles to the generated `color` and `normal` images. Absent in builds with no image assets (a headless server), so read it as optional |
| `renzora::GRID_CELLS` | constant | `4`: cells per texture repeat, which is also cells per metre |
| `renzora::build_grid_image` | function | Bakes the colour image, mips included |
| `renzora::build_grid_normal_image` | function | Bakes the matching normal map of the line grooves |

```rust
use bevy::prelude::*;
use renzora::GridTexture;

fn blockout_material(grid: Option<Res<GridTexture>>, mut materials: ResMut<Assets<StandardMaterial>>) -> Option<Handle<StandardMaterial>> {
    let grid = grid?;
    Some(materials.add(StandardMaterial {
        base_color: Color::srgb(0.9, 0.5, 0.2),
        base_color_texture: Some(grid.color.clone()),
        normal_map_texture: Some(grid.normal.clone()),
        ..default()
    }))
}
```

## Ground grid

The infinite ground plane under a scene, fading out with distance. Spawn an `InfiniteGrid` and the engine's grid renderer draws it; a plugin can put one under its own preview. Needs the `grid` feature.

| Name | Kind | What it is |
|---|---|---|
| `renzora::grid::InfiniteGrid` | component | Marks the grid entity. Brings its settings, `Transform` and `Visibility` with it |
| `renzora::grid::InfiniteGridSettings` | component | `x_axis_color`, `z_axis_color`, `minor_line_color`, `major_line_color` (every tenth line), `fadeout_distance`, `dot_fadeout_strength`, `scale` (smaller spreads the lines further apart). On the grid entity or on a camera that sees it |

`renzora::grid` also holds the 2D tile grid maths of the scene layer, which needs no feature.

```rust
use bevy::prelude::*;
use renzora::grid::{InfiniteGrid, InfiniteGridSettings};

fn ground(mut commands: Commands) {
    commands.spawn((InfiniteGrid, InfiniteGridSettings { fadeout_distance: 40.0, ..default() }));
}
```

## Custom render passes

`renzora::postprocess` is for plugins that record their own GPU work: a bloom, a reflection pass, an overlay. A pass picks a phase and an order inside it; the engine runs every pass of a phase in order, once per camera view, at a fixed point relative to tonemapping and anti-aliasing. Needs the `postprocess` feature. A single fullscreen effect does not need any of this: write it as an [effect file](/docs/r1-alpha9/extending/post-processing).

| Name | Kind | What it is |
|---|---|---|
| `renzora::postprocess::RenderPass` | trait | Your pass: `run(&self, world, render_context, view_target, view_entity)`, called in the render world once per view. Read your GPU resources from `world`, record on `render_context`, read and write the image through `view_target`, and return early for views without your component |
| `renzora::postprocess::RenderPhase` | enum | Where a pass runs: `Gi` (HDR, before temporal anti-aliasing), `HdrPost` (HDR, after it), `LdrPost` (after tonemapping), `Overlay` (last, after anti-aliasing). 2D cameras run only `LdrPost` and `Overlay`. Also at `renzora::RenderPhase` |
| `renzora::postprocess::RenderCompositionAppExt` | trait | `add_render_pass(id, phase, order, pass)` on the render sub-app. Lower `order` runs first |
| `renzora::postprocess::PostProcessCorePlugin` | plugin | Installs the dispatchers that run registered passes. Add it if you register passes, or nothing runs them; adding it twice is harmless |
| `renzora::postprocess::RenderComposition` | resource | The render world's list of passes, sorted by phase and order. `add_pass`, `add`, and `passes()` to read them |
| `renzora::postprocess::RenderPassEntry` | struct | One registered pass: `id`, `phase`, `order`, `enabled` |

```rust
use bevy::prelude::*;
use bevy::render::{renderer::RenderContext, view::ViewTarget, RenderApp};
use renzora::postprocess::{PostProcessCorePlugin, RenderCompositionAppExt, RenderPass, RenderPhase};

struct GlowPass;

impl RenderPass for GlowPass {
    fn run(&self, world: &World, render_context: &mut RenderContext, view_target: &ViewTarget, view_entity: Entity) {
        // Record GPU work for this view.
    }
}

fn install(app: &mut App) {
    app.add_plugins(PostProcessCorePlugin);
    app.sub_app_mut(RenderApp).add_render_pass("my_plugin.glow", RenderPhase::HdrPost, 0.0, GlowPass);
}
```

## Shared crates for GPU code

A native plugin must use the engine's own copies of these two crates, because Bevy's GPU and render-phase APIs name their types and a plugin's own copy would be a different type.

| Name | Kind | What it is |
|---|---|---|
| `renzora::bytemuck` | crate | For GPU buffer data. Point the derives at it with `#[bytemuck(crate = "renzora::bytemuck")]` |
| `renzora::indexmap` | crate | For a sorted render phase, whose sort method takes an `IndexMap` |

```rust
use renzora::bytemuck;

#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
#[bytemuck(crate = "renzora::bytemuck")]
#[repr(C)]
struct GlowUniform {
    strength: f32,
    radius: f32,
}
```

## For engine crates

Engine crates depend on the layer directly, `renzora_render_api = { path = "../api/renzora_render_api" }`, turning on the features they use (`features = ["postprocess"]`), and write `renzora_render_api::SolariLit`, `renzora_render_api::postprocess::RenderPass` and so on. See [The renzora Namespace](/docs/r1-alpha9/api/namespace).
