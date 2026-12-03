# Editor Features from Code

Everything the editor does that a plugin can hook into, and the call that hooks into it.

[Panels](panels.md) covers *drawing* — this page covers *behaviour*: the registries a [native plugin](native-plugins.md) writes into to add inspector sections, spawn menu entries, keyboard shortcuts, viewport tools, hierarchy icons and console output, plus the shared state every plugin reads.

All of it lives in the **contract crate**, `renzora`, and is glob-re-exported at the crate root. Write `renzora::EditorSelection`, never `renzora::editor_contract::EditorSelection`. Most of the registrations are methods on `App` from one of two traits:

```rust
use renzora::editor_contract::AppEditorExt;   // inspector, presets, tools, shortcuts, icons
use renzora::core::RenzoraShellExt;           // panels, status bar
```

A registration is a build-time act. Call it from your plugin's `build(&self, app: &mut App)`; there is no runtime registration, and nothing is ever unregistered (see [Limits](native-plugins.md#limits)).

## Selection

`EditorSelection` is the resource everything in the editor agrees on. It uses interior mutability, so `Res<EditorSelection>` is enough to change it — a system that only *sets* selection needs no exclusive access and no `ResMut`.

```rust
use renzora::EditorSelection;

fn my_system(selection: Res<EditorSelection>, q: Query<&Name>) {
    for e in selection.get_all() {
        if let Ok(name) = q.get(e) { info!("selected: {name}"); }
    }
}
```

| Method | |
|---|---|
| `get() -> Option<Entity>` | the primary (last-clicked) selection |
| `get_all() -> Vec<Entity>` | everything selected, in click order |
| `set(Option<Entity>)` | replace the selection |
| `set_multiple(Vec<Entity>)` | replace with many |
| `toggle(Entity)` | add/remove one (ctrl-click semantics) |
| `select_range(&visible_order, anchor, target)` | shift-click semantics; you supply the display order |
| `is_selected(Entity) -> bool` | |
| `has_multi_selection() -> bool` | |
| `clear()` | |
| `version() -> u64` | bumps on every change — a cheap dirty check for a `keyed_list_tokened` token |

`version()` is the right dependency for a panel that must rebuild on selection change: comparing it is O(1), where diffing `get_all()` is not.

## Play mode

`PlayModeState` tells you what the editor is doing. The distinctions matter and are easy to get wrong:

| Method | True when |
|---|---|
| `is_editing()` | stopped |
| `is_playing()` / `is_paused()` | full play mode |
| `is_simulating()` | in-editor Simulate — the scene runs, editor chrome stays live |
| `is_in_play_mode()` | Playing or Paused — **deliberately excludes Simulate** |
| `is_scripts_running()` | Playing or Simulating — scripts, physics and animation are ticking |

Use `is_in_play_mode()` to decide whether to hide editor chrome or swap to the game camera; Simulate must read as "not in play mode" there or all that tooling switches off. Use `is_scripts_running()` to decide whether gameplay logic should tick.

Two run conditions ship ready-made: `not_in_play_mode` for editor systems that must stop during play, and `in_three_view` / `in_two_view` for systems whose visuals only make sense through a 3D or 2D camera.

```rust
app.add_systems(Update, my_gizmo_system.run_if(renzora::core::not_in_play_mode));
```

## The inspector

### Declarative fields

Register a component and the inspector builds its section: a header with your icon, one row per field, drag-values and colour pickers and asset slots chosen from the field types.

```rust
use renzora::editor_contract::{
    AppEditorExt, FieldDef, FieldType, FieldValue, InspectorEntry,
};

app.register_inspector(InspectorEntry {
    type_id: "my_glow",
    display_name: "Glow",
    icon: "sun",
    category: "rendering",
    has_fn: |world, e| world.get::<Glow>(e).is_some(),
    add_fn: Some(|world, e| { world.entity_mut(e).insert(Glow::default()); }),
    remove_fn: Some(|world, e| { world.entity_mut(e).remove::<Glow>(); }),
    is_enabled_fn: None,
    set_enabled_fn: None,
    fields: vec![FieldDef {
        name: "Intensity",
        field_type: FieldType::Float { speed: 0.01, min: 0.0, max: 10.0 },
        get_fn: |world, e| world.get::<Glow>(e).map(|g| FieldValue::Float(g.intensity)),
        set_fn: |world, e, v| {
            if let (Some(mut g), FieldValue::Float(f)) = (world.get_mut::<Glow>(e), v) {
                g.intensity = f;
            }
        },
    }],
});
```

