# Editor API

The editor contract: the selection, the Inspector's sections and fields, the viewport toolbar, the Hierarchy's presets, starters, icons and footer buttons, plugin shortcuts, the transform gizmo, drag and drop from the Assets panel, and the timeline bridge. Plugin authors who extend the editor use it; a game never sees it.

**Crate:** `renzora_editor_api` · **Plugins and scripts:** at the root of `renzora`, under the `editor` feature

Everything on this page is at the root (`renzora::EditorSelection`, `renzora::float_field!`), but only when `renzora` is built with its `editor` feature, which the editor's copy always is. A plugin with `Runtime` scope keeps this code in its editor half; see [Native Plugins](/docs/r1-alpha8/extending/native-plugins). For a walkthrough of the same calls with more context, read [Editor Features from Code](/docs/r1-alpha8/extending/editor-api).

Most registrations are methods on `App` from one trait, `AppEditorExt`. Call them from your plugin's `build`. Each one creates the registry it writes to if it does not exist yet, so plugin order never matters, and nothing is ever unregistered.

## Registering on the App

| Name | Kind | What it is |
|---|---|---|
| `renzora::AppEditorExt` | trait | Registration methods on `App`, listed below |
| `register_inspector(entry)` | method | Add an Inspector section (an `InspectorEntry`) |
| `extend_inspector(type_id, fields)` | method | Add rows to a section another crate owns |
| `register_inspectable::<T>()` | method | Register a component that implements `InspectableComponent`, including its reflection type and its `inspector_reads` |
| `inspector_reads::<C>(type_id)` | method | Say that section `type_id` reads only component `C`, so its rows re-run only when `C` changes |
| `register_native_inspector_ui(type_id, drawer)` | method | Replace a section's body with your own UI |
| `register_entity_preset(preset)` | method | Add an entry to Add Entity |
| `register_scene_starter(starter)` | method | Add a card to the empty scene's starter picker |
| `register_component_icon(entry)` | method | Give entities with a component an icon in the Hierarchy |
| `register_tool(entry)` | method | Add a button to the viewport toolbar or shelf |
| `register_hierarchy_footer_button(entry)` | method | Add a button under the Hierarchy tree |
| `register_shortcut(entry)` | method | Add a rebindable keyboard shortcut |
| `register_gpu_pass_source::<C>(prefix, noun)` | method | Credit GPU passes named `prefix...` to entities carrying `C` in the GPU Pass Breakdown |

## Selection

`EditorSelection` is the one selection the Hierarchy, the Inspector and the viewport share. It uses interior mutability, so `Res<EditorSelection>` is enough to change it, and a panel holding `&World` can write it too.

| Name | Kind | What it is |
|---|---|---|
| `renzora::EditorSelection` | resource | The selected entities, in order. The first one is the primary selection the Inspector shows |
| `get()` | method | The primary selected entity, if any |
| `get_all()` | method | Every selected entity |
| `set(Some(e))` / `set(None)` | method | Select one entity, replacing the selection, or clear it |
| `set_multiple(vec)` | method | Replace the selection with a list |
| `toggle(e)` | method | Add or remove one entity (Ctrl+click) |
| `select_range(order, anchor, target)` | method | Select everything between two entities of a visible list (Shift+click); does nothing if either is not in the list |
| `is_selected(e)`, `has_multi_selection()`, `clear()` | method | Membership, more than one selected, clear |
| `version()` | method | A counter every write bumps. The editor turns a change in it into Bevy change detection once a frame, so `resource_changed::<EditorSelection>` works |

```rust
use renzora::EditorSelection;

fn print_selection(selection: Res<EditorSelection>, names: Query<&Name>) {
    for entity in selection.get_all() {
        if let Ok(name) = names.get(entity) {
            info!("selected: {name}");
        }
    }
}
```

## Inspector sections

