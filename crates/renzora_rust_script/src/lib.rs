//! Rust scripts: per-entity native code, compiled from the project, with the
//! same `&mut World` an exclusive system gets.
//!
//! ```ignore
//! // <project>/scripts/spin.rs
//! use bevy::prelude::*;
//!
//! fn update(world: &mut World, me: Entity) {
//!     let dt = world.resource::<Time>().delta_secs();
//!     if let Some(mut t) = world.get_mut::<Transform>(me) {
//!         t.rotate_y(dt);
//!     }
//! }
//!
//! renzora::script!(update);
//! ```
//!
//! Attached exactly like a Lua script: drop it into the entity's **Scripts**
//! component. Routing is by file extension, the same way `.lua` already
//! routes.
//!
//! Everything Bevy allows is allowed: spawn hierarchies, build UI, insert
//! components, swap materials, reach other entities by [`Entity`]. There is no
//! vocabulary in the way, because the script and the engine share one Bevy.
//!
//! # How this fits the scripting layer, and where it does not
//!
//! A backend normally returns [`ScriptCommand`]s for a queue to apply — safe,
//! interchangeable, and exactly what a Rust script does not want. So this crate
//! splits the two halves a backend usually does together:
//!
//! * [`backend::RustScriptBackend`] **claims** `.rs`, so the Scripts component
//!   accepts one and the execution loop does not flag it as broken.
//! * [`dispatch`] **runs** it, from an exclusive system with the real world.
//! * [`hooks::dispatch_hooks`] delivers the **lifecycle events** — `Ready`,
//!   `SceneLoaded`, `Ui`, `Rpc` and the rest — to the optional second entry
//!   point a script exports via `renzora::script!(update, hooks = …)`.
//!
//! That third piece is why the split above is not a compromise. An interpreted
//! language receives those events through `ScriptBackend`, whose context has no
//! `World` because a command vocabulary is all it can be given; a Rust script
//! receives the same events with the real world in hand. Before it existed,
//! `on_scene_loaded` and everything like
//! it were Lua-only, which made a loading screen — a global-scene script that
//! must be told when the incoming scene arrived — impossible to write in Rust.
//!
//! # A script IS a native plugin
//!
//! Not "like one" — the same thing, built by the same compiler driver against
//! the same SDK. The only difference is the convention: a plugin exports a
//! `Plugin` and installs once, a script exports a per-entity function called for
//! each entity carrying it. So the limits are the plugin limits, not new ones —
//! see `crates/renzora_native_plugin`.
//!
//! # Reloading
//!
//! Saving a script rebuilds it, off the main thread, and swaps the function
//! pointer — see [`watch`]. Every reload leaks the old image, because a schedule
//! or a captured closure may still hold pointers into it; a restart reclaims it.
//!
//! # What is not solved yet
//!
//! **Nothing in a lean export.** A static build links no shared images, so a
//! script library has nothing to bind to. The answer is to compile scripts INTO
//! the export, which the lean exporter is already shaped for.
//!
//! **No props.** Lua declares tunables in a table the backend parses; the Rust
//! equivalent is reading attributes off the source. Until then, a script's
//! tunables are ordinary components on the entity, which the inspector already
//! edits.

pub mod backend;
pub mod hooks;
// Building scripts into dylibs and loading them: the `dynamic_linking` half (see
// the manifest). A static build dispatches compiled-in scripts and has neither.
#[cfg(feature = "dynamic_linking")]
pub mod toolchain;
#[cfg(feature = "dynamic_linking")]
pub mod watch;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use bevy::prelude::*;
#[cfg(not(target_arch = "wasm32"))]
use libloading::Library;
#[cfg(all(not(target_arch = "wasm32"), feature = "dynamic_linking"))]
use libloading::Symbol;
#[cfg(target_arch = "wasm32")]
use wasm_dl::Library;
#[cfg(all(target_arch = "wasm32", feature = "dynamic_linking"))]
use wasm_dl::Symbol;
use renzora_log_api::console_error;
#[cfg(feature = "dynamic_linking")]
use renzora_project_api::SplashState;
#[cfg(any(feature = "linked_scripts", feature = "dynamic_linking"))]
use renzora_scripting::scripts_should_run;
use renzora_scripting::ScriptComponent;

/// `libloading`'s shape, for a platform that has no dynamic loading at all.
///
/// The web has no `dlopen` and no shared engine image, so `dynamic_linking` is
/// never on there and [`RustScriptPlugin::build`] returns before any of this is
/// reached. Compiling is a separate question, and `libloading` has no wasm
/// backend — hence the shim, which is the same one (and the same reasoning) as
/// `renzora_native_plugin`'s.
///
/// Note this leaves `static_scripts` untouched: a lean *desktop* export runs its
/// Rust scripts from a linked-in table with no library involved, and that path
/// does not go through here at all. A lean *web* export takes the same route.
#[cfg(target_arch = "wasm32")]
mod wasm_dl {
    use std::ffi::OsStr;
    use std::marker::PhantomData;
    use std::ops::Deref;

