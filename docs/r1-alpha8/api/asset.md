# Asset Loading API

By default a game loads each asset when something first needs it. This layer lets a game decide **when** instead: load everything the next level needs behind a loading screen with real progress, warm the next scene in the background, hold a scene switch until its assets are in, or load an area as the player approaches it. It is used by Rust scripts and plugins; Lua scripts reach the same operations through the `preload`, `load_start`, `load_progress`, `preload_scene` (and related) script functions. See [Saving and Loading](/docs/r1-alpha8/gameplay/saving) and [Asset Pipeline](/docs/r1-alpha8/engine-core/asset-pipeline).

**Crate:** `renzora_asset_api` · **Plugins and scripts:** `renzora::assets`

Nothing here loads anything by itself. You queue requests on the `AssetLoads` resource; the engine's loader applies them and writes progress back to the same resource. A game that never makes a group loads exactly as before.

## Load groups

A **load group** is a named set of asset paths that the engine loads when told to, reports progress on, and keeps in memory until it is unloaded. A path can be a file, a folder (`"art/sprites/"`, everything in it recursively), or a scene or prefab (`.bsn`, which stands for every asset it references).

| Name | Kind | What it is |
|---|---|---|
| `renzora::assets::AssetLoads` | resource | Ask for loading here, and read progress here. Methods below |
| `renzora::assets::LoadState` | enum | Where a group is: `Idle`, `Loading`, `Paused`, `Stopped`, `Ready`, `Activated`. `name()` gives the lowercase name scripts read (`"loading"`) |
| `renzora::assets::LoadProgress` | struct | How far a group has got (fields below). `fraction()` is 0 to 1; `is_ready()` is true once everything has loaded or failed |
| `renzora::assets::SceneActivation` | enum | When a scene load switches scenes: `WhenReady` (as soon as its assets are in) or `Manual` (only when you call `activate`) |
| `renzora::assets::LoadCommand` | enum | One queued request: `Create`, `Append(paths)`, `Start`, `Pause`, `Resume`, `Stop`, `Unload`, `Scene { path, activation }`, `Activate`. The methods on `AssetLoads` push these for you |

Requests are applied **at the start of the next frame**, so a group's state shows the change one frame after you ask. A group appears in `progress` the moment it is first named.

`AssetLoads` methods (each takes the group name first):

| Method | What it does |
|---|---|
| `create(name)` | Make an empty, idle group. Making one that exists does nothing |
| `append(name, &paths)` | Add paths, making the group if needed. Added to a group that is loading or ready, they start loading at once |
| `start(name)` | Start loading, or carry on with a stopped group |
| `pause(name)` / `resume(name)` | Request nothing new until resumed. Loads already under way finish |
| `stop(name)` | Let go of what has not finished. What has finished stays; `start` again loads the rest |
| `unload(name)` | Release everything the group holds and forget it. An asset the scene still uses stays loaded |
| `preload(name, &paths)` | `create`, `append` and `start` in one call |
| `load_scene(name, path, activation)` | Load a scene's assets as a group, then switch to the scene per `activation`. Starts at once |
| `activate(name)` | Switch to a `Manual` scene load's scene: now if its assets are in, otherwise the moment they are |
| `progress(name)` | `Option<&LoadProgress>` |
| `fraction(name)` | 0 to 1, or 0 for a group that does not exist |
| `is_ready(name)` | Whether the group has loaded (or failed) everything |
| `groups()` | Every group's name |

`AssetLoads` also has two public fields: `commands` (requests not yet applied, drained by the loader) and `progress` (`HashMap<String, LoadProgress>`, written by the loader).

`LoadProgress` fields:

- `state`: the `LoadState`.
- `total`, `loaded`, `failed`: asset counts. `total` grows while a scene's references are being found. A failed asset counts as done, so a missing file never holds a loading screen forever.
- `total_bytes`, `loaded_bytes`: sizes on disk, when known. `fraction()` uses bytes when it has them (a music track and an icon differ a lot), and counts otherwise.
- `current`: the asset most recently started, for "Loading: ..." text.
- `failures`: every failure so far, as (path, reason).
- `elapsed`: seconds spent loading, not counting time paused or stopped.

