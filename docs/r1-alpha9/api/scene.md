# Scene API

The scene layer is the shared vocabulary of a scene: the components and marker tags that more than one part of the engine reads, entity names and ids, prefabs and streaming, scene cameras, 2D sprite data, the 2D grid maths, the shape registry, and a byte loader for project files. Scripts and plugins use it to spawn, tag and find scene content.

**Crate:** `renzora_scene_api` · **Plugins and scripts:** at the root of `renzora`, plus the modules `renzora::prefab` and `renzora::grid`

Every type here is also reachable under `renzora::core::` (for example `renzora::core::SceneCamera`), and the modules as `renzora::core::components`, `renzora::core::entity_id`, `renzora::core::shapes` and `renzora::core::asset_bytes`. Older code uses those paths; new code should use the root.

## What gets saved

A scene file holds only entities that have a `Name`, and only components that are reflected with `Serialize`/`Deserialize`. Components below marked "not saved" are rebuilt at runtime or describe this moment only. Reflected types here keep the type path they were first saved with (`renzora::core::components::SceneCamera`), so a saved scene never loses them when the code moves. See [Scenes](/docs/r1-alpha9/engine-core/scenes).

## Names and identity

An entity's identity is its `Name`: unique in the scene and limited to `[a-z0-9_-]` (lowercase, no spaces). Keeping names lowercase is what lets a dotted path such as `player.Transform.translation` tell an entity (lowercase) from a component (PascalCase).

| Name | Kind | What it is |
|---|---|---|
| `renzora::sanitize_id` | function | Turns any text into the id charset: `"Player #2!"` becomes `"player_2"`, an empty string becomes `"entity"`, and a leading digit gets an `n_` prefix |
| `renzora::unique_id` | function | Returns the desired id if free, otherwise appends `_1`, `_2`, ... using your own "is this taken" closure. The input must already be sanitized |
| `renzora::unique_entity_name` | function | Sanitizes a name and makes it unique among every other entity's `Name` in the world. Pass the entity being named so its own current name does not count as a clash |
| `renzora::SceneEntityId` | component | A random `u64` that identifies the same entity across processes and loads. Assigned and saved when the scene is saved; `0` means "not assigned yet". `SceneEntityId::new_random()` makes one |
| `renzora::EntityGroup` | component | A many-to-one group label (`group: String`), like a CSS class. Not an identity: many entities can share it. UI markup's `<for group="...">` repeats over it |
| `renzora::BindName` | component | The name an entity had before the editor made it unique, so animation clips still bind bones by their original names. Not saved. `BindName::of(name, bind)` gives the name to bind by |

```rust
use renzora::bevy::prelude::*;
use renzora::{sanitize_id, unique_entity_name, unique_id};

fn spawn_named(world: &mut World) {
    let e = world.spawn(Transform::default()).id();
    let name = unique_entity_name(world, "Treasure Chest", e);
    world.entity_mut(e).insert(Name::new(name));
}

fn ids() {
    assert_eq!(sanitize_id("Player #2!"), "player_2");
    let taken = ["coin", "coin_1"];
    let id = unique_id("coin", |s| taken.contains(&s));
    assert_eq!(id, "coin_2");
}
```

## Saving, the hierarchy and selection

