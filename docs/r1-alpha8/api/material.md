# Material API

The material layer is how an entity points at a `.material` file, how other code learns that the material has been applied, which material nodes exist, and the node-graph vocabulary (pins, values, comment boxes) the material and particle editors share. Scripts use `MaterialRef` to give an object a material; plugins use the rest to build tools around materials.

**Crate:** `renzora_material_api` · **Plugins and scripts:** at the root of `renzora`, also as the modules `renzora::material_ref`, `renzora::material_nodes` and `renzora::graph`

The modules are also reachable under `renzora::core::` (`renzora::core::material_ref`, ...), the path older code uses. Building shaders from text is a separate layer: see the [Shader API](/docs/r1-alpha8/api/shader).

## Giving an entity a material

Add a `MaterialRef` to any entity with a `Mesh3d` (or a sprite, for a Sprite-domain material). The engine's material resolver loads, compiles and attaches it, then adds `MaterialResolved`. See [Materials](/docs/r1-alpha8/world/materials) and [Material API (rendering)](/docs/r1-alpha8/rendering/material-api).

| Name | Kind | What it is |
|---|---|---|
| `renzora::MaterialRef` | component | The project-relative path of a `.material` file (or a hand-written `.wgsl` / `.wesl` shader). Saved with the scene |
| `renzora::MaterialResolved` | component | Added by the resolver once the material is attached; `source_path` is the path it came from. Remove it to make the resolver apply the entity's `MaterialRef` again |
| `renzora::MaterialOwned` | component | This mesh's material belongs to whatever spawned it (a particle effect's draw mesh). A `MaterialRef` is never resolved onto it, and "apply to everything under this" tools skip it. A mesh must never wear two materials at once |
| `renzora::MaterialAlphaOverride` | component | Overrides the alpha mode the resolved material renders with on this entity only: `mode` (a `PbrAlphaMode`) and `cutoff` (for `Mask`). `MaterialAlphaOverride::BLEND` is plain alpha blending. `key()` gives a hashable identity. The shared material is never changed |
| `renzora::MaterialTarget` | enum | What a material file can be worn by: `Mesh` or `Sprite`. `MaterialTarget::of_file(path)` reads it from a `.material`'s `domain` or a shader's imports (`None` for post-process effects and non-materials), `of_shader_source(source)`, and `fits(has_mesh, has_sprite)` |
| `renzora::PbrAlphaMode` | enum | `Opaque`, `Mask`, `Blend`. Part of the [Scene API](/docs/r1-alpha8/api/scene) |

```rust
use renzora::bevy::prelude::*;
use renzora::{MaterialAlphaOverride, MaterialRef, MaterialResolved, MaterialTarget};

fn assign(mut commands: Commands, mesh: Handle<Mesh>) {
    commands.spawn((
        Mesh3d(mesh),
        MaterialRef("materials/rock.material".into()),
        Transform::default(),
    ));
}

fn swap(mut commands: Commands, entity: Entity) {
    commands
        .entity(entity)
        .insert(MaterialRef("materials/gold.material".into()))
        .remove::<MaterialResolved>();
}

fn overlay(mut commands: Commands, entity: Entity) {
    commands.entity(entity).insert(MaterialAlphaOverride::BLEND);
}

fn can_drop(path: &std::path::Path, has_mesh: bool, has_sprite: bool) -> bool {
    MaterialTarget::of_file(path).is_some_and(|t| t.fits(has_mesh, has_sprite))
}
```

## The material node catalogue

A data-only list of every material node type the running editor knows, filled once at startup by the shader system. It lets a plugin or tool ask "what nodes are there, and what pins does this one have" without linking the shader system. An empty catalogue means nobody filled it (a build with no shader system), never that there are no nodes. See [Material Nodes Reference](/docs/r1-alpha8/rendering/material-nodes-reference) and [Custom Material Nodes](/docs/r1-alpha8/extending/material-nodes).

| Name | Kind | What it is |
|---|---|---|
| `renzora::MaterialNodeCatalog` | resource | `iter()`, `len()`, `is_empty()`, `get(node_type)`, `categories()` (in first-seen order), and `set(entries)` for the system that owns the definitions |
| `renzora::MaterialNodeDefinition` | struct | One node type: `node_type` (the `category/name` id a `.material` file stores, such as `procedural/noise_fbm`), `display_name`, `category`, `description`, `pins`. `inputs()`, `outputs()` |
| `renzora::MaterialNodePin` | struct | One pin: `name` (what a connection refers to), `label`, `pin_type` (the type's name as a string, such as `Float` or `Texture2D`), `input` |

```rust
use renzora::bevy::prelude::*;
use renzora::MaterialNodeCatalog;

fn list_nodes(catalog: Res<MaterialNodeCatalog>) {
    for category in catalog.categories() {}
    if let Some(node) = catalog.get("procedural/noise_fbm") {
        for pin in node.inputs() {
            info!("{} ({})", pin.name, pin.pin_type);
        }
    }
}
```

## The node-graph vocabulary

Pins, values and comment boxes shared by the material and particle graphs, so one graph view can draw any of them.

| Name | Kind | What it is |
|---|---|---|
| `renzora::NodeId` | type alias | `u64`, a node's id in a graph |
| `renzora::PinType` | enum | `Exec` (execution flow), `Float`, `Int`, `Bool`, `String`, `Vec2`, `Vec3`, `Color`, `Entity`, `Any` (wildcard). `PinType::compatible(from, to)` says whether a wire may connect them (for example `Int` into `Float`, `Float` into a vector or colour) |
| `renzora::PinDir` | enum | `Input`, `Output` |
| `renzora::PinValue` | enum | A constant on a pin: `None` (default), `Float`, `Int`, `Bool`, `String`, `Vec2`, `Vec3`, `Color`, `Entity`. Converters `as_float()`, `as_int()`, `as_bool()`, `as_string()`, `as_vec2()`, `as_vec3()`, `as_color()`, and `pin_type()` |
| `renzora::PinTemplate` | struct | A pin on a node type: `name`, `label`, `pin_type`, `direction`, `default_value`. Build with `exec_in`, `exec_out`, `input`, `output`, then `with_default(value)` |
| `renzora::GraphComment` | struct | A comment box behind the nodes: `id`, `rect` (`[x, y, w, h]` in canvas pixels), `text`, `color` (`[r, g, b]`). Dragging it moves the nodes inside; it is never compiled |

```rust
use renzora::{PinTemplate, PinType, PinValue};

fn pins() {
    let speed = PinTemplate::input("speed", "Speed", PinType::Float).with_default(PinValue::Float(1.0));
    assert!(PinType::compatible(PinType::Int, PinType::Float));
    let v = PinValue::Int(3).as_float();
}
```

## For engine crates

Engine crates depend on the layer directly, `renzora_material_api = { path = "../api/renzora_material_api" }`, and write `renzora_material_api::MaterialRef`, `renzora_material_api::MaterialNodeCatalog` and so on.

Every path on this page is compiled by `crates/shared/renzora_sdk/tests/api_material.rs`.
