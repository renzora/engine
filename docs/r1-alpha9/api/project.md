# Project API

This layer describes the open project and the process around it: `project.toml` and every setting in it, the editor's per-user preferences, what changed on disk under the project, whether this process is the editor, a game or a server, the Play / Simulate / Edit state, and the one-shot requests the editor's menus send. Game code reads it to change settings while the game runs; plugin authors use it to react to file changes, drive the editor, and teach the importer and exporter about their own formats.

**Crate:** `renzora_project_api` · **Plugins and scripts:** at the root of `renzora`, with a few names only in their modules (`renzora::settings_path`, `renzora::settings_file`, `renzora::viewport_types::GraphicsQuality`)

Every module of this layer is also reachable by name, so `renzora::session::EditorSession`, `renzora::project_config::CurrentProject` and `renzora::core::play_mode::PlayState` all work. The modules are `game_archive`, `image_formats`, `import_formats`, `model_file`, `play_mode`, `plugin_export`, `project_config`, `project_files`, `session`, `settings_file` and `settings_path`. Everything in the first nine is also at the root, which is the form this page uses. `settings_file` and `settings_path` are not flattened: their function names (`load_section`, `get_setting`) are too generic for the root, so you always write the module.

## The open project

| Name | Kind | What it is |
|---|---|---|
| `renzora::CurrentProject` | resource | The open project: `path` (its folder) and `config` (its `project.toml` as a `ProjectConfig`). In a running game this is the live settings store: the runtime reads it every frame, so writing a field changes the game |
| `renzora::ProjectConfig` | struct | The `project.toml` model. Each section is described under "project.toml, section by section" below |
| `renzora::open_project` | fn | `open_project(&Path) -> Result<CurrentProject, _>`: reads a `project.toml` and returns the project, with the per-user editor state (last scene, open tabs) laid over it |
| `renzora::scene_thumbnail_path` | fn | `scene_thumbnail_path(root, scene_rel) -> PathBuf`: where a scene's save-time picture is cached, `<root>/.cache/thumbnails/scenes/<scene_rel>.png`. A leading `assets/` is dropped and the extension is appended, not replaced |
| `renzora::scene_backdrop_path` | fn | `scene_backdrop_path(thumbnail) -> PathBuf`: the full-size picture saved beside that thumbnail, `<scene_rel>.backdrop.png`, at the viewport's own shape. The launcher shows it behind the window |
| `renzora::VirtualFileReader` | resource | Reads a file to a string from disk or from the game's archive. `read_string(path)`, `is_disk()`; the runtime swaps in an archive-backed reader with `VirtualFileReader::new(f)` in an exported game |
| `renzora::ProjectThemeSources` | resource | `files: Vec<(String, String)>`: every theme file `(archive key, contents)` in a game read from an archive, which has no `themes/` folder to list. Empty when the game runs from a project folder |

`CurrentProject` methods:

| Method | What it does |
|---|---|
| `resolve_path(relative)` | `path.join(relative)`. An absolute argument replaces the root |
| `main_scene_path()` | The absolute path of `config.main_scene` |
| `make_relative(&Path) -> Option<String>` | An absolute path as project-relative with `/` separators; `None` when it is outside the project |
| `make_asset_relative(&Path) -> String` | The same, for `AssetServer::load`; falls back to the path as given |
| `save_config()` | Writes `project.toml`, and the per-user editor state beside it. A game never needs this: settings a game changes are meant to last only as long as the game runs |
| `load_editor_state()` / `save_editor_state()` | Reads or writes this project's `[projects."<path>"]` section of the per-user settings file |

```rust
use renzora::bevy::prelude::*;
use renzora::{CurrentProject, ScriptCtx, WindowMode};

// In a plugin system.
fn cap_frame_rate(mut project: ResMut<CurrentProject>) {
    project.config.window.max_fps = 60;
    project.config.window.mode = WindowMode::Borderless;
}

// In a Rust script.
fn update(ctx: &mut ScriptCtx) {
    let mut project = ctx.world().resource_mut::<CurrentProject>();
    project.config.rendering.render_scale = 0.75;
}
```

## project.toml, section by section

`ProjectConfig` mirrors the file. The **Key** column is the dotted path a script passes to `set_setting` / `get_setting` (see "Changing a setting by path" below), which is also where the value sits in `project.toml`. Every section has defaults, so a file that leaves one out still loads.

### Top level

| Key | Type | Default | What it does |
|---|---|---|---|
| `name` | `String` | `"New Project"` | The project's name |
| `version` | `String` | `"0.1.0"` | The game's own version |
| `created_with` | `Option<String>` | `None` | The engine version that created the project (such as `"r1-alpha9"`). Written once by New Project and never again |
| `main_scene` | `String` | `"scenes/main.bsn"` | The scene a game starts in |
| `icon` | `Option<String>` | `None` | The game's icon, project-relative |
| `autoload` | `Vec<String>` | empty | Global scenes, loaded before `main_scene` and kept across every scene change: loading screens, music, save state |
| `console_logging` | `bool` | `false` | On Windows, attach a console to the game for `println!` and log output |
| `editor_hidden_in_game` | `bool` | `false` | Whether an entity hidden with the Hierarchy's eye is hidden in the game too. Read while the game runs |
| `show_scene_while_loading` | `bool` | `false` | Draw a scene while it is still loading. Off, only global scenes draw until the load hold ends, so a loading screen covers a black window |
| `ui_font` | `Option<String>` | `None` | The game UI's font: a registered font name, a `fonts/` path or a system family. `None` keeps the built-in default |
| `ui_theme` | `Option<String>` | `None` | The game UI's theme: `Dark`, `Light`, or the name of a theme in `themes/`. A player can switch it while the game runs |
| `default_language` | `Option<String>` | `None` | The language the game starts in (`"en"`, `"pt-BR"`). `None` follows the player's system, then English. `renzora::lang::set_active` changes it at run time |
| `profiling_key` | `Option<String>` | `None` | Set only by an export with "Allow profiling" on. **Read-only to scripts** |
| `editor_last_scene`, `editor_open_tabs` | `Option<String>`, `Vec<EditorOpenTab>` | | Read from older project files and carried to the per-user settings file; never written to `project.toml`. **Read-only to scripts** |