`add_fn: None` keeps the component out of the **Add Component** overlay; `remove_fn: None` hides the section's toggle and trash controls. `is_enabled_fn` + `set_enabled_fn` together give the section a toggle switch.

`category` is the **Inspector page** the card appears on, and the group it is listed under in Add Component. Use one of these ids (they are `renzora::inspector_pages::InspectorPage::ALL`, in the order the Inspector's page strip shows them):

| `category` | Page | For |
|---|---|---|
| `"object"` | Object | Transform, and anything describing the entity itself |
| `"rendering"` | Rendering | Meshes, materials, decals, LODs, text, sprites |
| `"lighting"` | Lighting | Lights, light probes, ray-traced GI |
| `"camera"` | Camera | The camera and its image effects: bloom, tonemapping, anti-aliasing, depth of field, motion blur |
| `"environment"` | Environment | Sky, atmosphere, clouds, fog, water, wind, terrain |
| `"post_process"` | Post Process | SSAO, SSR, shader post effects |
| `"physics"` | Physics | Bodies, colliders, joints, ragdolls |
| `"animation"` | Animation | Animators and clips |
| `"scripting"` | Scripting | Scripts, gameplay components |
| `"audio"` | Audio | Players and listeners |
| `"navigation"` | Navigation | Navmesh volumes, obstacles, agents |
| `"networking"` | Networking | Replication |
| `"ui"` | UI | Game UI nodes (offered only inside a UI canvas) |
| `"particles"` | Particles | Particle effects |

Older names still land somewhere sensible, so a plugin built before the pages existed keeps working: `"transform"`, `"general"` and `"component"` go to Object, `"effects"` to Particles, `"gameplay"` to Scripting, and a `"rendering"` entry whose `type_id` names a sky, fog, cloud or water component goes to Environment (SSAO and SSR to Post Process). Anything unrecognised goes to Object. Camera-page components are offered in Add Component only on a camera.

The field types available: `Float { speed, min, max }`, `Int { min, max }`, `Vec3 { speed }`, `Bool`, `Color`, `ColorRgba`, `String`, `ReadOnly`, `Asset { extensions }`, `AssetCreatable { extensions, create_fn }`, `Enum { options }`, `DynamicEnum { options }`, `CheckedEnum { options, warning }`, and `Button { icon }`.

`CheckedEnum` is an `Enum` (it speaks labels, `FieldValue::Enum`) whose options can each carry a warning. `warning` is `fn(&World, Entity, usize) -> Option<String>`, asked once per option index: an option it answers `Some(reason)` for gets an amber warning icon in the dropdown with `reason` as its tooltip, and the same icon shows beside the box while that option is selected. The options stay selectable, because a warning describes the world as it is now and that can change after the choice is made. The answers are re-read every frame, so a warning that depends on other entities (the rendering mode, an effect elsewhere on the camera) appears and clears by itself. The Camera section's Anti-Aliasing row is the example (`crates/renzora_antialiasing/editor`).

`app.inspector_reads::<C>(type_id)` declares that a section's fields read component `C` on the inspected entity and nothing else, so they update only when it changes instead of on every frame; call it once per component, and only when no field reads a resource, asset or other entity. `register_inspectable` does it for you. See [Custom Inspector Fields](../editor-dev/inspector-fields.md#declaring-what-a-section-reads).

`app.extend_inspector(type_id, fields)` adds rows to a section another crate owns, without that crate depending on yours. The rows land at the end of the section's settings, above any buttons that close it (the Camera section's Snap to Viewport stays last), whichever plugin builds first, and a row with a name already there replaces it. The Camera section's Anti-Aliasing and Tonemapping rows are added this way, from their own crates; each reads and writes its own component, so only where the setting is drawn changes.

