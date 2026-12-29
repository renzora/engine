//! Core script execution system — queries entities with ScriptComponent,
//! builds a ScriptContext for each script entry, and calls on_ready/on_update.

use bevy::prelude::*;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;
// `bevy::platform::time::Instant`, never `std`'s — std's panics on wasm.
use bevy::platform::time::Instant;


use crate::command::ScriptCommand;
use crate::component::{ScriptComponent, ScriptEntry};
use crate::context::{ChildNodeInfo, ScriptContext, ScriptTime, ScriptTransform};
use crate::engine::ScriptEngine;
use crate::input::ScriptInput;
use crate::perf::ScriptPerfStats;
use crate::resources::ScriptTimers;

/// Internal queue of per-script timing samples gathered during one
/// `run_scripts` pass. We collect them inline (while the immutable
/// `ScriptEngine` borrow is live) and flush to `ScriptPerfStats` after
/// each entity's hooks finish, when we can take a mutable borrow on
/// the resource.
#[derive(Default)]
struct PerfBatch {
    on_update: Vec<(PathBuf, Duration, Option<String>)>,
    on_ready: Vec<(PathBuf, Duration, Option<String>)>,
    on_rpc: Vec<(PathBuf, Duration)>,
    on_ui: Vec<(PathBuf, Duration)>,
}

impl PerfBatch {
    fn flush(self, world: &mut World) {
        if self.on_update.is_empty()
            && self.on_ready.is_empty()
            && self.on_rpc.is_empty()
            && self.on_ui.is_empty()
        {
            return;
        }
        let mut perf = world.resource_mut::<ScriptPerfStats>();
        for (path, dur, err) in self.on_update {
            perf.record_on_update(
                &path,
                dur,
                err.as_deref().map_or(Ok(()), Err),
            );
        }
        for (path, dur, err) in self.on_ready {
            perf.record_on_ready(
                &path,
                dur,
                err.as_deref().map_or(Ok(()), Err),
            );
        }
        for (path, dur) in self.on_rpc {
            perf.record_on_rpc(&path, dur);
        }
        for (path, dur) in self.on_ui {
            perf.record_on_ui(&path, dur);
        }
    }
}

/// Collected commands from all script executions this frame.
#[derive(Resource, Default)]
pub struct ScriptCommandQueue {
    /// (source_entity, command) pairs to process.
    pub commands: Vec<(Entity, ScriptCommand)>,
    /// Transform outputs applied directly by the execution system.
    pub transform_writes: Vec<TransformWrite>,
}

/// Pending environment commands for external systems to consume.
#[derive(Resource, Default)]
pub struct ScriptEnvironmentCommands {
    pub sun_angles: Option<(f32, f32)>,
}

/// Pending reflection-based component field writes.
#[derive(Resource, Default)]
pub struct ScriptReflectionQueue {
    pub sets: Vec<ReflectionSet>,
}

/// A single deferred reflection field write.
pub struct ReflectionSet {
    pub source_entity: Entity,
    pub entity_id: Option<u64>,
    pub entity_name: Option<String>,
    pub component_type: String,
    pub field_path: String,
    pub value: crate::command::PropertyValue,
}

// Re-export from renzora
pub use renzora_animation_api::TransformWrite;

/// Which schedule a script pass is running in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    /// `Update`: `on_ready`, `on_update`, `on_draw` and every event hook.
    Frame,
    /// `FixedUpdate`: `on_fixed_update` only.
    Fixed,
}

/// Exclusive system that executes scripts on all entities with a ScriptComponent.
///
/// Uses exclusive world access so scripts can read component fields via `get()`.
pub fn run_scripts(world: &mut World) {
    run_pass(world, Pass::Frame);
}

/// The `FixedUpdate` counterpart of [`run_scripts`]: calls `on_fixed_update`.
///
/// The same pass with the frame-only work switched off, rather than a second
/// copy of it, so the context a fixed hook sees cannot drift from the one
/// `on_update` sees. `Time` inside `FixedUpdate` is Bevy's fixed clock, so the
/// context's `delta` is the fixed step without anything here asking for it.
///
/// Three things are deliberately left to the frame pass:
///
/// * **The event inboxes.** They are drained with `mem::take`, and a drain has
///   one consumer. Draining here would hand an RPC or a UI callback to whichever
///   pass ran first, and a frame with no fixed tick would hand it to nobody.
/// * **`on_ready`.** A script that has not had it yet is skipped, so a fixed
///   hook never runs before the script set itself up. The first fixed tick of
///   play therefore comes a frame late, which is the right way round.
/// * **Input edges.** Input is sampled once per frame. A fixed tick sees the
///   last frame's state, so `just_pressed` can appear in two ticks or in none.
///   Held buttons and axes are reliable here; edges belong in `on_update`.
pub fn run_fixed_scripts(world: &mut World) {
    run_pass(world, Pass::Fixed);
}

