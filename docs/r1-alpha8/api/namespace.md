# The `renzora` Namespace

Everything the engine offers your code is reached through one name, `renzora`. A Rust script and a native plugin both write `use renzora::...`, and both see the same set of names. This page maps that namespace: what lives where, and the path to write for it.

Script functions for other languages (such as Lua) are listed on [Script Functions](/docs/r1-alpha8/api/script-functions).

## Every API

Each part of the engine has its own reference page, listing every name it offers and the path to import it by.

| API | Reach it as | What it covers |
|---|---|---|
| [Scripting](/docs/r1-alpha8/api/scripting) | root | `ScriptCtx`, hooks, input actions, script variables, declaring script functions |
| [Scene](/docs/r1-alpha8/api/scene) | root, `renzora::prefab`, `renzora::grid` | Shared components and scene markers, entity names, shapes, prefabs |
| [Project](/docs/r1-alpha8/api/project) | root, `renzora::settings_path` | The open project, every `project.toml` setting, play mode, file changes |
| [Asset Loading](/docs/r1-alpha8/api/asset) | `renzora::assets` | Background loading, progress, scene loads |
| [Saved Games](/docs/r1-alpha8/api/save) | `renzora::save` | Named values and save slots |
| [Physics](/docs/r1-alpha8/api/physics) | `renzora::physics`, `vehicle`, `scene_query`, `slide` | Bodies, colliders, contacts, queries, vehicles |
| [Animation](/docs/r1-alpha8/api/animation) | root | `.anim` clips, property keyframes, sprite sheets |
| [Particles](/docs/r1-alpha8/api/particles) | `renzora::particles` | Placing and driving particle effects |
| [UI](/docs/r1-alpha8/api/ui) | `renzora::ui` | Canvases, UI elements as markup, and filled 2D shapes (`renzora::ui::shape`): outline, gradient, stroke, glow, shadows |
| [Audio](/docs/r1-alpha8/api/audio) | `renzora::audio` | Sounds, voices, buses, audio backends |
| [Video](/docs/r1-alpha8/api/video) | `renzora::video` | Playing video files onto an image |
| [World](/docs/r1-alpha8/api/world) | root | Sky, sun, wind, splines, terrain tools |
| [Render](/docs/r1-alpha8/api/render) | root | Post effects, render passes, global illumination settings, the ground grid |
| [Material](/docs/r1-alpha8/api/material) | root | Material references, node graphs, the material node catalogue |
| [Shader](/docs/r1-alpha8/api/shader) | `renzora::shader_source`, `renzora::wgsl` | Building and checking shaders from text |
| [Solari](/docs/r1-alpha8/api/solari) | root, `renzora::gi` | Ray-traced lighting and DLSS settings |
| [Viewport](/docs/r1-alpha8/api/viewport) | `renzora::viewport_types` | Render targets, viewport settings, graphics quality, render layers |
| [Multiplayer](/docs/r1-alpha8/api/network) | `renzora::network` | Replication, RPCs, ownership, sessions |
| [HTTP](/docs/r1-alpha8/api/net) | `renzora::net` | Web requests (not multiplayer) |
| [Plugin Bus](/docs/r1-alpha8/api/bus) | `renzora::bus` | Events and services between plugins that share no types |
| [Localization](/docs/r1-alpha8/api/lang) | `renzora::lang` | Translated text and language packs |
| [Console Log](/docs/r1-alpha8/api/log) | `renzora::console_log`, `clog_*!` | Writing to the editor's Console |
| [Diagnostics](/docs/r1-alpha8/api/diagnostics) | `renzora::probes`, `profiling`, ... | Probes, profiling, warnings, content problems |
| [Recoverable Panics](/docs/r1-alpha8/api/crash) | `renzora::recoverable` | Panics the engine catches on purpose |
| [Platform](/docs/r1-alpha8/api/platform) | root | Engine version, plugins, child processes, the scene load hold |
| [Editor](/docs/r1-alpha8/api/editor) | root (editor builds) | Selection, inspector fields, toolbars, spawn and shortcut registries |
| [Shell](/docs/r1-alpha8/api/shell) | root, `renzora::undo`, ... | Panels, status items, menus, undo, editor events |

## Two kinds of path

Some parts of the engine are **modules**, and you name the module:

```rust
use renzora::assets::AssetLoads;
use renzora::physics::PhysicsContacts;
renzora::save::set("coins", renzora::ScriptValue::Int(10));
```

Everything else is **at the root**, with no module in the path:

```rust
use renzora::{ScriptCtx, Sun, WorldEnvironment, CurrentProject};
```

The rule: a subject that is a self-contained system (assets, saving, physics, networking, audio, particles, the bus) is a module. The shared vocabulary every part of the engine uses (components, scene markers, the project, the world, materials, scripting) is at the root. If a name is not where you expect it, check the table below before searching.

## Where things are

### Scripts

| Path | What it is |
|---|---|
| `renzora::ScriptCtx` | What a Rust script's functions receive: your entity, its components, the world. See [Scripting with Rust](/docs/r1-alpha8/gameplay/rust-scripts) |
| `renzora::ScriptHook` | Lifecycle events a script can react to, such as `SceneLoaded` |
| `renzora::script!` | Declares a Rust script's entry points |
| `renzora::ActionState`, `renzora::InputMap`, `renzora::InputBinding` | Named input actions and the rebindable action map. See [Input](/docs/r1-alpha8/gameplay/input) |
| `renzora::script_extension::{Bind, ParamKind, ScriptExtension, ScriptExtensions}` | Declaring new script functions for every language. See [Script Extensions](/docs/r1-alpha8/scripting/script-extensions) |

