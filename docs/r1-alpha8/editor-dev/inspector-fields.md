# Custom Inspector Fields

Make your own components editable in the Inspector with a `#[derive(Inspectable)]` and one `register_inspectable` call — no egui, no closures, just declarative field metadata.

## The model: declarative `FieldDef`s, not egui closures

The Inspector is data-driven. Each component type registers an `InspectorEntry` — a name, icon, category, and a `Vec<FieldDef>` — into the `renzora::InspectorRegistry` resource. A `FieldDef` is just a label, a `FieldType` (which widget to show), and a pair of `fn(&World, Entity)` get/set pointers. The editor's native **bevy_ui** inspector walks the registry, reads each field through `get_fn`, draws the matching widget, and writes edits back through `set_fn`. You almost never build a `FieldDef` by hand — the `#[derive(Inspectable)]` macro generates the whole entry from your struct.

These types live in the `renzora` crate (the shared `renzora.dll` contract), gated behind its **`editor`** feature so non-editor builds carry zero editor surface.

> ⚠️ **egui is gone.** There is no `InspectorRegistry::register::<T>(|ui, comp| { ui.add(egui::Slider …) })` closure API, no `egui::DragValue`/`ComboBox`/`CollapsingHeader`, and no `renzora_editor::InspectorRegistry` import. Any example showing an `egui::*` widget or a `|ui, comp|` body is from a dead API — ignore it. Declarative `FieldDef`s drive everything; for genuinely custom UI you register a **bevy_ui** drawer (last section), not an egui closure.

## The fast path: `#[derive(Inspectable)]`

Annotate a component struct, then register it from your plugin. A complete example:

```rust
use bevy::prelude::*;
use renzora::{AppEditorExt, Inspectable};

/// Health component with current/max HP and a shield flag.
#[derive(Component, Default, Reflect, Inspectable)]
#[inspectable(name = "Health", icon = "HEART", category = "gameplay")]
pub struct Health {
    #[field(speed = 1.0, min = 0.0, max = 10000.0)]
    pub current: f32,
    #[field(speed = 1.0, min = 1.0, max = 10000.0)]
    pub max: f32,
    #[field(name = "Shield")]
    pub has_shield: bool,
}

#[derive(Default)]
pub struct TestComponentPlugin;

impl Plugin for TestComponentPlugin {
    fn build(&self, app: &mut App) {
        app.register_inspectable::<Health>();
    }
}
```

```toml
# Cargo.toml. Editor-scope: replayed into the app by the renzora_editor bundle.
[[package.metadata.renzora.plugin]]
type = "TestComponentPlugin"
scope = "Editor"
```

`register_inspectable::<T>()` (an `AppEditorExt` method on `App`) does two things: it calls `app.register_type::<T>()` (so scripts and reflection can reach the component) and inserts `T::inspector_entry()` into the `InspectorRegistry`. Select an entity carrying `Health` and the component appears with a heart icon, two clamped drag values, and a "Shield" checkbox.

### Cargo dependencies

`Inspectable`, `AppEditorExt`, `FieldDef`, and friends are the editor contract, `renzora_editor_api`. An engine crate depends on it directly:

```toml
[dependencies]
bevy = { workspace = true }
renzora_editor_api = { path = "../api/renzora_editor_api" }
```

A crate that also ships in games makes it optional and turns it on from its own `editor` feature (`editor = ["dep:renzora_editor_api"]`), then applies the derive with `#[cfg_attr(feature = "editor", derive(renzora_editor_api::Inspectable))]`.

A native plugin sees the same items at `renzora::Inspectable`, `renzora::AppEditorExt` and so on, under `renzora`'s `editor` feature. The derive generates paths to whichever of the two the crate can see.

> There is **no prelude**. Import what you need directly, as in `use renzora_editor_api::{AppEditorExt, Inspectable};`.

### `#[inspectable(...)]` — struct attributes

All optional; each has a sensible default derived from the struct name.