fn run_pass(world: &mut World, pass: Pass) {
    let frame = pass == Pass::Frame;
    // Bump the perf-stats frame counter once per run_scripts pass. The
    // counter is what the diagnostics panel uses to grey out scripts
    // whose entities haven't been ticked this frame (despawned tabs,
    // disabled components).
    if frame {
        world.resource_mut::<ScriptPerfStats>().tick_frame();
    }
    // Local accumulator for this pass's timing samples. Flushed into
    // the shared resource at the end so we don't fight for a mutable
    // borrow while the immutable `ScriptEngine` resource is in scope.
    let mut perf_batch = PerfBatch::default();

    // Extract resources we need (take ownership to avoid borrow conflicts)
    let time_elapsed = world.resource::<Time>().elapsed_secs_f64();
    let time_delta = world.resource::<Time>().delta_secs();

    let input = world.resource::<ScriptInput>().clone();
    let timers_finished = world.resource::<ScriptTimers>().get_just_finished();

    // Snapshot the InputMap's action state so scripts can read it by name.
    // `renzora_scripting_api::ActionState` is populated each frame by renzora_input's
    // `update_action_state` system. If the resource isn't present (running
    // without the InputPlugin) we just expose empty maps.
    let mut action_pressed: HashMap<String, bool> = HashMap::new();
    let mut action_just_pressed: HashMap<String, bool> = HashMap::new();
    let mut action_just_released: HashMap<String, bool> = HashMap::new();
    let mut action_axis_1d: HashMap<String, f32> = HashMap::new();
    let mut action_axis_2d: HashMap<String, Vec2> = HashMap::new();
    if let Some(state) = world.get_resource::<renzora_scripting_api::ActionState>() {
        for (name, data) in &state.actions {
            action_pressed.insert(name.clone(), data.pressed);
            action_just_pressed.insert(name.clone(), data.just_pressed);
            action_just_released.insert(name.clone(), data.just_released);
            action_axis_1d.insert(name.clone(), data.axis_1d);
            action_axis_2d.insert(name.clone(), data.axis_2d);
        }
    }

    // Snapshot networked RPCs received since the last frame, draining the
    // inbox once. Every script's `on_rpc(name, args)` fires for each pending
    // RPC below (broadcast semantics for v1). Resource may be absent if the
    // network plugin isn't loaded — then there's simply nothing to dispatch.
    //
    // This and every inbox below are left alone by the fixed pass: see
    // `run_fixed_scripts` for why a drain must have one consumer.
    let pending_rpcs: Vec<renzora_scripting_api::IncomingRpc> = if !frame {
        Vec::new()
    } else {
        world
            .get_resource_mut::<renzora_scripting_api::ScriptRpcInbox>()
            .map(|mut inbox| std::mem::take(&mut inbox.pending))
            .unwrap_or_default()
    };

    // Player join/leave events received since last frame (server side). Each
    // fires every script's `on_player_joined(id)` / `on_player_left(id)` hook.
    let pending_player_events: Vec<renzora_scripting_api::NetPlayerEvent> = if !frame {
        Vec::new()
    } else {
        world
            .get_resource_mut::<renzora_scripting_api::ScriptNetLifecycleInbox>()
            .map(|mut inbox| std::mem::take(&mut inbox.pending))
            .unwrap_or_default()
    };

    // UI markup callbacks received since last frame (e.g. a markup button's
    // `on_press`). Each fires every script's `on_ui(name, args, entity)` hook.
    // The resource is absent when the game has no markup UI, and then there is
    // nothing to dispatch.
    let pending_ui_callbacks: Vec<renzora_scripting_api::UiCallback> = if !frame {
        Vec::new()
    } else {
        world
            .get_resource_mut::<renzora_scripting_api::ScriptUiInbox>()
            .map(|mut inbox| std::mem::take(&mut inbox.pending))
            .unwrap_or_default()
    };

    // Broadcast game events queued since last frame (from `emit()` or a Rust
    // send). Each fires every script's `on_event(name, args)`. Drained here so
    // dispatch happens between hooks rather than inside one.
    let pending_events: Vec<renzora_scripting_api::GameEvent> = if !frame {
        Vec::new()
    } else {
        world
            .get_resource_mut::<renzora_scripting_api::GameEventQueue>()
            .map(|mut q| std::mem::take(&mut q.pending))
            .unwrap_or_default()
    };
    // Rust-side observers see the same events. Fired before the script pass so
    // both halves of the engine observe one event in the same frame.
    for ev in &pending_events {
        world.trigger(ev.clone());
    }

    // Scene-load completions/failures since last frame. Each fires every
    // *surviving* script's `on_scene_loaded(path)` / `on_scene_load_failed(
    // path, error)` hook — in practice the `Persistent` ones, since a script
    // in the outgoing scene was despawned partway through the load.
    let pending_scene_events: Vec<renzora_scripting_api::SceneEvent> = if !frame {
        Vec::new()
    } else {
        world
            .get_resource_mut::<renzora_scripting_api::ScriptSceneInbox>()
            .map(|mut inbox| std::mem::take(&mut inbox.pending))
            .unwrap_or_default()
    };

    // Animation events fired when playback crosses a clip marker since last
    // frame. Each fires every script's `on_animation_event(name, entity)` hook.
    let pending_anim_events: Vec<renzora_scripting_api::AnimEvent> = if !frame {
        Vec::new()
    } else {
        world
            .get_resource_mut::<renzora_scripting_api::ScriptAnimEventInbox>()
            .map(|mut inbox| std::mem::take(&mut inbox.pending))
            .unwrap_or_default()
    };

    // Completed HTTP responses since last frame (from background request
    // threads). Each fires every script's `on_http(callback, status, body)`.
    let pending_http: Vec<crate::http::HttpResult> = if !frame {
        Vec::new()
    } else {
        world
            .get_resource::<crate::http::HttpInbox>()
            .map(|inbox| inbox.drain())
            .unwrap_or_default()
    };

    // Draw-surface sizes published by the UI vector renderer, keyed by script
    // entity. `on_draw` is called only for entities that have a surface, sized to
    // it; the frame's draw lists collect here and get published after the loop.
    // Empty in the fixed pass, which therefore draws nothing.
    let draw_surfaces: HashMap<Entity, Vec2> = if !frame {
        HashMap::new()
    } else {
        world
            .get_resource::<renzora_scripting_api::ScriptDrawSurfaces>()
            .map(|s| s.per_entity.clone())
            .unwrap_or_default()
    };
    let mut draw_results: HashMap<Entity, Vec<renzora_scripting_api::DrawCmd>> = HashMap::new();

    // Edit-mode preview: if PlayModeState exists but scripts aren't "running", the
    // run condition only let us through because ≥1 script is being previewed (the
    // inspector's per-script play button). Run ONLY previewing scripts, skip the
    // rest, so the rest of the scene stays static.
    let preview_only = world
        .get_resource::<renzora_project_api::PlayModeState>()
        .map(|pm| !pm.is_scripts_running())
        .unwrap_or(false);

    // Note: do NOT clear the command queue here: other systems
    // may have already pushed writes this frame. The queue is drained by
    // apply_script_commands in the CommandProcessing set.

    // A real frame number, not a placeholder. This was hardcoded to 0 for as
    // long as nothing read it — and then the plugin bridge started using it to
    // decide when its cached frame context had gone stale, so a constant 0 meant
    // "the frame never changes": every script saw the first call's `delta`
    // forever, which is zero, which silently froze every scripted entity in the
    // scene. If this ever stops being monotonic, that is the symptom.
    let frame_count = world
        .get_resource::<bevy::diagnostic::FrameCount>()
        .map(|f| f.0 as u64)
        .unwrap_or(0);
    // Read the real fixed timestep rather than assuming one. This was hardcoded
    // to 1/60, which is not even Bevy's default — that is 1/64 (15625us) — so a
    // script integrating against `fixed_delta` was off by ~7% before anyone
    // touched the setting, and would not have followed a project that changed it
    // at all.
    let fixed_delta = world
        .get_resource::<Time<bevy::time::Fixed>>()
        .map(|t| t.delta_secs())
        .unwrap_or_else(|| Time::<bevy::time::Fixed>::default().delta_secs());
    let script_time = ScriptTime {
        elapsed: time_elapsed,
        delta: time_delta,
        fixed_delta,
        frame_count,
    };

    // Collect input into context-friendly format
    let mut keys_pressed = HashMap::new();
    let mut keys_just_pressed = HashMap::new();
    let mut keys_just_released = HashMap::new();
    for (key, &pressed) in &input.keys_pressed {
        if pressed {
            keys_pressed.insert(format!("{:?}", key), true);
        }
    }
    for (key, &pressed) in &input.keys_just_pressed {
        if pressed {
            keys_just_pressed.insert(format!("{:?}", key), true);
        }
    }
    for (key, &released) in &input.keys_just_released {
        if released {
            keys_just_released.insert(format!("{:?}", key), true);
        }
    }

    let mouse_buttons_pressed = [
        input
            .mouse_pressed
            .get(&MouseButton::Left)
            .copied()
            .unwrap_or(false),
        input
            .mouse_pressed
            .get(&MouseButton::Right)
            .copied()
            .unwrap_or(false),
        input
            .mouse_pressed
            .get(&MouseButton::Middle)
            .copied()
            .unwrap_or(false),
        false,
        false,
    ];
    let mouse_buttons_just_pressed = [
        input
            .mouse_just_pressed
            .get(&MouseButton::Left)
            .copied()
            .unwrap_or(false),
        input
            .mouse_just_pressed
            .get(&MouseButton::Right)
            .copied()
            .unwrap_or(false),
        input
            .mouse_just_pressed
            .get(&MouseButton::Middle)
            .copied()
            .unwrap_or(false),
        false,
        false,
    ];

    // Snapshot every connected gamepad (slot ids are stable across the
    // session). The legacy single-pad context fields mirror the first
    // connected pad so existing scripts keep working when pad 0 unplugs.
    let gamepads: Vec<crate::context::GamepadSnapshot> = input
        .connected_gamepads
        .iter()
        .map(|&id| {
            let mut buttons = [false; 16];
            let mut buttons_just_pressed = [false; 16];
            for (i, btn) in crate::input::SCRIPT_GAMEPAD_BUTTONS.iter().enumerate() {
                buttons[i] = input.is_gamepad_button_pressed(id, *btn);
                buttons_just_pressed[i] = input.is_gamepad_button_just_pressed(id, *btn);
            }
            crate::context::GamepadSnapshot {
                id,
                left_stick: input.get_gamepad_left_stick(id),
                right_stick: input.get_gamepad_right_stick(id),
                left_trigger: input.get_gamepad_trigger(id, true),
                right_trigger: input.get_gamepad_trigger(id, false),
                buttons,
                buttons_just_pressed,
            }
        })
        .collect();
    let first_pad = gamepads.first().cloned().unwrap_or_default();

    // Collect all script entities and their data
    struct ScriptEntityData {
        entity: Entity,
        entity_name: String,
        transform: Transform,
        parent: Option<Entity>,
        children: Vec<Entity>,
    }

    let mut script_entities: Vec<ScriptEntityData> = Vec::new();
    {
        // `Transform` is optional: UI entities use `UiTransform` and have no
        // `Transform` component, so requiring it here would silently skip every
        // script attached to UI text, buttons, etc. For those we hand the
        // script the identity transform — `position_x/y/z` etc. read as 0
        // which matches the convention scripts already see for entities that
        // happen to sit at the origin.
        //
        // One whose scene is still arriving waits until all of it is here.
        let mut query = world.query_filtered::<(
            Entity,
            &ScriptComponent,
            Option<&Transform>,
            Option<&Name>,
            Option<&ChildOf>,
            Option<&Children>,
        ), Without<renzora_scene_api::SceneArriving>>();
        // Which hook this pass would call, for the "anything to run" test below.
        let hook = if frame { renzora_scripting_api::ANY_HOOK } else { "on_fixed_update" };
        let engine = world.get_resource::<ScriptEngine>();
        for (entity, sc, transform, name, parent, children) in query.iter(world) {
            // Skip entities with nothing to run: the per-entity subtree walk +
            // `take`/`insert` archetype churn below is pure waste for them, since
            // the inner loop would execute nothing anyway. This peek is the same
            // `enabled && path` test the executor applies per entry.
            //
            // This once mattered enormously, because a `ScriptComponent` was
            // auto-inserted on every named entity and the query therefore matched
            // the whole scene. It no longer is — the component arrives only when
            // a script is actually attached, and the inspector's always-visible
            // Scripts drawer is UI over its absence. The guard stays because
            // "attached but every entry disabled or unpathed" is still a normal
            // state, and reaching it should still cost nothing.
            //
            // The test is the inner loop's whole skip list, the hook check
            // included. Checking only `enabled && path` let a Rust script
            // through, which runs from its own dispatcher and defines no hook
            // here, so one Rust script made every pass name the whole world
            // for nothing: 11 ms a pass in a 27,000-entity town, once a frame
            // and once per physics step, until the fixed clock fell behind
            // and ran seven steps a frame to catch up (9 fps).
            let runs = |e: &ScriptEntry| {
                e.enabled
                    && (!preview_only || e.preview)
                    && (frame || e.runtime_state.initialized)
                    && e.script_path
                        .as_deref()
                        .is_some_and(|p| engine.is_none_or(|engine| engine.defines_hook(p, hook)))
            };
            if !sc.scripts.iter().any(runs) {
                continue;
            }
            script_entities.push(ScriptEntityData {
                entity,
                entity_name: name
                    .map(|n| n.as_str().to_string())
                    .unwrap_or_else(|| format!("Entity_{}", entity.index())),
                transform: transform.copied().unwrap_or(Transform::IDENTITY),
                parent: parent.map(|p| p.0),
                children: children.map(|c| c.iter().collect()).unwrap_or_default(),
            });
        }
    }

    // Build the entity lookup table. Entities are addressed by their unique,
    // snake_case id — stored in `Name` (see `renzora::entity_id`). This is the
    // single identifier scripts use in `get_on`/`set_on`/`{{ … }}`; the old
    // separate `EntityTag` overlay is gone, so `id` is the only way in.
    //
    // Only when a script will run: it names every entity in the world, two
    // strings each, and it used to be built on every pass whether or not any
    // script existed. In a 1000-body physics scene with no scripts that was
    // most of a millisecond per physics step, for nothing.
    let mut entities_by_name: HashMap<String, u64> = HashMap::new();
    let mut name_to_entity: HashMap<String, Entity> = HashMap::new();
    if !script_entities.is_empty() {
        let mut query = world.query::<(Entity, &Name)>();
        for (e, n) in query.iter(world) {
            let name = n.as_str().to_string();
            entities_by_name.insert(name.clone(), e.to_bits());
            name_to_entity.insert(name, e);
        }
    }

    // Process each script entity
    for sed in &script_entities {
        // Get parent/child transforms
        let parent_transform = sed.parent.and_then(|p| world.get::<Transform>(p).copied());
        // Walk the whole subtree, not just direct children, so scripts can
        // address descendants by name regardless of how deep the GLTF
        // wrapper hierarchy parks them. `set_child_rotation("wheel_frontleft", …)`
        // attached to a car root finds `wheel_frontleft` even if it sits
        // under an intermediate `RootNode_2` group.
        //
        // Traversal is breadth-first so direct children are recorded before
        // their descendants. The Lua API matches on `name` equality and
        // breaks on the first hit — putting shallower entries first lines
        // up with what users expect when names accidentally repeat.
        use std::collections::VecDeque;
        let mut child_infos: Vec<(Entity, String, Transform)> = Vec::new();
        let mut queue: VecDeque<Entity> = sed.children.iter().copied().collect();
        while let Some(child_e) = queue.pop_front() {
            let Some(t) = world.get::<Transform>(child_e) else {
                continue;
            };
            let name = world
                .get::<Name>(child_e)
                .map(|n| n.as_str().to_string())
                .unwrap_or_else(|| format!("Entity_{}", child_e.index()));
            child_infos.push((child_e, name, *t));
            if let Some(grandchildren) = world.get::<Children>(child_e) {
                queue.extend(grandchildren.iter());
            }
        }

        // Take the ScriptComponent off the entity so we can use world freely
        let Some(mut sc) = world.entity_mut(sed.entity).take::<ScriptComponent>() else {
            continue;
        };

        for entry in sc.scripts.iter_mut() {
            if !entry.enabled {
                continue;
            }
            // Edit-mode preview runs only the previewed scripts.
            if preview_only && !entry.preview {
                continue;
            }
            let script_path = match &entry.script_path {
                Some(p) => p.clone(),
                None => continue,
            };
            // A fixed tick waits for the frame pass to have run `on_ready`.
            if !frame && !entry.runtime_state.initialized {
                continue;
            }
            // Asked before the context is built, because building it is the
            // cost: per script, per pass, an input snapshot and clones of the
            // scene's name maps. A Rust script is run by its own dispatcher and
            // says so for every hook; a fixed tick skips a script with no
            // `on_fixed_update`. Measured at 0.9 ms a tick for one Rust script
            // in a furnished scene before this.
            let hook = if frame { renzora_scripting_api::ANY_HOOK } else { "on_fixed_update" };
            if !world.resource::<ScriptEngine>().defines_hook(&script_path, hook) {
                continue;
            }

            // Build context
            let mut ctx =
                ScriptContext::new(script_time, ScriptTransform::from_transform(&sed.transform));

            ctx.self_entity = Some(sed.entity);
            ctx.self_entity_id = sed.entity.to_bits();
            ctx.self_entity_name = sed.entity_name.clone();
            ctx.found_entities = entities_by_name.clone();

            // Input
            ctx.input_movement = input.get_movement_vector();
            ctx.mouse_position = input.mouse_position;
            ctx.mouse_delta = input.mouse_delta;
            ctx.mouse_scroll = input.scroll_delta.y;
            ctx.camera_ev = world
                .get_resource::<renzora_scene_api::CameraExposureState>()
                .map(|s| s.ev100)
                .unwrap_or(0.0);
            // Project resolution (world units) — keeps the ctx defaults
            // (1920×1080) when no project is loaded.
            if let Some(project) = world.get_resource::<renzora_project_api::CurrentProject>() {
                ctx.project_width = project.config.viewport.width.max(1) as f32;
                ctx.project_height = project.config.viewport.height.max(1) as f32;
            }
            if let Some(net) = world.get_resource::<renzora_scripting_api::NetworkBridge>() {
                ctx.net_is_server = net.is_server;
                ctx.net_is_connected = net.is_connected;
                ctx.net_player_count = net.player_count;
            }
            ctx.keys_pressed = keys_pressed.clone();
            ctx.keys_just_pressed = keys_just_pressed.clone();
            ctx.keys_just_released = keys_just_released.clone();
            ctx.mouse_buttons_pressed = mouse_buttons_pressed;
            ctx.mouse_buttons_just_pressed = mouse_buttons_just_pressed;

            // Actions (InputMap-based, unified keyboard + gamepad)
            ctx.action_pressed = action_pressed.clone();
            ctx.action_just_pressed = action_just_pressed.clone();
            ctx.action_just_released = action_just_released.clone();
            ctx.action_axis_1d = action_axis_1d.clone();
            ctx.action_axis_2d = action_axis_2d.clone();

            // Gamepad (legacy flat fields = first connected pad)
            ctx.gamepad_left_stick = first_pad.left_stick;
            ctx.gamepad_right_stick = first_pad.right_stick;
            ctx.gamepad_left_trigger = first_pad.left_trigger;
            ctx.gamepad_right_trigger = first_pad.right_trigger;
            ctx.gamepad_buttons = first_pad.buttons;
            ctx.gamepad_buttons_just_pressed = first_pad.buttons_just_pressed;
            ctx.gamepads = gamepads.clone();
            ctx.touch = input.touch.clone();

            // Timers
            ctx.timers_just_finished = timers_finished.clone();

            // Parent
            if let (Some(parent_e), Some(parent_t)) = (sed.parent, &parent_transform) {
                ctx.has_parent = true;
                ctx.parent_entity = Some(parent_e);
                ctx.parent_position = parent_t.translation;
                let (y, x, z) = parent_t.rotation.to_euler(EulerRot::YXZ);
                ctx.parent_rotation = Vec3::new(x.to_degrees(), y.to_degrees(), z.to_degrees());
                ctx.parent_scale = parent_t.scale;
            }

            // Children
            for (child_e, child_name, child_t) in &child_infos {
                let (ry, rx, rz) = child_t.rotation.to_euler(EulerRot::YXZ);
                ctx.children.push(ChildNodeInfo {
                    entity: *child_e,
                    name: child_name.clone(),
                    position: child_t.translation,
                    rotation: Vec3::new(rx.to_degrees(), ry.to_degrees(), rz.to_degrees()),
                    scale: child_t.scale,
                });
            }

            // Let the backend reach the declared bindings.
            //
            // SAFETY: the resource is borrowed from `world`, which outlives
            // `ctx`: the context is built here, handed to the backend, and
            // dropped before this system returns.
            if let Some(extensions) = world.get_resource::<crate::extension::ScriptExtensions>() {
                unsafe { ctx.set_extensions(extensions) };
            }

            // Set up the get handler so scripts can read component fields
            let self_entity = sed.entity;
            let name_map = name_to_entity.clone();
            let world_ptr = world as *const World;
            crate::get_handler::set_get_handler(Box::new({
                let name_map = name_map.clone();
                move |entity_name, component_type, field_path| {
                    let world_ref = unsafe { &*world_ptr };
                    let target = if let Some(name) = entity_name {
                        *name_map.get(name)?
                    } else {
                        self_entity
                    };
                    super::reflection::get_reflected_field(
                        world_ref,
                        target,
                        component_type,
                        field_path,
                    )
                }
            }));

            // Set up get_component handler (returns all fields as a map)
            crate::get_handler::set_get_component_handler(Box::new({
                let name_map = name_map.clone();
                move |entity_name, component_type| {
                    let world_ref = unsafe { &*world_ptr };
                    let target = if let Some(name) = entity_name {
                        *name_map.get(name)?
                    } else {
                        Some(self_entity)?
                    };
                    super::reflection::get_all_component_fields(world_ref, target, component_type)
                }
            }));

            // Set up get_components handler (lists component names)
            crate::get_handler::set_get_components_handler(Box::new({
                let name_map = name_map.clone();
                move |entity_name| {
                    let world_ref = unsafe { &*world_ptr };
                    let target = if let Some(name) = entity_name {
                        match name_map.get(name) {
                            Some(&e) => e,
                            None => return Vec::new(),
                        }
                    } else {
                        self_entity
                    };
                    super::reflection::get_entity_component_names(world_ref, target)
                }
            }));

            // Snapshot asset-load progress for `asset_progress()` reads inside
            // this script's tick. The data is published into the
            // `AssetProgressBridge` resource by `renzora_engine` (which depends
            // on this crate, so we can't reference its types directly — the
            // bridge is the indirection that breaks the dep cycle).
            {
                let world_ref = unsafe { &*world_ptr };
                if let Some(bridge) = world_ref.get_resource::<crate::AssetProgressBridge>() {
                    if let Some(snapshot) = bridge.snapshot.clone() {
                        crate::get_handler::set_asset_progress(snapshot);
                    }
                }
                // Same indirection for `scene_load_state()`.
                if let Some(bridge) = world_ref.get_resource::<crate::SceneLoadBridge>() {
                    if let Some(snapshot) = bridge.snapshot.clone() {
                        crate::get_handler::set_scene_load(snapshot);
                    }
                }
            }

            // Execute script
            let engine = world.resource::<ScriptEngine>();
            if !entry.runtime_state.initialized {
                // Merge any props defined in the script into the variable set.
                // Existing values (from the scene or user edits in the inspector)
                // are preserved; only missing props get their defaults. Without
                // this, adding a new `props()` field after a scene save would
                // leave it undefined on load — nil/zero in the script would
                // then break whatever logic relies on it.
                let props = engine.get_script_props(&script_path);
                for prop in &props {
                    if entry.variables.get(&prop.name).is_none() {
                        entry
                            .variables
                            .set(prop.name.clone(), prop.default_value.clone());
                    }
                }

                let start = Instant::now();
                let on_ready_result =
                    engine.call_on_ready(&script_path, &mut ctx, &mut entry.variables);
                let on_ready_dur = start.elapsed();
                let err_msg = on_ready_result.as_ref().err().map(|e| e.to_string());
                perf_batch
                    .on_ready
                    .push((script_path.clone(), on_ready_dur, err_msg.clone()));
                if let Some(e) = err_msg {
                    warn!("Script on_ready error [{}]: {}", script_path.display(), e);
                    entry.runtime_state.has_error = true;
                }
                entry.runtime_state.initialized = true;
            }

            let start = Instant::now();
            let (hook, tick_result, has_error) = if frame {
                (
                    "on_update",
                    engine.call_on_update(&script_path, &mut ctx, &mut entry.variables),
                    &mut entry.runtime_state.has_error,
                )
            } else {
                (
                    "on_fixed_update",
                    engine.call_on_fixed_update(&script_path, &mut ctx, &mut entry.variables),
                    &mut entry.runtime_state.fixed_has_error,
                )
            };
            let tick_dur = start.elapsed();
            let err_msg = tick_result.as_ref().err().map(|e| e.to_string());
            if frame {
                perf_batch
                    .on_update
                    .push((script_path.clone(), tick_dur, err_msg.clone()));
            }
            if let Some(e) = err_msg {
                if !*has_error {
                    warn!("Script {hook} error [{}]: {}", script_path.display(), e);
                    *has_error = true;
                }
            } else {
                *has_error = false;
            }

            // Immediate-mode draw pass — only for entities the UI renderer gave a
            // draw surface. Runs while the get-handler is live so `on_draw` can read
            // script/component state (e.g. a `speed` prop) to compute geometry.
            if let Some(size) = draw_surfaces.get(&sed.entity).copied() {
                match engine.call_on_draw(
                    &script_path,
                    size.x,
                    size.y,
                    &mut ctx,
                    &mut entry.variables,
                ) {
                    Ok(cmds) => {
                        draw_results.insert(sed.entity, cmds);
                    }
                    Err(e) => warn!("Script on_draw error [{}]: {}", script_path.display(), e),
                }
            }

            // Deliver any networked RPCs received this frame to the script's
            // `on_rpc(name, args)` hook. Runs while the get-handler is still
            // live so handlers can read component fields too.
            for rpc in &pending_rpcs {
                let start = Instant::now();
                let res = engine.call_on_rpc(
                    &script_path,
                    &rpc.name,
                    &rpc.args,
                    rpc.from,
                    &mut ctx,
                    &mut entry.variables,
                );
                let dur = start.elapsed();
                perf_batch.on_rpc.push((script_path.clone(), dur));
                if let Err(e) = res {
                    warn!("Script on_rpc error [{}]: {}", script_path.display(), e);
                }
            }

            // Deliver UI markup callbacks to the script's `on_ui(name, args)`
            // hook. Same broadcast + live-handler placement as `on_rpc` above.
            for cb in &pending_ui_callbacks {
                let start = Instant::now();
                let res = engine.call_on_ui(
                    &script_path,
                    &cb.name,
                    &cb.args,
                    cb.entity_bits,
                    &mut ctx,
                    &mut entry.variables,
                );
                let dur = start.elapsed();
                perf_batch.on_ui.push((script_path.clone(), dur));
                if let Err(e) = res {
                    warn!("Script on_ui error [{}]: {}", script_path.display(), e);
                }
            }

            // Deliver animation events to `on_animation_event(name, entity)`.
            for ev in &pending_anim_events {
                if let Err(e) = engine.call_on_animation_event(
                    &script_path,
                    &ev.name,
                    ev.entity_bits,
                    &mut ctx,
                    &mut entry.variables,
                ) {
                    warn!(
                        "Script on_animation_event error [{}]: {}",
                        script_path.display(),
                        e
                    );
                }
            }

            // Deliver completed HTTP responses to the script's
            // `on_http(callback, status, body)` hook (broadcast, like on_ui).
            for r in &pending_http {
                if let Err(e) = engine.call_on_http(
                    &script_path,
                    &r.callback,
                    r.status,
                    &r.body,
                    &mut ctx,
                    &mut entry.variables,
                ) {
                    warn!("Script on_http error [{}]: {}", script_path.display(), e);
                }
            }

            // Deliver player join/leave events to `on_player_joined(id)` /
            // `on_player_left(id)` (server side).
            for ev in &pending_player_events {
                if let Err(e) = engine.call_on_player_event(
                    &script_path,
                    ev.id,
                    ev.joined,
                    &mut ctx,
                    &mut entry.variables,
                ) {
                    warn!(
                        "Script on_player_event error [{}]: {}",
                        script_path.display(),
                        e
                    );
                }
            }

            // Deliver broadcast events to `on_event(name, args)`.
            for ev in &pending_events {
                if let Err(e) = engine.call_on_event(
                    &script_path,
                    &ev.name,
                    &ev.args,
                    &mut ctx,
                    &mut entry.variables,
                ) {
                    warn!("Script on_event error [{}]: {}", script_path.display(), e);
                }
            }

            // Deliver scene-load results to `on_scene_loaded(path)` /
            // `on_scene_load_failed(path, error)`.
            for ev in &pending_scene_events {
                if let Err(e) = engine.call_on_scene_event(
                    &script_path,
                    &ev.path,
                    ev.error.as_deref(),
                    &mut ctx,
                    &mut entry.variables,
                ) {
                    warn!(
                        "Script on_scene_event error [{}]: {}",
                        script_path.display(),
                        e
                    );
                }
            }

            // Clear the get handler before any mutable world access
            crate::get_handler::clear_get_handler();

            // Collect transform outputs
            let mut cmd_queue = world.resource_mut::<ScriptCommandQueue>();

            if ctx.new_position.is_some()
                || ctx.new_rotation.is_some()
                || ctx.translation.is_some()
                || ctx.rotation_delta.is_some()
                || ctx.new_scale.is_some()
                || ctx.look_at_target.is_some()
            {
                cmd_queue.transform_writes.push(TransformWrite {
                    entity: sed.entity,
                    new_position: ctx.new_position,
                    new_rotation: ctx.new_rotation,
                    translation: ctx.translation,
                    rotation_delta: ctx.rotation_delta,
                    new_scale: ctx.new_scale,
                    look_at: ctx.look_at_target,
                });
            }

            // Parent transform outputs
            if let Some(parent_e) = sed.parent {
                if ctx.parent_new_position.is_some()
                    || ctx.parent_new_rotation.is_some()
                    || ctx.parent_translation.is_some()
                {
                    cmd_queue.transform_writes.push(TransformWrite {
                        entity: parent_e,
                        new_position: ctx.parent_new_position,
                        new_rotation: ctx.parent_new_rotation,
                        translation: ctx.parent_translation,
                        rotation_delta: None,
                        new_scale: None,
                        look_at: None,
                    });
                }
            }

            // Child transform outputs
            for (child_name, change) in &ctx.child_changes {
                for (child_e, cn, _) in &child_infos {
                    if cn == child_name {
                        cmd_queue.transform_writes.push(TransformWrite {
                            entity: *child_e,
                            new_position: change.new_position,
                            new_rotation: change.new_rotation,
                            translation: change.translation,
                            rotation_delta: None,
                            new_scale: None,
                            look_at: None,
                        });
                        break;
                    }
                }
            }

            // Collect general commands
            for cmd in ctx.commands.drain(..) {
                cmd_queue.commands.push((sed.entity, cmd));
            }
        }

        // Put the ScriptComponent back on the entity
        world.entity_mut(sed.entity).insert(sc);
    }

    // Publish this frame's immediate-mode draw lists for the UI vector renderer to
    // reconcile into pooled shape entities. Replaces the whole map (immediate mode),
    // which is why the fixed pass must not: it draws nothing, and publishing its
    // empty map would blank every canvas the frame pass just filled.
    if frame {
        if let Some(mut buf) = world.get_resource_mut::<renzora_scripting_api::ScriptDrawBuffer>() {
            buf.per_entity = draw_results;
        }
    }

    // Apply collected per-hook timings to the shared stats resource.
    // Deferred until after the per-entity loop so we don't fight the
    // immutable `ScriptEngine` borrow held inside it.
    perf_batch.flush(world);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{FakeBackend, FakeBackendState};
    use std::sync::{Arc, Mutex};

    /// A world with just what a script pass reads, and one entity running
    /// `player.fake`.
    fn world() -> (World, Entity, Arc<Mutex<FakeBackendState>>) {
        world_with(|_| None)
    }

    /// [`world`] with the backend answering `defines_hook` with `defines`.
    fn world_with(defines: fn(&str) -> Option<bool>) -> (World, Entity, Arc<Mutex<FakeBackendState>>) {
        let mut backend = FakeBackend::new("fake", &["fake"]);
        backend.defines = defines;
        let state = backend.state_handle();
        let mut engine = ScriptEngine::new();
        engine.add_backend(Box::new(backend));

        let mut world = World::new();
        world.insert_resource(engine);
        world.insert_resource(Time::<()>::default());
        world.init_resource::<ScriptPerfStats>();
        world.init_resource::<ScriptInput>();
        world.init_resource::<ScriptTimers>();
        world.init_resource::<ScriptCommandQueue>();
        let entity = world
            .spawn((
                Name::new("player"),
                ScriptComponent::from_file(PathBuf::from("player.fake")),
            ))
            .id();
        (world, entity, state)
    }

    #[test]
    fn fixed_pass_waits_for_on_ready() {
        let (mut world, _, state) = world();

        // Play's first frame: the fixed tick comes before `Update`, so the
        // script has not been set up yet and must not be ticked.
        run_fixed_scripts(&mut world);
        assert!(state.lock().unwrap().fixed_update_paths.is_empty());
        assert!(state.lock().unwrap().ready_paths.is_empty());

        run_scripts(&mut world);
        run_fixed_scripts(&mut world);
        let state = state.lock().unwrap();
        assert_eq!(state.ready_paths.len(), 1);
        assert_eq!(state.fixed_update_paths, vec![PathBuf::from("player.fake")]);
    }

    /// A script whose scene is still streaming in starts once all of it is
    /// here, not when its own entity is.
    #[test]
    fn a_script_waits_for_the_rest_of_its_scene() {
        let (mut world, entity, state) = world();
        world.entity_mut(entity).insert(renzora_scene_api::SceneArriving);
        run_scripts(&mut world);
        assert!(state.lock().unwrap().ready_paths.is_empty());

        world.entity_mut(entity).remove::<renzora_scene_api::SceneArriving>();
        run_scripts(&mut world);
        assert_eq!(state.lock().unwrap().ready_paths.len(), 1);
    }

    /// A script that has no `on_fixed_update` is not handed to the backend on a
    /// fixed tick, and still gets its frame hooks.
    #[test]
    fn fixed_pass_skips_a_script_without_the_hook() {
        let (mut world, _, state) = world_with(|hook| Some(hook != "on_fixed_update"));
        run_scripts(&mut world);
        run_fixed_scripts(&mut world);
        let state = state.lock().unwrap();
        assert_eq!(state.ready_paths.len(), 1);
        assert_eq!(state.update_paths.len(), 1);
        assert!(state.fixed_update_paths.is_empty());
    }

    /// A backend that runs its scripts itself (Rust) is skipped by both passes.
    #[test]
    fn a_backend_that_defines_no_hooks_is_skipped_entirely() {
        let (mut world, _, state) = world_with(|_| Some(false));
        run_scripts(&mut world);
        run_fixed_scripts(&mut world);
        let state = state.lock().unwrap();
        assert!(state.ready_paths.is_empty());
        assert!(state.update_paths.is_empty());
        assert!(state.fixed_update_paths.is_empty());
    }

    #[test]
    fn fixed_pass_calls_only_the_fixed_hook() {
        let (mut world, _, state) = world();
        run_scripts(&mut world);
        let updates_before = state.lock().unwrap().update_paths.len();

        run_fixed_scripts(&mut world);
        run_fixed_scripts(&mut world);
        let state = state.lock().unwrap();
        assert_eq!(state.update_paths.len(), updates_before);
        assert_eq!(state.ready_paths.len(), 1);
        assert_eq!(state.fixed_update_paths.len(), 2);
    }

    #[test]
    fn fixed_pass_delta_is_the_clock_it_runs_under() {
        let (mut world, _, state) = world();
        run_scripts(&mut world);
        // Bevy swaps `Time` for the fixed clock inside `FixedUpdate`; the pass
        // must read whatever `Time` holds rather than the frame's own delta.
        world
            .resource_mut::<Time>()
            .advance_by(Duration::from_micros(15_625));
        run_fixed_scripts(&mut world);
        assert_eq!(state.lock().unwrap().fixed_deltas, vec![0.015625]);
    }

    /// The inboxes are drained with `mem::take`, which has one consumer. A
    /// fixed tick that took them would steal the frame's events.
    #[test]
    fn fixed_pass_leaves_the_event_inboxes_for_the_frame() {
        let (mut world, _, _) = world();
        run_scripts(&mut world);
        world.insert_resource(renzora_scripting_api::GameEventQueue {
            pending: vec![renzora_scripting_api::GameEvent {
                name: "door_opened".into(),
                args: HashMap::new(),
                from: None,
            }],
        });

        run_fixed_scripts(&mut world);
        assert_eq!(world.resource::<renzora_scripting_api::GameEventQueue>().pending.len(), 1);

        run_scripts(&mut world);
        assert!(world.resource::<renzora_scripting_api::GameEventQueue>().pending.is_empty());
    }

    /// The draw buffer is replaced wholesale by a pass. The fixed pass draws
    /// nothing, so publishing would blank every canvas between frames.
    #[test]
    fn fixed_pass_does_not_clear_the_draw_buffer() {
        let (mut world, entity, _) = world();
        run_scripts(&mut world);
        let mut buffer = renzora_scripting_api::ScriptDrawBuffer::default();
        buffer.per_entity.insert(entity, Vec::new());
        world.insert_resource(buffer);

        run_fixed_scripts(&mut world);
        assert!(world
            .resource::<renzora_scripting_api::ScriptDrawBuffer>()
            .per_entity
            .contains_key(&entity));
    }
}