### Scenes and entities

| Path | What it is |
|---|---|
| `renzora::Persistent` | On every entity of a global (autoload) scene; it survives scene changes |
| `renzora::HideInHierarchy` | Keeps a helper entity out of the Hierarchy and out of saved scenes |
| `renzora::EditorHidden` | Set by the Hierarchy's eye |
| `renzora::unique_entity_name` | A scene-unique `snake_case` name for a new entity |
| `renzora::prefab` | Spawning a prefab instance from code |

### The project and game settings

| Path | What it is |
|---|---|
| `renzora::CurrentProject` | The open project: its folder and its `project.toml` as `config`. Writing a setting here changes the running game |
| `renzora::ProjectConfig` | The type of `config` |
| `renzora::PlayModeState` | Whether the editor is editing, playing or simulating |
| `renzora::GameUiScale` | The player's multiplier on the game UI's size |
| `renzora::viewport_types::GraphicsQuality` | The graphics quality tier |

### Loading, saving and messages between plugins

| Path | What it is |
|---|---|
| `renzora::assets::{AssetLoads, LoadProgress, SceneActivation}` | Loading scenes and files in the background, with progress. See [Saving and Loading](/docs/r1-alpha8/gameplay/saving) |
| `renzora::SceneLoadWork` | What a freshly loaded scene still has to build before it is ready |
| `renzora::save` | Saved games: `save::set`, `save::get`, `save::write`, `save::load`, slots |
| `renzora::bus::{Bus, BusValue}` | Named events and services between plugins that share no Rust types. See [The Plugin Bus](/docs/r1-alpha8/extending/plugin-bus) |

### Physics

| Path | What it is |
|---|---|
| `renzora::physics::{PhysicsBodyData, CollisionShapeData}` | A body and its collider, as the Inspector edits them |
| `renzora::physics::{PhysicsContacts, BodyVelocity}` | What touched what this frame, and how fast a body moves |
| `renzora::physics::PhysicsSettings` | Gravity, pausing, and whether a scene is still loading |
| `renzora::vehicle`, `renzora::scene_query`, `renzora::slide` | Vehicles; ray casts and shape queries against the world; sliding a body along what it hits |

See [Physics](/docs/r1-alpha8/gameplay/physics).

### Animation, particles and audio

| Path | What it is |
|---|---|
| `renzora::AnimClip`, `renzora::SpriteImages` | `.anim` clips and multi-sheet sprites |
| `renzora::particles::{ParticleSystem, ParticlePlayback}` | Placing and driving a particle effect |
| `renzora::ui::shape::{Shape2d, Shape2dKind}` | A filled 2D shape and the kinds of outline it can have |
| `renzora::audio::{SoundId, VoiceId}` | Handles to playing sounds |

### World and rendering

| Path | What it is |
|---|---|
| `renzora::WorldEnvironment`, `renzora::Sun`, `renzora::WindState` | The sky, the sun and the wind |
| `renzora::MaterialRef` | Points an entity at a `.material` file |
| `renzora::PostEffects`, `renzora::SolariLit` | Post-processing, and Solari ray-traced lighting |
| `renzora::shader_source` | Building a shader from text in any dialect |

### Networking and the web

| Path | What it is |
|---|---|
| `renzora::network::{Rpc, RpcTarget, NetOutbox}` | Multiplayer: replication, RPCs, ownership. See [Multiplayer](/docs/r1-alpha8/gameplay/multiplayer) |
| `renzora::net::{fetch, Request, Response}` | HTTP requests. Not the same thing as `network` |

### Text, logging and diagnostics

| Path | What it is |
|---|---|
| `renzora::lang::t` | A translated string by key. See [Localization](/docs/r1-alpha8/extending/localization) |
| `renzora::clog_info!`, `renzora::clog_warn!` | Write to the editor's Console |
| `renzora::probes` | Debug probes. See [Debug Probes](/docs/r1-alpha8/extending/probes) |

### Writing plugins

| Path | What it is |
|---|---|
| `renzora::plugin!` | Declares a native plugin. See [Native Plugins](/docs/r1-alpha8/extending/native-plugins) |
| `renzora::serde`, `renzora::serde_json` | The engine's own copies. Use these, never your own `serde` dependency |
| `renzora::bevy` | Bevy itself, so `use renzora::bevy::prelude::*;` needs no separate dependency |
| `renzora::ui` | The UI contract (canvases, elements, shapes), and the UI framework for panels and widgets |
| `renzora::EditorSelection`, `renzora::FieldDef`, `renzora::Inspectable` | The editor contract: selection, inspector fields. In editor builds. See [Editor Features from Code](/docs/r1-alpha8/extending/editor-api) |

## Finding everything else

The tables above are the common names; each API page in [Every API](#every-api) lists all of them. To browse all of them with their documentation, build the API docs locally (the first run also documents Bevy, so it takes a while):

```sh
cargo doc --profile dist -p renzora_sdk --open
```

`renzora_sdk` is the crate that assembles the namespace; its page lists every module and every name at the root. In the engine's source it is `crates/shared/renzora_sdk/src/lib.rs`, one commented line per part.

## For engine contributors

Engine crates do not use the `renzora` namespace. They depend on the layer crates in `crates/api/` directly (`renzora_physics_api`, `renzora_asset_api`, ...), so an edit to one layer rebuilds only the crates that use it. See [Architecture](/docs/r1-alpha8/setup/architecture).

Every path on this page is compiled by `crates/shared/renzora_sdk/tests/namespace.rs`. When a name moves, that test fails; update the page with it.
