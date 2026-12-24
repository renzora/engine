# Shell API

The editor's chrome as a plugin sees it: panels, status-bar items and top-bar buttons, the key map, the events the editor fires at other crates, the Inspector's pages, undo and redo, and the rows a plugin adds to the create-file, Assets and Hierarchy menus. Unlike the [Editor API](/docs/r1-alpha9/api/editor), none of it needs the `editor` feature: the UI framework builds its panels from these registries in shipped games too.

**Crate:** `renzora_shell_api` · **Plugins and scripts:** at the root of `renzora`, plus the modules `renzora::keybindings`, `renzora::inspector_pages`, `renzora::undo`, `renzora::create_menu`, `renzora::asset_actions`, `renzora::entity_actions`

The shell items and the editor events are flat at the root (`renzora::RenzoraShellExt`, `renzora::PausePhysics`) and also under `renzora::core` (`renzora::core::RenzoraShellExt`), the older path. The modules `shell` and `editor_events` are reachable by name too (`renzora::shell`, `renzora::editor_events`).

## Panels, status bar and top bar

`RenzoraShellExt` adds methods to `App`. A panel's metadata goes here; its content is built with the UI framework, `renzora::ui`, as [Editor Panels from a Plugin](/docs/r1-alpha9/extending/editor-panels) explains. Buttons and clickable status items never call into your plugin: they write a `ShellActionInvoked` message carrying your id, and your plugin reads it.

| Name | Kind | What it is |
|---|---|---|
| `renzora::RenzoraShellExt` | trait | `register_shell_panel(id, title, icon, category)`, `register_shell_status_item(item)`, `register_shell_action(item)` (a labelled chip at the right of the top bar), `register_shell_tool(item)` (an icon beside the Settings gear) |
| `renzora::ShellPanelRegistry` | resource | `panels`: a map from panel id to `ShellPanelInfo` |
| `renzora::ShellPanelInfo` | struct | `title`, `icon` (Phosphor name), `category` (where Add Panel lists it) |
| `renzora::NativePanelExt` | trait | `register_native_panel(id)`: your crate builds this panel's content itself, so the shell leaves it alone |
| `renzora::NativePanelIds` | resource | The ids registered that way |
| `renzora::ShellStatusItem` | struct | A status-bar item: `id`, `align`, `order`, `render: fn(&World) -> Vec<ShellStatusSegment>` (run every frame, so it shows live values) |
| `renzora::ShellStatusAlign` | enum | `Left`, `Right`, or `Ready` (in place of the "Ready" label while the item returns segments; return none when idle) |
| `renzora::ShellStatusSegment` | struct | One piece of a status item: `icon`, `text`, `color`, `bar`, `action`, `priority`. `ShellStatusSegment::new(icon, text, color)`, then `.bar(..)`, `.action(id)` (a click invokes that shell action) and `.priority(n)` (lower is hidden sooner on a narrow status bar; default `0`) |
| `renzora::ShellStatusBar` | enum | A progress bar after the text: `Busy` (no known total, animated) or `Fraction(0.0..=1.0)` |
| `renzora::ShellStatusRegistry` | resource | `items` |
| `renzora::ShellActionItem` | struct | A top-bar button: `id`, `icon`, `label: Option<fn() -> String>`, `color: Option<[u8; 3]>`, `tooltip: fn() -> String`, `order`. Label and tooltip are functions so they follow a language change |
| `renzora::ShellActionRegistry` | resource | `items` (chips) and `tools` (icons by the gear; their `label` and `color` are ignored) |
| `renzora::ShellActionInvoked` | message | `ShellActionInvoked(id)`: a button, status segment or any other code asked for action `id`. `ShellActionInvoked::invoke(world, id)` sends one from an exclusive system, and does nothing if no plugin registered an action |
| `renzora::ACTION_MARKETPLACE` | constant | `"marketplace.open"`, the Marketplace overlay's action id |
| `renzora::ShellReadyStatus` | resource | `label: Option<String>`, `color`: replaces the status bar's "Ready" text while `label` is `Some` |
| `renzora::EDITOR_OS_FRAME` | constant | Whether the editor window uses the operating system's title bar and frame |
| `renzora::exit_now(code)` | function | Leave the process immediately, skipping exit handlers (flushes stdout and stderr first). Not on the web. `RENZORA_FULL_TEARDOWN=1` restores a normal exit |
| `renzora::restart_process()` | function | Relaunch this executable with the same arguments, then `exit_now(0)`. It asks nobody about unsaved work; insert `renzora::RequestEditorRestart` for that. Not on the web |
| `renzora::set_restart_project(project)` | function | Which project `restart_process` comes back to (`None` for the start screen). The launcher sets it as projects open and close. Not on the web |