| Name | Kind | What it is |
|---|---|---|
| `renzora::Persistent` | component | The entity survives scene changes. Added to every entity of an autoload (global) scene; you may also add it by hand |
| `renzora::HideInHierarchy` | component | Keeps the entity and everything under it out of the Hierarchy panel and out of every scene save. The mark of editor chrome and helper entities |
| `renzora::EditorHidden` | component | Set by the Hierarchy's eye. Hidden while editing, and in the game only when the project setting `editor_hidden_in_game` asks for it. Saved. It never touches `Visibility` |
| `renzora::EditorLocked` | component | Locked from editing in the hierarchy |
| `renzora::EntityIcon` | component | A Phosphor icon name that overrides the icon the hierarchy and inspector derive from the entity's components. Empty or unknown names fall back. Saved |
| `renzora::EntityLabelColor` | component | `[r, g, b]` bytes for the entity's label colour in the hierarchy. Saved |
| `renzora::HierarchyOrder` | component | Sort order (`u32`, lower first) of root entities in the hierarchy. Saved, so the order on screen is the order on reload |
| `renzora::SiblingIndex` | component | A child's place among its siblings, written into the scene file only. The loader sorts children by it and then removes it; you will not see it on a live entity |
| `renzora::PickAsUnit` | component | A viewport click anywhere on this entity or its children selects this entity. Set from the hierarchy's right-click menu. Saved |
| `renzora::SelectionStop` | component | The same as `PickAsUnit`, but set by code for an entity whose children are its own machinery (a terrain's chunks). Not saved |
| `renzora::PickProxy` | component | Makes an entity with no mesh clickable: a sphere of `radius` around its position stands in for it (lights, particle systems) |
| `renzora::NoSelectionBounds` | component | Keeps this mesh out of the selection box, pivot and hover outline, for meshes whose bounds are not the object's shape |
| `renzora::AudioEmitting` | component | Present while a sound this entity owns is playing. Maintained by the audio system; the hierarchy shows a playing indicator. Not saved |

## Prefabs, scene instances and streaming

A prefab instance is an entity with a `SceneInstance`; the engine fills in its contents from the file on the next frame. In the editor the contents do not arrive on their own: there, whatever adds the instance (a drop, a menu) expands it.

| Name | Kind | What it is |
|---|---|---|
| `renzora::prefab::spawn_prefab` | function | `spawn_prefab(world, "prefabs/coin.bsn", transform) -> Entity`. Spawns an instance named after the file |
| `renzora::prefab::prefab_bundle` | function | The bundle `spawn_prefab` spawns (a `Name`, the transform, `Visibility` and a `SceneInstance`), for use with `Commands` |
| `renzora::SceneInstance` | component | The root of a nested-scene instance. `source` is the project-relative scene file. With `streamed: true` the contents load only while the camera is within `load_radius` (default 150) and unload past `unload_radius` (default 200) in a running game; edit mode keeps them loaded |
| `renzora::WorldPartition` | component | Splits a scene into square cells on the ground plane that load and unload around the camera. One per scene. Fields: `cell_size` (1000), `load_radius` (1500), `unload_radius` (2000), `stream_in_editor`, `editor_load_all`. Helpers: `cell_of(position)`, `cell_center(cell)`, `effective_unload_radius()` |
| `renzora::PartitionCell` | component | Marks a streamed `SceneInstance` as cell `x`, `z` of the partition. `has_hlod` says a distant stand-in exists. `PartitionCell::new(x, z)`, `coord()`, and `PartitionCell::hlod_path(cell_source)` |
| `renzora::PartitionCellPinned` | component | Keeps a cell loaded in the editor however far the camera is. Editor state, not saved |
| `renzora::StreamedContent` | component | On every entity a stream spawned. Not saved. Caches use it to let streamed content release its assets |
| `renzora::SceneArriving` | component | On a scripted entity whose scene is still streaming in. Its scripts, in any language, wait until it is gone. Not saved |
| `renzora::SceneArrivalSet` | system set | The systems in `Update` that bring a requested or streamed scene into the world. Order after it, and before scripts, what builds something out of a scene's data |

```rust
use renzora::bevy::prelude::*;
use renzora::prefab::{prefab_bundle, spawn_prefab};

fn prefabs(world: &mut World) {
    let coin = spawn_prefab(world, "prefabs/coin.bsn", Transform::from_xyz(0.0, 1.0, 0.0));
}

fn prefabs_in_commands(mut commands: Commands) {
    commands.spawn(prefab_bundle("prefabs/coin.bsn", Transform::default()));
}
```

See [Large Worlds](/docs/r1-alpha9/world/large-worlds) for partitions and streaming.

## Scene cameras

`Camera3d` is not saved, so a scene camera carries saved markers that recreate it on load. See [Camera](/docs/r1-alpha9/rendering/camera).

| Name | Kind | What it is |
|---|---|---|
| `renzora::SceneCamera` | component | Marks a scene camera so it is recreated on load |
| `renzora::DefaultCamera` | component | The camera the game uses in preview and play mode |
| `renzora::UiViewCamera` | component | A scene camera drawing into the UI (a `<camera_view>`). It stays on beside the game's camera and is never taken for the game's view. The UI adds it to the camera it shows; not saved |
| `renzora::SceneCameraOrbit` | component | The editor's orbit view (`focus`, `distance`, `yaw`, `pitch`, `orthographic`), saved on the scene camera so a scene reopens on the same view |
| `renzora::CameraPresets` | component | A list of named camera poses (`presets: Vec<CameraPreset>`). `get(name)` finds the first match. Scripts jump to one with `goto_camera_preset("name")` |
| `renzora::CameraPreset` | struct | One pose: `name`, `translation`, `rotation`. `CameraPreset::from_transform(name, &transform)` and `to_transform()` |
| `renzora::CameraRenderResolution` | component | Renders this camera at a fraction of the display size and upscales. Absent means full resolution |
| `renzora::viewport_types::RenderResolution` | enum | `Full`, `Half`, `Quarter`. `scale()` gives 1.0, 0.5 or 0.25; `label()`, `from_label()`, `ALL` |
| `renzora::FollowNode` | component | Copies position and rotation (not scale) from the entity whose `Name` matches `target` after `sanitize_id`. Made for imported fly-through cameras |
| `renzora::IMPORTED_CAMERA_EXTRAS_KEY` | constant | `"renzora_camera"`, the glTF node extras key that marks an imported camera's view node |
| `renzora::CameraEffectsSeeded` | component | One-shot marker: the camera's default image effects have been added already, so a reload does not add them again |
| `renzora::IsolatedCamera` | component | Keeps a camera out of scene-wide effects (sky, post-processing) |
| `renzora::ReflectionCamera` | component | A camera rendering a mirror's reflection for another camera. Editor overlays that must not appear inside reflections check for it |
| `renzora::CameraExposureState` | resource | `ev100`: the live scene exposure from auto-exposure, `0.0` until the first reading |
| `renzora::EffectRouting` | resource | For each rendering camera, the entities whose effect settings apply to it (`routes: Vec<(camera, sources)>`). For each setting type the first source that has it wins |

```rust
use renzora::bevy::prelude::*;
use renzora::{CameraPresets, SceneCamera};

fn camera_presets(mut cameras: Query<(&CameraPresets, &mut Transform), With<SceneCamera>>) {
    for (presets, mut transform) in &mut cameras {
        if let Some(p) = presets.get("overview") {
            *transform = p.to_transform();
        }
    }
}
```

## 2D sprites and draw order

Bevy's `Sprite` is not saved, so each part of it a user can change has a saved mirror here that the engine copies back onto the `Sprite`. See [2D](/docs/r1-alpha9/world/2d) and [Tilemaps](/docs/r1-alpha9/world/tilemaps).

| Name | Kind | What it is |
|---|---|---|
| `renzora::Node2d` | component | Marks a 2D scene node, so the editor switches to 2D view when it is selected |
| `renzora::SpriteImagePath` | component | The project-relative path of the sprite's image, reloaded on scene load |
| `renzora::SpriteCustomSize` | component | The saved `Sprite::custom_size` of a resized sprite |
| `renzora::SpriteLook` | component | Saved flip, tint and fill: `flip_x`, `flip_y`, `tint` (sRGB 0..1), `mode`, `slice_border` (nine-slice inset in pixels), `tile_scale` |
| `renzora::SpriteDrawMode` | enum | `Stretch` (default), `NineSlice`, `Tile` |
| `renzora::SpriteSheet` | component | Shows one cell of a grid-sliced sheet: `hframes`, `vframes`, `frame` (row-major, wraps). Animate `frame` for a flipbook |
| `renzora::SpriteAtlasRegion` | component | A `w` by `h` block of atlas cells starting at `col`, `row`, with `tile_px` per cell, drawn as one sprite. Use one of this or `SpriteSheet`, not both |
| `renzora::YSort` | component | Sorts this sprite among its siblings by height on screen, so lower sprites draw in front. `offset` moves the sort point (negative for a tall sprite's base). `z_base` no longer affects drawing |
| `renzora::DrawOrder2d` | component | The computed back-to-front order (`f32`) the 2D renderer and picker use. Worked out every frame from the hierarchy; not saved |
| `renzora::PickBounds2d` | component | Pick box (`half_extents`, `offset`) for a 2D entity with no sprite. Not saved |
| `renzora::PickOutline2d` | component | Filled outline, in the entity's local frame, that the 2D picker hits like a sprite's pixels and orders by draw order. Not saved |
| `renzora::PaintedTile` | component | Marks a sprite the tilemap painter owns. Not saved |

## 2D grid maths

`renzora::grid` answers "which cell is this point in" and "where is this cell" for square, isometric and hexagonal grids, the same answers the tilemap and the 2D viewport use. Positions are local to whatever owns the grid.

| Name | Kind | What it is |
|---|---|---|
| `renzora::grid::GridShape` | enum | `Square` (default), `Isometric` (2:1 diamonds), `HexPointy`, `HexFlat`. `is_hex()`, `default_height(width)` |
| `renzora::grid::TileGrid` | struct | `shape` and `cell` size. Build with `TileGrid::square(size)`, `TileGrid::isometric(w, h)` or `TileGrid::new(shape, w, h)` (height 0 uses the shape's usual height) |

`TileGrid` methods: `cell_at(point)`, `cell_center(cell)`, `cell_bottom(cell)` (where a standing sprite rests), `cell_polygon(cell)`, `neighbours(cell)` (four, or six on a hex grid), `corner(c)` and `to_cell_space(p)` (lattice position and its inverse), `region_edges(min, max)`, `grid_edges(min, max)`, `cell_outline(min, max)`, `snap(point, half_steps)` and `is_valid()`.

When the `grid` feature is on, `renzora::grid` also holds the render layer's infinite ground grid types; both live under the one module.

```rust
use renzora::bevy::prelude::*;
use renzora::grid::{GridShape, TileGrid};

fn mouse_to_tile(cursor_world: Vec2) -> IVec2 {
    let grid = TileGrid::isometric(32.0, 16.0);
    let cell = grid.cell_at(cursor_world);
    let centre = grid.cell_center(cell);
    cell
}
```

## Shapes, meshes and models

`Mesh3d` handles are not saved either. A built-in shape saves its id, a model saves its file path, and edited geometry saves itself. See [Models](/docs/r1-alpha9/world/models).

| Name | Kind | What it is |
|---|---|---|
| `renzora::ShapeRegistry` | resource | Every built-in shape, keyed by id. `register(entry)` (duplicate ids are ignored), `get(id)`, `get_mut(id)`, `iter()`, `create_mesh(id, &mut meshes)` |
| `renzora::ShapeEntry` | struct | One shape: `id`, `name`, `icon`, `category`, `create_mesh` (a `fn(&mut Assets<Mesh>) -> Handle<Mesh>`), `default_color` |
| `renzora::MeshPrimitive` | component | The shape id a mesh was made from, so it can be rebuilt on load. Must match a registered shape |
| `renzora::MeshColor` | component | The saved base colour for a shape's material |
| `renzora::MakeBendable` | message | Asks the editor to turn a library shape into a model with `segments` bones. Only the editor answers it |
| `renzora::MeshInstanceData` | component | An imported model: `model_path` is the project-relative `.glb`/`.gltf`. The loaded scene is a child |
| `renzora::MeshLod` | component | Distance LOD bands for a model: `enabled`, `distances` (default 40, 100, 220), `crossfade` (5), `cull_distance` (0 means never) |
| `renzora::StandardGeometry` | component | Keeps a model (and everything under it) as ordinary geometry instead of virtual geometry |
| `renzora::EditedMesh` | component | Geometry edited in the mesh editor, saved as flat arrays (`positions`, `normals`, `uvs`, `indices`). Wins over `MeshPrimitive` and `MeshInstanceData` on load. `from_mesh(&mesh)` and `to_mesh()` |
| `renzora::EditedMeshApplied` | component | Marks that the live mesh already reflects its `EditedMesh`. Not saved |
| `renzora::GaussianSplat` | component | A Gaussian-splat cloud: `source` path, `opacity`, `splat_scale`. Inert data until a splat renderer plugin is installed, and still saved |

```rust
use renzora::bevy::prelude::*;
use renzora::ShapeRegistry;

fn shapes_example(registry: Res<ShapeRegistry>, mut meshes: ResMut<Assets<Mesh>>) {
    if let Some(handle) = registry.create_mesh("cube", &mut meshes) {}
}
```

## Asset moves, imports and shader recompiles

These are observer events (`#[derive(Event)]`): watch them with an observer taking `On<...>`.

| Name | Kind | What it is |
|---|---|---|
| `renzora::AssetPathChanged` | event | A file or folder in the project was renamed or moved: `old`, `new`, `is_dir`. `rewrite(path)` returns the new form of a stored path that pointed at the moved item; `rewrite_text(text)` rewrites every quoted reference in a file's text |
| `renzora::PbrMaterialExtracted` | event | A model importer pulled a PBR material out of a file and wants it written as a `.material`. Carries colours, factors, texture paths, `advanced`, `alpha_mode`, `alpha_cutoff`, `double_sided` |
| `renzora::PbrAdvanced` | struct | Extended PBR channels (clearcoat, transmission, thickness, ior, attenuation, anisotropy, reflectance, unlit) with glTF defaults. `is_default()`, `rewrite_textures(f)` |
| `renzora::PbrAlphaMode` | enum | `Opaque` (default), `Mask`, `Blend`. Also used by [`MaterialAlphaOverride`](/docs/r1-alpha9/api/material) |
| `renzora::ShaderCompileRequested` | event | Asks the shader system to recompile the shader at `path` (absolute) and everything using it. Sent by the code editor's Compile button |

```rust
use renzora::bevy::prelude::*;
use renzora::{AssetPathChanged, SpriteImagePath};

fn follow_renames(event: On<AssetPathChanged>, mut sprites: Query<&mut SpriteImagePath>) {
    for mut path in &mut sprites {
        if let Some(new) = event.rewrite(&path.0) {
            path.0 = new;
        }
    }
}
```

## Editor viewport cameras and redraw

The editor's own cameras. A game never has these; editor plugins use them to find the camera the user is looking through.

| Name | Kind | What it is |
|---|---|---|
| `renzora::EditorCamera` | component | The 3D editor camera of the focused viewport. Hidden from the hierarchy |
| `renzora::EditorCamera2d` | component | The 2D editor camera of the focused viewport, active only in 2D view |
| `renzora::ViewportCamera` | component | The 3D editor camera of viewport slot `.0` (0 to 3) |
| `renzora::ViewportCamera2d` | component | The 2D editor camera of viewport slot `.0` |
| `renzora::ViewportOverlayCamera` | component | The camera that draws slot `.0`'s gizmos and selection box over the scene. Leave it out of anything you add to every `Camera3d` |
| `renzora::PrimaryViewportCamera` | component | Slot 0's camera, which never moves off slot 0 |
| `renzora::FallbackCameraLook` | component | On the hidden entity whose picture settings the viewport uses while the scene has no 3D camera |
| `renzora::ViewportRedrawIdle` | component | On a viewport camera switched off only because nothing changed, not because its panel closed |
| `renzora::ViewportRedrawDemand` | resource | Asks the viewport to keep rendering: `continuous: Option<&'static str>` (render every frame, with a reason) and `settle_frames` (frames to render after each change) |
| `renzora::ViewportRedrawExempt` | component | Changes to this entity do not wake the idle viewport. For things that animate on their own every frame |

See [Viewport API](/docs/r1-alpha9/api/viewport) for the viewport's settings and slots.

## Rendering order, probes, VR and world-space UI

| Name | Kind | What it is |
|---|---|---|
| `renzora::RenderPhase` | system set | Where a render pass slots into the frame: `Gi` (before temporal AA), `HdrPost`, `LdrPost` (after tonemapping), `Overlay` (after AA). Join with `.in_set(RenderPhase::HdrPost)` |
| `renzora::ReflectionProbeSource` | component | A reflection probe's source image (`path`, equirect HDR or a cube file) and `intensity`. The engine builds the GPU cube from it once it is valid |
| `renzora::VrPlayState` | resource | Editor and XR handshake: `requested` (the editor wants a headset session) and `active` (it is running). Absent when no OpenXR runtime was found |
| `renzora::WorldUiPointers` | resource | Every device pointing into world-space UI this frame. Each producer owns fixed ids (0 and 1 for VR wands, 2 for the mouse) and removes only its own before pushing |
| `renzora::WorldUiPointerRay` | struct | One pointer: `id`, `ray` (a `Ray3d`), `trigger` (0..1 analog press) |
| `renzora::WorldUiPointerSet` | system set | `Publish` (producers) runs before `Consume` |

## Reading project files

Some systems load files without Bevy's `AssetServer` (audio, particle effects). These two functions read a project file by its project-relative path, from loose files in the editor or from the packed archive in an exported game.

| Name | Kind | What it is |
|---|---|---|
| `renzora::load_asset_bytes` | function | `load_asset_bytes("data/levels.json") -> Option<Vec<u8>>`. `None` if no loader is installed or the file is missing |
| `renzora::set_asset_byte_loader` | function | Installs the loader. The engine does this once at startup; plugins do not need to |

```rust
use renzora::load_asset_bytes;

fn read_bytes() {
    if let Some(bytes) = load_asset_bytes("data/levels.json") {}
}
```

## For engine crates

Engine crates depend on the layer directly, `renzora_scene_api = { path = "../api/renzora_scene_api" }`, and write `renzora_scene_api::SceneCamera`, `renzora_scene_api::grid::TileGrid`, `renzora_scene_api::prefab::spawn_prefab` and `renzora_scene_api::RenderResolution`. A new reflected type added here takes this crate's own type path; never change the `#[type_path]` of an existing one, or scenes already saved with it stop loading.

Every path on this page is compiled by `crates/shared/renzora_sdk/tests/api_scene.rs`.