### `[window]`: `WindowConfig`

| Key | Type | Default | What it does |
|---|---|---|---|
| `window.width`, `window.height` | `u32` | `1280`, `720` | The game window's size |
| `window.resizable` | `bool` | `true` | Whether the player can resize it |
| `window.mode` | `WindowMode` | `Windowed` | `Windowed`, `Fullscreen` or `Borderless` (sized to the monitor, no exclusive mode) |
| `window.vsync` | `bool` | `true` | Cap the frame rate to the monitor's refresh |
| `window.max_fps` | `u32` | `0` | The highest frame rate the game runs at; `0` is no limit. Combines with vsync. Read every frame by the game's frame limiter, never applied to the editor's own window |

### `[viewport]`: `ViewportConfig`

The resolution the game camera renders at, separate from the window size. Used for pixel art.

| Key | Type | Default | What it does |
|---|---|---|---|
| `viewport.width`, `viewport.height` | `u32` | `1280`, `720` | The render resolution; only used when `stretch_mode` is `viewport` |
| `viewport.stretch_mode` | `StretchMode` | `disabled` | `disabled` renders straight to the window; `viewport` renders at the fixed size and upscales with nearest sampling |
| `viewport.aspect_mode` | `AspectMode` | `keep` | How the image fills a window of another shape: `keep` (black bars), `expand` (stretch), `keep_width`, `keep_height` |

### `[rendering_2d]`: `Rendering2dConfig`

| Key | Type | Default | What it does |
|---|---|---|---|
| `rendering_2d.image_filter` | `TextureFilter` | `nearest` | Sampling for sprite textures: `nearest` keeps pixel art crisp, `linear` smooths |

### `[rendering]`: `RenderingConfig`

| Key | Type | Default | What it does |
|---|---|---|---|
| `rendering.mode` | `RenderingMode` | `auto` | `auto`, `forward` or `deferred`. `auto` currently resolves to `forward`; choose `deferred` explicitly |
| `rendering.graphics_quality` | `GraphicsQuality` | `Medium` | The game's quality tier (`Low`, `Medium`, `High`). Applied live to the game's cameras and to the editor viewport. See "Graphics quality" below |
| `rendering.render_scale` | `f32` | `1.0` | 3D render scale against the logical window size. `1.0` renders at design resolution (which also undoes high-DPI cost); lower values trade sharpness for speed. Game only, and ignored while a `viewport` stretch mode is active |
| `rendering.max_pixels` | `u32` | `0` | The most pixels a frame is drawn with, whatever the window's size; `0` is no limit. `2073600` is as many as 1920x1080. Past it the picture is stretched, so a bigger window does not lower the frame rate. Game only, and ignored while a `viewport` stretch mode is active |
| `rendering.virtual_geometry` | `bool` | `true` | Render models as virtual geometry where they have it |
| `rendering.virtual_geometry_budget_mb` | `u32` | `512` | GPU memory virtual geometry may keep resident |
| `rendering.backend` | `RendererBackend` | `auto` | The game's graphics backend: `auto`, `dx12`, `vulkan`, `metal`, `gl`. Takes effect at the next launch |

### `[physics]`: `PhysicsProjectConfig`

| Key | Type | Default | What it does |
|---|---|---|---|
| `physics.backend_3d`, `physics.backend_2d` | `Option<String>` | `None` | The registered physics backend, by name, that simulates each world. `None` is the first backend registered. A name with no installed backend falls back to the default with a warning. `is_default()` tells whether both are unset |

### `[network]`: `NetworkProjectConfig`

The whole section is optional (`ProjectConfig::network` is `Option<NetworkProjectConfig>`). Writing one field by path creates it.

| Key | Type | Default | What it does |
|---|---|---|---|
| `network.server_addr` | `String` | `"127.0.0.1"` | Server address |
| `network.port` | `u16` | `7636` | Port to listen on or connect to |
| `network.transport` | `String` | `"udp"` | `"udp"`, `"webtransport"` or `"websocket"` |
| `network.tick_rate` | `u16` | `64` | Server ticks per second |
| `network.max_clients` | `u16` | `32` | Most clients at once |
| `network.play_mode` | `PlayNetworkMode` | `single` | What the editor's Play starts: `single`, `host` (listen server) or `server` (dedicated server plus the game as its client) |
| `network.play_clients` | `u8` | `0` | Extra client windows Play opens; ignored for `single` |

See [Multiplayer](/docs/r1-alpha9/gameplay/multiplayer).

### `[audio]`: `AudioConfig`

`audio.buses` is the mixer's bus list (`Vec<BusConfig>`), built-ins included, in mixer order. Empty means the default board. Each bus is addressed by its `key` in a path: `audio.buses.Master.volume`.

| `BusConfig` field | Type | What it is |
|---|---|---|
| `key` | `String` | Permanent routing key, what `AudioPlayer.bus` and scripts name. Never changes |
| `name` | `String` | Display name in the mixer; free to change |
| `volume` | `f64` | Linear amplitude, `1.0` is unity |
| `panning` | `f64` | `-1.0` left to `1.0` right |
| `muted`, `soloed` | `bool` | Mute and solo; a shipped game applies both |
| `color` | `Option<[u8; 3]>` | Strip tint, cosmetic |
| `output` | `Option<String>` | Key of the bus this one feeds; `None` feeds Master |
| `reverb_send`, `delay_send` | `f32` | Post-fader sends to the shared reverb and delay, `0..1` |

