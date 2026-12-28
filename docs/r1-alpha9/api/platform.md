# Platform API

This layer is what the engine knows about the machine and the install it runs from: the engine version, native plugins and their updates, the Rust compiler scripts need, the companion process, the project file index, child processes, sign-in state, NVIDIA's DLSS libraries, world streaming, `renzora://` links, window resizing and the desktop session's windowing backend. Plugin authors use it most: `renzora::plugin!` declares a native plugin, and the rest lets a plugin hand heavy work to the companion, find files without walking the project, or hold a loading screen until its own content is built.

**Crate:** `renzora_platform_api` · **Plugins and scripts:** at the root of `renzora`, with `renzora::version`, `renzora::app_link`, `renzora::child_process`, `renzora::dlss_runtime`, `renzora::resize` and `renzora::desktop_session` as modules

Most of this layer is flattened onto the root (`renzora::CompanionJobs`, `renzora::PluginInventory`, `renzora::SceneLoadWork`). Every module is also reachable by name (`renzora::companion::CompanionJobs`, `renzora::streaming::world_streaming_active`), and the same names answer under `renzora::core::...` too. The modules that are **not** flattened are `version`, `app_link`, `child_process`, `dlss_runtime`, `resize` and `desktop_session`, because their names (`push`, `take`, `display`, `RELEASE`, `is_wayland`) mean nothing without the module in front.

## Engine version

| Name | Kind | What it is |
|---|---|---|
| `renzora::version::ENGINE_VERSION` | const `&str` | The engine version in the `r1-alphaN` scheme, such as `"r1-alpha9"`: what docs folders, release tags and everything shown to a user use |
| `renzora::version::BuildChannel` | enum | `Dev` (built from a checkout), `Nightly` (a dated prerelease), `Release` (a tagged release) |
| `renzora::version::channel` | fn | This build's channel. A release tag equal to `ENGINE_VERSION` is a release, any other tag is a nightly, no tag is dev |
| `renzora::version::release_tag` | fn | The exact GitHub release tag this binary was published under, or `None` for a build from source |
| `renzora::version::build_commit` | fn | The commit CI built this from, if stamped |
| `renzora::version::fallback_tag_prefix` | fn | `"<ENGINE_VERSION>-nightly-"`: the tag prefix a dev build matches nightlies against |
| `renzora::version::host_platform_key` | fn | This binary's platform key (`windows-x64`, `linux-arm64`, `macos-arm64`, ...), or `None` on a platform with no published builds |
| `renzora::version::display` | fn | The version for display: the release tag, or `"r1-alpha9 (dev)"` |

```rust
use renzora::version::{self, BuildChannel, ENGINE_VERSION};

fn about_line() -> String {
    match version::channel() {
        BuildChannel::Dev => format!("{ENGINE_VERSION}, built from source"),
        BuildChannel::Nightly | BuildChannel::Release => version::display(),
    }
}
```

## Declaring a native plugin

A native plugin is a Bevy plugin shipped as source and compiled on the machine that installs it, against the editor's staged SDK. See [Native Plugins](/docs/r1-alpha9/extending/native-plugins) for the whole workflow.

| Name | Kind | What it is |
|---|---|---|
| `renzora::plugin!` | macro | `renzora::plugin!(MyPlugin)` or `renzora::plugin!(MyPlugin, Runtime)`. Emits the entry point the loader finds the plugin by. Takes an expression, so `renzora::plugin!(MyPlugin::new(4))` works. Scope `Editor` (the default) keeps the plugin to the editor; `Runtime` also loads it in a shipped game |
| `renzora::editor!` | macro | Editor-only code written inline, items or statements. Compiled where the plugin loads beside the editor, left out when the plugin is compiled into a lean game |
| `renzora::NativePluginScope` | enum | `Editor` (0, the default) or `Runtime` (1). `from_byte(u8)`: any unknown byte reads as `Editor` |
| `renzora::WithEditor` | struct | A plugin plus its editor half's `register` function, installed as one plugin. `plugin!` builds it for you; `WithEditor::new(plugin, register)` |
| `renzora::NATIVE_PLUGIN_ABI_MARKER` | const `&[u8]` | The bytes that open the ABI record the loader searches a built library for |
| `renzora::NATIVE_PLUGIN_ABI_RECORD_LEN` | const `usize` | The record's fixed size, 128 bytes |
| `renzora::native_plugin_abi_record` | const fn | Builds the record: marker, stamp, NUL padding. Used by `plugin!`; a stamp that does not fit is a compile error |

