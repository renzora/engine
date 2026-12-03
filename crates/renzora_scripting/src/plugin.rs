#![allow(unused_variables, unused_assignments, dead_code)]

use bevy::prelude::*;
use renzora_physics_api::physics::PhysicsSet;
use std::path::PathBuf;

use crate::command::CharacterCommandQueue;
use crate::component::ScriptComponent;
use crate::engine::ScriptEngine;
use crate::input::{update_script_input, ScriptInput};
use crate::resources::update_script_timers;
use crate::resources::ScriptTimers;
use crate::systems::execution::{
    ScriptCommandQueue, ScriptEnvironmentCommands, ScriptReflectionQueue,
};

/// Events emitted when scripts are hot-reloaded.
#[derive(Resource, Default)]
pub struct ScriptReloadEvents {
    pub reloaded: Vec<String>,
}

/// System sets for ordering scripting systems
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum ScriptingSet {
    /// Pre-script systems (input, timers)
    PreScript,
    /// Script execution
    ScriptExecution,
    /// Post-script command processing
    CommandProcessing,
    /// Debug draw
    DebugDraw,
    /// Cleanup
    Cleanup,
}

/// Scripting plugin — registers backends, input collection, script execution,
/// and command processing systems.
pub struct ScriptingPlugin {
    /// Path to the scripts folder
    pub scripts_folder: Option<PathBuf>,
}

impl ScriptingPlugin {
    pub fn new() -> Self {
        Self {
            scripts_folder: None,
        }
    }

    pub fn with_scripts_folder(mut self, path: impl Into<PathBuf>) -> Self {
        self.scripts_folder = Some(path.into());
        self
    }
}

