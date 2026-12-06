# Multiplayer API

This layer is everything a game says about **multiplayer**: which entities replicate and who owns them, RPCs between players, questions such as "is this mine?" or "am I the server?", and requests to join or leave a session. Rust scripts and plugins use it; the sockets, protocol and replication systems live in the engine's network plugin. It is not HTTP: for web requests, see the [HTTP API](/docs/r1-alpha8/api/net). For a guide to building a multiplayer game, see [Multiplayer](/docs/r1-alpha8/gameplay/multiplayer).

**Crate:** `renzora_network_api` · **Plugins and scripts:** `renzora::network`

Every name below is also reachable through its module (`renzora::network::components::Networked`, `renzora::network::rpc::Rpc`, `renzora::network::session::is_mine`, `renzora::network::status::NetworkStatus`, `renzora::network::registry::ReplicationRegistry`), but the short paths at `renzora::network::...` are the ones to write.

**Code that uses this keeps working in a single-player game.** An export with networking stripped has no session: every `has_authority` answers true, `role` is `Offline`, and RPCs and requests queue into a `NetOutbox` that nothing drains. You do not need two versions of a script.

## Components

What a scene or a script puts on an entity to make it multiplayer. All of them can be added in the Inspector and are saved with the scene, except `NetworkId`.