Rules the macro enforces:

- **One call per plugin, at the crate root.** It names the plugin's entry symbol for you; writing it by hand fails silently (a misspelt or mangled symbol is "not a plugin" to the loader).
- **The editor half goes in `src/editor.rs` or `src/editor/mod.rs`**, with one entry point, `pub(crate) fn register(app: &mut App)`. Do not declare `mod editor;` yourself: `plugin!` declares it and runs `register` right after your plugin's `build`. A plugin compiled into a lean game never reads the folder, so code there may use the editor contract (`AppEditorExt`, `InspectorEntry`) freely.
- **Never `cargo build` a plugin's folder.** The plugin compiles only through the editor's driver; under plain cargo, `plugin!` stops with a compile error explaining why (it would build a second Bevy).
- A cargo feature cannot switch editor code off in a plugin, because a native plugin is compiled with no features of its own. Use the editor folder or `renzora::editor!`.

```rust
use renzora::bevy::prelude::*;

pub struct SpinThing;

impl Plugin for SpinThing {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, spin);
        renzora::editor! {
            info!("loaded beside the editor");
        }
    }
}

fn spin() {}

renzora::plugin!(SpinThing, Runtime);
```

## Plugins on disk

The native plugin loader reports what it found to `PluginInventory`, so a panel can list exactly the set the engine loaded. Disabling or deleting a plugin takes effect at the **next launch**: Bevy cannot withdraw what a plugin already added to the app.

| Name | Kind | What it is |
|---|---|---|
| `renzora::PluginInventory` | resource | `entries: Vec<PluginEntry>` in the order the loader reached them. `record(id, state)`, `record_project(id, state)`, `remove(id, project)`, `sorted()` (by name, case-insensitive) |
| `renzora::PluginEntry` | struct | `id` (the plugin's folder name under `plugins/`, the same on every platform), `state`, and `project` (one of the open project's own, rather than installed for all projects) |
| `renzora::record_project_plugin` | fn | `record_plugin` for one of the open project's own |
| `renzora::project_plugins_dir` | fn | `<project>/plugins`; not created |
| `renzora::project_plugin_thumbnail_path` | fn | `plugin_thumbnail_path` for one of a project's own plugins; `None` when it has no artwork |
| `renzora::delete_project_plugin` | fn | `delete_project_plugin(project, id) -> Result<(), String>`: deletes the plugin's folder from the project. Not on the web |
| `renzora::PluginState` | enum | `Loaded`, `Disabled`, `Untrusted` (in the project, and the user has not agreed to run it), `Skipped(reason)`, `Failed(error)`. `is_active()` is true only for `Loaded` |
| `renzora::record_plugin` | fn | `record_plugin(&mut World, id, state)`, creating the inventory if it is missing |
| `renzora::DisabledPlugins` | resource | `Vec<String>`: the editable copy of the saved disable list. `contains(id)`, `set_enabled(id, on) -> bool` (whether it changed). Save it with `renzora::save_disabled_plugins` |
| `renzora::plugin_dir` | fn | Where plugin `id` lives, searching every plugin root, nearest first. Not on the web |
| `renzora::plugins_dir` | fn | The writable folder new plugins are installed into, created if missing. Not on the web |
| `renzora::plugin_thumbnail_path` | fn | A plugin's store artwork (`thumbnail.webp`, then `.png`, `.jpg`, `.jpeg`); a candidate path even when none exists |
| `renzora::plugin_is_removable` | fn | Whether `id` can be deleted (a plugin sealed inside a macOS app bundle cannot) |
| `renzora::delete_plugin` | fn | `delete_plugin(id) -> Result<(), String>`: moves the plugin out of the writable root. It keeps running until the next launch. Not on the web |
| `renzora::reveal_in_explorer` | fn | Opens a folder, or shows a file inside its folder, in the OS file manager. Does nothing on the web |

