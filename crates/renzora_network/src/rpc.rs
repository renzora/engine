//! RPCs with no session: a multiplayer game played alone.
//!
//! A game written for multiplayer asks the server to do things: "I picked this
//! coin up", sent to `RpcTarget::Server`. With nobody connected this process is
//! as much the server as there is, so those calls are delivered to its own
//! scripts and the game plays single-player without a second code path.
//! What is addressed only to others goes nowhere, because there are none.

use bevy::prelude::*;
use renzora_network_api::{NetOutbox, RpcTarget};
use renzora_scripting_api::{IncomingRpc, ScriptRpcInbox};

/// Deliver queued RPCs locally when there is neither a server nor a client.
/// Ordinary parameters rather than `&mut World`, because an exclusive system
/// stalls every other system each frame just to find its queue empty.
pub fn route_offline(
    server: Option<Res<crate::server::NetServer>>,
    client: Option<Res<crate::client::NetClient>>,
    mut outbox: ResMut<NetOutbox>,
    mut inbox: ResMut<ScriptRpcInbox>,
) {
    if server.is_some() || client.is_some() || outbox.rpcs.is_empty() {
        return;
    }
    for rpc in std::mem::take(&mut outbox.rpcs) {
        if matches!(rpc.target, RpcTarget::Server | RpcTarget::All) {
            inbox.pending.push(IncomingRpc { name: rpc.name, args: rpc.args, from: 0 });
        }
    }
}
