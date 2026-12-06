# Plugin Bus API

The bus lets plugins that were compiled separately talk to each other. One plugin emits a named event or provides a named service, another listens or calls it, and the data travels as a `BusValue`, so neither plugin needs the other's Rust types, or even needs it installed. For a walkthrough, see [The Plugin Bus](/docs/r1-alpha8/extending/plugin-bus).

**Crate:** `renzora_bus_api` · **Plugins and scripts:** `renzora::bus`

```rust
use renzora::bus::prelude::*;
```

The prelude brings `BusValue`, `BusKind`, `BusError`, `EventDecl`, `ServiceDecl` and the three extension traits (`BusAppExt`, `BusWorldExt`, `BusCommandsExt`) that put the bus on `App`, `World` and `Commands`. The other names on this page (`Bus`, `BusField`, `FromBusValue`, `ListenerId`, `MAX_DEPTH`) are imported from `renzora::bus` itself.

Three rules hold for everything below:

- **Delivery is immediate.** `World::emit` runs every listener before it returns. `Commands::emit` does the same when the system's commands are applied. There is no queue and no system to install.
- **Name things `<plugin>.<thing>`** (`"combat.damaged"`, `"inventory.add_item"`). The bus has one flat namespace for every installed plugin. If you change a payload incompatibly, give it a new name (`inventory.add_item@2`) instead of breaking callers of the old one.
- **Nesting is capped** at `MAX_DEPTH` (32). A listener that emits, or a service that calls another, counts as one level; past the cap the bus refuses, which stops two plugins answering each other forever.

## Registering and using the bus

| Name | Kind | What it is |
|---|---|---|
| `renzora::bus::BusAppExt` | trait on `App` | Registration while a plugin builds: `declare_event(decl)`, `provide(decl, handler)`, `on_event(name, listener)`, `on_any_event(listener)`. Each returns `&mut App` for chaining |
| `renzora::bus::BusWorldExt` | trait on `World` | The bus from anything with `&mut World` (an exclusive system, a listener, a service handler, a Rust script): `emit`, `call`, `declare_event`, `provide`, `subscribe`, `subscribe_all`, `unsubscribe` |
| `renzora::bus::BusCommandsExt` | trait on `Commands` | The bus from an ordinary system: `emit(name, payload)` and `call_then(name, args, then)`. Both queue a command, so they run when the system's commands are applied |
| `renzora::bus::ListenerId` | struct | Returned by `subscribe` and `subscribe_all`; pass it to `unsubscribe` to stop listening |
| `renzora::bus::MAX_DEPTH` | const `u32` | How deep events and calls may nest (32) before the bus refuses with `BusError::TooDeep` |

What each method does:

- `emit(event, payload)`: delivers to every listener now. Nobody listening is not an error. A payload that does not match the event's declaration is logged once and **still delivered**.
- `call(service, args) -> Result<BusValue, BusError>`: runs the provider and returns its answer. Arguments are checked against the service's declaration first; a mismatch returns `BadArgs` without running the handler.
- `provide(decl, handler)`: answers calls. Only the first provider of a name answers; a second is refused with a warning (on `World` it returns `false`).
- `declare_event(decl)`: says which fields an event carries. Two plugins may declare the same event; if their fields disagree, the first declaration wins and a warning is logged.
- `on_event` / `subscribe(event, listener)`: runs `listener` every time `event` is emitted, by anyone. A listener returning `Err` is logged once, and the other listeners still run.
- `on_any_event` / `subscribe_all(listener)`: runs for every event, with its name. Meant for bridges and debugging tools, not gameplay. It runs before the named listeners of the same emit.
- `unsubscribe(id) -> bool`: `false` when the id was already removed. A listener removed while an event is being delivered still receives that event.

```rust
use renzora::bevy::prelude::*;
use renzora::bus::prelude::*;

fn build(app: &mut App) {
    // combat plugin: says what it emits
    app.declare_event(
        EventDecl::new("combat.damaged")
            .describe("An entity took damage")
            .field("entity", BusKind::Entity)
            .field("amount", BusKind::Float),
    );

    // hud plugin, which never links the combat plugin
    app.on_event("combat.damaged", |world, ev| {
        let entity: Entity = ev.field("entity")?;
        let amount: f32 = ev.field("amount")?;
        Ok(())
    });

    // inventory plugin: answers a service
    app.provide(
        ServiceDecl::new("inventory.add_item")
            .arg("id", BusKind::String)
            .optional_arg("count", BusKind::Int)
            .returns(BusKind::Bool),
        |world, args| {
            let id: String = args.field("id")?;
            let count = args.opt_field::<i64>("count")?.unwrap_or(1);
            Ok(true.into())
        },
    );
}

fn with_world(world: &mut World, target: Entity) {
    world.emit("combat.damaged", BusValue::map().with("entity", target).with("amount", 25.0));

    match world.call("inventory.add_item", BusValue::map().with("id", "sword")) {
        Ok(answer) => { let added = answer.as_bool().unwrap_or(false); }
        Err(BusError::NotProvided(_)) => { /* the inventory plugin is not installed */ }
        Err(err) => warn!("{err}"),
    }
}

fn from_a_system(mut commands: Commands) {
    commands.emit("combat.damaged", BusValue::map().with("amount", 10.0));
    commands.call_then("inventory.add_item", BusValue::map().with("id", "potion"), |world, answer| {
        // runs when commands are applied, with &mut World
    });
}
```