    #[derive(Debug)]
    pub struct Error;

    impl std::fmt::Display for Error {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("dynamic library loading is not available on wasm")
        }
    }

    pub struct Library;

    impl Library {
        /// # Safety
        /// Never loads anything, so trivially sound; `unsafe` only to match
        /// `libloading::Library::new`'s signature.
        pub unsafe fn new<P: AsRef<OsStr>>(_path: P) -> Result<Self, Error> {
            Err(Error)
        }

        /// # Safety
        /// Unreachable — a `Library` cannot be constructed on this target.
        pub unsafe fn get<T>(&self, _symbol: &[u8]) -> Result<Symbol<T>, Error> {
            Err(Error)
        }
    }

    pub struct Symbol<T>(PhantomData<T>);

    impl<T> Deref for Symbol<T> {
        type Target = T;
        fn deref(&self) -> &T {
            unreachable!("Library::get never returns Ok on wasm")
        }
    }
}

/// The symbol a script exports, written by [`renzora::script!`].
pub const SCRIPT_SYMBOL: &[u8] = b"renzora_script_update\0";

/// Its signature.
///
/// A plain Rust `fn` taking `&mut World`, sound only because the script and the
/// engine link one shared `bevy_dylib` — the precondition everything here rests
/// on.
pub type ScriptFn = fn(&mut World, Entity);

/// The optional second symbol, written by `renzora::script!(update, hooks = …)`.
///
/// Optional on purpose: its absence is how the dispatcher tells "this script
/// wants no lifecycle events" from "this script handles them and ignored one",
/// and it is what keeps every script written before hooks existed working
/// unchanged.
pub const SCRIPT_HOOK_SYMBOL: &[u8] = b"renzora_script_hook\0";