| Name | Kind | What it is |
|---|---|---|
| `renzora::network::Networked` | component | Replicate this entity from the server to every client. The server gives it a `NetworkId`, sends it to everyone who joins, streams its `Transform`, and sends any registered component that changes. A client that already has the same entity in its copy of the scene adopts it instead of spawning a second one |
| `renzora::network::NetworkId` | component | `NetworkId(u64)`: the id a replicated entity has on every peer, assigned by the server. An `Entity` means nothing on another machine; this does. Never saved |
| `renzora::network::NetworkOwner` | component | `NetworkOwner(OwnerKind)`: which peer owns the entity. Decides who may move it (when its transform authority is `Owner`) and what is despawned when a player leaves. Defaults to the server |
| `renzora::network::OwnerKind` | enum | `Server` (the default: NPCs, doors, pickups) or `Client(peer_id)` (a player's own things) |
| `renzora::network::NetworkTransform` | component | How the `Transform` replicates. Fields `interpolate` (smooth between updates; default on), `sync_rotation` (default on; translation always goes), `sync_scale` (default off), `authority`. Optional: without it, translation and rotation replicate, server-moved and interpolated. `NetworkTransform::owner_driven()` is the setting a player avatar wants |
| `renzora::network::TransformAuthority` | enum | Who moves the entity. `Server` (the default, and the only choice a cheating client cannot bend) or `Owner` (the owning client moves it and the server passes it on, so a player's own avatar responds with no round trip) |
| `renzora::network::NetworkPrefab` | component | `NetworkPrefab(String)`: a project-relative `.bsn` scene every peer instances under the entity locally, so a spawn sends a path instead of meshes |
| `renzora::network::NetworkPlayerSpawner` | component | Placed in a scene; the server spawns an avatar for every peer that joins (the host too, on a listen server). Fields `prefab` (a project-relative `.bsn`, such as `prefabs/player.bsn`) and `spawn_radius` (default 2.0: players spread on a ring so two joining at once do not overlap; 0 spawns everyone on the spawner). The avatar is owned and moved by its player |
| `renzora::network::NetworkPlayer` | component | Marks a player's avatar: one per connected peer, despawned when that peer leaves |

```rust
use renzora::bevy::prelude::*;
use renzora::network::{Networked, NetworkOwner, NetworkTransform, OwnerKind};

fn make_crate_networked(mut commands: Commands, crate_entity: Entity) {
    commands.entity(crate_entity).insert((
        Networked,
        NetworkOwner(OwnerKind::Server),
        NetworkTransform { sync_scale: true, ..Default::default() },
    ));
}
```

## Asking about the session

Free functions over the `World`, because that is what a Rust script holds (`ctx.world()`). Each one has a sensible answer when there is no session.

| Name | Kind | What it is |
|---|---|---|
| `renzora::network::role` | fn | `role(&World) -> NetRole`: what this process is in the session. `Offline` without networking |
| `renzora::network::is_server` | fn | Whether this process runs the authoritative simulation (a dedicated server or a host) |
| `renzora::network::is_client` | fn | Whether this process is a client of a server elsewhere |
| `renzora::network::is_connected` | fn | Whether there is a live session: a client that finished connecting, or a running server |
| `renzora::network::local_peer_id` | fn | `Option<u64>`: this peer's id, once it has one |
| `renzora::network::players` | fn | `Vec<u64>`: every player in the session, this one included |
| `renzora::network::has_authority` | fn | `has_authority(&World, Entity) -> bool`: whether this process should simulate the entity (move it, run its game logic). True for anything not networked, and for everything with no session. In a session, the owner simulates an owner-moved entity and the server simulates the rest. Guard game logic with it and it runs once across the session instead of once per screen |
| `renzora::network::is_mine` | fn | `is_mine(&World, Entity) -> bool`: whether the entity (or its networked ancestor) belongs to this peer's player |
| `renzora::network::owner_of` | fn | `Option<OwnerKind>`: who owns the networked entity at or above `entity` |
| `renzora::network::net_id_of` | fn | `Option<u64>`: the network id of the networked entity at or above `entity` |
| `renzora::network::networked_root` | fn | `Option<Entity>`: the nearest entity at or above `entity` that has `Networked`. An avatar is a prefab instance, so its meshes and scripts are children of the networked root; the functions above all walk up to it |
| `renzora::network::entity_by_net_id` | fn | `entity_by_net_id(&mut World, u64) -> Option<Entity>`: the local entity a network id names, if this peer has it |

```rust
use renzora::bevy::prelude::*;
use renzora::ScriptCtx;
use renzora::network::{has_authority, is_mine};

fn update(ctx: &mut ScriptCtx) {
    let me = ctx.entity();
    // Only the peer that simulates this entity moves it.
    if !has_authority(ctx.world(), me) {
        return;
    }
    let dt = ctx.delta();
    if let Some(mut t) = ctx.get_mut::<Transform>() {
        t.translation.x += 2.0 * dt;
    }
}
```

## Joining, leaving and spawning

| Name | Kind | What it is |
|---|---|---|
| `renzora::network::connect` | fn | `connect(&mut World, address, port)`: join a server. An empty address or a zero port uses the project's `[network]` setting |
| `renzora::network::disconnect` | fn | `disconnect(&mut World)`: leave the session |
| `renzora::network::spawn_prefab` | fn | `spawn_prefab(&mut World, prefab, Transform, OwnerKind) -> Option<Entity>`: spawn a networked instance of a project-relative `.bsn` that every client gets. **Server only** (or offline): on a client it logs a warning, spawns nothing and returns `None`. A client that wants something spawned sends the server an RPC. A client-owned spawn is owner-moved |

```rust
use renzora::bevy::prelude::*;
use renzora::network::{connect, disconnect, is_server, spawn_prefab, OwnerKind};

fn join(world: &mut World) {
    connect(world, "192.168.1.20", 7636);
}

fn drop_coin(world: &mut World) {
    if is_server(world) {
        let at = Transform::from_xyz(0.0, 1.0, 0.0);
        spawn_prefab(world, "prefabs/coin.bsn", at, OwnerKind::Server);
    }
}
```

## RPCs

A remote procedure call is a name and a bag of named arguments, sent to one peer or many. It arrives as `ScriptHook::Rpc` in a Rust script and as `on_rpc` in other script languages, and the arguments are the same either way, so a Rust script and a Lua script on two machines can talk to each other.

| Name | Kind | What it is |
|---|---|---|
| `renzora::network::Rpc` | struct | An RPC being built: `Rpc::new(name)`, then `.arg(key, value)`, `.to(target)`, `.unreliable()`, and finally `.send(world)`, which queues it to go out at the end of the frame. Does nothing until sent. `into_outgoing()` gives the raw `OutgoingRpc` |
| `renzora::network::RpcTarget` | enum | Who it is for: `Server` (a client asking the server to act), `All` (every peer, sender and server included), `Others` (every peer except the sender; the default), `Peer(id)` (one peer) |
| `renzora::network::Delivery` | enum | `Reliable` (the default: arrives exactly once, in order) or `Unreliable` (may be lost or overtaken; right for something re-sent every frame) |
| `renzora::network::IntoRpcArg` | trait | What an argument can be made from: `f32`, `i32`, `i64`, `u64` (peer and network ids; read back with `u64()`, which reverses the conversion exactly), `bool`, `&str`, `String`, `Vec3`, or a `ScriptActionValue` |
| `renzora::network::RpcArgs` | trait | Typed reads from a received argument map (`HashMap<String, ScriptActionValue>`): `f32`, `i64`, `u64`, `bool`, `str`, `vec3`, each `Option`. Lenient about numbers: an integer reads as a float and a whole float as an integer |
| `renzora::network::OutgoingRpc` | struct | One RPC waiting to go out: `target`, `delivery`, `name`, `args` |
| `renzora::network::NetRequest` | enum | A session request other than an RPC: `Connect { address, port }` or `Disconnect`. Made by `connect` and `disconnect` |
| `renzora::network::NetOutbox` | resource | The queue scripts and plugins write and the network plugin drains each frame: `rpcs` and `requests`. A call made before networking starts waits here instead of vanishing |

With nobody connected, an RPC sent to `Server` or `All` is delivered straight back to your own scripts, so a game written for multiplayer still works alone. Every script with a hooks function hears every RPC, so check the name.

```rust
use renzora::bevy::prelude::*;
use renzora::{ScriptCtx, ScriptHook};
use renzora::network::{is_server, Rpc, RpcArgs, RpcTarget};

fn open_door(ctx: &mut ScriptCtx, door: &str) {
    Rpc::new("open_door")
        .arg("door", door)
        .arg("at", Vec3::new(1.0, 0.0, 4.0))
        .to(RpcTarget::Server)
        .send(ctx.world());
}

fn hooks(ctx: &mut ScriptCtx, hook: &ScriptHook) {
    if let ScriptHook::Rpc { name, args, from } = hook {
        if *name == "open_door" && is_server(ctx.world()) {
            let door = args.str("door").unwrap_or_default().to_string();
            let at = args.vec3("at").unwrap_or(Vec3::ZERO);
            info!("player {from} opened {door}");
            Rpc::new("door_opened").arg("door", door).to(RpcTarget::All).send(ctx.world());
        }
    }
}
```

## Session status

| Name | Kind | What it is |
|---|---|---|
| `renzora::network::NetworkStatus` | resource | The session as last observed, updated by the network plugin every frame. Fields: `role`, `state`, `is_server`, `client_id` (this peer's id), `rtt_ms`, `jitter_ms` and `packet_loss` (client only), `bytes_in_per_sec`, `bytes_out_per_sec`, `tick` (the server's simulation tick), `connected_clients` (server only), `players`, `replicated_entities`, `last_error` (why the last connection attempt ended, if not by choice). Methods `is_connected()`, `client_count()`. Absent in a build without networking, which is why the session functions above are the easier way to ask |
| `renzora::network::NetRole` | enum | `Offline` (the default), `Client`, `DedicatedServer` (`--server`, no player of its own), `Host` (`--host`: the server plus a local player). `is_server()` is true for the last two |
| `renzora::network::ConnectionState` | enum | `Disconnected`, `Connecting`, `Connected` |
| `renzora::network::ConnectedClient` | struct | One remote peer as the server sees it: `client_id`, `rtt_ms`, `packet_loss` |
| `renzora::network::SERVER_PEER_ID` | const `u64` | `0`: the server's own peer id, as an owner and as the sender of its RPCs. Never given to a client |
| `renzora::network::HOST_PEER_ID` | const `u64` | `1`: the host's own player on a listen server. Never given to a remote client |

```rust
use renzora::bevy::prelude::*;
use renzora::network::NetworkStatus;

fn ping_label(status: Option<Res<NetworkStatus>>) -> String {
    match status {
        Some(s) if s.is_connected() => format!("{:.0} ms, {} players", s.rtt_ms, s.players.len()),
        _ => "offline".to_string(),
    }
}
```

## Choosing what replicates

A component replicates when it is registered here, reflected with `#[reflect(Component)]`, and on a `Networked` entity. The server compares each one's serialized value every tick and sends only what changed. Components are registered by type path, which is also how they are named on the wire.

| Name | Kind | What it is |
|---|---|---|
| `renzora::network::ReplicationRegistry` | resource | The component types every networked entity replicates. Starts with `Name`, `NetworkOwner`, `NetworkPlayer`, `NetworkPrefab` and `NetworkTransform`. Methods `register::<T>()`, `register_path(path)` (registering twice keeps one), `paths()`, `contains(path)` |
| `renzora::network::AppReplicateExt` | trait on `App` | `app.replicate::<T>()`, for a plugin |

A Rust script cannot reach `App`, so it registers through the world instead:

```rust
use renzora::bevy::prelude::*;
use renzora::network::{AppReplicateExt, ReplicationRegistry};

#[derive(Component, Reflect, Default)]
#[reflect(Component)]
struct Health(f32);

fn build(app: &mut App) {
    app.replicate::<Health>();
}

fn from_a_script(world: &mut World) {
    world
        .get_resource_or_insert_with(ReplicationRegistry::default)
        .register::<Health>();
}
```

## For engine crates

Engine crates depend on the layer directly, `renzora_network_api = { path = "../api/renzora_network_api" }`, and write `renzora_network_api::Rpc`, `renzora_network_api::has_authority` and so on.