```rust
use renzora::bevy::prelude::*;
use renzora::{save_disabled_plugins, DisabledPlugins, PluginInventory, PluginState};

fn report(inventory: Res<PluginInventory>, mut disabled: ResMut<DisabledPlugins>) {
    for entry in inventory.sorted() {
        if let PluginState::Failed(error) = &entry.state {
            warn!("{} failed: {error}", entry.id);
        }
    }
    if disabled.set_enabled("system_monitor", false) {
        let _ = save_disabled_plugins(&disabled.0);
    }
}
```

## Plugin updates

What the marketplace publishes for the installed plugins. The marketplace fills it in; panels that cannot link the marketplace read it.

| Name | Kind | What it is |
|---|---|---|
| `renzora::PluginUpdates` | resource | `entries: Vec<PluginUpdate>`, `installed: Vec<InstalledPluginAsset>`, `checked` (false until a check has completed: "nothing to update" and "not looked yet" are different). `for_plugin(id)`, `for_asset(asset_id)`, `installed_asset(asset_id)`, `ready()` (installable now), `blocked()` (needs a newer editor), `is_empty()` |
| `renzora::PluginUpdate` | struct | `id` (folder name), `asset_id`, `slug`, `name`, `installed_version`, `available_version`, `needs_newer_engine`, `requires_engine` |
| `renzora::InstalledPluginAsset` | struct | A marketplace plugin found on disk: `id`, `asset_id`, `version` |
| `renzora::PluginInstallState` | enum | `Absent` (default), `Installed`, `UpdateAvailable`, `UpdateBlocked`. `PluginInstallState::of(&updates, asset_id)`, `is_installed()`, `is_stale()` |
| `renzora::PluginUpdateReminders` | resource | `bool`, default `true`: whether to mention updates unprompted. Treat it as on when absent |
| `renzora::PluginUpdatesRequested` | resource | Insert to open the marketplace on its Updates view |
| `renzora::PLUGIN_UPDATE_AMBER` | const `(u8, u8, u8)` | The colour for anything with a pending update |
| `renzora::PLUGIN_INSTALLED_GREEN` | const `(u8, u8, u8)` | The colour for "installed and current" |

```rust
use renzora::bevy::prelude::*;
use renzora::{PluginInstallState, PluginUpdates, PluginUpdatesRequested};

fn badge(mut commands: Commands, updates: Res<PluginUpdates>) {
    if updates.checked && updates.ready() > 0 {
        commands.insert_resource(PluginUpdatesRequested);
    }
    let state = PluginInstallState::of(&updates, "asset-123");
}
```

## The Rust toolchain

Scripts and native plugins are compiled on the machine that uses them. This is what the editor knows about the compiler.

| Name | Kind | What it is |
|---|---|---|
| `renzora::RustToolchain` | resource | `Unknown` (default; a game never checks), `Checking`, `Ready`, `Missing { version, rustup_installed, scripts_waiting }`, `Installing { version }`, `Installed { version }`, `Declined`, `Failed(reason)`. `is_ready()` is true for `Ready` and `Installed` |
| `renzora::RustToolchainAnswer` | message | The user's answer to the install offer: `Install` or `NotNow` |

```rust
use renzora::bevy::prelude::*;
use renzora::{RustToolchain, RustToolchainAnswer};

fn offer_install(toolchain: Option<Res<RustToolchain>>, mut answers: MessageWriter<RustToolchainAnswer>) {
    if let Some(RustToolchain::Missing { scripts_waiting: true, .. }) = toolchain.as_deref() {
        answers.write(RustToolchainAnswer::Install);
    }
}
```

## Companion jobs

The companion is a second process that runs heavy work off the editor. A crate asks for a job by kind with serialized arguments, without linking the companion. The companion may be absent or unable to run a kind: then `submit` and `run` return `None` and **you do the work yourself**. See [Companion](/docs/r1-alpha9/editor-dev/companion).