Three of those have traps worth naming. **`Int` is not cosmetic** — a `set_fn` that rounds into an integer field *must* pair with `FieldType::Int`, or the widget's fractional drag model and your rounded re-read fight each other and the value visibly stutters mid-drag. **`Button` has no value**: its `get_fn` should return `None`, and a click calls `set_fn` with `FieldValue::Bool(true)` as the press signal. **`DynamicEnum` speaks indices**, not labels — `FieldValue::Float(idx)` — which is what makes it keyframeable.

`register_inspectable::<T>()` is the shortcut when your component derives `Inspectable`: it registers the type for reflection *and* the generated entry in one call. See [Custom Inspector Fields](../editor-dev/inspector-fields.md) for the derive attributes.

### Native drawers

When declarative fields are not enough — conditional rows, a custom widget, a button that depends on other state — register a drawer instead. It gets `&mut World` and returns the root entity of a `bevy_ui` subtree, so the whole of [ember](panels.md) is available:

```rust
app.register_native_inspector_ui("my_glow", |world, entity| { /* -> Entity */ });
```

The `type_id` must match the `InspectorEntry` you registered. A drawer replaces the field rows; the section header stays.

## Spawning

### Entity presets

An entry in the hierarchy's spawn overlay:

```rust
use renzora::editor_contract::EntityPreset;

app.register_entity_preset(EntityPreset {
    id: "my_plugin.beacon",
    display_name: "Beacon",
    icon: "lighthouse",
    category: "Lights",
    spawn_fn: |world| {
        world.spawn((Name::new("Beacon"), Transform::default(), Beacon)).id()
    },
});
```

Give what you spawn a `Name`. The hierarchy panel queries `(Entity, &Name)`, so an unnamed entity has no row, cannot be clicked, cannot be selected and gets no gizmo — and the scene serializer only writes named entities, so it also vanishes on reload.

### Scene starters

The cards on the hierarchy's empty-state picker, for filling a blank scene in one click:

```rust
use renzora::editor_contract::SceneStarter;

app.register_scene_starter(SceneStarter {
    id: "my_plugin.arena",
    title: "Physics Arena",
    description: "A floor, four walls and a camera.",
    icon: "cube",
    spawn_fn: |world| { /* spawn as much as you like */ },
});
```

`spawn_fn` may spawn any number of entities, insert resources, or switch workspace. Re-registering an existing id is ignored rather than replacing.

### Adding to a new World Environment

When the editor spawns a World Environment (the preset, or the New Environment starter), it triggers `renzora::WorldEnvironmentSpawned` on the new entity. Observe it to put your part of the sky on the entity; this is how the engine's clouds get there without the preset naming them:

```rust
app.add_observer(|spawned: On<renzora::WorldEnvironmentSpawned>, mut commands: Commands| {
    commands.entity(spawned.entity).insert(MyHaze::default());
});
```

`outdoor_daylight` is set for the New Environment starter's clear mid-morning look, so a component with a look of its own can match it. A scene being loaded does not fire it; it already carries what it was saved with.

### Hierarchy icons

So the tree shows your component with its own glyph instead of the generic one:

```rust
use renzora::editor_contract::ComponentIconEntry;

app.register_component_icon(ComponentIconEntry {
    type_id: std::any::TypeId::of::<Beacon>(),
    name: "Beacon",
    icon: "lighthouse",
    color: [255, 200, 120],
    priority: 10,
    dynamic_icon_fn: None,
});
```

`priority` breaks ties when an entity has several registered components — higher wins, which is how a camera outranks the mesh it also carries. `name` is what the hierarchy's filter-by-type control shows. `dynamic_icon_fn` lets the icon depend on entity state (an on/off light, a playing/stopped emitter).

### Hierarchy right-click actions