impl Default for ScriptingPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for ScriptingPlugin {
    fn build(&self, app: &mut App) {
        info!("[runtime] ScriptingPlugin");
        // See `collect_script_backends` below for why registration is a queue.
        // The engine starts with no backends at all. A language registers itself
        // with `add_script_backend`, so a build with no language present simply
        // runs no scripts rather than carrying an interpreter it may never use.
        let mut engine = ScriptEngine::new();

        if let Some(ref folder) = self.scripts_folder {
            engine.set_scripts_folder(folder.clone());
        }

        app.insert_resource(engine)
            .init_resource::<renzora_scripting_api::backend::PendingScriptBackends>()
            .add_systems(PreStartup, collect_script_backends)
            .init_resource::<ScriptInput>()
            .init_resource::<ScriptTimers>()
            .init_resource::<ScriptCommandQueue>()
            .init_resource::<renzora_scripting_api::ScriptDrawBuffer>()
            .init_resource::<renzora_scripting_api::ScriptDrawSurfaces>()
            .init_resource::<CharacterCommandQueue>()
            .init_resource::<renzora_animation_api::TransformWriteQueue>()
            .init_resource::<ScriptEnvironmentCommands>()
            .init_resource::<ScriptReflectionQueue>()
            .init_resource::<ScriptReloadEvents>()
            .init_resource::<ScriptsActive>()
            .init_resource::<crate::extension::ScriptExtensions>()
            .init_resource::<crate::get_handler::AssetProgressBridge>()
            .init_resource::<crate::get_handler::SceneLoadBridge>()
            .init_resource::<renzora_scripting_api::ScriptSceneInbox>()
            .init_resource::<renzora_scripting_api::GameEventQueue>()
            .init_resource::<crate::perf::ScriptPerfStats>()
            .init_resource::<renzora_diagnostics_api::diagnostics::ScriptInventory>()
            .add_systems(bevy::prelude::Update, publish_script_inventory)
            .init_resource::<crate::http::HttpInbox>()
            .register_type::<ScriptComponent>()
            // Configure system set ordering
            .configure_sets(
                Update,
                (
                    ScriptingSet::PreScript,
                    ScriptingSet::ScriptExecution,
                    ScriptingSet::CommandProcessing,
                    ScriptingSet::DebugDraw,
                    ScriptingSet::Cleanup,
                )
                    .chain(),
            )
            // Scripts read this frame's velocities and contacts, not last
            // frame's. Unordered, a script that reads its body's velocity and
            // sets it again could run before the backend wrote back the step
            // that just ran, and every write then threw that step's gravity
            // away: a character controller fell at about half speed.
            .configure_sets(Update, ScriptingSet::PreScript.after(PhysicsSet::Read))
            // Pre-script systems (always run — input collection is cheap)
            .add_systems(
                Update,
                (
                    // Its answer moves only with the play state (or its
                    // absence, the first run decides that case) and with a
                    // script's preview flag, on an edit or a removal.
                    update_scripts_active.run_if(
                        run_once
                            .or_eager(resource_changed_or_removed::<renzora_project_api::PlayModeState>)
                            .or_eager(any_match_filter::<Changed<ScriptComponent>>)
                            .or_eager(any_component_removed::<ScriptComponent>),
                    ),
                    update_script_input,
                    update_script_timers,
                )
                    .in_set(ScriptingSet::PreScript),
            )
            // Script execution — only when scripts should run
            .add_systems(
                Update,
                crate::systems::run_scripts
                    .in_set(ScriptingSet::ScriptExecution)
                    .run_if(scripts_should_run),
            )
            // Command processing — only when scripts should run
            .add_systems(
                Update,
                crate::systems::apply_script_commands
                    .in_set(ScriptingSet::CommandProcessing)
                    .run_if(scripts_should_run),
            )
            // Reflection-based component writes — exclusive system, runs after commands
            .add_systems(
                Update,
                crate::systems::apply_reflection_sets
                    .after(ScriptingSet::CommandProcessing)
                    .run_if(scripts_should_run),
            )
            // `on_fixed_update`, once per fixed tick. Its commands are applied
            // inside the tick, and before `PhysicsSet::Commands`, so a force or
            // velocity a script sets reaches the physics step that follows it.
            // Applied any later and every fixed hook would act a frame behind,
            // and two ticks in one frame would both see the state from before
            // either of them ran.
            .configure_sets(
                FixedUpdate,
                (ScriptingSet::ScriptExecution, ScriptingSet::CommandProcessing)
                    .chain()
                    .before(PhysicsSet::Commands),
            )
            .add_systems(
                FixedUpdate,
                (
                    crate::systems::run_fixed_scripts.in_set(ScriptingSet::ScriptExecution),
                    (
                        crate::systems::apply_script_commands,
                        crate::systems::apply_reflection_sets,
                    )
                        .chain()
                        .in_set(ScriptingSet::CommandProcessing),
                )
                    .run_if(scripts_should_run),
            )
            // Sync scripts folder from CurrentProject
            .add_systems(Update, sync_scripts_folder.in_set(ScriptingSet::PreScript))
            // Hot-reload: check for modified script files
            .add_systems(
                Update,
                check_script_hot_reload.in_set(ScriptingSet::PreScript),
            );

        // Listen for editor reset-script-states event (Observer pattern)
        app.add_observer(handle_reset_script_states);

        // Tell backends when a scripted entity goes away. A backend keeps a VM
        // per (entity, script) so a script's globals are per-entity state, and
        // without this that map grows for the life of the process — which is
        // what happened before, since the in-tree interpreter's `evict_entity`
        // existed and nothing ever called it.
        // Gated on the same removals it reads, seen the frame they happen.
        app.add_systems(
            Update,
            evict_despawned_scripts
                .in_set(ScriptingSet::Cleanup)
                .run_if(any_component_removed::<ScriptComponent>),
        );

        // Bridge lifecycle/cursor ScriptActions (a script's generic `action()`
        // call; despawn + cursor lock would otherwise be no-ops).
        app.add_observer(handle_lifecycle_actions);

        // `http_get` / `http_post` as actions, for scripts with no command queue.
        app.add_observer(crate::http::on_http_action);

        // Scripts on the plugin bus: their events and a plugin's in one space,
        // and `action(name, ...)` calling a bus service of that name.
        crate::bus_bridge::install(app);
    }
}

