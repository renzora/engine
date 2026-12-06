//! Every path and example on docs/r1-alpha8/api/network.md, compiled. A failure here means the page needs the same change.
#![allow(unused_imports, dead_code, unused_variables)]
use renzora_sdk as renzora;

use renzora::network::{
    connect, disconnect, entity_by_net_id, has_authority, is_client, is_connected, is_mine,
    is_server, local_peer_id, net_id_of, networked_root, owner_of, players, role, spawn_prefab,
    AppReplicateExt, ConnectedClient, ConnectionState, Delivery, IntoRpcArg, NetOutbox,
    NetRequest, NetRole, NetworkId, NetworkOwner, NetworkPlayer, NetworkPlayerSpawner,
    NetworkPrefab, NetworkStatus, NetworkTransform, Networked, OutgoingRpc, OwnerKind,
    ReplicationRegistry, Rpc, RpcArgs, RpcTarget, TransformAuthority, HOST_PEER_ID,
    SERVER_PEER_ID,
};
use renzora::network::components::Networked as _ModNetworked;
use renzora::network::rpc::Rpc as _ModRpc;
use renzora::network::session::is_mine as _mod_is_mine;
use renzora::network::status::NetworkStatus as _ModStatus;
use renzora::network::registry::ReplicationRegistry as _ModRegistry;
use renzora::ScriptActionValue;

mod components {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;
    use renzora::network::{Networked, NetworkOwner, NetworkTransform, OwnerKind};

    fn make_crate_networked(mut commands: Commands, crate_entity: Entity) {
        commands.entity(crate_entity).insert((
            Networked,
            NetworkOwner(OwnerKind::Server),
            NetworkTransform { sync_scale: true, ..Default::default() },
        ));
    }
}

mod asking {
    use renzora_sdk as renzora;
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
}

mod joining {
    use renzora_sdk as renzora;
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
}

mod rpcs {
    use renzora_sdk as renzora;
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
}

mod status {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;
    use renzora::network::NetworkStatus;

    fn ping_label(status: Option<Res<NetworkStatus>>) -> String {
        match status {
            Some(s) if s.is_connected() => format!("{:.0} ms, {} players", s.rtt_ms, s.players.len()),
            _ => "offline".to_string(),
        }
    }
}

mod replication {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;
    use renzora::network::{AppReplicateExt, ReplicationRegistry};
    // A script or plugin has `bevy` as a crate of its own; this test has only
    // `renzora`, so the derives' paths are pointed at its copy.
    use renzora::bevy::ecs as bevy_ecs;
    use renzora::bevy::reflect as bevy_reflect;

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
}

fn examples(world: &mut renzora::bevy::prelude::World, e: renzora::bevy::prelude::Entity) {
    let _: NetRole = role(world);
    let _ = (is_client(world), is_connected(world), local_peer_id(world), players(world));
    let _ = (is_mine(world, e), owner_of(world, e), net_id_of(world, e), networked_root(world, e));
    let _ = entity_by_net_id(world, 3);
    disconnect(world);
    let _ = NetworkTransform::owner_driven();
    let _ = (TransformAuthority::Owner, OwnerKind::Client(2), NetworkId(1), NetworkPrefab(String::new()), NetworkPlayer);
    let _ = NetworkPlayerSpawner { prefab: "prefabs/player.bsn".into(), spawn_radius: 0.0 };
    let out: OutgoingRpc = Rpc::new("x").unreliable().arg("id", 5u64).arg("f", 1.0f32).arg("b", true).into_outgoing();
    let _ = (out.target, out.delivery, out.name, out.args);
    let _ = (Delivery::Reliable, RpcTarget::Peer(4), RpcTarget::Others);
    let _ = [NetRequest::Connect { address: String::new(), port: 0 }, NetRequest::Disconnect];
    let ob = NetOutbox::default();
    let _ = (ob.rpcs, ob.requests);
    let _ = ScriptActionValue::Bool(true).into_rpc_arg();
    let s = NetworkStatus::default();
    let _ = (s.state == ConnectionState::Connecting, s.client_count(), s.last_error, s.connected_clients, NetRole::Host.is_server());
    let c = ConnectedClient::default();
    let _ = (c.client_id, c.rtt_ms, c.packet_loss, SERVER_PEER_ID, HOST_PEER_ID);
    let r = ReplicationRegistry::default();
    let _ = (r.paths(), r.contains("Name"));
}

#[test]
fn every_documented_path_resolves() {}