Add your own row to the menu a right-click on a Hierarchy row opens. World partition's **Partition into cells** is one of these.

```rust
use renzora::{EntityAction, RegisterEntityAction};

app.register_entity_action(
    EntityAction::new("light_beacons", |world, clicked| {
        // Act on the selection when the clicked row is part of it, as Delete
        // does, or on `clicked` alone.
    })
    .label("hierarchy.action.light_beacons", "Light beacons")
    .icon("lighthouse")
    .applies_to(|world, entity| world.get::<Beacon>(entity).is_some()),
);
```

`applies_to` decides which rows offer it (the default is every row); `run` gets the right-clicked entity and full `&mut World`. Registering the same id again replaces the earlier action. The rows appear above Delete, and not on UI canvas rows.

## Accepting files dragged from the Assets panel

While a file is dragged out of the Assets panel, the editor holds a `renzora::AssetDragPayload` resource: the dragged paths, and `is_detached` once the pointer has moved far enough to count as a drag. Any panel can be a drop target. Put `renzora::ui::UiCursor` on the node that accepts drops, and on the frame the left button is released, take the paths if the pointer is over it:

```rust
use renzora::AssetDragPayload;
use renzora::ui::UiCursor;

#[derive(Component)]
struct MyDropZone;

fn accept_drop(
    mouse: Res<ButtonInput<MouseButton>>,
    payload: Option<Res<AssetDragPayload>>,
    zones: Query<&UiCursor, With<MyDropZone>>,
) {
    if !mouse.just_released(MouseButton::Left) {
        return;
    }
    let Some(payload) = payload.filter(|p| p.is_detached) else { return };
    if !zones.iter().any(|c| c.cursor_over()) || !payload.matches_extensions(&["png"]) {
        return;
    }
    for path in &payload.paths {
        // An absolute path inside the project.
    }
}
```

The Assets panel removes the resource that same frame, through `Commands`, so every system in the frame still sees it. While the payload exists and `is_detached` is set, highlight your drop zone so the user can see it will take the file.

## Keyboard shortcuts

```rust
use bevy::input::keyboard::KeyCode;
use renzora::core::keybindings::KeyBinding;
use renzora::editor_contract::ShortcutEntry;

app.register_shortcut(ShortcutEntry::new(
    "my_plugin.snap_all",
    "Snap Selection to Ground",
    "Transform",
    KeyBinding::new(KeyCode::KeyG).ctrl().shift(),
    |world| { /* &mut World */ },
));
```

The binding you pass is a *default*. It is seeded into `KeyBindings::plugin_bindings` under your id, appears in **Settings → Shortcuts** under your category, and the user can rebind it — after which your default is never consulted again. So the id must stay stable across releases; changing it orphans everyone's rebind.

Use an existing category (`"Camera"`, `"Tools"`, `"Transform"`, …) to group with the built-ins, or any string for a category of your own.

### Taking the keyboard away from the shortcuts

The other direction: a panel that reads raw keystrokes has to stop the editor's own shortcuts firing while the user types, or `g`, `s` and `Delete` reach the scene instead.

```rust
fn claim_keyboard(mine: Res<MyPanelState>, focus: Option<ResMut<renzora::InputFocusState>>) {
    if mine.focused {
        if let Some(mut focus) = focus {
            focus.plugin_wants_keyboard = true;
        }
    }
}
```