/// Hand the engine every backend a language plugin registered during `build`.
///
/// `add_script_backend` cannot insert into [`ScriptEngine`] directly any more:
/// the trait lives in the contract crate, so that an installed plugin can
/// implement one, and the contract crate knows nothing about this one. So it
/// queues into `renzora_scripting_api::backend::PendingScriptBackends` and this drains it.
///
/// `PreStartup`, because that is the first point at which every plugin's `build`
/// has run. A language plugin has no ordering relationship with this one, and
/// the queue is what keeps it that way: it does not matter which was added
/// first, only that both finished building before this runs.
///
/// It also repairs a hazard the old direct insert had. `ScriptingPlugin::build`
/// does `insert_resource(engine)` unconditionally, so a backend registered by a
/// plugin that happened to build FIRST was silently thrown away with the
/// resource it had created. Nothing ordered them, so that was luck rather than
/// design.
fn collect_script_backends(
    mut pending: ResMut<renzora_scripting_api::backend::PendingScriptBackends>,
    mut engine: ResMut<ScriptEngine>,
) {
    for backend in pending.0.drain(..) {
        // `add_backend` propagates the scripts folder and the file reader the
        // engine already holds, so arriving late costs a backend nothing.
        engine.add_backend(backend);
    }
}

/// Bridge `ScriptAction`s that have no other handler: `despawn_self`,
/// `despawn` (target by name, empty = self), and `lock_cursor`/`unlock_cursor`.
/// Scripts usually reach these via `ScriptCommand`; one raised through the
/// generic `action("name", ...)` call arrives as a `ScriptAction` and routes here.
fn handle_lifecycle_actions(
    trigger: On<renzora_scripting_api::ScriptAction>,
    mut commands: Commands,
    names: Query<(Entity, &Name)>,
    mut cursor: Query<&mut bevy::window::CursorOptions>,
) {
    let action = trigger.event();
    match action.name.as_str() {
        "despawn_self" => {
            if let Ok(mut e) = commands.get_entity(action.entity) {
                e.despawn();
            }
        }
        "despawn" => {
            let target = match &action.target_entity {
                Some(n) => names.iter().find(|(_, nm)| nm.as_str() == n).map(|(e, _)| e),
                None => Some(action.entity),
            };
            if let Some(t) = target {
                if let Ok(mut e) = commands.get_entity(t) {
                    e.despawn();
                }
            }
        }
        "lock_cursor" => {
            if let Ok(mut c) = cursor.single_mut() {
                c.grab_mode = bevy::window::CursorGrabMode::Locked;
                c.visible = false;
            }
        }
        "unlock_cursor" => {
            if let Ok(mut c) = cursor.single_mut() {
                c.grab_mode = bevy::window::CursorGrabMode::None;
                c.visible = true;
            }
        }
        _ => {}
    }
}

/// Reset all script runtime states when the editor sends `ResetScriptStates`.
fn handle_reset_script_states(
    _trigger: On<renzora_shell_api::ResetScriptStates>,
    mut query: Query<&mut ScriptComponent>,
) {
    for mut sc in &mut query {
        for entry in sc.scripts.iter_mut() {
            entry.runtime_state.initialized = false;
            entry.runtime_state.has_error = false;
            entry.runtime_state.fixed_has_error = false;
        }
    }
}

/// Whether scripts should execute this frame — computed once, read by many.
///
/// Four systems gate on this answer (three here, plus `renzora_rust_script`'s
/// `dispatch`), and Bevy evaluates a run condition per system rather than
/// sharing one result. Computing it inside each condition therefore ran the
/// underlying scan four times a frame to reach the same conclusion, so it lives
/// in a resource that [`update_scripts_active`] fills once in
/// `ScriptingSet::PreScript` instead.
#[derive(Resource, Default)]
pub struct ScriptsActive(pub bool);