## Declarations

A declaration says what a payload or argument map should hold. It is used for checking and for tools that list what installed plugins offer. An event or service with no fields declared accepts any payload, and keys nobody declared are always allowed, so a provider can add a field without breaking callers.

| Name | Kind | What it is |
|---|---|---|
| `renzora::bus::EventDecl` | struct | An event a plugin emits. Fields `name`, `description`, `fields`. Built with `EventDecl::new(name)`, then `.describe(text)`, `.field(name, kind)`, `.optional_field(name, kind)`. A plain `&str` converts into one with no fields |
| `renzora::bus::ServiceDecl` | struct | A service a plugin answers. Fields `name`, `description`, `args`, `returns`. Built with `ServiceDecl::new(name)`, then `.describe`, `.arg`, `.optional_arg`, `.returns(kind)`. A plain `&str` converts into one. `returns` is documentation only: answers are not checked against it |
| `renzora::bus::BusField` | struct | One named field: `name`, `kind` (`BusKind`), `optional`. A missing optional field passes the check; one that is present must still be the right kind |

## Values

| Name | Kind | What it is |
|---|---|---|
| `renzora::bus::BusValue` | enum | The data an event or call carries. Variants `Null` (the default), `Bool`, `Int(i64)`, `Float(f64)`, `String`, `Entity`, `Vec2`, `Vec3`, `Vec4` (also how a colour travels, as linear RGBA), `List(Vec<BusValue>)`, `Map(BTreeMap<String, BusValue>)` (keys sorted, so a payload prints and compares the same however it was built) |
| `renzora::bus::BusKind` | enum | The shape a declared field or return value has: `Any`, `Null`, `Bool`, `Int`, `Float`, `String`, `Entity`, `Vec2`, `Vec3`, `Vec4`, `List`, `Map`. `Float` also accepts an `Int`, and `Entity` also accepts an `Int` holding `Entity::to_bits` (how a script passes an entity). `accepts(&value)` checks a value, `name()` gives its display name |
| `renzora::bus::FromBusValue` | trait | A Rust type a `BusValue` converts into. Implemented for `BusValue`, `bool`, `i64`, `i32`, `u32`, `usize`, `f64`, `f32`, `String`, `Entity`, `Vec2`, `Vec3`, `Vec4`. An out-of-range integer is an error, never a silent wrap |

Building a value: `BusValue::map().with(key, value)` starts a map payload. Anything that implements `Into<BusValue>` can go in: `()`, `bool`, `i32`, `i64`, `u32`, `f32`, `f64`, `&str`, `String`, `Entity`, `Vec2`, `Vec3`, `Vec4`, a `Vec<T>` of any of them, an `Option<T>` (where `None` becomes `Null`) and a `BTreeMap<String, BusValue>`.

Reading a value:

- `field::<T>(key)`: a map field converted, with an error naming the field. In a handler, `?` turns a malformed payload into a `BadArgs` answer instead of a panic.
- `opt_field::<T>(key)`: like `field`, but a missing key or a `Null` is `Ok(None)`.
- `to::<T>()`: the whole value converted, for a payload that is a bare value rather than a map.
- `get(key)`, `kind()`, `is_null()`, and the plain accessors `as_bool`, `as_int`, `as_float` (an `Int` reads as a float too), `as_str`, `as_entity`, `as_list`, `as_map`, which return `None` on a mismatch.

```rust
use renzora::bus::{BusValue, BusError};

fn read(ev: &BusValue) -> Result<(), BusError> {
    let amount: f32 = ev.field("amount")?;
    let crit: Option<bool> = ev.opt_field("crit")?;
    let tags = ev.get("tags").and_then(|v| v.as_list()).unwrap_or(&[]);
    Ok(())
}
```

## Errors

| Name | Kind | What it is |
|---|---|---|
| `renzora::bus::BusError` | enum | Why a call failed. `NotProvided(name)`: nothing answers this name, usually because the plugin that would is not installed. `BadArgs(problem)`: the arguments did not match the declaration, or a handler's `field` refused one. `Failed(message)`: the handler reported a failure of its own; build one with `BusError::failed("no such item")`. `TooDeep(name)`: nesting reached `MAX_DEPTH`, almost always two plugins answering each other in a loop. Implements `Display` and `std::error::Error` |

## Inspecting the bus

| Name | Kind | What it is |
|---|---|---|
| `renzora::bus::Bus` | resource | Every event declaration, service and listener in the `World`. Created on first use, so nothing has to be installed first. Read-only methods: `events()` and `services()` (sorted by name), `event(name)`, `service(name)`, `has_service(name)`, `listener_count(event)`, `depth()` |

`has_service` is how a plugin finds out whether an optional companion plugin is installed:

```rust
use renzora::bevy::prelude::*;
use renzora::bus::Bus;

fn inventory_installed(bus: Option<Res<Bus>>) -> bool {
    bus.is_some_and(|bus| bus.has_service("inventory.add_item"))
}
```

## For engine crates

Engine crates depend on the layer directly, `renzora_bus_api = { path = "../api/renzora_bus_api" }`, and write `renzora_bus_api::prelude::*`, `renzora_bus_api::BusValue` and so on. The names are the same; only the crate name in front changes.