A section is an `InspectorEntry`: an id, a title, which component it is for, and a list of `FieldDef` rows. Each row is a pair of plain functions, one reading a `FieldValue` from the world and one writing it back. Full guide: [Custom Inspector Fields](/docs/r1-alpha8/editor-dev/inspector-fields).

| Name | Kind | What it is |
|---|---|---|
| `renzora::InspectorEntry` | struct | One section. Fields: `type_id` (short stable id such as `"hover"`), `display_name`, `icon` (Phosphor name), `category` (an Inspector page id, see `InspectorPage` on the [Shell API](/docs/r1-alpha8/api/shell) page), `has_fn`, `add_fn` (`None` keeps it out of Add Component), `remove_fn`, `is_enabled_fn`, `set_enabled_fn`, `fields` |
| `renzora::FieldDef` | struct | One row: `name`, `field_type`, `get_fn`, `set_fn`. A `get_fn` returning `None` hides the row |
| `FieldDef::group(name, fields)` | function | A foldable group of rows |
| `FieldDef::toggle_group(switch, fields)` | function | A group whose header is a `Bool` row's on/off switch |
| `renzora::FieldType` | enum | The widget: `Float { speed, min, max }`, `Int { min, max }` (values still travel as `FieldValue::Float`), `Vec3 { speed }`, `Bool`, `Color`, `ColorRgba`, `String`, `ReadOnly`, `Asset { extensions }`, `AssetCreatable { extensions, create_fn }`, `Enum { options }`, `DynamicEnum { options }` (the value is the index), `CheckedEnum { options, warning }`, `Button { icon }` (pressing calls `set_fn` with `Bool(true)`), `Group { fields }` |
| `renzora::FieldValue` | enum | A value in flight: `Float`, `Vec3`, `Bool`, `Color`, `ColorRgba`, `String`, `ReadOnly`, `Asset(Option<String>)`, `Enum(String)`. `type_default()` gives the reset value |
| `renzora::InspectorRegistry` | resource | Every section. `iter()`, `register`, `extend`, `reads::<C>`, `section_reads`, `is_extension`. Registering a `type_id` again replaces the old entry |
| `renzora::NativeInspectorDrawer` | type | `fn(&mut World, Entity) -> Entity`: builds a custom section body and returns its root node |
| `renzora::NativeInspectorRegistry` | resource | The custom drawers by `type_id`. `register`, `get` |

Rows another crate adds with `extend_inspector` land after the section's own rows but above any trailing buttons, and a row whose name is already there replaces it. Declare `inspector_reads` only if every row reads nothing but the named components (no resources, no assets, no other entity), or those rows stop updating.

### Field macros

Each macro writes a whole `FieldDef` for one named field of a component. Arguments are the label, the component type and the field.

| Name | Kind | What it is |
|---|---|---|
| `renzora::float_field!(label, Comp, field, speed, min, max)` | macro | An `f32` drag value |
| `renzora::int_field!(label, Comp, field, ty, speed, min, max)` | macro | An integer field of type `ty`, shown as a drag value and cast back |
| `renzora::bool_field!(label, Comp, field)` | macro | A `bool` checkbox |
| `renzora::string_field!(label, Comp, field)` | macro | A `String` text input |
| `renzora::color_rgba_field!(label, Comp, field)` | macro | A `Color` with editable alpha. Needs `bevy` in scope at the call site |
| `renzora::vec3_color_field!(label, Comp, field)` | macro | An RGB colour stored as a `Vec3` |
| `renzora::tuple_color_field!(label, Comp, field)` | macro | An RGB colour stored as `(f32, f32, f32)` |
| `renzora::enum_u32_field!(label, Comp, field, ["A", "B"])` | macro | A `u32` index shown as a dropdown of labels |