/// Recompute [`ScriptsActive`] for this frame.
///
/// In the editor: true when `PlayModeState` says scripts are running, or when at
/// least one script is being *previewed* (the inspector's per-script play
/// button) — in which case `run_scripts` runs only the previewing scripts. In a
/// standalone runtime there is no `PlayModeState`, so always.
///
/// The preview scan is the only branch that touches the query, and it is
/// deliberately last: play mode running is answered from the resource alone, so
/// the common in-play case never iterates anything. When play is stopped the
/// scan visits one entity per *scripted* entity — `ScriptComponent` is absent
/// until a script is actually attached (the inspector's always-visible Scripts
/// drawer is UI over an absence; see `renzora_inspector::scripts`), so this
/// stays proportional to the scripts in the scene rather than to its size.
///
/// `pub` because `ScriptingPlugin` is behind the runtime's strippable
/// `scripting` feature while `RustScriptPlugin` is added unconditionally, so a
/// lean export that ships no Lua still has to fill this resource for `.rs`
/// scripts to be gated at all. That plugin re-adds this exact system when it
/// finds itself running without a scripting host — sharing the function rather
/// than copying the rule, which is how the two paths used to drift.
pub fn update_scripts_active(
    mut active: ResMut<ScriptsActive>,
    play_mode: Option<Res<renzora_project_api::PlayModeState>>,
    scripts: Query<&ScriptComponent>,
) {
    let running = match play_mode {
        Some(pm) if pm.is_scripts_running() => true,
        Some(_) => scripts
            .iter()
            .any(|sc| sc.scripts.iter().any(|e| e.enabled && e.preview)),
        None => true, // standalone runtime — always run
    };
    // Write only on a real transition: `ResMut` sets the change tick on every
    // `deref_mut`, and this runs every frame.
    if active.0 != running {
        active.0 = running;
    }
}

/// Run condition: scripts should execute this frame. See [`ScriptsActive`].
pub fn scripts_should_run(active: Res<ScriptsActive>) -> bool {
    active.0
}

/// Check all active scripts for file changes and reload if modified.
fn check_script_hot_reload(
    engine: Res<ScriptEngine>,
    mut scripts: Query<&mut ScriptComponent>,
    mut reload_events: ResMut<ScriptReloadEvents>,
    mut commands: Commands,
    mut timer: Local<f32>,
    time: Res<Time>,
) {
    // Only check every 0.5 seconds to avoid hammering the filesystem
    *timer += time.delta_secs();
    if *timer < 0.5 {
        return;
    }
    *timer = 0.0;

    reload_events.reloaded.clear();

    for mut sc in scripts.iter_mut() {
        // Read through `Mut`'s immutable `Deref` first and bail before ever
        // touching `DerefMut`. Nothing is stale the overwhelming majority of the
        // time, and `deref_mut` sets the component's change tick whether or not
        // the write that follows changes anything — so the obvious
        // `for entry in sc.scripts.iter_mut()` marked *every* `ScriptComponent`
        // in the scene as `Changed` twice a second, forever.
        //
        // That is not a small waste. `renzora_hierarchy`'s `AssetBadgeChanges`
        // watches `Changed<ScriptComponent>` to know when a script badge needs
        // redrawing, so the storm set `HierarchyDirty` on a 0.5 s cadence and
        // forced `update_hierarchy_cache` to run `build_entity_tree` — a
        // full-world scan on an exclusive system — at 2 Hz forever, in a scene
        // where nothing had changed. The cost is O(entities in the world), not
        // O(scripts), so it hurt most exactly where it was least deserved.
        //
        // `needs_reload` takes `&self` and stays true until `reload` runs, so
        // re-asking below for the rare stale entry is free of side effects.
        let any_stale = sc.scripts.iter().any(|entry| {
            entry.enabled
                && entry
                    .script_path
                    .as_ref()
                    .is_some_and(|path| engine.needs_reload(path))
        });
        if !any_stale {
            continue;
        }

        for entry in sc.scripts.iter_mut() {
            let Some(ref path) = entry.script_path else {
                continue;
            };
            if !entry.enabled {
                continue;
            }

            if engine.needs_reload(path) {
                let display_name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("unknown")
                    .to_string();

                match engine.reload(path) {
                    Ok(_) => {
                        entry.runtime_state.initialized = false;
                        entry.runtime_state.has_error = false;
                        reload_events.reloaded.push(display_name);
                        info!("[Scripting] Hot-reloaded: {}", path.display());
                    }
                    Err(e) => {
                        warn!(
                            "[Scripting] Hot-reload failed for {}: {}",
                            path.display(),
                            e
                        );
                    }
                }
            }
        }
    }

    // Notify the editor (or any observer) about reloaded scripts
    if !reload_events.reloaded.is_empty() {
        let names = reload_events.reloaded.clone();
        commands.queue(move |world: &mut World| {
            world.trigger(renzora_shell_api::ScriptsReloaded { names });
        });
    }
}

/// Tracks whether we've already synced the scripts folder for the current project.
#[derive(Resource, Default)]
struct ScriptsFolderSynced(Option<PathBuf>);

