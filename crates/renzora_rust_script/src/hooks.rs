//! Delivering lifecycle events to Rust scripts.
//!
//! [`crate::dispatch`] calls one function per entity per frame. This module
//! calls the *other* entry point — the optional `renzora_script_hook` a script
//! exports via `renzora::script!(update, hooks = …)` — with the events Lua has
//! always had: `on_ready`, `on_ui`, `on_rpc`, `on_scene_loaded`,
//! `on_animation_event`, `on_http`, `on_player_joined` / `on_player_left`.
//!
//! # Why this reads the inboxes instead of being handed them
//!
//! Those events arrive in resources in the contract crate (`ScriptUiInbox`,
//! `ScriptSceneInbox`, …) which `renzora_scripting`'s executor drains with
//! `std::mem::take` each frame to fan out to the Lua VM. A destructive drain has
//! exactly one consumer, and it was Lua — which is why a Rust script could not
//! be told a scene had loaded, and why a loading screen was Lua-only.
//!
//! Rather than change that drain and every backend that depends on its timing,
//! this runs **before** [`ScriptingSet::ScriptExecution`] and *reads* the
//! inboxes without emptying them. Lua then drains as it always did. Both
//! backends see the same frame's events, and the ordering is explicit rather
//! than whichever system the scheduler happened to run first.
//!
//! Copying the pending events out is deliberate too: a script gets `&mut World`
//! and may despawn anything, including the resource holding the list it is being
//! told about.

use bevy::platform::collections::HashSet;
use bevy::prelude::*;
use renzora_scripting_api::ScriptHook;
use renzora_scripting::ScriptComponent;

use crate::{LoadedScripts, ScriptHookFn};

/// Which `(entity, script)` pairs have had their `Ready` hook called.
///
/// A resource rather than a component because readiness is per *script*, and an
/// entity can carry several. Pruned each frame against live entities so a scene
/// change — which despawns everything and frees the ids for reuse — cannot leave
/// a stale entry that suppresses the next scene's `Ready`.
#[derive(Resource, Default)]
pub struct ReadiedScripts(HashSet<(Entity, String)>);

/// Game events waiting for Rust scripts' `Event` hook.
///
/// Game events are the one inbox that cannot be read in place like the others.
/// `GameEventQueue` is filled by the very scripts this module calls: a Rust
/// script that emits from inside a hook pushes onto it during
/// [`dispatch_hooks`], and one that emits from `update` pushes during
/// [`crate::dispatch`], which runs after this. Either way the
/// executor's drain in `ScriptExecution` took the event before any Rust hook had
/// read it, so an event sent from one Rust script to another never arrived
/// (a coin's `coin` never reached the script keeping score).
///
/// The drain triggers each event as a `GameEvent` observer event, exactly once,
/// whoever emitted it. Collecting them from there and delivering them on the
/// next [`dispatch_hooks`] gives every event one Rust delivery regardless of
/// system order, the frame after it was emitted, as the docs have always said.
#[derive(Resource, Default)]
pub struct RustEventInbox(Vec<renzora_scripting_api::GameEvent>);

/// Most events held while nothing delivers them (no Rust script attached, or
/// scripts stopped), so an idle editor fed by the plugin bus cannot grow the
/// inbox without bound. The oldest go first.
const EVENT_INBOX_LIMIT: usize = 1024;

/// Observer: keep each drained game event for the Rust hooks.
pub fn collect_game_event(ev: On<renzora_scripting_api::GameEvent>, mut inbox: ResMut<RustEventInbox>) {
    if inbox.0.len() >= EVENT_INBOX_LIMIT {
        inbox.0.remove(0);
    }
    inbox.0.push(ev.event().clone());
}