```rust
use renzora::{bool_field, float_field, AppEditorExt, InspectorEntry};

app.register_inspector(InspectorEntry {
    type_id: "hover",
    display_name: "Hover",
    icon: "arrow-up",
    category: "physics",
    has_fn: |world, entity| world.get::<Hover>(entity).is_some(),
    add_fn: Some(|world, entity| {
        world.entity_mut(entity).insert(Hover::default());
    }),
    remove_fn: Some(|world, entity| {
        world.entity_mut(entity).remove::<Hover>();
    }),
    is_enabled_fn: None,
    set_enabled_fn: None,
    fields: vec![
        float_field!("Height", Hover, height, 0.05, 0.0, 20.0),
        bool_field!("Enabled", Hover, enabled),
    ],
})
.inspector_reads::<Hover>("hover");

// Two rows on the Camera section, which another crate owns.
app.extend_inspector("camera", vec![float_field!("Hover Height", Hover, height, 0.05, 0.0, 20.0)]);
```

### The `Inspectable` derive

| Name | Kind | What it is |
|---|---|---|
| `renzora::Inspectable` | derive macro | Writes an `InspectableComponent` impl from a struct's named fields |
| `renzora::InspectableComponent` | trait | `inspector_entry() -> InspectorEntry`. Requires `Component + Default` |

`#[inspectable(name = "...", icon = "HEART", category = "...", type_id = "...")]` sets the section (icon is a Phosphor constant name; `type_id` defaults to the struct name in `snake_case`). `#[field(name = "...", speed = .., min = .., max = ..)]` tunes a row, `#[field(readonly)]` shows it read-only, `#[field(skip)]` leaves it out. Fields named `enabled` or starting with `_p` are skipped. The derive edits `f32`, `bool`, `Vec3`, `String` and `Color` fields; every other type, integers included, is shown read-only, so register an integer with `int_field!` by hand. The generated code names `renzora`, so a plugin must keep its dependency under that name.

```rust
use renzora::{AppEditorExt, Inspectable};

#[derive(Component, Default, Reflect, Inspectable)]
#[inspectable(name = "Health", icon = "HEART", category = "scripting")]
struct Health {
    #[field(speed = 1.0, min = 0.0, max = 100.0)]
    current: f32,
}

app.register_inspectable::<Health>();
```

## Spawning, starters and icons

| Name | Kind | What it is |
|---|---|---|
| `renzora::EntityPreset` | struct | An Add Entity entry: `id`, `display_name`, `icon`, `category`, `spawn_fn: fn(&mut World) -> Entity` |
| `renzora::SpawnRegistry` | resource | Every preset. `register`, `iter` |
| `renzora::SpawnCategoryScope` | resource | `Some(categories)` narrows Add Entity to those (English) categories; `None` offers all. `allows(category)` |
| `renzora::SceneStarter` | struct | A card on the empty scene's picker: `id`, `title`, `description`, `icon`, `produces` (component type names it builds; empty means a whole scene, offered only when the Hierarchy is unfiltered), `spawn_fn: fn(&mut World)` |
| `renzora::SceneStarterRegistry` | resource | Every starter. `register` (a repeated id is ignored), `iter`, `get` |
| `renzora::ComponentIconEntry` | struct | `type_id` (`TypeId`), `name` (shown in the Hierarchy's type filter), `icon`, `color`, `priority` (higher wins), `dynamic_icon_fn` (pick an icon from the entity's state) |
| `renzora::ComponentIconRegistry` | resource | `entity_icon(world, e)`, `entity_type_name(world, e)`, `iter`. A despawned entity answers `None` |
| `renzora::Shape2dEntry` | struct | A tile on the Shape Library's 2D tab: `id`, `name`, `icon`, `spawn: fn(&mut World) -> Entity` (spawn it at the origin, named) |
| `renzora::Shape2dCatalogue` | resource | Every 2D tab entry, in `entries`. `get(id)` |
| `renzora::Shape2dDrag` | resource | The 2D shape being dragged from the library, in `dragging`; the viewport places it on release |
| `renzora::place_shape_2d` | fn | `place_shape_2d(world, id, position)` spawns a catalogue entry at a 2D point and selects it; the caller records the undo step |