```rust
use renzora::{RenzoraShellExt, ShellActionInvoked, ShellActionItem, ShellStatusAlign, ShellStatusItem, ShellStatusSegment};

fn enemy_status(world: &World) -> Vec<ShellStatusSegment> {
    let count = world.get_resource::<Enemies>().map_or(0, |e| e.0);
    vec![ShellStatusSegment::new("skull", format!("{count} enemies"), [220, 220, 220]).action("my_plugin.open")]
}

app.register_shell_status_item(ShellStatusItem {
    id: "my_plugin.enemies",
    align: ShellStatusAlign::Right,
    order: 0,
    render: enemy_status,
})
.register_shell_action(ShellActionItem {
    id: "my_plugin.open",
    icon: "skull",
    label: Some(|| "Enemies".to_string()),
    color: None,
    tooltip: || "Open the enemy list".to_string(),
    order: 0,
})
.add_systems(Update, open_on_action);

fn open_on_action(mut invoked: MessageReader<ShellActionInvoked>) {
    for ShellActionInvoked(id) in invoked.read() {
        if *id == "my_plugin.open" {
            // Open the panel.
        }
    }
}
```

## Editor events

One-way events the editor triggers so that other crates can act without the editor linking them. Observe one with `app.add_observer(|e: On<TabClosed>| ...)`; trigger one with `commands.trigger(PausePhysics)`.