/// Its signature. Same soundness argument as [`ScriptFn`]: one shared
/// `bevy_dylib`, so `&mut World` and `ScriptHook` mean the same thing on both
/// sides.
pub type ScriptHookFn = fn(&mut World, Entity, &renzora_scripting_api::ScriptHook<'_>);


#[derive(Default)]
pub struct RustScriptPlugin;

impl Plugin for RustScriptPlugin {
    fn build(&self, app: &mut App) {
        // ── Compiled-in scripts: no compiler, no libraries, no watching ──────
        //
        // The whole first half of this plugin exists to turn `.rs` files into
        // dylibs and load them. A statically linked build has them already —
        // `renzora_static_scripts::scripts()` is a table the lean exporter
        // generated and the linker resolved — so all that is left is to publish
        // the table and dispatch from it.
        //
        // Wins over `dynamic_linking` if both were ever on: an export has neither
        // the shared images nor a Rust toolchain, and the dylib path would report
        // `No backend for Some("rs")`. Each configuration compiles exactly one of
        // the three branches below, so there is no early return to step around.
        #[cfg(feature = "linked_scripts")]
        {
            #[cfg(feature = "static_scripts")]
            app.add_systems(PreUpdate, load_static_scripts);
            app.init_resource::<LoadedScripts>()
                .init_resource::<hooks::ReadiedScripts>()
                .init_resource::<hooks::RustEventInbox>()
                .add_observer(hooks::collect_game_event)
                .add_systems(PreUpdate, register_backend)
                .add_systems(
                    Update,
                    dispatch
                        .run_if(scripts_should_run)
                        // `Ready` comes before a script's first `update`.
                        .after(hooks::dispatch_hooks)
                        .after(renzora_scripting::ScriptingSet::PreScript),
                )
                .add_systems(
                    Update,
                    hooks::dispatch_hooks
                        .after(renzora_scripting::ScriptingSet::PreScript)
                        .before(renzora_scripting::ScriptingSet::ScriptExecution)
                        .run_if(scripts_should_run),
                )
                .add_systems(
                    Update,
                    hooks::dispatch_draw_hooks
                        .in_set(renzora_scripting::ScriptingSet::DebugDraw)
                        .run_if(scripts_should_run),
                )
                .add_systems(
                    FixedUpdate,
                    hooks::dispatch_fixed_hooks
                        .in_set(renzora_scripting::ScriptingSet::ScriptExecution)
                        .run_if(scripts_should_run),
                );
        }

        #[cfg(all(not(feature = "linked_scripts"), not(feature = "dynamic_linking")))]
        {
            let _ = app;
            debug!("rust scripts unavailable: this build links no shared engine image");
        }
        #[cfg(all(feature = "dynamic_linking", not(feature = "linked_scripts")))]
        app.init_resource::<LoadedScripts>()
            .init_resource::<watch::ScriptWatcher>()
            // The compiler check and the install prompt's answer. The prompt
            // itself is editor UI and lives in `renzora_scripting_editor`.
            .init_resource::<renzora_platform_api::RustToolchain>()
            .init_resource::<toolchain::ToolchainTasks>()
            .add_message::<renzora_platform_api::RustToolchainAnswer>()
            // Registered here as well as by `renzora_project_watch`, and
            // `add_message` is idempotent so the second call is free.
            //
            // Without it an exported game panics on its first frame: this plugin
            // is added unconditionally by the generated list, the watcher plugin
            // is Editor-scope and absent, and a `MessageReader` for a message
            // nobody registered has no resource to read. Same shape as the
            // `ScriptsActive` problem `finish` handles below, and the same worst
            // place to discover it: a shipped game rather than the editor.
            .add_message::<renzora_project_api::project_files::ProjectFileChanged>()
            // Builds go to the companion when one is connected; registered
            // here too so a game, which has none, still has the messages.
            .add_message::<renzora_platform_api::CompanionJobDone>()
            // Recompile on save. Unlike `dispatch` these are NOT gated on play
            // mode: a script should build when you save it, so the error is in
            // front of you while you are still looking at the code — not the next
            // time you press play.
            .add_systems(
                Update,
                (
                    // This is also the project-open build: the walk runs on a
                    // task pool, each script builds on another, and each loads
                    // on the main thread as it finishes. It used to be a
                    // separate `OnEnter(Editor)` system that built every script
                    // in turn on the main thread, which held the editor at a
                    // few frames a second for the first seconds of every
                    // project open. Gated on `Editor` so a project's scripts are
                    // not built while the splash is still loading it.
                    //
                    // A game process runs it too. Play launches the game as a
                    // child (`--no-editor --project`), which never enters
                    // `SplashState::Editor`, so its scripts were never queued and
                    // every `.rs` silently did nothing in Play. The child has the
                    // same SDK beside it, and builds are keyed on source and SDK,
                    // so the walk finds the editor's own libraries and loads them
                    // without compiling. An exported game has no SDK and ships no
                    // sources, so there it finds nothing to do.
                    watch::scan_on_project_open
                        .run_if(in_state(SplashState::Editor).or_else(not_editor_session)),
                    (watch::watch, toolchain::drive).chain(),
                    (watch::collect_remote, watch::finish.run_if(watch::builds_pending), watch::publish_builds)
                        .chain(),
                ),
            )
            .init_resource::<renzora_project_api::ScriptBuilds>()
            // Claims `.rs` with the engine. Not done in `build` because the
            // engine is a resource another plugin creates, and plugin build
            // order is not something to depend on.
            // Shipped scripts load here rather than on `SplashState::Editor`,
            // because an exported game never enters that state — and because it
            // has nothing to compile: the libraries were built by the editor at
            // export time and travel beside the executable. In the editor the
            // manifest is absent and this is a single failed file read.
            .add_systems(PreUpdate, (register_backend, load_prebuilt_scripts))
            // Gated exactly like the Lua path. Without this a script starts
            // running the moment it is dropped on an entity, in edit mode, which
            // is both surprising and destructive — a script that spawns or
            // despawns would do so while you are still arranging the scene.
            //
            // Ordered after `ScriptingSet::PreScript` because that is where
            // `ScriptsActive` — the resource the run condition reads — is filled
            // for the frame. Unordered, this would see last frame's answer
            // whenever the scheduler happened to run it first, so toggling a
            // script's preview button would take effect a frame later here than
            // in the Lua path for no reason anyone could see.
            .init_resource::<hooks::ReadiedScripts>()
            // Game events reach Rust hooks through the drain's observer event,
            // not by reading the queue; see `hooks::RustEventInbox`.
            .init_resource::<hooks::RustEventInbox>()
            .add_observer(hooks::collect_game_event)
            .add_systems(
                Update,
                dispatch
                    // `Ready` comes before a script's first `update`.
                    .after(hooks::dispatch_hooks)
                    .after(renzora_scripting::ScriptingSet::PreScript)
                    .run_if(scripts_should_run),
            )
            // Before `ScriptExecution`, which is where the Lua executor drains
            // the event inboxes with `mem::take`. Reading them first is what
            // lets both backends see the same frame's events; unordered, a Rust
            // script would be told about a scene load only on the frames the
            // scheduler happened to run it first.
            .add_systems(
                Update,
                hooks::dispatch_hooks
                    .after(renzora_scripting::ScriptingSet::PreScript)
                    .before(renzora_scripting::ScriptingSet::ScriptExecution)
                    .run_if(scripts_should_run),
            )
            // After `ScriptExecution`, where the Lua executor replaces the
            // whole draw buffer; see `dispatch_draw_hooks`. The canvas renderer
            // runs after this set.
            .add_systems(
                Update,
                hooks::dispatch_draw_hooks
                    .in_set(renzora_scripting::ScriptingSet::DebugDraw)
                    .run_if(scripts_should_run),
            )
            // In the scripting executor's fixed set, so it runs before that
            // tick's commands are applied and before the physics step.
            .add_systems(
                FixedUpdate,
                hooks::dispatch_fixed_hooks
                    .in_set(renzora_scripting::ScriptingSet::ScriptExecution)
                    .run_if(scripts_should_run),
            );
    }

    /// Take ownership of `ScriptsActive` when nothing else has.
    ///
    /// `ScriptingPlugin` normally fills that resource once per frame, and the
    /// run condition above reads it. But that plugin sits behind the runtime's
    /// strippable `scripting` feature — a shipped game with no Lua drops the
    /// whole host layer — while this plugin is added unconditionally by the
    /// generated plugin list. In that build the run condition would ask for a
    /// resource with no owner and panic on the first frame, which is the worst
    /// possible place to find out: an exported game, not the editor.
    ///
    /// `.rs` scripts do not need the scripting host to run (they are dispatched
    /// from here against `&mut World`), so the right answer is to keep gating
    /// them rather than to silently stop. Adding `renzora_scripting`'s own
    /// system re-uses the rule instead of restating it.
    ///
    /// In `finish` rather than `build` because it has to observe whether
    /// `ScriptingPlugin` was added, and plugin build order is not something to
    /// depend on — `finish` runs after every `build`.
    fn finish(&self, app: &mut App) {
        if app.is_plugin_added::<renzora_scripting::ScriptingPlugin>() {
            return;
        }
        app.init_resource::<renzora_scripting::ScriptsActive>()
            .configure_sets(
                Update,
                renzora_scripting::ScriptingSet::PreScript.after(renzora_physics_api::physics::PhysicsSet::Read),
            )
            .add_systems(
                Update,
                renzora_scripting::update_scripts_active
                    .in_set(renzora_scripting::ScriptingSet::PreScript),
            );
    }
}

/// A game process rather than the editor: Play's child, or an exported game.
/// Absent counts as a game, matching `EditorSession`'s own default.
#[cfg(feature = "dynamic_linking")]
fn not_editor_session(session: Option<Res<renzora_project_api::EditorSession>>) -> bool {
    !session.is_some_and(|s| s.is_editor())
}

/// Register the `.rs` backend the first time a [`ScriptEngine`] exists.
///
/// A polled `Local` rather than a one-shot at startup, because the engine may be
/// created after this plugin is built — and if it is not registered, `.rs` is an
/// extension nothing claims: the Scripts component refuses the drop, the picker
/// does not list it, and the execution loop reports `No backend for Some("rs")`.
///
/// The steady-state cost is one `bool` test per frame.
#[cfg(any(feature = "linked_scripts", feature = "dynamic_linking"))]
fn register_backend(
    engine: Option<ResMut<renzora_scripting::ScriptEngine>>,
    mut done: Local<bool>,
) {
    if *done {
        return;
    }
    let Some(mut engine) = engine else { return };
    engine.add_backend(Box::new(backend::RustScriptBackend::default()));
    *done = true;
}

/// Publish the compiled-in script table into [`LoadedScripts`].
///
/// Runs once. There is nothing to compile, nothing to load and nothing that can
/// fail — the entry points were resolved by the linker, so if the binary started
/// they are valid. That is the whole difference from the editor's build
/// ([`watch`]): the same map, filled from an array instead of from `dlopen`.
///
/// Keyed by file name to match what `dispatch` resolves against, which is also
/// what the exporter keyed the table on.
#[cfg(feature = "static_scripts")]
fn load_static_scripts(mut loaded: ResMut<LoadedScripts>, mut done: Local<bool>) {
    if *done {
        return;
    }
    *done = true;
    loaded.link(renzora_static_scripts::scripts(), renzora_static_scripts::hooks());
}

/// Give a built app the scripts its own binary was compiled with, as the two
/// tables `renzora_static_scripts` generates: each script's entry point, and the
/// lifecycle hook of those that have one. Call it once the plugins are added.
#[cfg(feature = "linked_scripts")]
pub fn link_scripts(
    app: &mut App,
    scripts: Vec<(&'static str, ScriptFn)>,
    hooks: Vec<(&'static str, ScriptHookFn)>,
) {
    app.world_mut().get_resource_or_init::<LoadedScripts>().link(scripts, hooks);
}

#[cfg(feature = "linked_scripts")]
impl LoadedScripts {
    fn link(&mut self, table: Vec<(&'static str, ScriptFn)>, hook_table: Vec<(&'static str, ScriptHookFn)>) {
        if table.is_empty() {
            return;
        }
        for (name, f) in &table {
            self.entries.insert((*name).to_string(), *f);
        }
        // Hooks come from a second generated table, under the same keys.
        //
        // The dylib path finds a script's hook entry point by looking up a second
        // symbol; a statically linked build has nothing to look up, so this used
        // to be left empty and a lean export ran `update` and delivered no
        // lifecycle events at all. A loading screen IS `on_scene_loaded`, so a
        // game that worked in the editor shipped with its transition curtain
        // stuck up: the exact editor/export divergence the static path exists to
        // avoid. The tell in a build log was `warning: function 'hooks' is never
        // used`.
        for (name, f) in &hook_table {
            self.hooks.insert((*name).to_string(), *f);
        }
        info!(
            "[rust-script] {} script(s) compiled into this build, {} with lifecycle hooks",
            table.len(),
            hook_table.len(),
        );
    }
}

/// Every script image loaded this session, and each one's entry point.
///
/// `ManuallyDrop` because a resource is dropped with the World on every clean
/// shutdown, and unmapping code something may still call has crashed the runtime
/// here before. See `renzora_native_plugin`'s loader.
#[derive(Resource, Default)]
pub struct LoadedScripts {
    entries: HashMap<String, ScriptFn>,
    /// Only for scripts that exported one — see [`SCRIPT_HOOK_SYMBOL`].
    hooks: HashMap<String, ScriptHookFn>,
    _images: Vec<std::mem::ManuallyDrop<Library>>,
}

impl LoadedScripts {
    pub fn is_loaded(&self, file_name: &str) -> bool {
        self.entries.contains_key(file_name)
    }

    /// The script's lifecycle-hook entry point, if it declared one.
    pub fn hook(&self, file_name: &str) -> Option<ScriptHookFn> {
        self.hooks.get(file_name).copied()
    }

    /// Point `file_name` at a newly loaded image.
    ///
    /// Replacing the entry retires the previous function pointer, but the image
    /// it lived in is kept — see [`crate::watch`] for why unmapping it is not an
    /// option.
    pub fn insert(
        &mut self,
        file_name: String,
        f: ScriptFn,
        hook: Option<ScriptHookFn>,
        lib: Library,
    ) {
        self.entries.insert(file_name.clone(), f);
        // Removed when absent, not left behind: a script that dropped its hooks
        // and was recompiled would otherwise keep being called through the old
        // image's pointer.
        match hook {
            Some(h) => {
                self.hooks.insert(file_name, h);
            }
            None => {
                self.hooks.remove(&file_name);
            }
        }
        self._images.push(std::mem::ManuallyDrop::new(lib));
    }

    /// Another name for a script already loaded: its update function and its
    /// lifecycle hook both, so the script behaves the same whichever name it
    /// is looked up by.
    pub fn alias(&mut self, name: String, f: ScriptFn, hook: Option<ScriptHookFn>) {
        self.entries.insert(name.clone(), f);
        match hook {
            Some(h) => {
                self.hooks.insert(name, h);
            }
            None => {
                self.hooks.remove(&name);
            }
        }
    }
}

/// Compile one `.rs` into `<project>/.renzora/scripts/`, returning the library.
/// Defined in `renzora_plugin_build`, which has no Bevy, so the standalone
/// companion builds scripts with the same code; split from [`load_library`] so
/// the compile can run off the main thread.
#[cfg(feature = "dynamic_linking")]
pub use renzora_plugin_build::script::build_to_path;

/// `dlopen` a built script and find its entry point.
///
/// SAFETY: code compiled from the project's own source, put there by the person
/// running the editor. Same trust model as a plugin.
/// Every Rust script in a project: any `.rs` under it, at any depth, that
/// declares itself one.
///
/// Shared by the editor's compiler and the exporter, deliberately. They used to
/// disagree — the editor read `<project>/scripts/` flat while the exporter walked
/// the whole tree — and a script in a subfolder would then be compiled into a
/// lean export having never once run in the editor. One definition removes the
/// class of bug rather than the instance.
///
/// **Anywhere, not just `scripts/`.** A script is attached by path and nothing
/// requires that path to live in one directory; a project may keep scripts beside
/// the scenes that use them.
///
/// **Declared, not merely `.rs`.** The marker is `renzora::script!`, which every
/// script must call to export an entry point at all.
///
/// It keeps the project's own plugins (`<project>/plugins/`) out, whose files
/// are Rust and not scripts. It matters most to the lean export, which compiles
/// every file this returns *into the game binary*, so one `.rs` that is not a
/// script (a helper module, a vendored snippet, anything a user happens to keep)
/// fails the entire export build rather than being skipped. A copy-based export degrades more gently
/// (that file simply has no library) but still reports a script that was never
/// one. Requiring the declaration keeps both failures off files their author
/// never called a script.
///
/// Build output is skipped: `.renzora/` holds this compiler's own staged copies,
/// so scanning it would compile everything a second time under another path.
pub fn collect_project_scripts(project: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        const SKIP: &[&str] =
            &["target", ".git", ".renzora", "node_modules", "dist", ".svn", ".hg"];
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            if path.is_dir() {
                if !SKIP.contains(&name) && !name.starts_with('.') {
                    walk(&path, out);
                }
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs")
                && declares_script(&path)
            {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    walk(project, &mut out);
    // Sorted so callers that index by position (the lean exporter's generated
    // module names) are stable across runs.
    out.sort();
    out
}

/// Does this file call `renzora::script!`?
///
/// A substring test, not a parse. It can be fooled by the macro's name appearing
/// in a comment, which costs one confusing compile error in a file that was
/// nearly a script anyway — against parsing every `.rs` in a project on every
/// open. Both spellings are accepted because either compiles.
fn declares_script(path: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    text.contains("renzora::script!") || text.contains("script!(")
}

/// The manifest a copy-based export ships beside the script libraries.
///
/// One line per key, `key<TAB>library-file`. Deliberately not JSON: the runtime
/// needs no parser for two columns, and the exporter writes it with `format!`.
/// A script is registered under more than one key (its project-relative path and,
/// where unambiguous, its bare file name), so keys outnumber libraries and the
/// same file appears on several lines.
pub const PREBUILT_MANIFEST: &str = "scripts.index";

/// Load the script libraries a copy-based export shipped.
///
/// This is the third way a `.rs` script can run, and the one that makes an
/// exported game work without asking anything of the player:
///
/// | | compiled | loaded by |
/// |---|---|---|
/// | editor | on project open and on save, from source | [`watch`] |
/// | copy-based export | at export time, by the editor | this |
/// | lean export | into the binary | `load_static_scripts` |
///
/// No SDK and no Rust toolchain are involved — the editor did the compiling and
/// the game ships the result. It works because a copy-based export carries the
/// same `bevy_dylib` and `renzora_dylib` the script was compiled against, so
/// there is one `World` type on both sides of the boundary. (A *lean* export
/// links Bevy statically and shares no image, which is why it compiles scripts
/// in rather than loading them.)
///
/// Runs once. Absent manifest means no scripts were shipped, which is the normal
/// case for a project that has none.
#[cfg(feature = "dynamic_linking")]
fn load_prebuilt_scripts(mut loaded: ResMut<LoadedScripts>, mut done: Local<bool>) {
    if *done {
        return;
    }
    *done = true;

    let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf))
    else {
        return;
    };
    let dir = dir.join("scripts");
    let Ok(index) = std::fs::read_to_string(dir.join(PREBUILT_MANIFEST)) else {
        return;
    };

    // One `Library` per FILE, not per key: two keys naming the same library must
    // share one image, or the second `dlopen` would map a second copy of a
    // library holding its own statics.
    //
    // The second key gets the hook as well as the update function. Only the
    // first used to: the index lists each script by path and by file name, and
    // dispatch looks scripts up by file name, which is the second, so no
    // shipped script ever received `Ready` or any other lifecycle event. A
    // script that set itself up in `Ready` did nothing at all in an export.
    let mut opened: HashMap<String, (ScriptFn, Option<ScriptHookFn>)> = HashMap::new();
    let mut count = 0usize;
    for line in index.lines() {
        let Some((key, file)) = line.split_once('\t') else { continue };
        let (key, file) = (key.trim(), file.trim());
        if key.is_empty() || file.is_empty() {
            continue;
        }
        if let Some(&(f, hook)) = opened.get(file) {
            loaded.alias(key.to_string(), f, hook);
            continue;
        }
        match load_library(&dir.join(file)) {
            Ok((f, hook, lib)) => {
                opened.insert(file.to_string(), (f, hook));
                loaded.insert(key.to_string(), f, hook, lib);
                count += 1;
            }
            Err(e) => {
                // Loud, and not fatal: one unloadable script should not stop the
                // others, and the game is still playable minus that behaviour.
                error!("[rust-script] could not load shipped script {file}: {e}");
                console_error("Script", format!("could not load {file}: {e}"));
            }
        }
    }
    if count > 0 {
        info!("[rust-script] loaded {count} shipped script librar(ies)");
    }
}

#[cfg(feature = "dynamic_linking")]
pub fn load_library(path: &Path) -> Result<(ScriptFn, Option<ScriptHookFn>, Library), String> {
    let lib = unsafe { Library::new(path) }.map_err(|e| e.to_string())?;
    let f: Symbol<ScriptFn> = match unsafe { lib.get(SCRIPT_SYMBOL) } {
        Ok(f) => f,
        Err(_) => {
            // Leaked rather than returned to be dropped. `Library::new` already
            // ran the image's static initializers, and unmapping a warmed Rust
            // dylib runs `FreeLibrary` inside the loader lock — the deadlock the
            // plugin loader hit. A script missing its entry point is
            // an author typo, so this happens while someone iterates: exactly
            // the situation where it would be hit repeatedly.
            std::mem::forget(lib);
            return Err(
                "exports no entry point — did you forget `renzora::script!(update);`?".to_string(),
            );
        }
    };
    let f = *f;
    // Absent is the normal case, not a failure: hooks are opt-in, and most
    // scripts only want a per-frame update.
    let hook: Option<ScriptHookFn> = unsafe { lib.get::<ScriptHookFn>(SCRIPT_HOOK_SYMBOL) }
        .ok()
        .map(|s| *s);
    // Its `info!` lines go to the Console from now on. The library is named
    // `<stem>-<key>.<ext>` and its crate after the stem, hyphens made
    // underscores, which is the target its log lines carry.
    if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
        let name = stem.rsplit_once('-').map_or(stem, |(name, _)| name);
        renzora_log_api::register_script_log_target(&name.replace('-', "_"));
    }
    Ok((f, hook, lib))
}

/// The SDK tree scripts are compiled against.
///
/// Returns the `sdk/` directory itself rather than the install root that used to
/// hold it. The two stopped being the same thing on macOS, where the tree lives
/// under Application Support because a signed `.app` cannot be written into —
/// so a caller appending `"sdk"` to an install root is now wrong there, and
/// resolving it in one place is what stops that reappearing.
#[cfg(feature = "dynamic_linking")]
pub fn sdk_dir() -> Option<PathBuf> {
    exe_dir().map(|root| renzora_plugin_build::install::sdk_dir(&root))
}

// Whether scripts should run this frame is `renzora_scripting`'s
// `scripts_should_run`, imported above rather than reimplemented here. This used
// to be a hand-kept copy because the original was private, with a comment noting
// that the two "must agree" — a Rust script that ran in edit mode while the Lua
// script beside it did not would be a confusing bug to chase. It is now `pub`
// and reads a resource computed once per frame, so the copy is gone and the two
// paths cannot drift apart. `finish` below covers the one build where the
// resource would otherwise have no owner.

/// Call each entity's `.rs` scripts once per frame.
///
/// Exclusive, because a script takes `&mut World` and nothing else may be
/// borrowed while it runs — which is also why the pairs are collected first.
pub fn dispatch(
    world: &mut World,
    // Cached rather than `world.query::<…>()` per call. Building a `QueryState`
    // walks every archetype in the world to work out which ones match, and this
    // runs each frame of play mode in a scene with thousands of them — paid to
    // rediscover an answer that changes only when an archetype is created.
    // `Local` keeps one across frames and `iter` updates it incrementally.
    //
    // One whose scene is still arriving waits, as it does for its hooks.
    mut q: Local<
        bevy::ecs::query::QueryState<(Entity, &'static ScriptComponent), Without<renzora_scene_api::SceneArriving>>,
    >,
) {
    // Edit-mode preview: the run condition let us through because at least one
    // script has its inspector play button on, not because play mode started. Run
    // ONLY those, so the rest of the scene stays static — same rule as the Lua
    // executor.
    let preview_only = world
        .get_resource::<renzora_project_api::PlayModeState>()
        .map(|pm| !pm.is_scripts_running())
        .unwrap_or(false);

    let calls: Vec<(Entity, String)> = q
        .iter(world)
        .flat_map(|(entity, sc)| {
            sc.scripts
                .iter()
                .filter(|e| e.enabled && (!preview_only || e.preview))
                .filter_map(|e| e.script_path.as_ref())
                .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("rs"))
                // Keyed by file name: an entry's path may be project-relative or
                // scripts-relative depending on how it was added, but the leaf is
                // the same either way and is what the loader keyed on.
                .filter_map(|p| p.file_name()?.to_str().map(|n| (entity, n.to_string())))
                .collect::<Vec<_>>()
        })
        .collect();
    if calls.is_empty() {
        return;
    }

    // Resolved before the loop so the resource is not borrowed across a call that
    // may insert, remove or despawn anything at all.
    let resolved: Vec<(Entity, String, ScriptFn)> = {
        let loaded = world.resource::<LoadedScripts>();
        calls
            .into_iter()
            .filter_map(|(e, name)| loaded.entries.get(&name).map(|f| (e, name, *f)))
            .collect()
    };

    for (entity, name, f) in resolved {
        // An earlier script may have despawned this entity — its own, even.
        if world.get_entity(entity).is_err() {
            continue;
        }
        // One profiler row per script file. Without it every script in the game
        // is one lump under `dispatch`, and nothing says which to look at.
        let _span = info_span!("script", name = name.as_str()).entered();
        // A panic crossing the boundary is undefined, so it is caught: a broken
        // script stops working rather than taking the editor with it. A segfault
        // is still fatal and nothing here can help with that.
        //
        // Through `recoverable::catch` rather than bare `catch_unwind`, which is
        // what keeps the crash reporter's dialog from announcing a crash that
        // this line is about to recover from.
        if let Err(caught) = renzora_crash_api::catch(|| f(world, entity)) {
            let why = describe_panic(&name, &caught);
            error!("[rust-script] {name} panicked on {entity}: {why}");
            // Deliberately not per-frame-guarded: a panicking script panics every
            // frame, and a Console that says so sixty times is still better than
            // one that says it once and scrolls away. The panel coalesces repeats
            // into a count.
            console_error("Script", format!("{name} panicked on {entity}: {why}"));
        }
    }
}

/// A caught script panic, pointed at the file the author edits.
///
/// The panic location is the staged copy the compiler actually read,
/// `<project>/.renzora/scripts/<stem>/src/lib.rs`, which is overwritten on every
/// build and which the author has never opened. The line and column are the
/// same in both, so only the file is swapped for the script's own name.
pub(crate) fn describe_panic(name: &str, caught: &renzora_crash_api::CaughtPanic) -> String {
    let at = caught.location.as_deref().map(|loc| {
        match loc.rsplit_once("lib.rs:") {
            Some((staged, line_col)) if staged.contains(".renzora") => format!("{name}:{line_col}"),
            _ => loc.to_string(),
        }
    });
    match at {
        Some(at) => format!("{} (at {at})", caught.message),
        None => caught.message.clone(),
    }
}

/// The directory holding `sdk/`, which is where scripts are compiled against.
///
/// NOT simply the executable's parent: inside a Linux AppImage that is a
/// read-only temporary mount with no SDK beside it. See
/// [`renzora_plugin_build::install`].
#[cfg(feature = "dynamic_linking")]
fn exe_dir() -> Option<PathBuf> {
    renzora_plugin_build::install::root()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn update(_: &mut World, _: Entity) {}
    fn hook(_: &mut World, _: Entity, _: &renzora_scripting_api::ScriptHook<'_>) {}

    /// What the script under test was called with, in order.
    #[derive(Resource, Default)]
    struct Calls(Vec<&'static str>);

    fn noted_update(world: &mut World, _: Entity) {
        world.resource_mut::<Calls>().0.push("update");
    }
    fn noted_hook(world: &mut World, _: Entity, hook: &renzora_scripting_api::ScriptHook<'_>) {
        world.resource_mut::<Calls>().0.push(hook.name());
    }

    /// A scene that streams in over several frames starts no script until the
    /// whole of it is here, and then `Ready` comes before `update`.
    #[test]
    fn a_script_waits_for_the_rest_of_its_scene() {
        let mut app = App::new();
        app.init_resource::<Calls>()
            .init_resource::<hooks::ReadiedScripts>()
            .init_resource::<LoadedScripts>()
            .add_systems(Update, (hooks::dispatch_hooks, dispatch).chain());
        app.world_mut()
            .resource_mut::<LoadedScripts>()
            .alias("menu.rs".into(), noted_update, Some(noted_hook));
        let menu = app
            .world_mut()
            .spawn((ScriptComponent::from_file("menu.rs".into()), renzora_scene_api::SceneArriving))
            .id();
        app.update();
        assert!(app.world().resource::<Calls>().0.is_empty());

        app.world_mut().entity_mut(menu).remove::<renzora_scene_api::SceneArriving>();
        app.update();
        let ready = renzora_scripting_api::ScriptHook::Ready.name();
        assert_eq!(app.world().resource::<Calls>().0, [ready, "update"]);
    }

    /// A shipped script is indexed by path and by file name, and looked up by
    /// file name. Both names must reach its hooks, or it never hears `Ready`.
    #[test]
    fn a_second_name_for_a_script_reaches_its_hooks_too() {
        let mut loaded = LoadedScripts::default();
        loaded.alias("scripts/car.rs".into(), update, Some(hook));
        loaded.alias("car.rs".into(), update, Some(hook));
        assert!(loaded.is_loaded("car.rs"));
        assert!(loaded.hook("car.rs").is_some());
        assert!(loaded.hook("scripts/car.rs").is_some());
    }
}