```rust
use renzora::{AppEditorExt, ComponentIconEntry, EntityPreset};

app.register_entity_preset(EntityPreset {
    id: "hover_pad",
    display_name: "Hover Pad",
    icon: "arrow-up",
    category: "Physics",
    spawn_fn: spawn_hover_pad,
})
.register_component_icon(ComponentIconEntry {
    type_id: std::any::TypeId::of::<Hover>(),
    name: "Hover",
    icon: "arrow-up",
    color: [120, 200, 255],
    priority: 10,
    dynamic_icon_fn: None,
});
```

A plugin with a 2D shape of its own adds it to the Shape Library's 2D tab:

```rust
use renzora::{Shape2dCatalogue, Shape2dEntry};

app.world_mut()
    .get_resource_or_insert_with(Shape2dCatalogue::default)
    .entries
    .push(Shape2dEntry { id: "pad", name: "Pad", icon: "square", spawn: spawn_hover_pad });
```

## Viewport tools

A tool is a button on the strip across the top of the viewport or on the shelf down its left edge. The editor calls its closures; it knows nothing else about your tool.

| Name | Kind | What it is |
|---|---|---|
| `renzora::ToolEntry` | struct | One button. Build with `ToolEntry::new(id, icon, tooltip, section)`, then `.order(n)`, `.visible_if(f)`, `.active_if(f)`, `.active_style(style)`, `.on_activate(f)` |
| `renzora::ToolSection` | enum | `Transform`, `Terrain` (shown with a terrain selected), `Custom(id)` (the strip), `Shelf(group)` (the shelf; groups are drawn in alphabetical order of `group`) |
| `renzora::ToolActiveStyle` | enum | `Fill` (default, for a tool) or `Tint` (for an on/off toggle) |
| `renzora::ToolPredicate`, `renzora::ToolActivator` | type | `Arc<dyn Fn(&World) -> bool>` and `Arc<dyn Fn(&mut World)>`, the closure types the builder stores |
| `renzora::ToolbarRegistry` | resource | `entries`, `visible_in_section`, `custom_sections`, `shelf_groups` |
| `renzora::ActiveTool` | resource | Which tool drives the viewport: `Select`, `Translate`, `Rotate`, `Scale`, terrain and foliage tools, or `None`. Set `None` while your tool owns the mouse, so click picking and box select stand down. `gizmo_mode()`, `is_terrain()`, `is_terrain_or_foliage()`, `needs_terrain_selection()` |
| `renzora::GizmoMode` | resource | The gizmo's mode: `Select` (default), `Translate`, `Rotate`, `Scale`, `None` |
| `renzora::EditorCommands` | resource | A queue of `FnOnce(&mut World)` closures run after the panels draw. `push(f)`; lets code holding only `&World` write |

```rust
use renzora::{ActiveTool, AppEditorExt, EditorCommands, ToolEntry, ToolSection};

app.register_tool(
    ToolEntry::new("my_plugin.paint", "paint-brush", "Paint (B)", ToolSection::Shelf("my_plugin"))
        .order(10)
        .active_if(|world| world.get_resource::<PaintMode>().is_some_and(|m| m.0))
        .on_activate(|world| {
            world.insert_resource(PaintMode(true));
            world.insert_resource(ActiveTool::None);
        }),
);

fn from_a_panel(commands: Res<EditorCommands>) {
    commands.push(|world: &mut World| {
        world.insert_resource(PaintMode(false));
    });
}
```

## Borrowing the transform gizmo

A plugin that moves something other than an entity's `Transform` (vertices, bones, a collider offset) can borrow the editor's gizmo instead of drawing its own. While borrowed, the gizmo draws where you say, writes no `Transform`, records no undo, and reports the drag for you to apply.

| Name | Kind | What it is |
|---|---|---|
| `renzora::GizmoTarget` | resource | The claim. Fields: `mode`, `pivot`, `basis`, then the drag so far as `translation`, `rotation`, `scale` (measured from where the drag started, not per frame), and `dragging`, `drag_started`, `drag_ended` (the last two true for one frame) |
| `engage(mode, pivot, basis)` | method | Claim the gizmo. Call it every frame you want the handles: stop calling and the gizmo goes back to the selection. The pivot does not move mid-drag |
| `release()`, `engaged()`, `clear_edges()` | method | Hand it back now; whether a plugin holds it; clear the one-frame flags (the gizmo does this itself) |