| Name | Kind | What it is |
|---|---|---|
| `renzora::PausePhysics`, `renzora::UnpausePhysics` | event | Pause or resume the physics simulation |
| `renzora::SeparateModelParts` | event | `entity`: split the meshes under a model part into separate pieces (the Hierarchy's Separate Parts) |
| `renzora::ResetScriptStates` | event | Reset every script's runtime state |
| `renzora::ScriptsReloaded` | event | `names`: scripts that were hot-reloaded |
| `renzora::HotPluginNotice` | event | A native plugin hot-load attempt: `id`, `outcome`, `message` (toast text) |
| `renzora::HotLoadOutcome` | enum | `Loaded`, `NeedsReload` (it also targets the render world, so restart), `Skipped`, `Failed` |
| `renzora::SaveCurrentScene` | event | Save the open scene (sent before play mode) |
| `renzora::SnapshotSceneForSimulate`, `renzora::RestoreSimulateSnapshot` | event | Snapshot the scene on entering Simulate and restore it on Stop |
| `renzora::LoadAutoloadScenes`, `renzora::UnloadAutoloadScenes` | event | Load the project's global scenes on Play and remove exactly those on Stop |
| `renzora::TabClosed` | event | `tab_id`: a document tab was closed, so drop anything cached for it |

```rust
use renzora::{HotLoadOutcome, HotPluginNotice, PausePhysics, TabClosed};

app.add_observer(|tab: On<TabClosed>| {
    let closed = tab.tab_id;
});
app.add_observer(|notice: On<HotPluginNotice>| {
    if notice.outcome == HotLoadOutcome::NeedsReload {
        info!("{}", notice.message);
    }
});

fn pause_from_a_tool(mut commands: Commands) {
    commands.trigger(PausePhysics);
}
```

## Keybindings

`renzora::keybindings` (also `renzora::core::keybindings`). The editor's built-in actions and the user's bindings for them. To add your own shortcut, use `register_shortcut` from the [Editor API](/docs/r1-alpha9/api/editor); its binding is a `KeyBinding` from here.

| Name | Kind | What it is |
|---|---|---|
| `renzora::keybindings::EditorAction` | enum | Every built-in action: camera movement and views, tool modes, selection, edit and file operations, view toggles, play, and the code editor's commands. `display_name()`, `category()`, `EditorAction::all()` |
| `renzora::keybindings::KeyBinding` | struct | `key` (a `KeyCode`), `ctrl`, `shift`, `alt`. `KeyBinding::new(key)`, then `.ctrl()`, `.shift()`, `.alt()`; `display()` gives "Ctrl + S" |
| `renzora::keybindings::KeyBindings` | resource | `bindings` (action to binding), `plugin_bindings` (plugin shortcut id to binding), `rebinding`, `plugin_rebinding` |
| `pressed(action, &keys)` / `just_pressed(action, &keys)` | method | Held, or pressed this frame with exactly the bound modifiers. `just_pressed` is also true once for an action sent with `dispatch` |
| `dispatch(action)` / `dispatch_plugin(id)` | method | Press an action or plugin shortcut from code, for one frame. Works through `Res<KeyBindings>` |
| `get`, `set`, `get_plugin`, `set_plugin`, `set_plugin_default`, `is_plugin_dispatched` | method | Read and change bindings. `set_plugin_default` never overwrites a user's choice |
| `to_persisted()` / `apply_persisted(map)` | method | The bindings that differ from the defaults, as written to `settings.toml`, and reading them back (unknown actions or keys are skipped) |
| `renzora::keybindings::PersistedBinding` | struct | One saved binding: `key` (its display name), `ctrl`, `shift`, `alt` |
| `renzora::keybindings::key_name(key)` | function | A key's display name, such as `"Space"` |
| `renzora::keybindings::bindable_keys()` | function | Every key a binding may use |
| `renzora::keybindings::clear_dispatched_actions` | function | The system that clears dispatched actions each frame. The editor runs it |

```rust
use renzora::keybindings::{EditorAction, KeyBinding, KeyBindings};

fn shortcut_check(bindings: Res<KeyBindings>, keys: Res<ButtonInput<KeyCode>>) {
    if bindings.just_pressed(EditorAction::FocusSelected, &keys) {
        // Frame the selection.
    }
}

fn press_from_code(bindings: Res<KeyBindings>) {
    bindings.dispatch(EditorAction::ToggleGrid);
}

let chord = KeyBinding::new(KeyCode::KeyD).ctrl().shift();
```

## Inspector pages

`renzora::inspector_pages`. The Inspector shows one page of component sections at a time, and Add Component groups the same way. A section picks its page through the `category` string of its `InspectorEntry`.

| Name | Kind | What it is |
|---|---|---|
| `renzora::inspector_pages::InspectorPage` | enum | `Object`, `Rendering`, `Lighting`, `Camera`, `Environment`, `PostProcess`, `Physics`, `Animation`, `Scripting`, `Audio`, `Navigation`, `Networking`, `Ui`, `Particles` |
| `InspectorPage::ALL` | constant | Every page, in rail order |
| `id()` | method | The category string to write: `"object"`, `"rendering"`, `"lighting"`, `"camera"`, `"environment"`, `"post_process"`, `"physics"`, `"animation"`, `"scripting"`, `"audio"`, `"navigation"`, `"networking"`, `"ui"`, `"particles"` |
| `label()`, `display_name()`, `icon()`, `hue()` | method | English name, translated name, Phosphor icon, colour |
| `from_id(id)` | function | The page with that id |
| `for_entry(category, type_id)` | function | Where a registration lands. Older names are mapped (`"effects"` to Particles, `"general"` to Object, ...) and anything unknown goes to Object |

```rust
use renzora::inspector_pages::InspectorPage;

let page = InspectorPage::for_entry("physics", "hover");
let (id, name, icon) = (page.id(), page.display_name(), page.icon());
```

## Undo and redo

`renzora::undo`. Every editor edit is an `UndoCommand` on a stack. A plugin implements the trait for its own edits and pushes them onto the same history Ctrl+Z reads. In a shipped game there are no stacks, and recording is a silent no-op. Guide: [Making Edits Undoable](/docs/r1-alpha9/editor-dev/undo).

| Name | Kind | What it is |
|---|---|---|
| `renzora::undo::UndoCommand` | trait | `execute(&mut self, world)` (runs on the first push and on every redo), `undo(&mut self, world)`, optional `label()` and `merge(other)` (fold a later edit into this one) |
| `renzora::undo::UndoContext` | enum | Which stack: `Scene` (default), `MaterialGraph(String)`, `Lifecycle`, `Other(String)` |
| `renzora::undo::UndoStacks` | resource | Every stack. `active` (the context Ctrl+Z targets), `scene_edited`, `can_undo`, `can_redo`, `labels`, `clear`, `clear_all`, `pop_undo`, `pop_redo`, `push_undo`, `push_redo` |
| `renzora::undo::execute(world, context, cmd)` | function | Run a command and record it. The normal way to make an edit |
| `renzora::undo::record(world, context, cmd)` | function | Record a command whose change already happened |
| `renzora::undo::undo_once(world)` / `redo_once(world)` | function | Undo or redo on the active stack; `false` if there was nothing |
| `renzora::undo::seal(world, &context)` | function | End a gesture (mouse release, text commit) so the next edit starts a new step instead of merging |
| `renzora::undo::active_context(world)` | function | The context Ctrl+Z targets now. Record into this rather than hard-coding `Scene` |
| `renzora::undo::MAX_DEPTH` | constant | 500, the most steps one stack keeps |

```rust
use renzora::undo::{self, UndoCommand};

struct SetHeight {
    entity: Entity,
    old: f32,
    new: f32,
}

impl UndoCommand for SetHeight {
    fn label(&self) -> &str {
        "Set height"
    }
    fn execute(&mut self, world: &mut World) {
        if let Some(mut h) = world.get_mut::<Height>(self.entity) {
            h.0 = self.new;
        }
    }
    fn undo(&mut self, world: &mut World) {
        if let Some(mut h) = world.get_mut::<Height>(self.entity) {
            h.0 = self.old;
        }
    }
}

fn set_height(world: &mut World, entity: Entity, new: f32) {
    let old = world.get::<Height>(entity).map_or(0.0, |h| h.0);
    let context = undo::active_context(world);
    undo::execute(world, context, Box::new(SetHeight { entity, old, new }));
}
```

## Menu rows from a plugin

Three registries let a plugin add rows to menus it does not own. Each is a trait on `App`; registering an id again replaces the earlier row. Labels are a translation key plus the English text to fall back on.

| Name | Kind | What it is |
|---|---|---|
| `renzora::CreateMenuItem` | struct | A "new file" entry in the Assets panel's Add menu (and, with `.attaches()`, the Hierarchy's Attach menu). `CreateMenuItem::new(id, stem, extension, starter)`, then `.label(key, fallback)`, `.subtitle(key, fallback)`, `.icon(name)`, `.folder(dir)` (default `assets`), `.attaches()`, `.opens(f)` (run `f` instead of writing a file, such as opening a gallery). `filename()`, `label_text()`, `subtitle_text()` |
| `renzora::create_menu::CreateStarter` | type | `Box<dyn Fn(bool) -> String>`: the new file's text. The flag is the user's "include boilerplate" preference |
| `renzora::RegisterCreateMenuItem` | trait | `register_create_menu_item(item)` |
| `renzora::CreateMenuRegistry` | resource | `items`, `attachable`, `get` |
| `renzora::AssetAction` | struct | A row in the Assets panel's right-click menu, for files with given extensions. `AssetAction::new(id, scope, &["ext"], run)`, then `.label(..)`, `.icon(..)`. `run: fn(&mut World, &Path)` gets an absolute path |
| `renzora::AssetActionScope` | enum | `File` (the right-clicked file) or `Folder` (shown on a folder that directly holds a matching file) |
| `renzora::RegisterAssetAction` | trait | `register_asset_action(action)` |
| `renzora::AssetActionRegistry` | resource | `items`, `for_file(path)`, `for_folder(dir)` |
| `renzora::EntityAction` | struct | A row in the Hierarchy's right-click menu. `EntityAction::new(id, run)`, then `.label(..)`, `.icon(..)`, `.applies_to(f)`. `run: fn(&mut World, Entity)` gets the right-clicked entity; the selection is in `EditorSelection` |
| `renzora::RegisterEntityAction` | trait | `register_entity_action(action)` |
| `renzora::EntityActionRegistry` | resource | `items`, `for_entity(world, e)` |