| Name | Kind | What it is |
|---|---|---|
| `renzora::CompanionJobs` | resource | The queue. `submit(kind, target, &args) -> Option<CompanionJobId>` (`None`: do it yourself), `can_run(kind)`, `remote()`. Fields `available` and `starting` (a companion has been launched and has not connected yet). `drain`, `take_cancels`, `set_available`, `set_kinds`, `finish_remote` and `progress_remote` are for the companion's host |
| `renzora::CompanionRemote` | struct | Runs jobs from a worker thread, which has no world. Clone one from `CompanionJobs::remote()` before starting the thread. `available()`, `can_run(kind)`, `run(kind, target, &args, on_progress)` (blocks until the answer; never call it from a system), `run_cancellable(..., &AtomicBool)` |
| `renzora::CompanionJobDone` | message | A job finished: `id`, `kind`, `result: Result<String, String>`. A job lost to a crash arrives as `Err`, so every submitter hears back exactly once |
| `renzora::CompanionJobProgress` | message | `id`, `fraction: Option<f32>`, `note` |
| `renzora::CompanionJobRequest` | struct | A queued request: `id`, `kind`, `payload` (JSON), `target` (shown in the job list) |
| `renzora::CompanionJobId` | type | `u64`, unique within a session |
| `renzora::init_companion_jobs` | fn | Registers the queue and both messages. Call it from every plugin that submits jobs; twice is harmless |
| `renzora::job_args` | module | The argument struct for each job kind, shared by both ends |

The job kinds and their arguments in `renzora::job_args`:

| Struct | Kind string | What it does |
|---|---|---|
| `TextureThumbnail { source, cache, size }` | `"texture_thumbnail"` | Shrinks an image to a square PNG thumbnail |
| `RustScriptBuild { sdk_dir, project, source }` | `"rust_script"` | Compiles a Rust script; answers with the built library's path |
| `RvgBake { model }` | `"rvg_bake"` | Brings a GLB's virtual geometry up to date; answers with `RvgBakeOutcome` as JSON |
| `TextureBake { source, target, role }` | `"texture_bake"` | Bakes an image into a `.rmip` (`role`: `"color"`, `"normal"` or `"linear"`) |
| `RvgMigrate { glb }` | `"rvg_migrate"` | Turns a `.glb` into an `.rvg`; answers with `RvgMigrateOutcome` (`Written`, `AlreadyConverted`, `NameTaken`) |
| `ModelThumbnail { project, model }` | `"model_thumbnail"` | Renders a model's cached thumbnail |
| `MaterialThumbnail { project, material }` | `"material_thumbnail"` | Renders a material's cached thumbnail |
| `ShapeThumbnail { id, path, clear }` | `"shape_thumbnail"` | Renders a built-in shape to a PNG |
| `ProjectIndexWalk { root }` | `"project_index"` | Walks the project; answers with `Vec<IndexedFile>` as JSON |
| `ProfilerRecord { on, game }` | `"profiler.record"` | Starts or stops profiler recording |
| `ProfilerQuery { seconds, limit, over_ms }` | `"profiler.status"`, `"profiler.summary"`, `"profiler.spikes"` | Questions about the recent capture |
| `ProfilerFrameQuery { seconds, limit, frame, pick, schedule }` | `"profiler.frame"` | How one frame ran |
| `RvgBakeOutcome` | | The `"rvg_bake"` answer: `built`, `primitives`, `bytes`, `seconds`, `skipped` |

```rust
use renzora::bevy::prelude::*;
use renzora::job_args::TextureThumbnail;
use renzora::{CompanionJobDone, CompanionJobs};

fn request_thumbnail(mut jobs: ResMut<CompanionJobs>) {
    let args = TextureThumbnail { source: "textures/rock.png".into(), cache: "rock_thumb.png".into(), size: 256 };
    if jobs.submit("texture_thumbnail", "rock.png", &args).is_none() {
        // No companion, or it cannot run this kind: make the thumbnail here.
    }
}

fn hear_back(mut done: MessageReader<CompanionJobDone>) {
    for job in done.read() {
        match &job.result {
            Ok(answer) => info!("{} finished: {answer}", job.kind),
            Err(reason) => warn!("{} failed: {reason}", job.kind),
        }
    }
}

fn from_a_thread(jobs: Res<CompanionJobs>) {
    let remote = jobs.remote();
    std::thread::spawn(move || {
        let args = TextureThumbnail { source: "textures/sand.png".into(), cache: "sand_thumb.png".into(), size: 128 };
        match remote.run("texture_thumbnail", "sand.png", &args, &mut |fraction, note| {}) {
            Some(Ok(path)) => {}
            Some(Err(reason)) => {}
            None => {} // no companion: do the work on this thread
        }
    });
}
```