Snapshot your data on `drag_started`, apply the offset to the snapshot every frame, and record one undo step on `drag_ended`. Borrowing the gizmo does not take the mouse from click picking: set `ActiveTool::None` for that.

```rust
use renzora::{GizmoMode, GizmoTarget};

fn drive_gizmo(mut gizmo: ResMut<GizmoTarget>, mut edit: ResMut<VertexEdit>) {
    let pivot = edit.pivot;
    gizmo.engage(GizmoMode::Translate, pivot, Quat::IDENTITY);
    if gizmo.drag_started {
        edit.snapshot = edit.points.clone();
    }
    if gizmo.dragging {
        let offset = gizmo.translation;
        edit.points = edit.snapshot.iter().map(|p| *p + offset).collect();
    }
}
```

## The Hierarchy

| Name | Kind | What it is |
|---|---|---|
| `renzora::HierarchyFooterButton` | struct | A button under the tree. `HierarchyFooterButton::new(id, icon, tooltip)`, then `.order(n)`, `.visible_if(f)`, `.on_activate(f)`. The built-ins sit at 0 (New Group), 100 (Duplicate) and 1000 (Delete), so a button that creates something belongs between 0 and 100 |
| `renzora::HierarchyFooterPredicate`, `renzora::HierarchyFooterActivator` | type | The closure types the builder stores |
| `renzora::HierarchyFooterRegistry` | resource | Every footer button. `register` (a repeated id replaces), `sorted` |
| `renzora::place_above_selection(world, new)` | function | Put a new entity directly above the primary selection, in its parent, or at the top of the scene with nothing selected. In 2D the Hierarchy is the draw order, so this keeps a new item in front |
| `renzora::place_above(world, new, anchor)` | function | The same, above a given entity |
| `renzora::place_first_in(world, new, parent)` | function | First among `parent`'s children, or the top of the scene for `None` |
| `renzora::HierarchyRenameRequest` | resource | `HierarchyRenameRequest::request(world, e)` opens the inline rename field on `e`, as a double-click does |
| `renzora::HierarchyExpandRequests` | resource | `push(parent)` makes the Hierarchy expand that row so a newly spawned child shows; `drain` |

```rust
use renzora::{place_above_selection, AppEditorExt, HierarchyFooterButton, HierarchyRenameRequest};

app.register_hierarchy_footer_button(
    HierarchyFooterButton::new("my_plugin.new_pad", "plus-square", "New Hover Pad")
        .order(50)
        .on_activate(|world| {
            let pad = spawn_hover_pad(world);
            place_above_selection(world, pad);
            HierarchyRenameRequest::request(world, pad);
        }),
);
```

## Keyboard shortcuts

A registered shortcut appears in Settings, Shortcuts, where the user can rebind it. Its handler runs with `&mut World` when the bound chord is pressed, and not while a text field has keyboard focus.

| Name | Kind | What it is |
|---|---|---|
| `renzora::ShortcutEntry` | struct | `ShortcutEntry::new(id, display_name, category, default_binding, handler)`. Use an existing category ("Camera", "Tools", "Transform") to sit with the built-ins |
| `renzora::ShortcutHandler` | type | `Arc<dyn Fn(&mut World) + Send + Sync>` |
| `renzora::ShortcutRegistry` | resource | Every plugin shortcut. `register` (a repeated id replaces), `entries` |
| `renzora::shortcut_dispatch_system` | function | The system that fires handlers. The editor runs it; you do not add it |

The binding type, `KeyBinding`, and the built-in actions live in `renzora::keybindings`; see the [Shell API](/docs/r1-alpha8/api/shell) page.