### The config types

| Name | Kind | What it is |
|---|---|---|
| `renzora::WindowConfig`, `renzora::WindowMode` | struct, enum | `[window]` |
| `renzora::ViewportConfig`, `renzora::StretchMode`, `renzora::AspectMode` | struct, enums | `[viewport]` |
| `renzora::Rendering2dConfig`, `renzora::TextureFilter` | struct, enum | `[rendering_2d]` |
| `renzora::RenderingConfig`, `renzora::RenderingMode` | struct, enum | `[rendering]`. `RenderingMode::resolve()` turns `Auto` into a concrete mode |
| `renzora::RendererBackend` | enum | `Auto`, `Dx12`, `Vulkan`, `Metal`, `Gl`. `label()`, `resolved()` (what `Auto` means here: Metal on Apple, Vulkan elsewhere), `available()` (only the backends this platform can create) |
| `renzora::PhysicsProjectConfig` | struct | `[physics]` |
| `renzora::NetworkProjectConfig`, `renzora::PlayNetworkMode` | struct, enum | `[network]` |
| `renzora::AudioConfig`, `renzora::BusConfig` | structs | `[audio]` |
| `renzora::EditorOpenTab` | struct | One remembered document tab: `path` and `kind` (`"scene"`, `"material"`, `"script"`, ...) |
| `renzora::ResolvedRenderingMode` | resource | The rendering mode in force this run, never `Auto`. `is_deferred()`, `is_forward()` |
| `renzora::ResolvedGraphicsQuality` | resource | The quality tier in force this session. Re-resolved from the config every frame: **write the config, not this** |

## Changing a setting by path

`renzora::settings_path` reads and writes one `ProjectConfig` field by its dotted key, the way a script's `set_setting("window.vsync", false)` does. It works on the serialized form, so every key in `project.toml` is reachable, and a wrong type or an unknown enum label is refused by the same rules that would refuse it in the file. It never writes `project.toml`: a change lasts as long as the game. Saving a player's choices is the game's job (see [Saving and Loading](/docs/r1-alpha9/gameplay/saving)).

| Name | Kind | What it is |
|---|---|---|
| `renzora::settings_path::get_setting` | fn | `get_setting(&ProjectConfig, path) -> Option<Value>`. An unset optional setting reads as `None` |
| `renzora::settings_path::set_setting` | fn | `set_setting(&mut ProjectConfig, path, Value) -> Result<bool, SettingError>`. `Ok(true)` when it changed something, `Ok(false)` when the value was already there. On any error the config is left untouched |
| `renzora::settings_path::coerce` | fn | Converts a loosely typed value to the type of the setting it replaces: `"false"` to a bool, `60.0` or `"60"` to an integer, a number to text |
| `renzora::settings_path::value_text` | fn | A value as display text, without the float noise an `f32` picks up |
| `renzora::settings_path::setting_leaves` | fn | Every setting as `(path, Value)` |
| `renzora::settings_path::Value` | enum | The TOML value type every function here speaks, re-exported so you need no `toml` dependency |
| `renzora::settings_path::SettingError` | enum | `Unknown(path)`, `ReadOnly(path)`, `Invalid { path, reason }`. Implements `Display` |
| `renzora::settings_path::SettingsReadState` | component | Read-only mirror of every setting as `values` (text), `numbers` (`f32`) and `flags` (`bool`) maps keyed by path. The runtime keeps one on each scripted entity in a game so script `get_setting` calls can read it. `insert(path, &Value)`, `from_config(&ProjectConfig)` |

Rules worth knowing:

- Arrays of tables are addressed by an element's `key`, then `name`, or by position: `audio.buses.Master.volume` and `audio.buses.0.volume` name the same field.
- `editor_last_scene`, `editor_open_tabs` and `profiling_key` are read-only (`SettingError::ReadOnly`).
- A path naming a field the config does not have is refused (`SettingError::Unknown`), rather than silently dropped.

```rust
use renzora::bevy::prelude::*;
use renzora::settings_path::{get_setting, set_setting, value_text, SettingError, Value};
use renzora::CurrentProject;

fn apply_options(mut project: ResMut<CurrentProject>) {
    let config = &mut project.config;
    match set_setting(config, "window.max_fps", Value::Integer(60)) {
        Ok(changed) => info!("frame cap set (changed: {changed})"),
        Err(SettingError::Invalid { reason, .. }) => warn!("refused: {reason}"),
        Err(e) => warn!("{e}"),
    }
    let _ = set_setting(config, "audio.buses.Master.volume", Value::Float(0.5));
    if let Some(tier) = get_setting(config, "rendering.graphics_quality") {
        info!("quality is {}", value_text(&tier));
    }
}
```

## Graphics quality

The tier is a project setting (`rendering.graphics_quality`). It switches off the expensive full-screen passes as it steps down. Engine code reads the tier in force from `ResolvedGraphicsQuality`.

| Name | Kind | What it is |
|---|---|---|
| `renzora::viewport_types::GraphicsQuality` | enum | `Low`, `Medium` (the default), `High`. `ALL`, `label()`, `from_label(&str)` (anything unknown is `Medium`) |
| `renzora::viewport_types::QualityGate` | enum | What a tier does to an effect: `Disabled` (switched off, its settings still edit) or `Downgraded` (kept on a cheaper path) |

What each tier keeps, as the `GraphicsQuality` methods answer it:

| Method | `Low` | `Medium` | `High` |
|---|---|---|---|
| `auto_exposure()`, `bloom()`, `taa()`, `clouds()` | off | on | on |
| `ssao()`, `ssil()`, `atmosphere_raymarched()` | off | off | on |
| `ibl_face_size()` | 64 | 128 | 256 |
| `shadow_map_size()` | 512 | 1024 | 2048 |

`inspector_gate(type_id)` returns the `QualityGate` the Inspector shows in an effect section's header (`"clouds"`, `"bloom"`, `"auto_exposure"`, `"world_env_ssao"`, `"ssil"`, `"atmosphere"`), or `None` for anything the tier does not touch.

```rust
use renzora::bevy::prelude::*;
use renzora::viewport_types::GraphicsQuality;
use renzora::{CurrentProject, ResolvedGraphicsQuality};

fn heavy_effect_enabled(quality: Res<ResolvedGraphicsQuality>) -> bool {
    quality.0.ssao()
}

fn lower_quality(mut project: ResMut<CurrentProject>) {
    project.config.rendering.graphics_quality = GraphicsQuality::Low;
}
```

## Play mode

| Name | Kind | What it is |
|---|---|---|
| `renzora::PlayState` | enum | `Editing` (default), `Playing`, `Paused`, `Simulating`. Simulate runs scripts, physics and animation while the editor camera, gizmos and Inspector stay live; Stop restores the scene |
| `renzora::PlayModeState` | resource | Editor only. `state`, `active_game_camera`, and request flags read next frame: `request_play`, `request_simulate`, `request_stop`, `request_pause`. `play_scene` starts Play in a given scene instead of the boot scene; `playing_scene` is the scene the running game started in; `game_launched` is true while the game runs in its own process |
| `renzora::PlayDevices` | resource | Editor only. Playing the project on a connected Android device: `devices`, `checked`, `setup_problem`, `active` (the device's name while a game is being built for it or runs on it), and requests: `request` (a device id), `request_stop`. Set `watching` while you show the list; devices are only looked for then |
| `renzora::PlayDevice` | struct | One device: `id`, `name`, and `problem`, why it can't be used right now (`None` when it is ready) |
| `renzora::PlayModeCamera` | component | Marks the game camera during play mode |
| `renzora::ViewportBrushActive` | resource | `bool`: a paint or brush tool owns viewport clicks, so 2D picking and dragging stand down |
| `renzora::not_in_play_mode` | run condition | True while editing or simulating, false in Play or Pause. For editor systems that must stop during Play |
| `renzora::game_running` | run condition | True when gameplay should advance: always in a shipped game (which has no `PlayModeState`), and in the editor only while scripts run (Play or Simulate) |

`PlayModeState` helpers: `is_playing()`, `is_paused()`, `is_editing()`, `is_simulating()`, `is_in_play_mode()` (Playing or Paused; deliberately **not** Simulating, because Simulate keeps the editor live), and `is_scripts_running()` (Playing or Simulating).

```rust
use renzora::bevy::prelude::*;
use renzora::{game_running, not_in_play_mode, PlayModeState};

fn build(app: &mut App) {
    app.add_systems(Update, (sway.run_if(game_running), editor_tool.run_if(not_in_play_mode)));
}

fn sway() {}
fn editor_tool() {}

fn press_play(mut play: ResMut<PlayModeState>) {
    play.play_scene = Some("scenes/level2.bsn".into());
    play.request_play = true;
}
```

## What kind of process this is

| Name | Kind | What it is |
|---|---|---|
| `renzora::EditorSession` | resource | `bool`: the editor bundle is present. `is_editor()`. Absent or `false` in a shipped game. Use this, not a cargo feature, to decide editor behaviour at run time |
| `renzora::DedicatedServer` | resource | Present in a dedicated server (`--server`). It has no render world, so GPU plugins must skip their render setup |
| `renzora::HostServer` | resource | Present in a listen server (`--host`), which renders normally and runs client and server together |
| `renzora::DevMode` | resource | `bool`: live mirror of the editor's developer-mode toggle. `renzora::load_dev_mode()` reads the saved value before the app exists |
| `renzora::ScriptBuilds` | resource | Scripts still to compile or load: `pending`, `scanned`, `building` (file names), `done` / `total`. Play waits for it to clear, and a game stays covered until its scripts land |
| `renzora::PluginBuilds` | resource | Project plugins the code editor is compiling, by name: `building` (Play waits for it to empty) and `ready` (rebuilt since the editor started, loaded when it restarts) |
| `renzora::ThumbnailRendering` | resource | `bool`, default `true`: whether the editor renders model and material thumbnails |
| `renzora::ViewportRenderTarget` | resource | `image: Option<Handle<Image>>`: the image the game camera renders into in the editor; `None` renders to the window |
| `renzora::LiveLinkEndpoint` | resource | `port` and `token` of the editor's live link, passed to the game Play starts |
| `renzora::GameLink` | resource | Editor tools' line to the running game: `connected`, `inputs` (each with an optional release delay in seconds), `screenshot_requests`, `screenshots` (PNG or error, by id). `request_screenshot()` returns the id the reply is filed under. Absent when there is no live link |
| `renzora::GameInput` | enum | One input for the game: `Key { code, pressed }`, `GamepadButton { button, value }`, `GamepadAxis { axis, value }`, `Pointer { x, y }` (in screenshot pixels), `MouseButton { button, pressed }`, `Text { text }`, `ImePreedit { value, cursor, consumed }`, `ImeCommit { value, consumed }` |

```rust
use renzora::bevy::prelude::*;
use renzora::{DedicatedServer, EditorSession, GameInput, GameLink};

fn setup(session: Option<Res<EditorSession>>, server: Option<Res<DedicatedServer>>) {
    let in_editor = session.is_some_and(|s| s.is_editor());
    let headless = server.is_some();
}

fn jump_in_game(link: Option<ResMut<GameLink>>) {
    let Some(mut link) = link else { return };
    link.inputs.push((GameInput::Key { code: "Space".into(), pressed: true }, Some(0.1)));
    let shot = link.request_screenshot();
}
```

## Editor requests

The editor's menus ask for things by inserting a resource, and whichever crate owns the answer removes it. A plugin can make the same requests without linking that crate. Insert with `commands.insert_resource(...)`.

| Name | Kind | What it asks for |
|---|---|---|
| `renzora::SaveSceneRequested` | resource | Save the open scene next frame |
| `renzora::SaveAsSceneRequested` | resource | Save As (prompts for a path) |
| `renzora::NewSceneRequested` | resource | A blank scene |
| `renzora::OpenSceneRequested` | resource | Open a scene through a file dialog |
| `renzora::OpenScenePathRequested` | resource | Open this scene file in its own tab, no dialog |
| `renzora::PendingSceneLoad` | resource | `requests: Vec<String>`: scene names or paths to load, drained each frame by the runtime |
| `renzora::TabSwitchRequest` | resource | `old_tab_id`, `new_tab_id`: switch scene tabs |
| `renzora::ExportRequested` | resource | Open the Export window |
| `renzora::ImportRequested` | resource | Open the Import window; its `ImportPick` says what to pick first |
| `renzora::ImportPick` | enum | `Files` (default), `Folder`, or `Given(Vec<PathBuf>)` for files already chosen, which opens no OS dialog (use this from a plugin or tool) |
| `renzora::ImportTargetDir` | resource | Suggested destination folder for the next import |
| `renzora::ImportInPlaceQueue` | resource | `Vec<PathBuf>` of folders whose models are imported beside themselves, with no dialog. For a plugin that wrote model files into the project |
| `renzora::ConvertModelsRequested` | resource | Convert the project's `.glb` models to `.rvg` (asks first) |
| `renzora::UpdateRequested` | resource | Open the software-update dialog |
| `renzora::UpdateAvailable` | resource | Inserted by the updater with a newer release's tag |
| `renzora::ToggleSettingsRequested` | resource | Toggle the Settings window |
| `renzora::CreateNodeRequested` | resource | Open the Create Node overlay in the Hierarchy |
| `renzora::ToggleCommandPaletteRequested` | resource | Toggle the command palette |
| `renzora::OpenCodeEditorFile` | resource | `path`: open a file in the code editor |
| `renzora::OpenUiTemplateFile` | resource | `path`: open a `.html` template on a UI canvas |
| `renzora::CameraViewRequest` | resource | Move the editor camera: `ZoomIn`, `ZoomOut`, `ResetZoom`, `FrameAll`, `Frame(Entity)`, `LookAt { eye, target }`, `SetOrbit { focus, yaw, pitch, distance }`. Writing the camera's `Transform` does not work, because the controller recomputes it every frame; use this |
| `renzora::IsolationMode` | resource | `active`: show only the selected entity and its family |
| `renzora::PendingAssemblyWrites` | resource | Queue of `AssemblyWriteRequest`s (`prefab_path`, `entries: Vec<AssemblyMeshEntry>` of `name` and `model_path`) for the main thread to write as `.prefab` files |

```rust
use renzora::bevy::prelude::*;
use renzora::{CameraViewRequest, ExportRequested, ImportPick, ImportRequested};

fn show(mut commands: Commands, target: Entity) {
    commands.insert_resource(CameraViewRequest::Frame(target));
    commands.insert_resource(ImportRequested(ImportPick::Given(vec!["C:/art/crate.glb".into()])));
    commands.insert_resource(ExportRequested);
}
```

## Editor input and panel state

| Name | Kind | What it is |
|---|---|---|
| `renzora::InputFocusState` | resource | `ui_wants_keyboard` (a text field has focus, so shortcuts hold off), `pointer_over_ui`, `suppress_entity_delete`, and `plugin_wants_keyboard` |
| `renzora::SelectAllClaimed` | resource | `bool`: a hovered panel owns `Ctrl+A` this frame |
| `renzora::ArrowKeysClaimed` | resource | `bool`: a focused panel is using the arrow keys, so hover-driven scrolling and nudging stand down |
| `renzora::AssetBrowserCwd` | resource | `Option<String>`: the asset browser's folder, project-relative (`""` is the root) |
| `renzora::FileDragHovering` | resource | `bool`: an OS file drag is over the editor window |
| `renzora::AssetDropScrollRequest` | resource | `bool`: scroll the asset grid to freshly dropped files |
| `renzora::ModalTransformHud` | resource | What the viewport draws during a modal grab, rotate or scale: mode, pivot, axis, numeric input, scale factor |
| `renzora::SceneTabBuffers` | resource | `buffers: HashMap<u64, TabSceneSnapshot>`: each scene tab's serialized state |
| `renzora::TabSceneSnapshot` | struct | `scene_ron`, `camera_focus`, `camera_distance`, `camera_yaw`, `camera_pitch` |

`plugin_wants_keyboard` is a claim you **re-make every frame**: set it while your plugin wants the keyboard, and the editor folds it into `ui_wants_keyboard` and clears it. Stop setting it and the keyboard is released. Writing `ui_wants_keyboard` yourself does not work.

```rust
use renzora::bevy::prelude::*;
use renzora::InputFocusState;

fn claim_keyboard(mut focus: ResMut<InputFocusState>) {
    let terminal_focused = true;
    if terminal_focused {
        focus.plugin_wants_keyboard = true;
    }
}
```

## Launcher and opening projects

| Name | Kind | What it is |
|---|---|---|
| `renzora::SplashState` | state | `Splash` (launcher), `Loading`, `Editor` |
| `renzora::SplashEffects` | enum | `Auto` (default), `Full`, `Reduced`: the launcher's and loading screen's decorative effects |
| `renzora::SplashEffectsSetting` | resource | The chosen `SplashEffects`. `reduced(monitor)` resolves `Auto`: reduced on displays wider than 21:9 or larger than 4K, and always on the web |
| `renzora::SplashSeason` | enum | `Auto` (default, by date), `Off`, `NewYear`, `Valentines`, `Easter`, `Halloween`, `Christmas`: the launcher's and loading screen's seasonal look |
| `renzora::SplashSeasonSetting` | resource | The chosen `SplashSeason`, read when a launcher or loading screen opens |
| `renzora::RequestOpenProject` | resource | Open a project through a file dialog |
| `renzora::RequestOpenProjectPath` | resource | Open the project at this path now, no dialog and no unsaved-changes prompt |
| `renzora::RequestSwitchProject` | resource | Switch to the project at this path the way File > Recent Projects does, unsaved-changes prompt included. **The one a plugin should use** |
| `renzora::RequestEditorRestart` | resource | Restart the editor and come back to the open project, with the unsaved-changes prompt. For a change that only takes effect at startup |
| `renzora::RecentProjects` | resource | `Vec<PathBuf>`, most recent first. Empty in a build with no launcher |

```rust
use renzora::bevy::prelude::*;
use renzora::{RecentProjects, RequestSwitchProject};

fn reopen_last(mut commands: Commands, recent: Res<RecentProjects>) {
    if let Some(path) = recent.0.first() {
        commands.insert_resource(RequestSwitchProject(path.clone()));
    }
}
```

## Files changing on disk

The project watcher publishes one `ProjectFileChanged` message per change under the project root. Read it with an ordinary `MessageReader`; nothing needs registering. See [File Watching](/docs/r1-alpha9/engine-core/file-watching).

| Name | Kind | What it is |
|---|---|---|
| `renzora::ProjectFileChanged` | message | `change: FileChange`, `path` (absolute), `root` (the watched folder, almost always the project), `relative` (to `root`, `/` separators), `kind: AssetKind`, `is_dir`. Helpers: `has_extension(ext)`, `is_live()` (added, modified or renamed), `still_missing()` |
| `renzora::FileChange` | enum | `Added`, `Modified`, `Removed`, `Renamed { from }`. Treat `Removed` as a hint: a save by rename looks like a removal, so call `still_missing()` before telling the user a file is gone |
| `renzora::AssetKind` | enum | `Model`, `Texture`, `Material`, `Scene`, `Audio`, `Video`, `Script`, `Shader`, `Particle`, `Animation`, `UiTemplate`, `Other`. `AssetKind::from_path(&Path)` classifies by extension |
| `renzora::ExtraWatchRoots` | resource | Watch another folder besides the project: `add(dir)`, `paths()`. Only for folders that belong to the engine install, not the project |
| `renzora::SelfWrites` | resource | Recognise your own writes so you do not reload what you just saved: `record(path, bytes)` after a write or read, `matches(path, bytes)`, `forget(path)` |
| `renzora::AssetReloadSink` | resource | Forwards a change to the `AssetServer` for hot reload: `set(f)`, `send(event)` |
| `renzora::IGNORED_DIRS` | const | Folders never reported or indexed: `target`, `.git`, `.renzora`, `node_modules`, `dist`, `.svn`, `.hg` |
| `renzora::is_ignored` | fn | Whether a project-relative path is in an ignored or hidden folder |
| `renzora::is_transient` | fn | Whether a file name is an editor's scratch file (written then renamed over the real one) |
| `renzora::thumbnail_cache_dir` | fn | `thumbnail_cache_dir(root, kind)`: `<root>/.cache/thumbnails/<kind>` |
| `renzora::cached_thumbnail` | fn | `cached_thumbnail(root, relative, kind)`: the cached PNG for one file |

```rust
use renzora::bevy::prelude::*;
use renzora::{AssetKind, FileChange, ProjectFileChanged};

fn reload_materials(mut changes: MessageReader<ProjectFileChanged>) {
    for change in changes.read() {
        if change.kind == AssetKind::Material && change.is_live() {
            info!("reload {}", change.relative);
        }
        if change.change == FileChange::Removed && change.still_missing() {
            warn!("{} was deleted", change.relative);
        }
    }
}
```

## Image formats

One table of the extensions that load as an `Image`. See [SVG](/docs/r1-alpha9/engine-core/svg).

| Name | Kind | What it is |
|---|---|---|
| `renzora::RASTER_IMAGE_EXTENSIONS` | const | `png`, `jpg`, `jpeg`, `bmp`, `tga`, `webp`, `hdr`, `exr`, `ktx2`, `dds`, `rmip` |
| `renzora::VECTOR_IMAGE_EXTENSIONS` | const | `svg`, `svgz` (no fixed pixel size: ask the loaded `Image` for its size) |
| `renzora::IMAGE_EXTENSIONS` | const | Both, raster first. What a texture slot or file picker wants |
| `renzora::is_image_extension` | fn | `ext` without the dot, any case |
| `renzora::is_vector_image_extension` | fn | Same, for vector formats |
| `renzora::is_image_path` | fn | Checks a `&Path`'s extension |

## Teaching the importer a model format

A plugin adds a model format by converting it to a GLB; the importer does everything after that (preview, textures, `.material` files, animations, `.rvg`). The registry is static, so the converter runs on the importer's worker thread without a world. Plugin formats are converted in the editor process.

| Name | Kind | What it is |
|---|---|---|
| `renzora::register_import_format` | fn | Adds an `ImportFormat`. A later registration for an extension takes it over; built-in formats keep theirs |
| `renzora::ImportFormat` | struct | `name` (shown in the Import window), `extensions` (lowercase, no dot), `convert` |
| `renzora::ImportConvertFn` | type | `fn(&Path, &ImportConvertOptions) -> Result<ConvertedModel, String>` |
| `renzora::ImportConvertOptions` | struct | The Import window's choices: `scale`, `z_up`, `flip_uvs`, `generate_normals` |
| `renzora::ConvertedModel` | struct | `glb` (binary glTF, Y up, metres) and `warnings` |
| `renzora::import_format_for` | fn | The format registered for an extension |
| `renzora::import_formats` | fn | Every registered format, oldest first |

```rust
use std::path::Path;
use renzora::{register_import_format, ConvertedModel, ImportConvertOptions, ImportFormat};

fn my_3mf_to_glb(path: &Path, options: &ImportConvertOptions) -> Result<ConvertedModel, String> {
    let glb = Vec::new(); // convert here, honouring options.scale and options.z_up
    Ok(ConvertedModel { glb, warnings: Vec::new() })
}

fn register() {
    register_import_format(ImportFormat {
        name: "3MF (3D Manufacturing Format)",
        extensions: &["3mf"],
        convert: my_3mf_to_glb,
    });
}
```

## Building `.rvg` model files

| Name | Kind | What it is |
|---|---|---|
| `renzora::build_model_file` | fn | `build_model_file(glb) -> Option<Result<Vec<u8>, String>>`: builds an `.rvg` model from GLB bytes, as an import does. `None` in a build with no builder (a shipped game, the web editor): keep the `.glb` then. Can take seconds; call it off the main thread |
| `renzora::install_model_file_builder` | fn | Installs the builder. Called once by the editor; later calls are ignored |
| `renzora::ModelFileBuilder` | type | `fn(&[u8]) -> Result<Vec<u8>, String>` |

## What a plugin tells the exporter

A plugin declares which script extensions it runs (so a project scripted in its language ticks the plugin in the export) and, optionally, a stage function that lists files it needs in the game. Those land in the plugin's own folder in the game, `plugins/<id>/`, or in the game's archive. See [Export System](/docs/r1-alpha9/packaging/export-system).

| Name | Kind | What it is |
|---|---|---|
| `renzora::register_plugin_export` | fn | Declares a `PluginExport`. A second declaration for the same plugin replaces the first |
| `renzora::PluginExport` | struct | `plugin` (folder name under `plugins/`), `script_extensions`, `stage: Option<PluginStageFn>`, `options: Vec<PluginExportOption>`. Build it with `..Default::default()` so it keeps compiling when fields are added. `option_values(saved)` fills in defaults |
| `renzora::PluginStageFn` | type | `fn(&PluginExportTarget) -> Result<PluginExportFiles, String>`. Runs on the editor's main thread when an export starts; return `Err` to stop the export with a reason |
| `renzora::PluginExportTarget` | struct | `project_root`, `platform` (`windows-x64`, `web-wasm32`, ...), `linked_in` (compiled into a lean binary), `options`. `option(id)` reads one switch |
| `renzora::PluginExportOption` | struct | A switch in the Export window: `id`, `label`, `help`, `default` |
| `renzora::PluginExportFiles` | struct | `files` and `notes` (export log lines). Builders: `copy(path, source)`, `bytes(path, bytes)`, `archive_copy`, `archive_bytes`, `copy_dir(path, dir)` |
| `renzora::PluginFile`, `renzora::PluginFileSource` | struct, enum | One shipped file: `path`, `source` (`Copy(PathBuf)` or `Bytes(Vec<u8>)`), `in_archive` |
| `renzora::plugin_exports` | fn | Every declaration |
| `renzora::plugin_script_extensions` | fn | Every script extension any plugin runs, sorted |
| `renzora::plugin_option_key` | fn | `"<plugin>/<option>"`, the key saved option values use |
| `renzora::plugin_archive_path` | fn | Where an archived plugin file lives: `.renzora/plugins/<plugin>/<rel>` |
| `renzora::plugin_file_path` | fn | Resolves a relative file path inside a plugin folder, or `None` for one that would escape it |

```rust
use renzora::{register_plugin_export, PluginExport, PluginExportFiles, PluginExportOption, PluginExportTarget};

fn stage(target: &PluginExportTarget) -> Result<PluginExportFiles, String> {
    let mut files = PluginExportFiles::default();
    files.bytes("manifest.json", b"{}".to_vec());
    if target.option("bundle_runtime") {
        files.archive_copy("runtime/core.bin", target.project_root.join("build/core.bin"));
    }
    files.notes.push("shipped the script runtime".into());
    Ok(files)
}

fn register() {
    register_plugin_export(PluginExport {
        plugin: "my_lang".into(),
        script_extensions: vec!["mylang".into()],
        stage: Some(stage),
        options: vec![PluginExportOption {
            id: "bundle_runtime".into(),
            label: "Bundle runtime".into(),
            default: true,
            ..Default::default()
        }],
    });
}
```

## Reading the game's archive

An exported game carries its project in an `.rpak`. A plugin that packed files of its own (see above) reads them back here, from any thread. In the editor, or a game run from a folder, there is no archive and every read is `None`.

| Name | Kind | What it is |
|---|---|---|
| `renzora::has_game_archive` | fn | Whether this process is a game running from an archive |
| `renzora::game_archive_read` | fn | A file's bytes (forward slashes, project-relative) |
| `renzora::game_archive_paths` | fn | Every path under a prefix, sorted |
| `renzora::GameArchive` | trait | What the runtime installs: `read(path)`, `paths_under(prefix)` |
| `renzora::install_game_archive` | fn | Called by the runtime when it opens the archive |

```rust
use renzora::{game_archive_paths, game_archive_read, plugin_archive_path};

fn load_runtime() -> Option<Vec<u8>> {
    let files = game_archive_paths(".renzora/plugins/my_lang/");
    game_archive_read(&plugin_archive_path("my_lang", "runtime/core.bin"))
}
```

## Per-user preferences

Editor preferences live in one file, `~/.renzora/settings.toml`, divided into sections (`[app]`, `[editor]`, `[viewport]`, `[keybindings]`, `[projects."<path>"]`). A section is read and written whole and the others are left alone, so a plugin can keep its own section. `project.toml` holds the game's settings; nothing in this file ships with a game. On the web nothing is stored: reads return defaults and writes do nothing.

| Name | Kind | What it is |
|---|---|---|
| `renzora::settings_file::load_section` | fn | `load_section::<T>(name) -> Option<T>`; `None` when absent or not deserializable |
| `renzora::settings_file::save_section` | fn | `save_section(name, &value)`: writes one section, leaving the rest of the file untouched |
| `renzora::settings_file::load_project_section`, `renzora::settings_file::save_project_section` | fn | The same, for one project's `[projects."<path>"]` section |
| `renzora::settings_file::settings_path` | fn | The file's path, or `None` with no home directory |
| `renzora::settings_file::migrate_legacy_prefs` | fn | Folds the older preference files in, once, when `settings.toml` does not exist yet |
| `renzora::ProjectEditorState` | struct | A project's per-user editor state: `last_scene`, `open_tabs` |

```rust
use renzora::serde::{Deserialize, Serialize};
use renzora::settings_file::{load_section, save_section};

#[derive(Serialize, Deserialize, Default)]
#[serde(crate = "renzora::serde")]
struct MyPluginPrefs {
    grid_size: f32,
}

fn prefs() -> MyPluginPrefs {
    load_section("my_plugin").unwrap_or_default()
}

fn store(prefs: &MyPluginPrefs) -> std::io::Result<()> {
    save_section("my_plugin", prefs)
}
```

The engine's own preferences have typed readers and writers. Each `save_*` rewrites only its own fields:

| Name | Kind | What it is |
|---|---|---|
| `renzora::load_language`, `renzora::save_language` | fn | The editor's UI language code (default `"en"`) |
| `renzora::load_update_channel`, `renzora::save_update_channel` | fn | `"auto"` (default: follow the build's own channel), `"stable"` or `"nightly"` |
| `renzora::load_skipped_update`, `renzora::save_skipped_update` | fn | The one release tag the user chose to skip |
| `renzora::load_plugin_update_reminders`, `renzora::save_plugin_update_reminders` | fn | Whether to mention plugin updates unprompted (default on) |
| `renzora::load_disabled_plugins`, `renzora::save_disabled_plugins` | fn | Plugin ids the user turned off, among those installed for all projects. On the web the save returns an `Unsupported` error |
| `renzora::project_disabled_plugins(project)` | fn | Plugin ids a project turns off among its own (`disabled_plugins` in its `project.toml`), read straight from the file |
| `renzora::load_autosave`, `renzora::save_autosave` | fn | An `AutoSaveSettings` |
| `renzora::AutoSaveSettings` | resource | `enabled` (default `true`), `interval_secs` (default 300, read back clamped to 10..3600) |
| `renzora::load_stats_refresh`, `renzora::save_stats_refresh` | fn | A `StatsRefreshSettings` |
| `renzora::StatsRefreshSettings` | resource | Refresh intervals in ms for the status bar and stats panels (`system_monitor_ms`, `render_stats_ms`, `ecs_stats_ms`) and which status-bar readouts show (`show_fps`, `show_ram`, `show_gpu`, `show_rendering_mode`, `show_gpu_name`) |
| `renzora::stat_refresh_throttle` | fn | A run condition that fires at most once per interval, read live from `StatsRefreshSettings` (250 ms without it; `0` is every frame) |
| `renzora::load_ui_toolbar_order`, `renzora::save_ui_toolbar_order` | fn | The UI editor's toolbar group order |
| `renzora::load_inspector_component_order`, `renzora::save_inspector_component_order` | fn | The Inspector's section order, by type id |
| `renzora::load_renderer_backend` | fn | The editor's own backend preference (`RendererBackend`), read before the renderer starts |
| `renzora::load_dev_mode` | fn | The saved developer-mode flag |
| `renzora::load_console_log_limit` | fn | The Console's entry cap, at least 10 |
| `renzora::reset_editor_settings_prefs` | fn | Resets the settings half of `[app]` to defaults, keeping language, update choices, disabled plugins and arrangements. Not available on the web |

```rust
use renzora::bevy::prelude::*;
use renzora::{load_autosave, stat_refresh_throttle};

fn build(app: &mut App) {
    let autosave = load_autosave();
    app.add_systems(Update, refresh_panel.run_if(stat_refresh_throttle(|s| s.render_stats_ms)));
}

fn refresh_panel() {}
```

## For engine crates

Engine crates depend on the layer directly, `renzora_project_api = { path = "../api/renzora_project_api" }`, and write `renzora_project_api::CurrentProject`, `renzora_project_api::settings_path::set_setting` and so on. Every module is flattened onto that crate's root the same way, and `GraphicsQuality` and `QualityGate` are at its root too (`renzora_project_api::GraphicsQuality`), where plugins reach them as `renzora::viewport_types::GraphicsQuality`.

See also [The renzora Namespace](/docs/r1-alpha9/api/namespace) and [Settings](/docs/r1-alpha9/editor/settings).