```rust
use renzora::bevy::prelude::*;
use renzora::assets::{AssetLoads, SceneActivation};
use renzora::ScriptCtx;

fn update(ctx: &mut ScriptCtx) {
    let Some(mut loads) = ctx.get_resource_mut::<AssetLoads>() else { return };

    // First frame: ask for the next level, but do not switch to it yet.
    if loads.progress("level2").is_none() {
        loads.load_scene("level2", "scenes/level2.bsn", SceneActivation::Manual);
        loads.preload("ui_sounds", &["audio/ui/"]);
        return;
    }

    let percent = loads.fraction("level2") * 100.0;
    info!("loading level 2: {percent:.0}%");
    if loads.is_ready("level2") {
        loads.activate("level2");
    }
}
```

## Loading by distance

Put a `LoadZone` on an entity and its group loads itself when a `LoadZoneTarget` (usually the player) comes within `radius`, and unloads once every target is beyond `unload_radius`. The gap between the two stops a player standing on the edge from loading and unloading every other frame. With no target in the world, the active camera is used. Zones work in games only; the editor loads what it shows.

| Name | Kind | What it is |
|---|---|---|
| `renzora::assets::LoadZone` | component | `group` (empty means a name made from the entity, so two zones never share a group by accident; give the same name to share one), `paths` (separated by commas, semicolons or new lines), `radius` (default 512), `unload_radius` (default 768) |
| `renzora::assets::LoadZoneTarget` | component | Marks what zones measure their distance to |

`LoadZone::path_list()` splits `paths` into a list. `LoadZone::effective_unload_radius()` is the radius actually used for unloading: `unload_radius`, or `radius * 1.25` if `unload_radius` is smaller than `radius`.

```rust
use renzora::bevy::prelude::*;
use renzora::assets::{LoadZone, LoadZoneTarget};

fn setup(mut commands: Commands) {
    commands.spawn((Name::new("Player"), LoadZoneTarget, Transform::default()));
    commands.spawn((
        Name::new("CaveDoor"),
        Transform::from_xyz(40.0, 0.0, 0.0),
        LoadZone {
            paths: "scenes/cave.bsn, audio/cave/".into(),
            radius: 30.0,
            unload_radius: 45.0,
            ..default()
        },
    ));
}
```

## Loading other kinds of asset

Most assets load through Bevy's asset server, which the loader drives itself. A plugin that owns a kind of asset the asset server does not (as audio does, decoding into its own cache) registers a handler for its file extensions, and load groups then load those files through it.

| Name | Kind | What it is |
|---|---|---|
| `renzora::assets::AssetKindHandler` | trait | `handles(ext) -> bool` (lowercase, no dot), `load(world, path) -> HandlerLoad` (load now and keep it until unloaded), `unload(world, path)`. Called at most once per frame, since a handler may load synchronously |
| `renzora::assets::HandlerLoad` | enum | What one load came to: `Loaded` or `Failed(reason)` |
| `renzora::assets::AssetKindHandlers` | resource | The registered handlers. `register(handler)` adds one; `for_extension(ext)` gives the index of the first that claims it. Field `0` is the list |

```rust
use renzora::bevy::prelude::*;
use renzora::assets::{AssetKindHandler, AssetKindHandlers, HandlerLoad};

struct VoxelHandler;

impl AssetKindHandler for VoxelHandler {
    fn handles(&self, ext: &str) -> bool { ext == "vox" }
    fn load(&self, _world: &mut World, path: &str) -> HandlerLoad {
        if path.is_empty() { HandlerLoad::Failed("no path".into()) } else { HandlerLoad::Loaded }
    }
    fn unload(&self, _world: &mut World, _path: &str) {}
}

fn register(app: &mut App) {
    app.world_mut()
        .get_resource_or_insert_with(AssetKindHandlers::default)
        .register(VoxelHandler);
}
```

## For script languages

| Name | Kind | What it is |
|---|---|---|
| `renzora::assets::LoadReadState` | component | A copy of every group's progress, kept on each scripted entity so script functions such as `load_progress(name)` can read it. Maps keyed by group name: `fraction`, `ready`, `state`, `loaded`, `total`, `failed`. `LoadReadState::from_loads(&loads)` builds one. Runtime only, never saved. Rust code reads `AssetLoads` instead |

## For engine crates

Depend on the layer directly, `renzora_asset_api = { path = "../api/renzora_asset_api" }`, and write `renzora_asset_api::AssetLoads`.