The modules are also reachable by name: `renzora::create_menu`, `renzora::asset_actions`, `renzora::entity_actions`.

```rust
use renzora::{AssetAction, AssetActionScope, CreateMenuItem, EntityAction};
use renzora::{RegisterAssetAction, RegisterCreateMenuItem, RegisterEntityAction};

app.register_create_menu_item(
    CreateMenuItem::new("wave", "new_wave", "wave", starter_toml)
        .label("assets.new.wave", "Enemy Wave")
        .icon("waves")
        .folder("waves"),
)
.register_asset_action(
    AssetAction::new("my_plugin.convert", AssetActionScope::File, &["wave"], convert)
        .label("assets.action.convert_wave", "Convert to New Format")
        .icon("arrows-clockwise"),
)
.register_entity_action(
    EntityAction::new("my_plugin.freeze", freeze)
        .label("hierarchy.action.freeze", "Freeze Height")
        .applies_to(|world, entity| world.get::<Height>(entity).is_some()),
);
```

## For engine crates

Engine crates depend on the layer directly, `renzora_shell_api = { path = "../api/renzora_shell_api" }`, and write `renzora_shell_api::RenzoraShellExt`, `renzora_shell_api::undo::execute`, `renzora_shell_api::keybindings::KeyBindings`.

Every path and example on this page is compiled by `crates/shared/renzora_sdk/tests/api_shell.rs`.