## The project file index

Every file in the open project, walked once off the main thread and then kept current from the file watcher's changes. Reading it is a map lookup; use it instead of walking folders yourself. See [File Watching](/docs/r1-alpha9/engine-core/file-watching).

| Name | Kind | What it is |
|---|---|---|
| `renzora::ProjectIndex` | resource | `root()`, `ready()` (false until the first walk lands: an empty index then means "not looked yet"), `revision()` (bumped on every change), `len()`, `is_empty()`, `get(relative)`, `files()` (in path order), `with_extensions(&["rvg", "glb"])`. `begin`, `complete` and `apply` are for the engine's indexer |
| `renzora::IndexChange` | enum | `Upsert(IndexedFile)` or `Remove(path)`; removing a folder removes everything under it |
| `renzora::IndexedFile` | struct | `path` (project-relative, `/` separators), `size`, `modified` (Unix seconds). `extension()`, `file_name()`, `IndexedFile::stat(relative, absolute)` |
| `renzora::walk_project` | fn | Walks a folder by the watcher's rules. Slow for a big project: run it on a thread, never in a frame |

```rust
use renzora::bevy::prelude::*;
use renzora::ProjectIndex;

fn list_models(index: Res<ProjectIndex>, mut seen: Local<u64>) {
    if !index.ready() || index.revision() == *seen {
        return;
    }
    *seen = index.revision();
    for file in index.with_extensions(&["rvg", "glb"]) {
        info!("{} ({} bytes)", file.path, file.size);
    }
}
```

## Holding a scene until it is built

After a scene loads, much of it fills in over the next frames. Each owner reports how much it still has to build, under its own id, and the loading screen and physics wait until every count reaches zero. Keep writing zero when you are done: an owner that stops writing leaves its last count behind.

| Name | Kind | What it is |
|---|---|---|
| `renzora::SceneLoadWork` | resource | `set(id, pending)` (zero removes the entry), `get(id)`, `total()`, `holding()` (a freshly loaded scene is still filling in). `set_holding` is for the progress tracker only |

```rust
use renzora::bevy::prelude::*;
use renzora::SceneLoadWork;

fn report_chunks(mut work: ResMut<SceneLoadWork>) {
    let chunks_left = 12;
    if work.get("my_terrain") != chunks_left {
        work.set("my_terrain", chunks_left);
    }
}
```

## World streaming

Shared answers for anything that loads or unloads content by camera distance, so every streamer agrees. See [Streaming](/docs/r1-alpha9/engine-core/streaming).

| Name | Kind | What it is |
|---|---|---|
| `renzora::world_streaming_active` | fn | `(&World) -> bool`. Never on a dedicated server, always in a shipped game, and in the editor only while playing, paused or simulating |
| `renzora::streaming_camera_pos` | fn | `(&mut World) -> Option<Vec3>`. The default game camera, then any active scene camera, then the editor camera. `None` means leave residency as it is |
| `renzora::editor_camera_pos` | fn | `(&mut World) -> Option<Vec3>`: the active editor camera's position |
| `renzora::editor_editing` | fn | `(&World) -> bool`: the editor is open and not playing |

```rust
use renzora::bevy::prelude::*;
use renzora::{streaming_camera_pos, world_streaming_active};

fn stream_props(world: &mut World) {
    if !world_streaming_active(world) {
        return;
    }
    let Some(eye) = streaming_camera_pos(world) else { return };
}
```

## Creating a project

| Name | Kind | What it is |
|---|---|---|
| `renzora::create_project` | fn | `create_project(path, name) -> Result<CurrentProject, _>`: creates the folder, a `project.toml` stamped with this engine version, and an empty `scenes/main.bsn`. Whether an existing folder is acceptable is up to the caller. Not on the web |

