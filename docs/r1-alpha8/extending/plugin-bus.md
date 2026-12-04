# The Plugin Bus

Every native plugin runs in the same `World`, but each one is compiled on its own. A struct defined in one plugin is a type the others have never seen, so they cannot query it, import it or send it as a Bevy `Message`.

`renzora::bus` (the `renzora_bus_api` layer) is how they talk anyway. A plugin **emits events** and **provides services** under a string name, and the data travels as a `BusValue`, a contract type every plugin already has. Neither side needs the other installed to compile, load or run.

```rust
use renzora::bus::prelude::*;
```

The prelude brings `BusValue`, `BusKind`, `BusError`, `EventDecl`, `ServiceDecl` and the three extension traits that put the bus on `App`, `World` and `Commands`.

## Events

An event is fire and forget: one plugin says something happened, and any number of others react.

```rust
// combat plugin
world.emit(
    "combat.damaged",
    BusValue::map().with("entity", target).with("amount", 25.0),
);

// hud plugin, which never links the combat plugin
app.on_event("combat.damaged", |world, ev| {
    let entity: Entity = ev.field("entity")?;
    let amount: f32 = ev.field("amount")?;
    // flash the health bar ...
    Ok(())
});
```

Nobody listening is not an error. The emitter cannot know which plugins are installed and does not need to.

From an ordinary system, which has no `&mut World`, emit through `Commands`:

```rust
fn hit(mut commands: Commands) {
    commands.emit("combat.damaged", BusValue::map().with("amount", 10.0));
}
```

## Services

A service is a request with an answer. Exactly one plugin provides each name.

```rust
// inventory plugin
app.provide(
    ServiceDecl::new("inventory.add_item")
        .describe("Adds items to the player's inventory")
        .arg("id", BusKind::String)
        .optional_arg("count", BusKind::Int)
        .returns(BusKind::Bool),
    |world, args| {
        let id: String = args.field("id")?;
        let count = args.opt_field::<i64>("count")?.unwrap_or(1);
        // ...
        Ok(true.into())
    },
);

// any other plugin
match world.call("inventory.add_item", BusValue::map().with("id", "sword")) {
    Ok(added) => { /* ... */ }
    Err(BusError::NotProvided(_)) => { /* the inventory plugin is not installed */ }
    Err(err) => warn!("{err}"),
}
```

From a system, `commands.call_then(name, args, |world, answer| ...)` makes the call when the commands are applied and hands you the answer with `&mut World`.

To check for an optional companion plugin before offering a feature, ask `world.resource::<Bus>().has_service("inventory.add_item")`.

A second provider of a name that is already taken is refused with a warning, and the first keeps answering (`World::provide` returns `false`). Which plugin builds first is load order, and a service that changed hands with load order would be a bug nobody could reproduce.

`BusError` is one of `NotProvided`, `BadArgs` (the arguments did not match), `Failed` (the handler reported a failure; build one with `BusError::failed("why")`) and `TooDeep` (see below).

## Payloads

`BusValue` is a small JSON-like tree with the engine's own types as leaves:

| Variant | Rust |
|---|---|
| `Null`, `Bool`, `Int`, `Float`, `String` | `()`, `bool`, integers (stored as `i64`), floats (stored as `f64`), `&str` / `String` |
| `Entity`, `Vec2`, `Vec3`, `Vec4` | the Bevy types |
| `List`, `Map` | `Vec<BusValue>`, `BTreeMap<String, BusValue>` |

Build a map with `BusValue::map().with(key, value)`. Read one with:

- `field::<T>(key)`: the value, or a `BadArgs` error naming the field. Written for `?` in a handler, so a malformed payload becomes an answer rather than a panic.
- `opt_field::<T>(key)`: `None` when the key is missing or `Null`.
- `to::<T>()`: for a payload that is a bare value, not a map.
- `get`, `as_bool`, `as_int`, `as_float`, `as_str`, `as_entity`, `as_list`, `as_map`: for looking without converting.

An `Entity` means the same thing to every plugin, because there is only one `World`.

## Declarations

Declaring what you emit and provide is optional, but worth doing:

```rust
app.declare_event(
    EventDecl::new("combat.damaged")
        .describe("Something took damage")
        .field("entity", BusKind::Entity)
        .field("amount", BusKind::Float)
        .optional_field("source", BusKind::Entity),
);
```

- **A service's declared arguments are checked before its handler runs.** A missing or mistyped argument comes back to the caller as `BadArgs` with the field named, rather than failing inside code the caller did not write.
- **A declared event's payload is checked when it is emitted.** A mismatch is logged once and the event is still delivered, so one plugin's mistake does not become missing behaviour in another.
- **Keys nobody declared are allowed**, so a provider can add a field without breaking callers.
- **The bus lists them.** `Bus::events()` and `Bus::services()` iterate every declaration with its description and fields; `Bus::event(name)` and `Bus::service(name)` look one up.

## Naming and versioning

There is one namespace for every installed plugin, so **name things `<plugin>.<thing>`**: `combat.damaged`, `inventory.add_item`. The prefix keeps two plugins' `damaged` apart.

To change a payload incompatibly, give it a new name (`inventory.add_item@2`) and keep answering the old one for a while. Adding an optional field needs no new name.

## How delivery works

- **Delivery is immediate.** `world.emit` runs every listener before it returns, and `world.call` returns the handler's answer. `Commands::emit` and `call_then` do the same when the system's commands are applied. A queue drained by a system would need some crate to own that system and pick its place in the schedule; immediate delivery needs no installation at all.
- **Listeners and handlers get `&mut World`**, so they can query, spawn, emit and call like an exclusive system.
- **Nesting is bounded** at `MAX_DEPTH` (32). Two plugins that answer each other's events in a loop stop there with a warning instead of overflowing the stack.
- **A listener that returns an error** is logged once per event and error; the other listeners still run.
- `world.subscribe(event, listener)` is the `World` form of `on_event` and returns a `ListenerId` for `world.unsubscribe(id)`.
- `app.on_any_event` / `world.subscribe_all` hear every event, with its name, and run before the named listeners. They are for bridges and tools; a gameplay plugin that reacts to everything is coupled to everything.

## Scripts are on the bus too

`renzora_scripting` bridges the bus to the script event system, so there is one event space for plugins and scripts together. Language backends need nothing new: `emit`, `on_event` and `action` already exist in every one.

- **Plugin to script.** Every bus event is queued as a script `GameEvent` and arrives in each script's event hook on the next frame (`ScriptHook::Event` in a Rust script). Events reach scripts only while scripts are running, so a plugin that emits every frame in the editor does not leave a backlog for when Play starts.
- **Script to plugin.** A script's `emit(name, args)` is emitted on the bus under the same name, with the arguments as a map.
- **Script calls a service** with `action(name, args)`, putting the name of an answer event in the `callback` argument. The answer arrives as that event, carrying the service's answer (a map's keys become the arguments, any other value arrives as `value`) plus `ok`, and `error` when it failed. A script cannot wait for an answer inside its hook, which is why it comes back as an event. Without a `callback`, a failed call is reported in the Console.

Script arguments are flat, so a few values change type on the way: an `Entity` becomes its integer id, a `Vec2` a `Vec3` with `z = 0`, and a `Vec4`, `List` or nested `Map` a JSON string. A script's integer entity id is accepted wherever a declaration says `BusKind::Entity`.

A Rust script holds `&mut World`, so it can skip the bridge and use the bus directly, getting a service's answer on the spot:

```rust
use renzora::bus::prelude::*;

let added = ctx.world().call("inventory.add_item", BusValue::map().with("id", "sword"));
```

See [Rust Scripts](/docs/r1-alpha8/scripting/rust-scripts).

## This is not Bevy's `Event` or `Message`

Bevy's events and messages are keyed by a Rust type, which is exactly what two separately built plugins cannot agree on. Inside one plugin, keep using Bevy's: they are typed and checked at compile time. Use the bus at the edge, for what another plugin needs to hear or ask. The cost of crossing that edge is that names and fields are checked at run time; declarations are what make those failures say what went wrong.