`plugin_wants_keyboard` is a **claim, re-made every frame**: the editor ORs it into `ui_wants_keyboard` (the flag every shortcut, the gizmo keys and the camera's WASD already check) and clears it again. Raise it for as long as you want the keys and do nothing when you do not.

That shape, rather than a flag you set and reset, is what makes it safe from a plugin. `ui_wants_keyboard` itself is *computed* each frame from a fixed list of sources (focused text fields, an editing drag value, a focused code editor, play mode) that a plugin cannot join, so writing it directly is a race with whichever system runs second. A claim cannot be lost that way, several plugins can hold one at once without clearing each other's, and a plugin whose panel is no longer the active tab releases the keyboard by having stopped running. The cost is that a claim raised after the editor read it lands a frame late, which is invisible for taking focus on a click.

Register the claiming system through `PanelScope::systems` (the default), not `.always`: a hidden panel that is still claiming the keyboard is a dead editor with no visible cause.

## Viewport tools

A tool is a button on the viewport toolbar with predicates for visibility and active state:

```rust
use renzora::editor_contract::{ToolEntry, ToolSection};

app.register_tool(
    ToolEntry::new("my_plugin.paint", "paint-brush", "Paint (B)", ToolSection::Shelf("myplugin.a-paint"))
        .order(10)
        .visible_if(|world| world.get_resource::<MyMode>().is_some())
        .active_if(|world| world.resource::<MyMode>().painting)
        .on_activate(|world| { world.resource_mut::<MyMode>().painting = true; }),
);
```

Every tool renders in the tool group that leads the viewport toolbar on the left. Sections decide its order there:

| `ToolSection` | Where |
|---|---|
| `Transform` | first, with select / move / rotate / scale |
| `Terrain` | the context-sensitive terrain group |
| `Custom(key)` | a new group after the built-in ones |
| `Shelf(group)` | after those, one group per `group`, before Undo / Redo; primary viewport only |

A long run of always-visible buttons makes the toolbar wrap onto a second line. So the early sections are for the few buttons that *choose a mode*, and `Shelf` groups are for what a mode reveals (its brushes, its select modes, its ops), hidden with `visible_if` while the mode is off.

Shelf groups render **alphabetically by group string**, globally across all crates. A toolset whose groups must hold a fixed order encodes it in the id, the way terrain does: `terrain.a-sculpt` → `terrain.b-paint` → `terrain.c-foliage-brush`.

`on_activate` runs as a deferred editor command, so it gets `&mut World` safely from a click handler that is `&World`-only.

An active tool is drawn with an accent **fill**, which is what says only one tool in a group can be lit at a time. A **toggle** is not chosen out of a group — it is simply on — so it asks for the tinted-glyph style instead, the way the viewport's Grid button does:

```rust
use renzora::editor_contract::ToolActiveStyle;

ToolEntry::new("my_plugin.snap", "magnet", "Snap", ToolSection::Shelf("myplugin.z-view"))
    .active_if(|world| world.resource::<MyMode>().snapping)
    .active_style(ToolActiveStyle::Tint)
```

This is the *contract-crate* way to add a toolbar button. The [ember toolbar functions](panels.md#viewport-toolbar-and-strips) are the other way, and they differ: `ToolEntry` gives you a standard icon button with the editor's own predicates and arrangement; `register_viewport_tool_group` gives you a blank slate to build any widget into. Use `ToolEntry` unless you need a control the button shape cannot express.

## Hierarchy footer buttons

The row of icon buttons at the bottom of the Hierarchy panel takes plugin buttons the same way:

```rust
use renzora::{place_above_selection, EditorSelection, HierarchyFooterButton, HierarchyRenameRequest};

app.register_hierarchy_footer_button(
    HierarchyFooterButton::new("my_plugin.new_marker", "map-pin", "New Marker")
        .order(20)
        .visible_if(|world| world.get_resource::<MyMode>().is_some())
        .on_activate(|world| {
            let e = world.spawn((Name::new("marker"), Transform::default(), Visibility::default())).id();
            place_above_selection(world, e);
            if let Some(sel) = world.get_resource::<EditorSelection>() {
                sel.set(Some(e));
            }
            HierarchyRenameRequest::request(world, e);
        }),
);
```

Buttons sit left to right by `order`. The built-ins use 0 (New Group), 100 (Duplicate) and 1000 (Delete), so a button that creates something belongs between 0 and 100. `visible_if` is asked every frame; a hidden button is collapsed, not removed. `on_activate` runs as a deferred editor command, and one press should be one undo step: record what it spawned on the undo stack (in-workspace crates use `renzora_undo::record_spawned`).

Something created from the footer goes where the user is looking, which in 2D is also where it draws: directly above the selection, in the selection's parent, or at the top of the scene with nothing selected. Three helpers do the placing, for an entity that was just spawned at its parent's origin:

| Function | Puts `new` |
|---|---|
| `place_above_selection(world, new)` | directly above the primary selection, in its parent; at the top of the scene with nothing selected |
| `place_above(world, new, Some(anchor))` | directly above `anchor`, in its parent (`None`: the top of the scene) |
| `place_first_in(world, new, Some(parent))` | first among `parent`'s children, the top of that group (`None`: the top of the scene) |

For a scene root they renumber `HierarchyOrder` so the order holds when the scene is saved; for a child they insert it into the parent's `Children`. `HierarchyRenameRequest::request(world, entity)` opens the Hierarchy's inline rename on it, the way a double-click does.

## Console output

The Console panel reads a process-global buffer, so a plugin logs into it with a plain function call — no resource, no system param:

```rust
use renzora::core::console_log::{console_error, console_info, console_success, console_warn};

console_info("my-plugin", "scanned 412 meshes");
console_warn("my-plugin", format!("{n} meshes have no UVs"));
```

The first argument is a category, used for the Console's filter chips — use one stable string per plugin. The `clog_info!` / `clog_success!` / `clog_warn!` / `clog_error!` macros take format arguments directly.

Bevy's own `info!` / `warn!` / `error!` also reach the console through the tracing layer, so an ordinary Bevy log is not lost — but it lands with the module path as its category rather than a name you chose.

### Content problems

The Problems panel is fed by the `ContentProblems` resource, keyed by asset path. A validator plugin — an importer that checks what it imported, a lint that runs over the scene — publishes into it:

```rust
use renzora::content_problems::{ContentProblem, ContentProblems, ProblemSeverity};

fn report(mut problems: ResMut<ContentProblems>) {
    problems.set("models/tree.glb", vec![ContentProblem { /* … */ }]);
}
```

`set(path, problems)` replaces everything recorded for that path, `clear_path(path)` removes it, and `error_count()` / `warning_count()` drive the panel's badge. Replacing rather than appending is deliberate: a re-validation should not stack duplicates of the problems it just re-found.

## Localization

Every user-visible string should go through the contract crate's translation table:

```rust
use renzora::lang::{t, t_args, t_or};

t("menu.file")                                   // -> the active language's text
t_or("my_plugin.title", "My Plugin")             // -> fallback if the key is missing
t_args("my_plugin.count", &[("n", "12")])        // -> interpolated
```

A plugin ships its own keys by registering a pack at build time:

```rust
renzora::lang::register_pack_str(include_str!("../locales/en.toml"))?;
```

**A missing translation is not an error** — `t()` returns the key itself. That is why a plugin that accidentally links its own copy of `renzora` renders raw keys (`menu.file`, `common.settings`) everywhere with nothing logged: it got a private, empty translation table. If you ever see that, the shared image is the thing to check. See [Localization](localization.md).

## Project and lifecycle

| | |
|---|---|
| `CurrentProject` | the open project — paths, settings, name |
| `SplashState` | the boot state machine; `OnEnter(SplashState::Editor)` is where a plugin spawns scene content |
| `SaveSceneRequested` | trigger it to ask the editor to save; how the autosave plugin works |
| `GameEvent` | the broadcast event bus shared with scripts — `app.add_observer(\|t: On<GameEvent>\| …)` |

**Spawn on `OnEnter(SplashState::Editor)`, not `Startup`.** The project-load teardown despawns everything carrying a `Name` and it runs *after* `Startup`, so a named entity spawned in `Startup` appears and then vanishes.

## Making a plugin's edits undoable

Implement `UndoCommand` and hand it to `execute`. The trait, the stacks and the
entry points are in the contract crate for exactly this reason, so a plugin
pushes onto the same history Ctrl+Z reads.

```rust
use renzora::undo::{execute, UndoCommand, UndoContext};

struct TintEdit { entity: Entity, before: Color, after: Color }

impl UndoCommand for TintEdit {
    fn label(&self) -> &str { "tint" }
    fn execute(&mut self, world: &mut World) { write_tint(world, self.entity, self.after); }
    fn undo(&mut self, world: &mut World) { write_tint(world, self.entity, self.before); }
}

execute(world, UndoContext::Scene, Box::new(TintEdit { entity, before, after }));
```

`execute` applies the command and records it. Use `record` instead when the
mutation has already happened and you only want it on the stack.

**Do not define your own copy of the trait or the stacks.** They are shared
through `renzora_dylib` so the `TypeId`s are singular; a private copy pushes onto
a stack the editor's Ctrl+Z never reads, which is worse than recording nothing,
because the edit then *looks* undoable.

## Moving the viewport camera

Insert a `CameraViewRequest`. It is a one-shot resource: the camera controller in
`renzora_camera` applies it and removes it on the same frame.

```rust
use renzora::CameraViewRequest;

// Put the camera somewhere and aim it. The orbit pivot lands on the target, so
// the drag the user does next is about the thing they were just shown.
world.insert_resource(CameraViewRequest::LookAt {
    eye: Vec3::new(15.0, 11.0, 15.0),
    target: Vec3::ZERO,
});

// Or frame an entity and its descendants, exactly as the F key does.
world.insert_resource(CameraViewRequest::Frame(entity));
```

The full set is `ZoomIn`, `ZoomOut`, `ResetZoom`, `FrameAll`, `Frame(Entity)`,
`LookAt { eye, target }` and `SetOrbit { focus, yaw, pitch, distance }`. The last
three exist for callers that are not a person at a menu: a plugin, a test, or an
agent driving the editor.

**Do not write the camera's `Transform`.** It looks like it should work, it
reports success, and nothing happens: the controller recomputes that transform
from its orbit state every frame, so the write is gone before the next render.
There is no warning, because from the ECS's point of view nothing went wrong.

Requests are ignored during play mode, where the game owns the camera.

## GPU pass attribution

If your plugin adds its own render pass, tell the GPU Pass Breakdown what drives it, so a user profiling a slow frame sees *your entities* rather than an unexplained pass name:

```rust
app.register_gpu_pass_source::<MyEffect>("my_effect_", "effect");
```

Every pass whose name starts with `my_effect_` is then attributed to the live entities carrying `MyEffect`, labelled with that noun. See [Profiling](../editor-dev/profiling.md).

## Post-process effects

A fullscreen effect needs no plugin: it is a `.wesl` file that declares its own sliders, added to a Post Process component. See [Post-Processing Effects](post-processing.md). A plugin that needs more than one fragment pass registers a render pass with `add_render_pass` instead.

## What a plugin still cannot do

- **Reach the editor's concrete undo commands.** The undo *core* is in the contract crate, so a plugin's edits can be undoable: see [Making Edits Undoable](../editor-dev/undo.md) and the section below. What stays out of reach is `renzora_undo`'s own command types (`SpawnShapeCmd`, `ReparentCmd`, …), because those need crates a plugin cannot link. Implement `UndoCommand` for your own edit instead.
- **Unregister anything.** Registries are append-only for the life of the `App`, because Bevy cannot withdraw a system and unmapping a plugin's image would dangle every function pointer it left behind.
- **Reach another `renzora_*` crate.** Only `bevy` and `renzora` (with the UI framework as `renzora::ui`) are linkable. If you need a type from elsewhere, that type belongs in the contract crate — which is the rule the engine's own crates follow, and the reason this list is as short as it is.

## See also

- [Editor Panels from a Plugin](panels.md) — the UI half
- [Native Plugins](native-plugins.md) — how a plugin is built and loaded
- [Custom Inspector Fields](../editor-dev/inspector-fields.md) — the `Inspectable` derive
- [Making Edits Undoable](../editor-dev/undo.md) — for in-workspace crates, which can
- [Plugin API Status](plugin-api-status.md) — what is stable and what is not