```rust
use std::path::Path;
use renzora::create_project;

fn new_demo() {
    match create_project(Path::new("C:/games/demo"), "Demo") {
        Ok(project) => println!("created {}", project.path.display()),
        Err(e) => eprintln!("could not create the project: {e}"),
    }
}
```

## Sign-in state

| Name | Kind | What it is |
|---|---|---|
| `renzora::AuthBridge` | resource | Kept in sync by the marketplace plugin: `window_open`, `signed_in_username`, `avatar: Option<Handle<Image>>` (`None` is normal: draw a placeholder) |
| `renzora::AuthJustSignedIn` | resource | Present for one frame after a sign-in succeeds |
| `renzora::AuthToggleWindowRequest` | resource | Insert to open or close the sign-in window |
| `renzora::AuthSignOutRequest` | resource | Insert to sign out |

```rust
use renzora::bevy::prelude::*;
use renzora::{AuthBridge, AuthToggleWindowRequest};

fn account_button(mut commands: Commands, auth: Res<AuthBridge>) {
    if auth.signed_in_username.is_none() {
        commands.insert_resource(AuthToggleWindowRequest);
    }
}
```

## Child processes

For processes the editor starts. Not on the web.

| Name | Kind | What it is |
|---|---|---|
| `renzora::child_process::tie_to_editor` | fn | `tie_to_editor(&Child, what)`: the child ends when the editor ends, even on a crash (Windows; elsewhere a normal quit ends it). Best effort |
| `renzora::child_process::forward_to_console` | fn | `forward_to_console(stream, category)`: reads a child's output on its own thread into the editor Console. A piped child must be drained like this, or it blocks once the pipe fills |
| `renzora::child_process::read_game_line` | fn | `read_game_line(line, category) -> Option<(LogLevel, String, String)>`: one line a game printed, as the level, category and text of its Console line. For output that does not come from a pipe of your own |

```rust
use std::process::{Command, Stdio};
use renzora::child_process::{forward_to_console, tie_to_editor};

fn launch_tool() -> std::io::Result<()> {
    let mut child = Command::new("my_tool").stdout(Stdio::piped()).spawn()?;
    tie_to_editor(&child, "my tool");
    if let Some(out) = child.stdout.take() {
        forward_to_console(out, "MyTool");
    }
    Ok(())
}
```

## DLSS runtime libraries

The DLSS libraries are not in the download; the editor fetches them (pinned and checksummed) into `~/.renzora/dlss/<release>/`. See [DLSS](/docs/r1-alpha9/rendering/dlss).

| Name | Kind | What it is |
|---|---|---|
| `renzora::dlss_runtime::RELEASE` | const `&str` | The DLSS SDK release the engine is built against |
| `renzora::dlss_runtime::Library` | struct | One library: `name`, `sha256`, `size` |
| `renzora::dlss_runtime::libraries` | fn | This platform's libraries; empty where NVIDIA ships no DLSS |
| `renzora::dlss_runtime::library_url` | fn | A library's download URL at `RELEASE` |
| `renzora::dlss_runtime::license_url` | fn | NVIDIA's licence for the libraries |
| `renzora::dlss_runtime::install_root`, `renzora::dlss_runtime::install_dir` | fn | Where the install goes |
| `renzora::dlss_runtime::libraries_present` | fn | Whether the libraries are beside the executable, in the editor's install, or in `DLSS_SDK` |
| `renzora::dlss_runtime::point_env_at_install` | fn | Points `DLSS_SDK` at the editor's install when it is complete and unset. Call once, first thing in `main`, before any thread starts |
| `renzora::dlss_runtime::DlssInstall` | resource | `Idle` (default), `Downloading { done, total }`, `Installed` (DLSS starts on the next launch), `Failed(reason)` |

```rust
use renzora::dlss_runtime::{libraries, libraries_present, library_url};

fn missing_downloads() -> Vec<String> {
    if libraries_present() {
        return Vec::new();
    }
    libraries().iter().filter_map(library_url).collect()
}
```

## `renzora://` links

How a web page opens something in the editor. Only `renzora://marketplace/<slug>` is understood, and a link can only show something: installing still needs the user to press Install.