/// Every Rust script attached to a live entity this frame, as
/// `(entity, file name)`. One whose scene is still arriving waits; see
/// [`SceneArriving`](renzora_scene_api::SceneArriving).
fn attached(world: &mut World) -> Vec<(Entity, String)> {
    let mut q = world.query_filtered::<(Entity, &ScriptComponent), Without<renzora_scene_api::SceneArriving>>();
    q.iter(world)
        .flat_map(|(entity, sc)| {
            sc.scripts
                .iter()
                .filter(|e| e.enabled)
                .filter_map(|e| e.script_path.as_ref())
                .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("rs"))
                .filter_map(|p| p.file_name()?.to_str().map(|n| (entity, n.to_string())))
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Resolve the hook function for a script file, if it exported one.
fn hook_fn(world: &World, file: &str) -> Option<ScriptHookFn> {
    world.resource::<LoadedScripts>().hook(file)
}

/// Call one script's hook, catching a panic the way [`crate::dispatch`] does —
/// a broken script stops working rather than taking the editor with it.
fn call(world: &mut World, entity: Entity, name: &str, f: ScriptHookFn, hook: &ScriptHook<'_>) {
    if world.get_entity(entity).is_err() {
        return;
    }
    // Its own profiler row, apart from the script's `update` (see `dispatch`).
    let _span = info_span!("script hook", name).entered();
    if let Err(caught) = renzora_crash_api::catch(|| f(world, entity, hook)) {
        let why = crate::describe_panic(name, &caught);
        error!("[rust-script] {name} panicked in {} hook on {entity}: {why}", hook.name());
        renzora_log_api::console_error(
            "Script",
            format!("{name} panicked in the {} hook on {entity}: {why}", hook.name()),
        );
    }
}

/// Deliver `FixedUpdate` to every readied Rust script, once per fixed tick.
///
/// Only scripts that have already had `Ready`: that runs in `Update`, and a
/// fixed tick comes first in the frame, so on the opening frame of play this
/// skips everything rather than handing a script a tick before it set itself up.
/// The same rule the Lua executor's fixed pass applies.
pub fn dispatch_fixed_hooks(world: &mut World) {
    let attached = attached(world);
    if attached.is_empty() {
        return;
    }
    // Inside `FixedUpdate`, `Time` is the fixed clock.
    let delta = world.resource::<Time>().delta_secs();
    let ready: Vec<(Entity, String, ScriptHookFn)> = {
        let readied = world.resource::<ReadiedScripts>();
        attached
            .into_iter()
            .filter(|(e, name)| readied.0.contains(&(*e, name.clone())))
            .filter_map(|(e, name)| hook_fn(world, &name).map(|f| (e, name, f)))
            .collect()
    };
    for (entity, name, f) in ready {
        call(world, entity, &name, f, &ScriptHook::FixedUpdate { delta });
    }
}

/// Ask every Rust script that has a draw surface to paint it.
///
/// Its own system, in `ScriptingSet::DebugDraw`, so **after**
/// `ScriptingSet::ScriptExecution` (the sets are chained): the Lua
/// executor publishes its frame's draw lists there by replacing the whole
/// `ScriptDrawBuffer` map (immediate mode), with an empty list for every
/// entity with a surface whose script it does not draw, `.rs` included. Called
/// before that, as it once was from [`dispatch_hooks`], a Rust script's picture
/// was wiped every frame and its canvas stayed blank. Painting last keeps the
/// replace, so a Lua canvas that stops drawing still empties.
///
/// Only for entities that actually have a surface. The UI renderer publishes
/// those sizes; a script with no canvas would otherwise paint into a buffer
/// nothing drains. Same rule the Lua path applies.
pub fn dispatch_draw_hooks(world: &mut World) {
    let surfaces: Vec<(Entity, Vec2)> = world
        .get_resource::<renzora_scripting_api::ScriptDrawSurfaces>()
        .map(|s| s.per_entity.iter().map(|(e, v)| (*e, *v)).collect())
        .unwrap_or_default();
    if surfaces.is_empty() {
        return;
    }
    let attached = attached(world);
    for (entity, size) in surfaces {
        // Only if this entity runs a Rust script with hooks: the surface map
        // is shared with the Lua path and holds its canvases too.
        let Some((name, f)) = attached
            .iter()
            .find(|(e, _)| *e == entity)
            .and_then(|(_, name)| hook_fn(world, name).map(|f| (name.clone(), f)))
        else {
            continue;
        };
        call(world, entity, &name, f, &ScriptHook::Draw { width: size.x, height: size.y });
    }
}

/// Fire `Ready` once per `(entity, script)`, then broadcast the frame's events.
pub fn dispatch_hooks(world: &mut World) {
    // Taken before the early return, so events sent while no Rust script is
    // attached are dropped rather than delivered late to the next one.
    let game_events = world
        .get_resource_mut::<RustEventInbox>()
        .map(|mut inbox| std::mem::take(&mut inbox.0))
        .unwrap_or_default();
    let attached = attached(world);
    if attached.is_empty() {
        return;
    }

    // ── Ready ───────────────────────────────────────────────────────────────
    let pending_ready: Vec<(Entity, String, ScriptHookFn)> = {
        let readied = world.resource::<ReadiedScripts>();
        attached
            .iter()
            .filter(|(e, name)| !readied.0.contains(&(*e, name.clone())))
            .filter_map(|(e, name)| hook_fn(world, name).map(|f| (*e, name.clone(), f)))
            .collect()
    };
    for (entity, name, f) in pending_ready {
        call(world, entity, &name, f, &ScriptHook::Ready);
        world.resource_mut::<ReadiedScripts>().0.insert((entity, name));
    }

    // Prune readiness for entities that no longer exist, so the next scene's
    // scripts are not mistaken for ones that have already started.
    {
        let live: HashSet<Entity> = attached.iter().map(|(e, _)| *e).collect();
        let mut readied = world.resource_mut::<ReadiedScripts>();
        readied.0.retain(|(e, _)| live.contains(e));
    }

    // ── Broadcast events ────────────────────────────────────────────────────
    //
    // Copied out before any script runs: a script holds `&mut World` and may
    // despawn or replace the resources these came from.
    let scene_events: Vec<renzora_scripting_api::SceneEvent> = world
        .get_resource::<renzora_scripting_api::ScriptSceneInbox>()
        .map(|i| i.pending.clone())
        .unwrap_or_default();
    let ui_events: Vec<renzora_scripting_api::UiCallback> = world
        .get_resource::<renzora_scripting_api::ScriptUiInbox>()
        .map(|i| i.pending.clone())
        .unwrap_or_default();
    let rpc_events: Vec<renzora_scripting_api::IncomingRpc> = world
        .get_resource::<renzora_scripting_api::ScriptRpcInbox>()
        .map(|i| i.pending.clone())
        .unwrap_or_default();
    let anim_events: Vec<renzora_scripting_api::AnimEvent> = world
        .get_resource::<renzora_scripting_api::ScriptAnimEventInbox>()
        .map(|i| i.pending.clone())
        .unwrap_or_default();
    let player_events: Vec<renzora_scripting_api::NetPlayerEvent> = world
        .get_resource::<renzora_scripting_api::ScriptNetLifecycleInbox>()
        .map(|i| i.pending.clone())
        .unwrap_or_default();
    if scene_events.is_empty()
        && ui_events.is_empty()
        && rpc_events.is_empty()
        && anim_events.is_empty()
        && player_events.is_empty()
        && game_events.is_empty()
    {
        return;
    }

    // Resolved once: the same list serves every event this frame.
    let targets: Vec<(Entity, String, ScriptHookFn)> = attached
        .iter()
        .filter_map(|(e, name)| hook_fn(world, name).map(|f| (*e, name.clone(), f)))
        .collect();
    if targets.is_empty() {
        return;
    }

    for ev in &scene_events {
        let hook = ScriptHook::SceneLoaded {
            path: &ev.path,
            error: ev.error.as_deref(),
        };
        for (entity, name, f) in &targets {
            call(world, *entity, name, *f, &hook);
        }
    }
    for ev in &ui_events {
        let hook = ScriptHook::Ui {
            name: &ev.name,
            args: &ev.args,
            source: Entity::from_bits(ev.entity_bits),
        };
        for (entity, name, f) in &targets {
            call(world, *entity, name, *f, &hook);
        }
    }
    for ev in &rpc_events {
        let hook = ScriptHook::Rpc {
            name: &ev.name,
            args: &ev.args,
            from: ev.from,
        };
        for (entity, name, f) in &targets {
            call(world, *entity, name, *f, &hook);
        }
    }
    for ev in &anim_events {
        let hook = ScriptHook::AnimationEvent {
            name: &ev.name,
            source: Entity::from_bits(ev.entity_bits),
        };
        for (entity, name, f) in &targets {
            call(world, *entity, name, *f, &hook);
        }
    }
    for ev in &game_events {
        let hook = ScriptHook::Event {
            name: &ev.name,
            args: &ev.args,
            from: ev.from,
        };
        for (entity, name, f) in &targets {
            call(world, *entity, name, *f, &hook);
        }
    }
    for ev in &player_events {
        let hook = if ev.joined {
            ScriptHook::PlayerJoined { id: ev.id }
        } else {
            ScriptHook::PlayerLeft { id: ev.id }
        };
        for (entity, name, f) in &targets {
            call(world, *entity, name, *f, &hook);
        }
    }
}