| Attribute | Default | Effect |
|---|---|---|
| `name = "..."` | title-cased struct name | Section header shown in the Inspector |
| `icon = "..."` | `"CUBE"` | Phosphor icon **constant** (`SCREAMING_SNAKE_CASE`); emitted as a kebab-case name (`HEART` → `heart`, `SNEAKER_MOVE` → `sneaker-move`) that the native inspector resolves to a glyph |
| `category = "..."` | `"object"` | The Inspector page the card appears on, and its Add Component group (e.g. `"physics"`); see the page list in [Editor API](../extending/editor-api.md#declarative-fields) |
| `type_id = "..."` | snake_case struct name | Stable string key for the entry in the registry |

### `#[field(...)]` — field attributes

| Attribute | Applies to | Effect |
|---|---|---|
| `speed = <num>` | `Float` (default `0.01`), `Vec3` (default `0.1`) | Drag sensitivity |
| `min = <num>` | `Float` (default `f32::MIN`) | Lower clamp |
| `max = <num>` | `Float` (default `f32::MAX`) | Upper clamp |
| `name = "..."` | any field | Override the label (default = title-cased field name) |
| `skip` | any field | Omit the field from the Inspector entirely |
| `readonly` | any field | Force a non-editable `{:?}` debug display |
| `default = <num>` | (see note) | Parsed but **ignored** by `#[derive(Inspectable)]` |

> ⚠️ `#[field(default = ...)]` is recognised by the attribute parser but **has no effect under `#[derive(Inspectable)]`** — initial values come from your type's own `Default` impl (the generated "Add Component" action inserts `T::default()`). Don't rely on it to seed inspector fields.

### Supported field types

The derive infers the widget from each field's Rust type. Only these map to an editable widget; **anything else becomes a read-only debug string**:

| Rust field type | `FieldType` | Widget |
|---|---|---|
| `f32`, `f64` | `Float { speed, min, max }` | Drag value / slider |
| `bool` | `Bool` | Checkbox / toggle |
| `Vec3` | `Vec3 { speed }` | XYZ drag values |
| `String` | `String` | Text input |
| `Color` (bevy) | `Color` | RGB color picker |
| *everything else* | `ReadOnly` | Non-editable `{:?}` text |

> ⚠️ The derive does **not** auto-handle `i32`/`u32` and other integers, `Vec2`, `Entity`, enums, or `Handle<_>` — they all silently fall through to `ReadOnly`. To make those editable, use the manual field macros or a native drawer below. (This is the big departure from older docs, which claimed automatic integer drags, `Vec2`, entity pickers, and enum dropdowns from the derive.)

### Requirements

A struct deriving `Inspectable` must:

- Be a **struct with named fields** (tuple/unit structs and enums are rejected at compile time).
- Derive `Component` and `Default` — `register_inspectable::<T>()` requires `T: Component + Default`, and the generated add action inserts `T::default()`.
- Derive `Reflect` — `register_inspectable` calls `register_type::<T>()`, which needs `T: GetTypeRegistration`.

Fields named `enabled` or starting with `_p` are skipped automatically (a convenience for the post-process layout convention).

## Editor-only registration in dual-mode plugins

The `TestComponentPlugin` above is **editor-scope** (`scope = "Editor"` in its plugin table), so its whole crate is always built with the `editor` feature and the `register_inspectable` call needs no guard.

A plugin that must run in **both** the editor and the shipped game (any runtime component that also wants an inspector) is different: its `register_inspectable` call must be compiled out when the `editor` feature is off. The crate declares its own `editor` feature that forwards to `renzora/editor`, and gates the call. This is what a dual-mode plugin like `renzora_vignette` does:

```toml
[features]
default = ["editor", "dlopen"]
dlopen = []
editor = ["renzora/editor"]
```

```rust
use bevy::prelude::*;
#[cfg(feature = "editor")]
use renzora::AppEditorExt;

impl Plugin for MyPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<MySettings>();
        // ... runtime systems / plugins that run everywhere ...

        #[cfg(feature = "editor")]
        app.register_inspectable::<MySettings>();
    }
}
```

```toml
[[package.metadata.renzora.plugin]]
type = "MyPlugin"
```

When the game is built without the editor feature, the derive's `InspectableComponent` impl and the registration both vanish, leaving only the plain runtime component.

## Beyond the derive: manual `FieldDef`s

For fields the derive maps to `ReadOnly` (integers, enum-as-`u32`, RGBA-with-alpha, `Vec3`-stored colors), build the `FieldDef`s yourself with the field-builder macros and hand the entry to `register_inspector`. The macros are exported at the `renzora` crate root (under the `editor` feature):

| Macro | Field shape | Widget |
|---|---|---|
| `renzora::float_field!(name, Comp, field, speed, min, max)` | `f32` | Drag value |
| `renzora::int_field!(name, Comp, field, ty, speed, min, max)` | `u32`/`i32`/… | Drag value, cast on write |
| `renzora::bool_field!(name, Comp, field)` | `bool` | Checkbox |
| `renzora::string_field!(name, Comp, field)` | `String` | Text input |
| `renzora::color_rgba_field!(name, Comp, field)` | `Color` | RGBA picker (editable alpha) |
| `renzora::vec3_color_field!(name, Comp, field)` | `Vec3` (RGB) | Color picker |
| `renzora::tuple_color_field!(name, Comp, field)` | `(f32, f32, f32)` | Color picker |
| `renzora::enum_u32_field!(name, Comp, field, ["A", "B", ...])` | `u32` index | Dropdown |

```rust
use bevy::prelude::*;
use renzora::{
    AppEditorExt, FieldDef, FieldType, FieldValue, InspectorEntry,
    int_field, enum_u32_field,
};

#[derive(Component, Default, Reflect)]
pub struct SpawnConfig {
    pub max_entities: u32, // integer → not handled by the derive
    pub mode: u32,         // enum-as-index → dropdown
    pub spawn_rate: f32,
}

fn register_spawn_config(app: &mut App) {
    app.register_type::<SpawnConfig>();
    app.register_inspector(InspectorEntry {
        type_id: "spawn_config",
        display_name: "Spawn Config",
        icon: "sparkle", // already kebab-case here, not a constant
        category: "scripting", // the Inspector page; see the page list in Editor API
        has_fn: |w, e| w.get::<SpawnConfig>(e).is_some(),
        add_fn: Some(|w, e| { w.entity_mut(e).insert(SpawnConfig::default()); }),
        remove_fn: Some(|w, e| { w.entity_mut(e).remove::<SpawnConfig>(); }),
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: vec![
            int_field!("Max Entities", SpawnConfig, max_entities, u32, 1.0, 0.0, 10000.0),
            enum_u32_field!("Mode", SpawnConfig, mode, ["Burst", "Stream", "Trickle"]),
            FieldDef {
                name: "Spawn Rate",
                field_type: FieldType::Float { speed: 0.1, min: 0.0, max: 100.0 },
                get_fn: |w, e| w.get::<SpawnConfig>(e).map(|c| FieldValue::Float(c.spawn_rate)),
                set_fn: |w, e, v| {
                    if let (FieldValue::Float(f), Some(mut c)) = (v, w.get_mut::<SpawnConfig>(e)) {
                        c.spawn_rate = f;
                    }
                },
            },
        ],
    });
    // Every field above reads SpawnConfig on the inspected entity and
    // nothing else, so the section can say so.
    app.inspector_reads::<SpawnConfig>("spawn_config");
}
```

### Declaring what a section reads

Each field in the Inspector is a live binding to its `get_fn`. A `get_fn` is a
plain `fn(&World, Entity)`, so the Inspector cannot see what it reads and runs
every field of an undeclared section on every frame. That is always correct,
just not free. `app.inspector_reads::<C>("type_id")` (or
`InspectorRegistry::reads::<C>`) tells it: the section's fields then run only on
a frame where one of the declared components changed on that entity.

- Call it once for each component any of the section's fields, or its enable
  toggle, read. Several calls stack.
- Declare only when every field reads **nothing else**: no resource, no asset,
  no other entity. A field that also reads something undeclared would stop
  updating when only that changes. When in doubt, leave it out.
- `register_inspectable::<T>()` declares `T` by itself, since every field the
  derive writes reads only `T`.
- Rows another crate adds with `extend_inspector` are never covered by the
  section's declaration and keep running every frame, because they read their
  own components.

> Inspector entries sort with `type_id == "name"` first, `"transform"` second, `"material_ref"` third, and everything else appended in registration order. `add_fn`/`remove_fn` being `Some` is what makes a component show up in the **Add Component** overlay and gain a trash button; leave them `None` to register a read-only, non-removable card.

## Grouping fields

A long card reads better with related settings folded away. Put them in a group:

```rust
use renzora::FieldDef;

fields: vec![
    renzora::float_field!("Intensity", MySettings, intensity, 0.01, 0.0, 8.0),
    // A plain group: a row with a caret and the name, its fields under it.
    FieldDef::group("Advanced", vec![
        renzora::float_field!("Bias", MySettings, bias, 0.001, 0.0, 1.0),
        renzora::int_field!("Steps", MySettings, steps, u32, 1.0, 4.0, 64.0),
    ]),
    // A toggle group: the header is the feature's on/off switch.
    FieldDef::toggle_group(
        renzora::bool_field!("Fog", MySettings, fog),
        vec![renzora::float_field!("Density", MySettings, fog_density, 0.001, 0.0, 1.0)],
    ),
],
```

What the header shows comes from the group's own `get_fn`:

| `get_fn` returns | Header |
|---|---|
| `None` | The whole group is hidden, like any field |
| `Some(FieldValue::Bool(_))` | Caret, name and an on/off switch written through `set_fn` (what `toggle_group` gives) |
| anything else | Caret and name (what `group` gives) |

Groups start folded, and the inspector remembers per component type which ones the user opened. A folded group builds none of its rows, for the same reason a folded section builds nothing (below), so folding settings away saves their layout every frame, not just the scrolling. Groups can hold groups.

## Custom bevy_ui drawers

When declarative fields aren't enough — conditional rows, buttons, validation warnings, a bespoke layout — register a native drawer that builds an arbitrary `bevy_ui` subtree for the component. This is the modern replacement for the old egui closure:

```rust
use bevy::prelude::*;
use renzora::AppEditorExt;

// NativeInspectorDrawer = fn(&mut World, Entity) -> Entity
fn draw_spawn_config(world: &mut World, entity: Entity) -> Entity {
    let mut q = bevy::ecs::world::CommandQueue::default();
    let root;
    {
        let mut c = Commands::new(&mut q, world);
        root = c.spawn(Node { /* ... */ ..default() }).id();
        // build + bind ember widgets, conditional rows, buttons, etc.
    }
    q.apply(world);
    root
}

fn register(app: &mut App) {
    app.register_native_inspector_ui("spawn_config", draw_spawn_config);
}
```

The drawer takes `&mut World` and the selected `Entity`, builds its UI (typically via a local `CommandQueue` so it can use ember widgets and two-way bindings), and returns the **root entity**; the inspector parents that under the component's section header. Read the world through bindings and write it from your own systems or interaction callbacks — see *Building Editor Panels* for the reactive helpers.

> **Your drawer runs whenever its section becomes visible, and its subtree is
> thrown away whenever it stops being — write it idempotent.** A drawer is *not*
> called once per selection. It is called when its section is expanded **and** when
> the section scrolls back into view, and its subtree is despawned when the section
> is collapsed **or** scrolls far enough out of view. Two consequences: don't stash
> state in the returned entities that you can't rebuild (put it in a `Resource` and
> read it back), and don't do expensive one-time setup in the drawer body — it can
> run many times per selection.
>
> Why it works this way: hiding is not free. Collapsing a section only sets its
> body to `Display::None`, and `bevy_ui` does **not** prune hidden subtrees from its
> per-frame walk — `compute_hidden_layout` clears the cache and recurses, so hidden
> rows are never cached and pay full layout every frame. Scrolling a section off
> screen is the same story: still built, still walked, still charged. An entity with
> a dozen components and two sections open was laying out every row of the other
> ten, and running all ten drawers to build content nobody could see.
>
> So the inspector builds section bodies empty and fills them only while they are
> both expanded *and* near the viewport. Both decisions land in one place —
> `renzora_inspector::native::reconcile_section_bodies` builds and tears down;
> `cull_offscreen_sections` only sets the flag it reads. See
> [Profiling](profiling.md#standing-findings--dont-undo-these) for what it measured.

## Reference

### `FieldType`

```rust
pub enum FieldType {
    Float { speed: f32, min: f32, max: f32 },
    Vec3  { speed: f32 },
    Bool,
    Color,
    ColorRgba,                              // RGBA with editable alpha
    String,
    ReadOnly,
    Asset { extensions: Vec<String> },      // drag-drop from the asset browser
    Enum  { options: &'static [&'static str] },
    Group { fields: Vec<FieldDef> },         // foldable; see Grouping fields
}
```

### `FieldValue`

```rust
pub enum FieldValue {
    Float(f32),
    Vec3([f32; 3]),
    Bool(bool),
    Color([f32; 3]),
    ColorRgba([f32; 4]),
    String(String),
    ReadOnly(String),
    Asset(Option<String>),
    Enum(String),
}
```

### `InspectorEntry`

```rust
pub struct InspectorEntry {
    pub type_id: &'static str,
    pub display_name: &'static str,
    pub icon: &'static str,                 // kebab-case Phosphor name
    pub category: &'static str,
    pub has_fn: fn(&World, Entity) -> bool,
    pub add_fn: Option<fn(&mut World, Entity)>,
    pub remove_fn: Option<fn(&mut World, Entity)>,
    pub is_enabled_fn: Option<fn(&World, Entity) -> bool>,
    pub set_enabled_fn: Option<fn(&mut World, Entity, bool)>,
    pub fields: Vec<FieldDef>,
}
```

`InspectorRegistry::register` pins `transform` first and `material_ref` second; everything else keeps its registration order.

> **Not everything belongs in a section.** The entity's id, icon, hierarchy label colour and visibility are rendered by the Inspector's fixed *entity header*, not by registry entries — none of them is a component you can add or remove, so a collapsible card with add/remove/enable affordances was the wrong container for them. If you are adding something that describes the *entity* rather than a component on it, extend `renzora_inspector::entity_header` instead of registering an entry. The authored halves (`renzora::EntityIcon`, `renzora::EntityLabelColor`) live in the contract crate and are reflect-registered by `renzora_engine`, so they serialize into the scene and resolve in the runtime.