| Name | Kind | What it is |
|---|---|---|
| `renzora::app_link::SCHEME` | const `&str` | `"renzora"` |
| `renzora::app_link::AppLink` | enum | `MarketplaceItem { slug }`. `AppLink::parse(url)`, `url()` |
| `renzora::app_link::take` | fn | Every waiting link, oldest first |
| `renzora::app_link::pending` | fn | Whether a link is waiting; cheap enough for a run condition |
| `renzora::app_link::requeue` | fn | Put links back that cannot be handled yet |
| `renzora::app_link::push` | fn | Queue a link; one that does not parse is dropped with a log line |
| `renzora::app_link::take_focus_request` | fn | Whether a link arrived from another process since the last call, so the window should come to the front |
| `renzora::app_link::from_args`, `renzora::app_link::is_link` | fn | The link on this process's command line; whether an argument is one |
| `renzora::app_link::forward` | fn | Hand a link to an editor that is already running; `true` means it took it |
| `renzora::app_link::listen` | fn | Accept links from later launches for the rest of this process |
| `renzora::app_link::register_scheme` | fn | Make this executable the one that opens `renzora://`, per user, on a background thread |
| `renzora::app_link::percent_encode` | fn | Escape a slug for a URL or API path |

```rust
use renzora::bevy::prelude::*;
use renzora::app_link::{self, AppLink};

fn open_links() {
    let mut later = Vec::new();
    for link in app_link::take() {
        match link {
            AppLink::MarketplaceItem { ref slug } if slug.is_empty() => later.push(link),
            AppLink::MarketplaceItem { slug } => info!("show {slug}"),
        }
    }
    app_link::requeue(later);
}
```

## Resize gestures

A resize handle is bigger than the seam it sizes, so its press can land on the content under it. While `ResizeBusy` is set, anything that acts on a left press it decided by position (clear the selection, start a rubber band) must skip it.

| Name | Kind | What it is |
|---|---|---|
| `renzora::resize::ResizeBusy` | resource | `bool`, true for the whole resize gesture. `active()` |
| `renzora::resize::resize_in_flight` | fn | `resize_in_flight(&Option<Res<ResizeBusy>>) -> bool`; false when the resource is absent |
| `renzora::resize::not_resizing` | run condition | Skips the whole system during a resize |

```rust
use renzora::bevy::prelude::*;
use renzora::resize::not_resizing;

fn build(app: &mut App) {
    app.add_systems(Update, start_box_select.run_if(not_resizing));
}

fn start_box_select() {}
```

## Desktop session

winit chooses a windowing backend per process: Wayland or X11 on Linux, AppKit on macOS, Win32 on Windows. Some engine behaviour depends on that choice, most visibly whether `Window::set_cursor_position` is allowed. The answer comes from the display handle the primary window actually holds, not from `WAYLAND_DISPLAY`: a session launched with only `WAYLAND_SOCKET` loses that variable when wayland-client connects, so an environment check run later would mistake it for X11.

| Name | Kind | What it is |
|---|---|---|
| `renzora::desktop_session::is_wayland` | fn | `is_wayland(holder: Option<&RawHandleWrapperHolder>) -> bool`; whether the primary window's chosen backend is Wayland. A missing, not-yet-filled or locked holder reads as `false` (not Wayland) |

```rust
use renzora::bevy::prelude::*;
use renzora::bevy::window::{PrimaryWindow, RawHandleWrapperHolder};
use renzora::desktop_session::is_wayland;

fn on_wayland(holder: Query<&RawHandleWrapperHolder, With<PrimaryWindow>>) -> bool {
    is_wayland(holder.single().ok())
}
```

## For engine crates

Engine crates depend on the layer directly, `renzora_platform_api = { path = "../api/renzora_platform_api" }`, and write `renzora_platform_api::CompanionJobs`, `renzora_platform_api::version::ENGINE_VERSION` and so on. The same modules are flattened onto that crate's root as onto `renzora`'s. Engine crates are not native plugins and never use `plugin!`: they declare themselves with a `[[package.metadata.renzora.plugin]]` table (see [Plugins](/docs/r1-alpha9/extending/plugins)).

See also [The renzora Namespace](/docs/r1-alpha9/api/namespace) and [Project API](/docs/r1-alpha9/api/project).