/// System that sets the scripts folder on the engine when a project is loaded.
fn sync_scripts_folder(
    project: Option<Res<renzora_project_api::CurrentProject>>,
    mut engine: ResMut<ScriptEngine>,
    mut synced: Local<Option<PathBuf>>,
) {
    let current_path = project.as_ref().map(|p| p.path.clone());
    if *synced == current_path {
        return; // already synced
    }
    *synced = current_path.clone();
    if let Some(path) = current_path {
        info!("[Scripting] Scripts folder set to: {:?}", path);
        engine.set_scripts_folder(path);
    }
}

// No entity gets a `ScriptComponent` automatically.
//
// There used to be an `Insert, Name` observer here that gave one to every named
// entity that wasn't a `bevy_ui` node, so that naming a thing in the editor was
// enough to attach a script to it. That convenience cost more than it was worth:
// each insert is a deferred *archetype move* (the entity's whole component set
// is copied to a new table), it doubled the archetype count for the populations
// it touched, and it left the executor's `&ScriptComponent` query walking
// hundreds of entities that had no scripts on them at all. The observer had
// already been narrowed once, to exclude editor chrome — ~955 empty components
// on an empty scene — which is the shape of the problem.
//
// The component is now only ever inserted deliberately, and every path that
// needs one creates it on demand: the inspector's Scripts entry (`add_fn` in
// `renzora_scripting_editor`), dropping a script file onto an entity
// (`renzora_hierarchy::native::asset_drop`), creating a script from the
// hierarchy's New Asset menu, and authored game UI, which needs
// one for `<input bind="Entity.var">` to resolve against
// (`renzora_ember::game_ui`).

/// Drop backend state for entities whose `ScriptComponent` has gone.
///
/// The `still_scripted` check is load-bearing, not defensive. `run_scripts`
/// **takes** the `ScriptComponent` off the entity for the duration of the run
/// and re-inserts it at the end, so it can use `&mut World` freely — and a
/// `take` registers as a removal. Without the check this fires for every
/// scripted entity every frame and evicts the VM that is still in use, which
/// resets any state a script keeps in a global: an accumulator stops
/// accumulating, and the entity looks frozen while still responding to
/// inspector edits.
///
/// `run_scripts` is exclusive, so its re-insert has already landed by the time
/// this runs in `Cleanup` — an entity that still has the component is one the
/// executor merely borrowed.
fn evict_despawned_scripts(
    mut removed: RemovedComponents<ScriptComponent>,
    still_scripted: Query<(), With<ScriptComponent>>,
    engine: Res<ScriptEngine>,
) {
    for entity in removed.read() {
        if still_scripted.get(entity).is_err() {
            engine.evict_entity(entity.to_bits());
        }
    }
}

/// Publish what the scripting layer is carrying, for the Scripting diagnostics
/// panel.
///
/// The panel used to hold `Res<ScriptEngine>` and `Query<&ScriptComponent>`
/// itself. It cannot any more: it is a native plugin, which links `bevy`,
/// `renzora` and `renzora_ember` and can name neither type. What it actually
/// read was two counts, a backend count and a folder path, so that is what
/// crosses the boundary, and the engine stays free to change shape.
///
/// Written only on change. `ScriptInventory` is `PartialEq` for exactly that:
/// marking it changed every frame would wake every reactive binding watching it,
/// and in a scene nobody is editing these numbers never move.
fn publish_script_inventory(
    engine: Option<Res<ScriptEngine>>,
    components: Query<&ScriptComponent>,
    mut inventory: ResMut<renzora_diagnostics_api::diagnostics::ScriptInventory>,
) {
    let mut entities = 0usize;
    let mut attachments = 0usize;
    for comp in components.iter() {
        entities += 1;
        attachments += comp.scripts.len();
    }
    let current = renzora_diagnostics_api::diagnostics::ScriptInventory {
        entities_with_script: entities,
        total_attachments: attachments,
        backend_count: engine.as_ref().map(|e| e.backend_count()).unwrap_or(0),
        scripts_folder: engine
            .as_ref()
            .and_then(|e| e.scripts_folder())
            .map(|p| p.to_string_lossy().to_string()),
    };
    if *inventory != current {
        *inventory = current;
    }
}