```rust
use renzora::keybindings::KeyBinding;
use renzora::{AppEditorExt, ShortcutEntry};

app.register_shortcut(ShortcutEntry::new(
    "my_plugin.toggle_paint",
    "Toggle Paint",
    "Tools",
    KeyBinding::new(KeyCode::KeyB).ctrl(),
    |world| {
        let mut mode = world.get_resource_or_insert_with(PaintMode::default);
        mode.0 = !mode.0;
    },
));
```

## Files dragged from the Assets panel

| Name | Kind | What it is |
|---|---|---|
| `renzora::AssetDragPayload` | resource | Present while a file is dragged. Fields: `path` (the primary file), `paths` (every file of a multi-select drag, `path` first), `name`, `icon`, `color`, `origin`, `is_detached` (true once the pointer has moved 5 pixels), `drag_count`. `extension()`, `matches_extensions(&["png"])` (an empty list accepts anything) |

To accept a drop: on the frame the left mouse button is released, if the resource exists with `is_detached` set and the pointer is over your drop zone, take `paths`. The Assets panel removes the resource that same frame through `Commands`, so every system in that frame can still read it.

```rust
use renzora::AssetDragPayload;

fn accept_drop(
    payload: Option<Res<AssetDragPayload>>,
    mouse: Res<ButtonInput<MouseButton>>,
    zones: Query<&bevy::picking::hover::Hovered, With<DropZone>>,
) {
    let Some(payload) = payload else { return };
    if !mouse.just_released(MouseButton::Left) || !payload.is_detached {
        return;
    }
    if payload.matches_extensions(&["png", "jpg"]) && zones.iter().any(|hovered| hovered.get()) {
        for path in &payload.paths {
            info!("dropped {}", path.display());
        }
    }
}
```

## The animation timeline

The Inspector shows a keyframe button per field while the timeline has a clip open for the selected entity. These types let the two talk without linking each other, and let a plugin do the same.

| Name | Kind | What it is |
|---|---|---|
| `renzora::ActiveTimeline` | resource | `entity`: the entity the open clip animates, `None` with no clip open. `is_open()`, `animates(e)` |
| `renzora::KeyframeRequests` | resource | A queue the timeline drains. `push(entity, component, field)` keys that property's live value at the playhead; `is_empty`, `drain` |
| `renzora::KeyframeRequest` | struct | One request: `entity`, `component`, `field` (names are matched loosely, see `norm`) |
| `renzora::norm(s)` | function | Lowercases and drops `_ . -` and spaces, so `directional_light` matches `DirectionalLight` |

```rust
use renzora::{ActiveTimeline, EditorSelection, KeyframeRequests};

fn key_this_field(timeline: Res<ActiveTimeline>, mut requests: ResMut<KeyframeRequests>, selection: Res<EditorSelection>) {
    if let Some(entity) = selection.get().filter(|e| timeline.animates(*e)) {
        requests.push(entity, "Hover", "height");
    }
}
```

## GPU pass attribution

| Name | Kind | What it is |
|---|---|---|
| `renzora::GpuPassSource` | struct | One rule: `prefix` (render pass names starting with it), `component` (a `ComponentId`), `noun` (one driver, such as "volume") |
| `renzora::GpuPassSourceRegistry` | resource | `entries`, `register`, `lookup(pass)` (the first matching rule, so register narrower prefixes first) |

```rust
app.register_gpu_pass_source::<MyVolume>("my_volume_", "volume");
```

## For engine crates

An editor crate in the workspace depends on the layer directly, `renzora_editor_api = { path = "../api/renzora_editor_api" }`, and writes `renzora_editor_api::EditorSelection`. A crate that also ships in games makes it an optional dependency behind its own `editor` feature. The `Inspectable` derive notices it is compiling a `renzora_*` package and names `renzora_editor_api` instead of `renzora`, so the same derive works in both places.

Every path and example on this page is compiled by `crates/shared/renzora_sdk/tests/api_editor.rs` (run with `--features editor`).
