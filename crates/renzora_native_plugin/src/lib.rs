//! Loads **native plugins** — Bevy plugins shipped as Rust source and compiled
//! on the machine that installs them, rebuilt whenever the engine moves.
//!
//! "Native" as in *native API*: one of these links the real Bevy and the real
//! contract crate, so it takes `&mut World`, calls `app.add_systems`, and sees
//! the same `Transform` the engine does.
//!
//! ```text
//! <exe dir>/
//!   bevy_dylib-<hash>.dll   renzora_dylib.dll     the shared images
//!   sdk/                                          what plugins compile against
//!   plugins/
//!     spin-thing/                                 shipped as source
//!       src/lib.rs                                  what the marketplace sent
//!       build/spin_thing.dll                        what rustc produced
//!       build/stamp.txt                             what it was built against
//! ```
//!
//! # A plugin needs the shared images, so a lean export loads none
//!
//! Linking the real Bevy is only sound because the engine and the plugin share
//! one `bevy_dylib` and one `renzora_dylib`. A lean export drops
//! `dynamic_linking` and has neither, and wasm and mobile have no dylibs at all,
//! so there is nothing there for a plugin to bind to. The loader still walks the
//! directory in those builds and records why each plugin was declined, rather
//! than finding nothing and saying nothing.
//!
//! # Why a stamp instead of trusting the file
//!
//! A plugin is bound to one engine build. Its crate metadata, its `TypeId`s
//! and its imports all come from artifacts whose filenames hash the build
//! configuration, so a plugin built against a different engine is not "probably
//! fine" — it is memory corruption with no diagnostic. The boundary itself
//! cannot catch it: it is a plain Rust `fn() -> Box<dyn Plugin>`, with nothing
//! to negotiate, and by the time it is called the image is mapped.
//!
//! So each build records what it was built against, and load compares. A
//! mismatch rebuilds (a second, and invisible) rather than loading. This is the
//! property that makes source-shipped plugins better than prebuilt ones: an
//! engine dev changes `crates/renzora`, the stamp stops matching, and every
//! installed plugin quietly rebuilds itself. Nothing has to be republished and
//! no plugin silently rots.
//!
//! The record lives in two places, and the one that counts is the library.
//! `stamp.txt` beside it is what the *build* step compares, cheaply, to decide
//! whether to compile. But a text file describes whatever sits next to it, and
//! nothing stops a library from being copied in from another install with a
//! stamp that happens to agree — or with no stamp at all, which is what a
//! shipped game's `plugins/` looks like. So `renzora::plugin!` also writes the
//! stamp *into* the image (see [`image_abi`]), and the loader reads it off the
//! file bytes before `dlopen`, the same way it finds the constructor symbol.
//! That is the check an engine with no SDK can still make: a copy-based export
//! ships its stamp as [`ENGINE_STAMP_FILE`], and a library whose record names
//! any other build is refused, never mapped.
//!
//! # Why nothing is ever unloaded
//!
//! Every system a plugin registered is a function pointer into its image, and a
//! Bevy schedule holds those for the life of the `App`. Unmapping the image
//! turns them into dangling pointers. This engine learned it the hard way twice
//! — once as a `FreeLibrary` deadlock, once as a 0xC0000005 at process teardown
//! when a plain `Vec<Library>` was dropped with the World — so the handles here
//! are `ManuallyDrop`: "never dropped" has to include the last moment of the
//! process, which is exactly the moment a plain field does not give you.

use std::path::{Path, PathBuf};

/// First-run setup: unpack the shipped SDK and build every source-only plugin.
///
/// Desktop-only. It decompresses a ~1.9 GB archive and drives `rustc`, neither
/// of which a browser can do — and leaving it un-gated pulled `tar`, `filetime`
/// and a zstd decoder into every web game, because this crate is a hard
/// dependency of `renzora_runtime`. Its callers (`renzora_app`'s `main` and
/// `renzora_editor_app`'s) are gated to match.
#[cfg(not(target_arch = "wasm32"))]
pub mod prebuild;

/// Fetching a plugin's prebuilt binary for this engine build. See the module.
#[cfg(not(target_arch = "wasm32"))]
pub mod prebuilt_fetch;

use bevy::prelude::*;
#[cfg(not(target_arch = "wasm32"))]
use libloading::{Library, Symbol};
#[cfg(target_arch = "wasm32")]
use wasm_dl::{Library, Symbol};
use renzora_platform_api::PluginState;
use renzora_plugin_build::{Error as BuildError, Sdk};

/// `libloading`'s shape, for a platform that has no dynamic loading at all.
///
/// A native plugin is a dylib the host `dlopen`s and links against the shared
/// `bevy_dylib` — a browser has neither, and `dynamic_linking` is never on for
/// wasm, so [`NativePluginLoader::build`] already returns before reaching any of
/// this. What it does not do is stop the module from being *compiled*, and
/// `libloading` has no wasm backend.
///
/// The alternative was `#[cfg]`-ing the loading half of a 700-line file out,
/// which would have meant gating every caller for a platform where they all
/// correctly find nothing anyway.
///
/// Opening always fails, so no plugin is ever found, and `Symbol` can never be
/// constructed — which is what makes its `Deref` unreachable rather than wrong.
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

/// The one symbol a Rust plugin must export.
///
/// Symbol-dispatched: a library without it is not a plugin, and is skipped
/// rather than treated as an error. Includes the trailing NUL so it can go
/// straight to `Library::get`.
pub const CTOR_SYMBOL: &[u8] = b"renzora_native_plugin_ctor\0";

/// Where a plugin says it may load, written by `renzora::plugin!`.
///
/// Optional. A plugin built before scopes existed does not export it, and its
/// absence reads as [`NativePluginScope::Editor`] — the behaviour those plugins
/// were written for, and the safe direction to guess: an editor plugin missing
/// from a game is an absence, a runtime plugin that should not have shipped is
/// in the player's hands.
pub const SCOPE_SYMBOL: &[u8] = b"renzora_native_plugin_scope\0";

/// The signature of [`SCOPE_SYMBOL`]. A byte, not an enum: this crosses a
/// `dlopen` boundary, where a `#[repr(Rust)]` enum has no guaranteed layout.
type ScopeFn = extern "C" fn() -> u8;

/// One native plugin that has been built and can be loaded or shipped.
#[derive(Clone, Debug)]
pub struct InstalledNativePlugin {
    /// The directory name, which is the id everything else keys on — the
    /// Settings disable list, the export selection, the thumbnail path.
    pub id: String,
    /// Read from the built library, not the source. See [`installed`].
    pub scope: renzora_platform_api::NativePluginScope,
    pub lib: PathBuf,
}

/// A built plugin whose library was not compiled against this engine, by its
/// own record. Never mapped, so its scope is unknown: reading the scope means
/// running the image's initialisers, against a contract crate that is not the
/// one it was built for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForeignNativePlugin {
    pub id: String,
    pub lib: PathBuf,
    /// What the library says it was built for — another stamp, or nothing.
    pub abi: ImageAbi,
}

/// What [`installed`] found: the plugins this engine can load, and the ones it
/// must not.
#[derive(Clone, Debug, Default)]
pub struct Installed {
    pub plugins: Vec<InstalledNativePlugin>,
    pub foreign: Vec<ForeignNativePlugin>,
}

/// Every plugin installed for the engine at `root`, across all its plugin
/// roots.
///
/// [`installed`] answers for one directory. This is the question callers
/// actually have — "what does this install have" — and an install can keep
/// plugins in two places: inside a macOS `.app` the bundled ones are sealed by
/// the code signature, so anything the user installs lives in Application
/// Support instead.
///
/// `project` is the open project, whose own plugins come first. Reading a
/// plugin's scope maps its library, so an untrusted project plugin is left out
/// as firmly as the loader leaves it out.
///
/// Deduplicated by id with the project winning, then the writable root, matching
/// the precedence the loader applies, so an export ships the same plugin the
/// editor is running. Compared against [`expected_stamp`] of `root`, which is
/// also what the loader compares against.
pub fn installed_for(root: &Path, project: Option<&Path>, lib_ext: &str) -> Installed {
    let expected = expected_stamp(root);
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut out = Installed::default();
    let mut dirs = renzora_plugin_build::install::plugin_dirs(root);
    #[cfg(not(target_arch = "wasm32"))]
    let untrusted: Vec<String> = match project {
        Some(project) => {
            dirs.insert(0, renzora_plugin_build::project::plugins_dir(project));
            renzora_plugin_build::project::untrusted_in(project).iter().map(|p| name_of(p)).collect()
        }
        None => Vec::new(),
    };
    #[cfg(target_arch = "wasm32")]
    let untrusted: Vec<String> = Vec::new();
    for (i, dir) in dirs.into_iter().enumerate() {
        let skip: &[String] = if project.is_some() && i == 0 { &untrusted } else { &[] };
        let found = installed_except(&dir, lib_ext, expected.as_deref(), skip);
        for plugin in found.plugins {
            if seen.insert(plugin.id.clone()) {
                out.plugins.push(plugin);
            }
        }
        for plugin in found.foreign {
            if seen.insert(plugin.id.clone()) {
                out.foreign.push(plugin);
            }
        }
    }
    out
}

/// Every built native plugin under `plugins_dir`, with its scope.
///
/// Two callers need this list and were deriving it independently: the exporter,
/// to decide what to ship, and its plugin picker, to show what there is to
/// choose from. The directory layout — `<dir>/build/<name with - as _>.<ext>` —
/// was written out inline in the first of those, which is exactly the kind of
/// duplication that lets a picker offer a plugin the build then cannot find.
///
/// **Scope comes from the library, never the source.** A `plugin!(.., Runtime)`
/// in `src/lib.rs` says what the source *would* build to; what ships is the
/// artefact, and the two disagree whenever one was edited without rebuilding.
///
/// **The record is checked before the library is mapped.** Reading the scope
/// is a `dlopen`, and an image built for another engine is unsafe from that
/// moment — the loader's reason for reading the file bytes first (see
/// [`image_abi`]) applies here unchanged. So when `expected` is known, a
/// library whose record names any other build, or none, is reported as
/// foreign and never opened; only one that matches is asked for its scope.
/// With `expected` unknown there is nothing to compare against and every
/// library is mapped, as before.
///
/// A directory with no built library is skipped: it is a plugin that has not
/// been compiled yet, and there is nothing to read a scope from or copy. So is
/// a library that cannot be read or has no constructor — it is not ours — as
/// one that failed to map always was.
pub fn installed(plugins_dir: &Path, lib_ext: &str, expected: Option<&str>) -> Installed {
    installed_except(plugins_dir, lib_ext, expected, &[])
}

/// [`installed`], never opening the plugins named in `skip`.
fn installed_except(
    plugins_dir: &Path,
    lib_ext: &str,
    expected: Option<&str>,
    skip: &[String],
) -> Installed {
    let Ok(entries) = std::fs::read_dir(plugins_dir) else {
        return Installed::default();
    };
    let mut out = Installed::default();
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let Some(id) = dir.file_name().and_then(|n| n.to_str()).map(str::to_string) else {
            continue;
        };
        if skip.contains(&id) {
            continue;
        }
        let lib = build_dir(&dir, expected).join(format!("{}.{lib_ext}", id.replace('-', "_")));
        if !lib.is_file() {
            continue;
        }
        let Ok(bytes) = std::fs::read(&lib) else {
            continue;
        };
        if !exports_ctor_in(&bytes) {
            continue;
        }
        if let Some(want) = expected {
            let abi = image_abi(&bytes);
            if abi != ImageAbi::Stamped(want.to_string()) {
                out.foreign.push(ForeignNativePlugin { id, lib, abi });
                continue;
            }
        }
        let Some(scope) = read_scope(&lib) else {
            continue;
        };
        out.plugins.push(InstalledNativePlugin { id, scope, lib });
    }
    out.plugins.sort_by(|a, b| a.id.cmp(&b.id));
    out.foreign.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// Read a built plugin library's declared scope, without keeping it loaded.
///
/// For the exporter, which has to decide whether a plugin belongs in a shipped
/// game before copying it. The alternative — parsing the source for a
/// `plugin!(.., Runtime)` — would answer a question about the *source* when what
/// ships is the *library*, and the two can disagree if one was not rebuilt.
///
/// This maps the image, which is only sound for a library built against this
/// engine. [`installed`] settles that from the file bytes first and calls this
/// only for a library that passed; a caller reaching for this directly owes the
/// same check.
///
/// Returns `None` when the file is not a native plugin at all (no constructor),
/// so a caller can tell "not ours" from "ours, and editor-only".
///
/// The image is deliberately leaked rather than dropped, for the reason the
/// loader documents at length: `Library::new` has already run the image's static
/// initializers, and unmapping a warmed Rust dylib runs `FreeLibrary` inside the
/// loader lock. In the editor this is usually a second handle on an image
/// already mapped, so the cost is a refcount.
pub fn read_scope(lib_path: &Path) -> Option<renzora_platform_api::NativePluginScope> {
    // SAFETY: loading native code, which runs its static initializers. Same
    // exposure the loader accepts, and here the library is one the editor
    // produced from source in this very project.
    let lib = unsafe { Library::new(lib_path) }.ok()?;
    if unsafe { lib.get::<Ctor>(CTOR_SYMBOL) }.is_err() {
        std::mem::forget(lib);
        return None;
    }
    let scope = match unsafe { lib.get::<ScopeFn>(SCOPE_SYMBOL) } {
        Ok(f) => renzora_platform_api::NativePluginScope::from_byte(f()),
        // Built before scopes existed — editor-only, same as the loader assumes.
        Err(_) => renzora_platform_api::NativePluginScope::Editor,
    };
    std::mem::forget(lib);
    Some(scope)
}

/// The signature of [`CTOR_SYMBOL`].
///
/// A plain Rust `fn` returning a trait object, with no `extern "C"` and no
/// `#[repr(C)]` anywhere — which is sound *only* because both sides link one
/// shared `renzora_dylib` and one shared `bevy_dylib`, so `Plugin` is the same
/// trait and its vtable the same layout. Everything else in this crate exists to
/// guarantee that precondition still holds at the moment of the call.
type Ctor = fn() -> Box<dyn Plugin>;

// NOT `renzora::add!`. The two binaries add this by hand, late in assembly, so
// the order is visible where the rest of the boot sequence is rather than at
// whatever position a generated alphabetical list happened to put it.

/// Scans `<exe dir>/plugins/` for plugin directories, rebuilds what is stale,
/// and installs the rest.
///
/// All of it happens in `build`, because a Bevy plugin can only be added while
/// the `App` is being assembled. A rebuild is therefore synchronous and holds
/// startup — about a second per stale plugin. That is the right trade for a
/// mechanism whose whole point is that plugins are never out of date, but it is
/// also why the editor should be showing progress by the time this ships to
/// people (see the install flow, not yet written).
#[derive(Default)]
pub struct NativePluginLoader {
    /// Where to look for `plugins/` and `sdk/`. `None` means beside the
    /// running executable, which is the shipped arrangement.
    ///
    /// Overridable because the alternative is a loader that can only be
    /// exercised by launching the whole engine — and the parts most worth
    /// testing here (stamp staleness, rebuild, the ctor call) have nothing to do
    /// with a running editor.
    pub root: Option<PathBuf>,
}

/// Adapts a `Box<dyn Plugin>` into something `add_plugins` accepts.
///
/// Bevy's own `App::add_boxed_plugin` is `pub(crate)`, and `Plugins` is a sealed
/// trait, so a trait object cannot be handed over directly. Every method
/// delegates — including `name`, which matters: Bevy's duplicate-plugin check
/// compares names, and returning this wrapper's own name would make two
/// unrelated plugins look like the same one.
struct Boxed(Box<dyn Plugin>);

impl Plugin for Boxed {
    fn build(&self, app: &mut App) {
        self.0.build(app);
    }
    fn ready(&self, app: &App) -> bool {
        self.0.ready(app)
    }
    fn finish(&self, app: &mut App) {
        self.0.finish(app);
    }
    fn cleanup(&self, app: &mut App) {
        self.0.cleanup(app);
    }
    fn name(&self) -> &str {
        self.0.name()
    }
    fn is_unique(&self) -> bool {
        self.0.is_unique()
    }
}

impl Plugin for NativePluginLoader {
    fn build(&self, app: &mut App) {
        // A host without the shared images cannot load these at all. The plugin
        // links `bevy_dylib`; a statically linked host has its own Bevy, so the
        // two disagree about what `App` is and passing one across is memory
        // corruption. It does not announce itself either — the first symptom is
        // something impossible, like `Schedules does not exist in the World` on
        // a `World` that has one.
        //
        // There is no runtime check available: the boundary is a plain Rust fn
        // with no handshake, and by the time anything could be inspected the
        // damage is done. So the gate is the same compile-time switch that puts
        // the shared images in the build.
        //
        // NOT an early return: a build without them still walks the directory,
        // so every plugin it declines gets a card in Settings saying why. The
        // worst shape this failure can take is silence — the picker listed them,
        // the export copied them, and the game has no effects and says nothing.
        let shared_images = cfg!(feature = "dynamic_linking");

        let Some(root) = self.root.clone().or_else(exe_dir) else {
            return;
        };

        // Delete the plugin trees a previous session had to move aside instead
        // of deleting: one the marketplace replaced with an update, and one
        // Settings' Delete button removed. Both had to rename rather than
        // delete, because this loader had their library mapped into the
        // process. This process does not, which is what makes it the one that
        // can finish the job.
        //
        // Before the early return below, so an install with nothing left in
        // `plugins/` still cleans up after the delete that emptied it. On a
        // worker thread because a retired tree carries a `build/` directory and
        // nothing here is waiting on the answer.
        let sweep = renzora_native_build::install::plugins_write_dir(&root);
        std::thread::spawn(move || {
            renzora_native_build::install::sweep_retired_plugins(&sweep);
            #[cfg(not(target_arch = "wasm32"))]
            {
                if let Some(project) = renzora_plugin_build::project::session_project() {
                    renzora_native_build::install::sweep_retired_plugins(
                        &renzora_plugin_build::project::plugins_dir(&project),
                    );
                }
                renzora_plugin_build::project::sweep();
            }
        });

        // A project's plugins the user has not agreed to run. Said rather than
        // skipped in silence, because the project was made with them and may
        // look broken without them. This is also all that `--project` on a
        // command line gets: there is nobody to ask, so the answer is no.
        if !no_plugins() {
            for dir in session_project_plugins().1 {
                let name = name_of(&dir);
                let why = "is part of this project and has not been trusted, so it was not run. \
                           Trust it in Settings > Plugins, then restart.";
                warn!("[plugin] {name} {why}");
                renzora_log_api::console_warn("Plugin", format!("{name} {why}"));
                renzora_platform_api::record_project_plugin(app.world_mut(), name, PluginState::Untrusted);
            }
        }

        // The project's own, then both install roots: the writable one and,
        // inside a macOS bundle, the plugins that shipped with the editor.
        // `plugin_entries` settles precedence.
        let entries = plugin_entries(&root);
        if entries.is_empty() {
            return;
        }

        // Absent SDK is normal, not an error: only a machine that has installed
        // a plugin has one. Already-built plugins with a matching stamp still
        // load — what is lost is the ability to *rebuild* a stale one.
        //
        // Without an SDK the engine still knows its own build when a copy-based
        // export wrote it beside the plugins it shipped. With neither there is
        // nothing to compare against, and an existing artefact is loaded on
        // trust, as it always was.
        let sdk = Sdk::load(sdk_dir(&root)).ok();
        let expected = expected_stamp_with(sdk.as_ref(), &root);

        // Which scopes this process admits. `EditorSession` is inserted by
        // `add_engine_plugins` during assembly, and is `false` (or absent) in a
        // shipped game, which is the engine's standard way to tell the two
        // apart: a cargo feature cannot, since one build produces both.
        let in_editor = app
            .world()
            .get_resource::<renzora_project_api::EditorSession>()
            .is_some_and(|s| s.0);

        // Read once, off disk, because this runs during `App` assembly: there
        // is no settings resource yet, and there will not be one until long
        // after every plugin has been installed. See `Disabled`.
        let disabled = Disabled::for_session(in_editor);

        let mut libraries = Vec::new();

        // Asked per DIRECTORY rather than per root, because `plugin_entries` has
        // already settled which directory each plugin name resolves to — a
        // bundled plugin is invisible here once the user has installed their own
        // copy of it.
        //
        // Every entry, NOT only the ones with a compiled artefact. This loop used
        // to be built from a `filter_map` over `artefact_in`, which dropped any
        // plugin that had never been built before the disabled check below could
        // record it — and `prebuild` deliberately does not build a disabled one.
        // The two together made a disabled, never-built plugin unreachable: no
        // artefact, so no inventory entry, so no card in Settings, so no way to
        // turn it back on short of hand-editing `settings.toml`.
        for entry in &entries {
            let name = name_of(entry);
            let artefact = artefact_in(entry, expected.as_deref());
            let project = in_project(entry);
            let record = |app: &mut App, name: &str, state| record(app, name, project, state);

            // A directory is only a plugin if it says so in source or has
            // something built in it. `plugin_entries` returns every non-dot
            // directory, so without this an unrelated folder someone dropped in
            // `plugins/` would get a card of its own.
            if !is_native_source(entry) && artefact.is_none() {
                continue;
            }

            // Checked before anything else touches the directory, so a disabled
            // plugin costs nothing at all: no rebuild when its stamp is stale,
            // no `Library::new`, no static initializers. Turning a plugin off to
            // find out whether it is the one breaking your editor should not
            // leave it half-running.
            if disabled.contains(entry) {
                info!("[plugin] {name} is disabled — Settings → Editor → Plugins");
                record(app, &name, PluginState::Disabled);
                continue;
            }

            // Enabled, with source, and nothing built. `prebuild` runs before the
            // `App` exists precisely so this does not happen, so reaching it means
            // it could not: no SDK yet, or the build failed and left its
            // `failed.txt`. Recorded rather than skipped silently, so the card
            // says why instead of the plugin simply not being there.
            let Some(artefact) = artefact else {
                let why = if sdk.is_none() {
                    "has not been built — no SDK is installed (Settings → Plugins)".to_string()
                } else {
                    "has not been built yet — restart to build it".to_string()
                };
                info!("[plugin] {name} {why}");
                record(app, &name, PluginState::Skipped(why));
                continue;
            };
            let _ = &artefact;

            // A native plugin links the real Bevy and can only load into a host
            // that shares the same image. A static build has its own, so the two
            // disagree about what `App` is and handing one across is memory
            // corruption — with no runtime check available, because the boundary
            // is a plain Rust fn with no handshake. The gate is therefore the
            // same compile-time switch that puts the shared images in the build.
            if !shared_images {
                let why = "is a native plugin and this build links no shared engine image";
                debug!("[plugin] skipping {name} — {why}");
                record(app, &name, PluginState::Skipped(why.to_string()));
                continue;
            }

            match load_one(entry, sdk.as_ref(), expected.as_deref(), in_editor) {
                Ok(Outcome::Skipped(why)) => {
                    info!("[plugin] {name} {why}");
                    record(app, &name,PluginState::Skipped(why));
                }
                Ok(Outcome::Loaded((plugin, lib))) => {
                    // Held for the life of the process. See the module doc.
                    libraries.push(std::mem::ManuallyDrop::new(lib));
                    app.add_plugins(Boxed(plugin));
                    record(app, &name,PluginState::Loaded);
                }
                Ok(Outcome::NotAPlugin) => {}
                Err(e) => {
                    // Both, and neither is redundant. `warn!` reaches stdout and
                    // the Problems panel; the Console has no tracing layer and
                    // shows only what is pushed to it, and a plugin that failed
                    // to compile is exactly what its author is looking for.
                    warn!("plugin '{name}' not loaded: {e}");
                    renzora_log_api::console_error(
                        "Plugin",
                        format!("{name}\n{e}"),
                    );
                    record(app, &name,PluginState::Failed(e));
                }
            }
        }
        app.insert_resource(LoadedNativePlugins { _libraries: libraries });
    }
}

/// The plugins this session should skip because the user switched them off.
///
/// The list is the editor user's preference (`[app] disabled_plugins` in
/// `~/.renzora/settings.toml`, written by Settings > Plugins), so it applies in
/// an editor session and nowhere else. A shipped game loads the plugins it was
/// shipped with. It used to read the same file, so a game exported with a
/// plugin beside it, run on a machine whose editor had that plugin switched
/// off, silently ran without it, and a player's machine (no `settings.toml`)
/// ran with it: the same build behaving differently by who had installed the
/// editor.
///
/// `load` is a function so a game never opens the editor's settings file at all.
pub(crate) fn session_disabled_plugins(
    in_editor: bool,
    load: impl FnOnce() -> Vec<String>,
) -> Vec<String> {
    if in_editor {
        load()
    } else {
        Vec::new()
    }
}

/// The plugins switched off for this session, from the two places that can say
/// so.
///
/// Whether an installed plugin loads is the user's own preference, so it is in
/// their settings and a game never reads it ([`session_disabled_plugins`]).
/// Whether a project's plugin loads is part of the project, so it is in
/// `project.toml`, and the game honours it as the editor does: a plugin the
/// author switched off must not come back when they press Play.
pub(crate) struct Disabled {
    pub(crate) installed: Vec<String>,
    project: Vec<String>,
}

impl Disabled {
    pub(crate) fn for_session(in_editor: bool) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let project = renzora_plugin_build::project::session_project()
            .map(|root| renzora_project_api::project_disabled_plugins(&root))
            .unwrap_or_default();
        #[cfg(target_arch = "wasm32")]
        let project = Vec::new();
        Self {
            installed: session_disabled_plugins(in_editor, renzora_project_api::load_disabled_plugins),
            project,
        }
    }

    pub(crate) fn contains(&self, dir: &Path) -> bool {
        let list = if in_project(dir) { &self.project } else { &self.installed };
        list.contains(&name_of(dir))
    }
}

/// Keeps every loaded image mapped for the life of the process.
///
/// `ManuallyDrop` is load-bearing, not defensive — a resource is dropped when
/// the World is, which is every clean shutdown, and running `FreeLibrary` over
/// plugin images at teardown is what produced an access violation in the runtime
/// binary the last time this was done with a plain `Vec`.
#[derive(Resource)]
pub struct LoadedNativePlugins {
    _libraries: Vec<std::mem::ManuallyDrop<Library>>,
}

/// Note one plugin's fate for the Settings UI.
///
/// Reported from here rather than re-derived by the panel, because "is this
/// directory a plugin, and did it load?" is this loader's question — a second
/// implementation in the UI would list a different set the first time either
/// side's rules changed.
fn record(app: &mut App, name: &str, project: bool, state: PluginState) {
    if project {
        renzora_platform_api::record_project_plugin(app.world_mut(), name, state);
    } else {
        renzora_platform_api::record_plugin(app.world_mut(), name, state);
    }
}

/// A constructed plugin and the image it came from, which must outlive it.
type Loaded = (Box<dyn Plugin>, Library);

/// What [`load_one`] found in a directory.
///
/// `Skipped` exists so a plugin the loader declined is REPORTED rather than
/// treated as absent. It is the difference between "my plugin does not load and
/// nothing says why" and one line naming it — which is the only feedback
/// available in a shipped game, where there is no Settings panel to look at.
enum Outcome {
    /// Loaded and ready to install.
    Loaded(Loaded),
    /// Not a plugin at all: a stray file, or a directory that is not one.
    NotAPlugin,
    /// A plugin, declined for a reason worth saying out loud.
    Skipped(String),
}

/// Prepare and load one `plugins/<name>/` directory.
///
/// `Ok(Outcome::NotAPlugin)` means "nothing to load here" — a stray file, or a
/// directory that
/// is not a plugin. Only real failures are `Err`.
/// Where a plugin's artefacts live, and whether they need rebuilding.
struct Layout {
    lib_path: PathBuf,
    stamp_path: PathBuf,
    /// Records a build that failed, so the same failure is not retried on every
    /// launch forever. See [`layout`].
    fail_path: PathBuf,
    needs_build: bool,
    /// True when a build is wanted but a previous identical attempt failed.
    /// The loader reports this instead of compiling again.
    build_failed_before: bool,
}

/// Decide whether a plugin must be compiled before it can be loaded.
///
/// Shared by [`load_one`] and [`prebuild`], which MUST agree: the pre-boot pass
/// exists so that by the time the loader runs there is nothing left to build, and
/// if the two predicates diverged the loader would compile during `App` assembly
/// anyway — silently undoing the reason the pre-boot pass exists.
///
/// Rebuild when the stamp is absent, stale, or the artifact is missing — or
/// when the artifact's own record (see [`image_abi`]) names a build other than
/// `expected`, whatever the stamp file beside it claims.
///
/// `expected` is None when neither an SDK nor a shipped engine stamp says what
/// this engine is: there is nothing to compare against, so an existing
/// artifact is the best available.
///
/// [`prebuild`] passes the SDK's stamp alone, without the shipped-stamp
/// fallback the loader has: it only asks when an SDK is present, since without
/// one there is nothing to build with, so the two cannot disagree.
///
/// The stamp catches "the engine moved" — a native plugin's case, where the
/// source has not changed at all but the artifacts it was built against have.
///
/// Source mtime catches "someone edited it", which the stamp cannot see because
/// the SDK did not move. That is not a niche case: a plugin author working from a
/// DOWNLOADED editor has no repository and no `xtask`. Editing
/// `plugins/<name>/src/lib.rs` and restarting is their entire loop, and without
/// this their edits would silently do nothing — the old library loads, behaves
/// exactly as before, and nothing reports why.
///
/// # Why a failed build is remembered
///
/// A plugin that does not compile used to put the editor in an infinite restart
/// loop, and the mechanism is worth stating because nothing about it is obvious
/// from either end. `prebuild::needed()` answers "is there work to do" from this
/// predicate; `main` runs the setup window when it says yes and then restarts the
/// process. A build that fails writes no artifact and no stamp, so the next
/// launch asks the same question, gets the same answer, and shows the same
/// window — forever, with two windows the user cannot close because each is
/// respawned by the next iteration.
///
/// So a failure is recorded in `build/failed.txt`, and a build is not attempted
/// again while that record still describes the current inputs. It invalidates
/// itself the two ways that matter: the file holds the SDK stamp it failed
/// against, so a moved engine retries, and it is compared by mtime against the
/// source, so an edit retries. That is exactly the plugin author's loop — fix
/// the code, relaunch, it builds — while a plugin nobody is editing stops
/// costing a compile per launch.
fn layout(dir: &Path, sdk: Option<&Sdk>, expected: Option<&str>) -> Layout {
    let name = name_of(dir);
    let build = build_dir(dir, expected);
    // A project plugin's build directory is named after its source, so a library
    // in it was built from exactly what is there now. Its file times must not be
    // compared as well: a checkout gives every file a new one, and that would
    // rebuild a library the running editor has open.
    let edited_since = |file: &Path| !in_project(dir) && source_newer_than(dir, file);
    let ext = sdk
        .map(|s| s.manifest().lib_ext.clone())
        .unwrap_or_else(default_lib_ext);
    let lib_path = build.join(format!("{}.{ext}", name.replace('-', "_")));
    let stamp_path = build.join("stamp.txt");
    let fail_path = build.join("failed.txt");
    let current = std::fs::read_to_string(&stamp_path).ok();

    let stale = match (expected, current.as_deref()) {
        (Some(want), Some(have)) => want != have,
        (Some(_), None) => true,
        (None, _) => false,
    };
    // The text file agreeing is necessary, not sufficient: it describes
    // whatever library sits beside it, and a library copied in from another
    // install brings its own. The library's own record is the authority, and
    // it is read only once the cheap check has passed, so a plugin already
    // known to be stale costs no file read.
    let stale = stale
        || match expected {
            Some(want) if lib_path.is_file() => std::fs::read(&lib_path)
                .is_ok_and(|bytes| image_abi(&bytes) != ImageAbi::Stamped(want.to_string())),
            _ => false,
        };
    let wants_build = stale || !lib_path.is_file() || edited_since(&lib_path);

    // Does the recorded failure still describe what we would build right now?
    let failed_against = std::fs::read_to_string(&fail_path).ok();
    let build_failed_before = wants_build
        && match (expected, failed_against.as_deref()) {
            // Same SDK, and nothing edited since the attempt: it would fail
            // identically, so don't spend the compile finding that out.
            (Some(want), Some(have)) => want == have && !edited_since(&fail_path),
            // No SDK, so nothing about the engine can change the outcome: the
            // record stands until the source is edited.
            //
            // This arm is load-bearing rather than tidy. Without it a plugin that
            // does not compile is retried on every launch, and since a pending
            // build is what makes `prebuild::needed()` true and `main` restarts
            // after running it, that is the endless setup window again.
            (None, Some(_)) => !edited_since(&fail_path),
            _ => false,
        };

    Layout {
        lib_path,
        stamp_path,
        fail_path,
        needs_build: wants_build && !build_failed_before,
        build_failed_before,
    }
}

/// Whether rustc's output says the link failed only because the library file
/// could not be written, which on Windows means it is loaded.
fn output_locked(out: &str) -> bool {
    let out = out.to_ascii_lowercase();
    out.contains("failed to write output")
        && (out.contains("permission denied")
            || out.contains("access is denied")
            || out.contains("being used by another process"))
}

/// Compile a plugin into its build directory, creating that first.
fn compile(
    sdk: &Sdk,
    dir: &Path,
    lib_path: &Path,
    on_line: &mut dyn FnMut(&str),
) -> Result<String, BuildError> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let paths = renzora_plugin_build::project::build_paths(dir, Some(&sdk.stamp()));
        renzora_plugin_build::project::prepare(dir, &paths)?;
        sdk.compile_in(dir, lib_path, &paths.deps, on_line)
    }
    #[cfg(target_arch = "wasm32")]
    sdk.compile_with(dir, lib_path, on_line)
}

fn load_one(
    dir: &Path,
    sdk: Option<&Sdk>,
    expected: Option<&str>,
    // Whether this process is the editor. Decides which scopes are admitted —
    // see the scope check below.
    in_editor: bool,
) -> Result<Outcome, String> {
    if !dir.is_dir() {
        return Ok(Outcome::NotAPlugin);
    }
    let name = name_of(dir);
    let Layout {
        lib_path,
        stamp_path,
        fail_path,
        mut needs_build,
        build_failed_before,
    } = layout(dir, sdk, expected);

    // `src/lib.rs` plus a `dylib` crate-type is what makes a directory a plugin
    // *on a machine that can build one* — `Sdk::compile` derives the rest of the
    // layout from it.
    //
    // A shipped game has no source and no SDK: the export staged the library the
    // editor had already built. So a directory holding a built library and
    // nothing else is a plugin too, and one that can only be loaded. Requiring
    // the source here would mean shipping a plugin author's code inside every
    // game that uses it, to satisfy a marker file nothing would then read.
    if !is_native_source(dir) {
        if !lib_path.is_file() {
            // Neither source nor library: a stray directory, not a plugin.
            return Ok(Outcome::NotAPlugin);
        }
        // Nothing to build FROM, so never mind what `layout` concluded — its
        // staleness test compares source mtimes that do not exist.
        needs_build = false;
    }

    // A build we already know fails. Report it — the author still needs telling
    // that their plugin is not loaded — but do not compile it again: retrying on
    // every launch is what put the editor in a restart loop. See `layout`.
    if build_failed_before {
        return Err(format!(
            "failed to compile last time and has not changed since. Fix it and \
             relaunch, or delete {} to force a retry.",
            fail_path.display()
        ));
    }

    if needs_build {
        let Some(sdk) = sdk else {
            // Two quite different situations, and conflating them produces a
            // message that is actively wrong. Someone who has just dropped a
            // plugin folder in by hand has never built it against anything —
            // telling them it "was built for a different version" sends them
            // looking for a version problem that does not exist.
            return Err(if lib_path.is_file() {
                "was built for a different version of Renzora. Rebuilding it \
                 needs the plugin SDK, which is not installed — Settings → \
                 Plugins."
            } else {
                "ships as source and has not been compiled yet. Building it \
                 needs the plugin SDK, which is not installed — Settings → \
                 Plugins."
            }
            .to_string());
        };
        info!("compiling plugin '{name}' for this engine build");
        let stamp = compile(sdk, dir, &lib_path, &mut |_| {}).map_err(|e| {
            // Record the failure before returning, against the SDK stamp it was
            // attempted with. Without this the next launch retries identically;
            // see `layout` for why that loops rather than merely wasting time.
            //
            // Except a missing compiler, which is no fault of the plugin's and
            // cannot loop: `prebuild::needed()` answers false without one. A
            // record would stand until the source changed, so the plugin would
            // never build even after Rust was installed.
            //
            // And a link that could not write its output because the previous
            // library is loaded: rebuilding a running editor's own plugin after
            // its source changed ends exactly this way on Windows. It says
            // nothing about the source, and a record would keep the plugin
            // unloaded after the restart that would have built it.
            let locked = matches!(&e, BuildError::Compile(out) if output_locked(out));
            if let (Some(want), false, false) =
                (expected, matches!(e, BuildError::Toolchain { .. }), locked)
            {
                let _ = std::fs::write(&fail_path, want);
            }
            if locked {
                return format!(
                    "changed on disk, but its library is in use by this editor; \
                     it builds when the editor next starts ({})",
                    lib_path.display()
                );
            }
            match e {
                // rustc's own diagnostics, written for the plugin author. Passing
                // them through unedited is more useful than any summary.
                BuildError::Compile(out) => format!("failed to compile:\n{out}"),
                // The toolchain states already phrase themselves for a person,
                // naming the compiler and where it would land. Relaying that beats
                // anything this layer could summarise.
                other => other.to_string(),
            }
        })?;
        std::fs::write(&stamp_path, &stamp).map_err(|e| e.to_string())?;
        // It built: drop any record of it having failed before, so a later
        // genuine failure is not mistaken for this one.
        let _ = std::fs::remove_file(&fail_path);
    }

    // Decline a library that is not ours BEFORE mapping it, not after.
    //
    // Doing it after `Library::new` would not do. Opening an image runs its
    // static initializers, and the `Err` arm below can then only leak it —
    // unmapping a half-warmed image is the `FreeLibrary` deadlock. Every library
    // declined that way is an image initialised and held for the life of the
    // process, every launch.
    //
    // A byte search over the file rather than a symbol lookup: an exported name
    // appears verbatim in the export table of a PE, an ELF and a Mach-O alike,
    // so this settles it with no format parsing and nothing mapped.
    let Ok(bytes) = std::fs::read(&lib_path) else {
        return Ok(Outcome::NotAPlugin);
    };
    if !exports_ctor_in(&bytes) {
        return Ok(Outcome::NotAPlugin);
    }

    // ── ABI: was this library built for the engine about to map it? ─────────
    //
    // Same bytes, same reason it happens here: an image built against another
    // `renzora_dylib` runs its initialisers against the wrong layouts the moment
    // it is opened, so the question has to be settled before `Library::new`.
    //
    // Reaching this with a mismatch means the build step could not fix it:
    // there is no source to rebuild from (a library shipped in a game, or
    // dropped in by hand), or no SDK to rebuild with. Either way the honest
    // outcome is a refusal that names both builds, rather than a load that
    // corrupts memory and names nothing.
    //
    // `expected` is `None` only when this engine does not know its own build —
    // no SDK and no shipped stamp — and then there is nothing to compare, so
    // the library is loaded on trust as it always was.
    if let Some(want) = expected {
        match image_abi(&bytes) {
            ImageAbi::Stamped(have) if have == want => {}
            // The record is there but empty: `renzora::plugin!` was expanded
            // with `RENZORA_PLUGIN_ABI` unset, which the SDK driver never does.
            ImageAbi::Stamped(have) if have.is_empty() => {
                return Err(
                    "was compiled without the plugin SDK driver, so it does not \
                     say which engine build it was built against. Rebuild it \
                     against this engine."
                        .to_string(),
                );
            }
            ImageAbi::Stamped(have) => {
                return Err(format!(
                    "was built for a different engine build ({have}; this engine is \
                     {want}) and was not loaded. Rebuild it against this engine."
                ));
            }
            ImageAbi::Absent => {
                return Err(
                    "was built by a plugin SDK that recorded no engine build, so \
                     there is no way to tell whether it matches this one. Rebuild \
                     it against this engine."
                        .to_string(),
                );
            }
        }
    }

    // SAFETY: loading arbitrary native code, which runs the image's static
    // initializers. That is inherent to the mechanism; the protection is that
    // installation is an explicit act and the source is on disk to read.
    let lib = unsafe { Library::new(&lib_path) }.map_err(|e| e.to_string())?;
    let ctor: Symbol<Ctor> = match unsafe { lib.get(CTOR_SYMBOL) } {
        Ok(f) => f,
        // Not a plugin. Skipped silently: a library that does not export the
        // entry point is simply not ours.
        //
        // Leaked rather than dropped, even here. `Library::new` has already run
        // the image's static initializers — a Rust dylib registers a panic hook
        // and touches std's lazily-initialised globals on the way in — and
        // unmapping it puts a `FreeLibrary` inside the loader lock on a
        // half-warmed image, which has deadlocked here before. The "nothing
        // registered anything yet, so it must be safe" reasoning is exactly what
        // made it look fine then. One skipped library is a few hundred KB held
        // until exit.
        Err(_) => {
            std::mem::forget(lib);
            return Ok(Outcome::NotAPlugin);
        }
    };

    // ── Scope: does this plugin belong in the process that just loaded it? ───
    //
    // Read before the constructor is called, because calling it is what builds
    // the plugin and there is no way to un-add one afterwards.
    //
    // A missing symbol is `Editor`, which is what every native plugin was before
    // scopes existed — so an old plugin keeps its old behaviour instead of
    // appearing in a game it was never written for.
    let scope = match unsafe { lib.get::<ScopeFn>(SCOPE_SYMBOL) } {
        Ok(f) => renzora_platform_api::NativePluginScope::from_byte(f()),
        Err(_) => renzora_platform_api::NativePluginScope::Editor,
    };
    // `EditorSession` absent means this is the shipped game — the same check the
    // rest of the engine uses, because a cargo feature cannot answer it (both
    // binaries come out of one `--workspace` build).
    if !in_editor && scope == renzora_platform_api::NativePluginScope::Editor {
        std::mem::forget(lib);
        // Reported, not silent. A plugin sitting in a game's `plugins/` and
        // doing nothing, with nothing said about it, is indistinguishable from a
        // loader that is broken — and a shipped game has no Settings panel to
        // check, so this line is the only feedback there is.
        return Ok(Outcome::Skipped(
            "is editor-only and does not load in a game. Declare \
             `renzora::plugin!(.., Runtime)` to ship it with one."
                .to_string(),
        ));
    }

    // A panic here would unwind across the library boundary, which is undefined.
    // Catching it turns a broken plugin into one that fails to load rather than
    // one that takes the editor with it. A segfault is still fatal — nothing at
    // this layer can help with that. `recoverable::catch` rather than bare
    // `catch_unwind`, so the crash reporter does not announce a crash that this
    // line recovers from.
    let plugin = renzora_crash_api::catch(*ctor)
        .map_err(|caught| format!("panicked while constructing: {caught}"))?;
    Ok(Outcome::Loaded((plugin, lib)))
}

/// Whether anything under `dir/src` is newer than the built library.
///
/// A missing or unreadable library counts as stale — better to rebuild and find
/// out why than to skip and load something unexplained.
///
/// Recursive: a plugin large enough to have a `src/ui/panel.rs` still has to
/// rebuild when that file changes, and a one-level scan silently kept the old
/// library instead.
fn source_newer_than(dir: &Path, lib: &Path) -> bool {
    let Ok(built) = std::fs::metadata(lib).and_then(|m| m.modified()) else {
        return true;
    };
    fn any_newer(dir: &Path, built: std::time::SystemTime) -> bool {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return false;
        };
        entries.flatten().any(|e| {
            let p = e.path();
            if p.is_dir() {
                return any_newer(&p, built);
            }
            e.metadata()
                .and_then(|m| m.modified())
                .map(|t| t > built)
                .unwrap_or(true)
        })
    }
    any_newer(&dir.join("src"), built)
}

/// The directory holding `plugins/` and the shipped `sdk.tar.zst`.
///
/// NOT simply the executable's parent: inside a Linux AppImage that is a
/// read-only temporary mount with none of this beside it. See
/// [`renzora_plugin_build::install`].
fn exe_dir() -> Option<PathBuf> {
    renzora_plugin_build::install::root()
}

/// The unpacked SDK tree for an install rooted at `root`.
///
/// Not `root.join("sdk")` — on macOS the tree lives under Application Support,
/// because unpacking it into a signed `.app` would break the bundle's seal. See
/// [`renzora_plugin_build::install::sdk_dir`].
fn sdk_dir(root: &Path) -> PathBuf {
    renzora_plugin_build::install::sdk_dir(root)
}

/// Does this library export the native plugin constructor?
///
/// The cheap half of "is this one of ours" — see the call site in [`load_one`]
/// for why it has to be answered before the image is mapped rather than after.
/// Takes the bytes rather than the path because the caller reads the ABI
/// record off the same bytes, and the file is read once.
///
/// `CTOR_SYMBOL` carries a trailing NUL for `libloading`; the export table does
/// not, so the search drops it.
fn exports_ctor_in(bytes: &[u8]) -> bool {
    let needle = CTOR_SYMBOL.strip_suffix(b"\0").unwrap_or(CTOR_SYMBOL);
    find(bytes, needle).is_some()
}

/// What a library's bytes say about the engine build it was compiled against.
///
/// Read with [`image_abi`], before the image is mapped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageAbi {
    /// The record `renzora::plugin!` writes is present and carries this stamp.
    /// Empty when the plugin was compiled with `RENZORA_PLUGIN_ABI` unset — by
    /// a bare `rustc` rather than the SDK driver — which no engine matches.
    Stamped(String),
    /// No record at all: built by an SDK from before the record existed. It
    /// might match; nothing can say, so it is treated as not matching. Also
    /// the answer when the marker appears but nothing after it is shaped like
    /// a record.
    Absent,
}

/// Read the ABI record `renzora::plugin!` embedded in a built plugin.
///
/// A byte search for [`renzora_platform_api::NATIVE_PLUGIN_ABI_MARKER`], then the stamp up
/// to the NUL the record is padded with. The same approach as [`exports_ctor_in`]
/// and for the same reason: the question is whether mapping the file is sound,
/// so it has to be answered from the file.
///
/// Public so the exporter can refuse to stage a library that does not match
/// the editor shipping it.
pub fn image_abi(bytes: &[u8]) -> ImageAbi {
    let marker = renzora_platform_api::NATIVE_PLUGIN_ABI_MARKER;
    let max = renzora_platform_api::NATIVE_PLUGIN_ABI_RECORD_LEN - marker.len();
    let mut from = 0;
    while let Some(at) = find(&bytes[from..], marker) {
        let start = from + at + marker.len();
        let rest = &bytes[start..];
        // The record is padded to a fixed length, so a well-formed one always
        // ends in NUL within it. A marker with no NUL in range is not a record
        // — the marker constant spelled out in a plugin's own code, or a
        // damaged image — so the search moves on rather than reading garbage
        // as a stamp and reporting a mismatch against it.
        let bound = rest.len().min(max);
        if let Some(end) = rest[..bound].iter().position(|&b| b == 0) {
            return ImageAbi::Stamped(String::from_utf8_lossy(&rest[..end]).into_owned());
        }
        from = start;
    }
    ImageAbi::Absent
}

/// Offset of the first occurrence of `needle` in `haystack`.
fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Where a copy-based export records the engine build it shipped, inside the
/// `plugins/` folder beside the binary.
///
/// A shipped game has no SDK, so without this it would not know its own build
/// and could not tell a plugin compiled for it from one compiled for the
/// version before. It sits in `plugins/` rather than beside the executable
/// because it describes what may load from there, and because that folder is
/// the one thing a player editing their install is sure to see.
pub const ENGINE_STAMP_FILE: &str = "engine-stamp.txt";

/// The build the engine at `root` is, as far as it can tell: its SDK's stamp,
/// else the one a copy-based export wrote beside the plugins it shipped, else
/// nothing.
///
/// One function because three places compare a library against it — the
/// loader, the exporter and the export dialog's picker — and a plugin the
/// loader would refuse is not one the picker should offer.
pub fn expected_stamp(root: &Path) -> Option<String> {
    expected_stamp_with(Sdk::load(sdk_dir(root)).ok().as_ref(), root)
}

/// [`expected_stamp`] for a caller that has already loaded the SDK.
fn expected_stamp_with(sdk: Option<&Sdk>, root: &Path) -> Option<String> {
    sdk.map(Sdk::stamp).or_else(|| shipped_engine_stamp(root))
}

/// The build an export recorded in [`ENGINE_STAMP_FILE`], if it recorded one.
pub fn shipped_engine_stamp(root: &Path) -> Option<String> {
    let text = std::fs::read_to_string(root.join("plugins").join(ENGINE_STAMP_FILE)).ok()?;
    let stamp = text.trim();
    (!stamp.is_empty()).then(|| stamp.to_string())
}

/// The library a built plugin leaves in its build directory: `<build>/<id>.<ext>`.
///
/// `None` when the plugin has never been built, or its build failed. For a
/// project's plugin that means for this source and this engine build, which is
/// why `expected` is needed to find it.
pub fn artefact_in(dir: &Path, expected: Option<&str>) -> Option<PathBuf> {
    let id = dir.file_name()?.to_str()?;
    let lib = build_dir(dir, expected).join(format!(
        "{}.{}",
        id.replace('-', "_"),
        std::env::consts::DLL_EXTENSION
    ));
    lib.is_file().then_some(lib)
}

pub use renzora_plugin_build::is_native_source;

/// Every plugin directory this process may load, deduplicated by name.
///
/// The open project's own plugins come first, so a game that ships a version of
/// a plugin gets that version whatever the user has installed for themselves.
/// Only the ones the user has agreed to run: an untrusted one is left out here,
/// which is the one place the pre-boot build and the loader both ask, so it is
/// neither compiled nor opened. It does not hide an installed plugin of the same
/// name either. See `renzora_plugin_build::project`.
///
/// An install can have two plugin roots — see
/// [`renzora_plugin_build::install::plugin_dirs`]. Inside a macOS `.app` the
/// writable one under Application Support comes first and the bundled one
/// second, so a plugin the user installed shadows a plugin of the same name
/// that shipped with the editor.
///
/// One function rather than the same loop in the loader and in `prebuild`,
/// because those two MUST agree on what exists. They already share `layout` for
/// the same reason: if the pre-boot pass and the loader disagreed about which
/// directories to look in, the loader would compile during `App` assembly —
/// silently undoing the reason the pre-boot pass exists.
pub(crate) fn plugin_entries(root: &Path) -> Vec<PathBuf> {
    // `--no-plugins`: start with none, for a bench run that measures the
    // engine alone (`cargo renzora bench --no-plugins`) or for ruling a plugin
    // out of a problem. Here, so the pre-boot build and the loader both see
    // nothing and neither compiles nor loads anything.
    if no_plugins() {
        return Vec::new();
    }
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut out = Vec::new();
    for entry in session_project_plugins().0 {
        seen.insert(name_of(&entry));
        out.push(entry);
    }
    for dir in renzora_plugin_build::install::plugin_dirs(root) {
        for entry in read_dir_sorted(&dir) {
            if !entry.is_dir() {
                continue;
            }
            let name = name_of(&entry);
            // Dotfiles are not plugins, and `.DS_Store` is a file macOS drops in
            // every directory a user has opened in the Finder.
            if name.starts_with('.') {
                continue;
            }
            if seen.insert(name) {
                out.push(entry);
            }
        }
    }
    out
}

fn no_plugins() -> bool {
    std::env::args().any(|a| a == "--no-plugins")
}

/// The plugins of the project this process was started for: the ones the user
/// trusts, and the ones they have not been asked about (or that changed since).
#[cfg(not(target_arch = "wasm32"))]
fn session_project_plugins() -> (Vec<PathBuf>, Vec<PathBuf>) {
    use renzora_plugin_build::project;
    let Some(root) = project::session_project() else {
        return Default::default();
    };
    let untrusted = project::untrusted_in(&root);
    let trusted = project::plugins_in(&root).into_iter().filter(|p| !untrusted.contains(p)).collect();
    (trusted, untrusted)
}

/// A browser loads no native plugins, a project's included.
#[cfg(target_arch = "wasm32")]
fn session_project_plugins() -> (Vec<PathBuf>, Vec<PathBuf>) {
    Default::default()
}

/// Whether a plugin directory is a project's, rather than installed beside the
/// editor.
fn in_project(dir: &Path) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    return renzora_plugin_build::project::project_of(dir).is_some();
    #[cfg(target_arch = "wasm32")]
    {
        let _ = dir;
        false
    }
}

/// Where a plugin's library is, or would be, for the engine build `expected`
/// names. Beside the source for an installed plugin; in the user's build cache
/// for a project's.
fn build_dir(dir: &Path, expected: Option<&str>) -> PathBuf {
    #[cfg(not(target_arch = "wasm32"))]
    return renzora_plugin_build::project::build_paths(dir, expected).out;
    #[cfg(target_arch = "wasm32")]
    {
        let _ = expected;
        dir.join("build")
    }
}

/// Entries of `dir`, in a stable order.
///
/// Sorted because load order decides plugin-build order in the `App`, and a
/// directory iteration order that varies between machines would make a
/// misbehaving plugin reproduce for one person and not another.
fn read_dir_sorted(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    v.sort();
    v
}

pub(crate) fn name_of(p: &Path) -> String {
    p.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("?")
        .to_string()
}

fn default_lib_ext() -> String {
    if cfg!(target_os = "windows") {
        "dll"
    } else if cfg!(target_os = "macos") {
        "dylib"
    } else {
        "so"
    }
    .to_string()
}

/// Regression cover for the failed-build record in [`layout`].
///
/// The bug this pins: a plugin that would not compile made `needs_build` true
/// forever. `prebuild::needed()` reads that, `main` runs the setup window when it
/// says yes and then restarts the process — so a single broken plugin looped the
/// editor through setup windows endlessly, none of which could be closed because
/// the next iteration reopened them.
///
/// Only `layout` is exercised. It is the shared predicate both the pre-boot pass
/// and the loader ask, so it is where the loop begins and ends.
#[cfg(test)]
mod tests {
    use super::*;

    /// A link that only failed to overwrite a loaded library is told apart
    /// from a compile error, so it is not recorded as the plugin's fault.
    #[test]
    fn a_locked_output_is_not_a_compile_failure() {
        assert!(output_locked(
            "rust-lld: error: failed to write output 'C:\\p\\build\\mcp.dll': permission denied"
        ));
        assert!(!output_locked("error[E0425]: cannot find value `x` in this scope"));
    }

    /// A plugin directory with a source file, in a unique temp path.
    fn plugin(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "renzora_layout_{tag}_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).expect("create plugin dir");
        std::fs::write(dir.join("src").join("lib.rs"), "// source").expect("write source");
        dir
    }

    /// Enough of a gap that the next write lands on a later mtime even on a
    /// filesystem with coarse timestamps.
    fn settle() {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    fn record_failure(dir: &Path, stamp: &str) {
        let build = dir.join("build");
        std::fs::create_dir_all(&build).expect("create build dir");
        std::fs::write(build.join("failed.txt"), stamp).expect("write failure record");
    }

    #[test]
    fn fresh_plugin_wants_building() {
        let dir = plugin("fresh");
        let l = layout(&dir, None, Some("stamp-a"));
        assert!(l.needs_build, "a plugin with no artifacts must build");
        assert!(!l.build_failed_before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The loop, directly: same engine, untouched source, previous failure.
    #[test]
    fn known_failure_is_not_retried() {
        let dir = plugin("known");
        settle();
        record_failure(&dir, "stamp-a");

        let l = layout(&dir, None, Some("stamp-a"));
        assert!(
            !l.needs_build,
            "retrying a build already known to fail is what looped the editor"
        );
        assert!(l.build_failed_before, "the loader needs this to report it instead");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The engine moved: the failure said nothing about *this* SDK.
    #[test]
    fn failure_record_expires_when_the_engine_moves() {
        let dir = plugin("moved");
        settle();
        record_failure(&dir, "stamp-a");

        let l = layout(&dir, None, Some("stamp-b"));
        assert!(l.needs_build, "a new engine build must be retried");
        assert!(!l.build_failed_before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The author fixed it. This is the loop that matters most — edit, relaunch,
    /// build — and a failure record that outlived an edit would break it.
    #[test]
    fn failure_record_expires_when_the_source_is_edited() {
        let dir = plugin("edited");
        record_failure(&dir, "stamp-a");
        settle();
        std::fs::write(dir.join("src").join("lib.rs"), "// fixed").expect("edit source");

        let l = layout(&dir, None, Some("stamp-a"));
        assert!(l.needs_build, "an edit must be retried");
        assert!(!l.build_failed_before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Guarding on `crate-type` rather than on the marketplace sidecar because
    /// the manifest is the only thing that knows, and a plugin dropped in by hand
    /// has no sidecar.
    #[test]
    fn a_dylib_plugin_is_native_source() {
        let dir = plugin("native");
        std::fs::write(
            dir.join("Cargo.toml"),
            "[lib]\ncrate-type = [\"dylib\"]\n\n[dependencies]\nbevy = \"*\"\n",
        )
        .expect("write manifest");
        assert!(is_native_source(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A shipped game's plugin directory: a built library and no source at all.
    /// Answering false here is what routes it to the load-only path rather than
    /// to a compile it has nothing to compile from.
    #[test]
    fn a_directory_with_no_manifest_is_not_native_source() {
        let dir = plugin("nomanifest");
        assert!(!is_native_source(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `"cdylib"` also ends in `dylib`, so a loose match would claim a directory
    /// the driver cannot compile. A failing build is what makes
    /// `prebuild::needed()` true, so that is the endless setup window.
    #[test]
    fn only_a_dylib_crate_type_is_claimed() {
        let native = plugin("route_native");
        std::fs::write(native.join("Cargo.toml"), "[lib]\ncrate-type = [\"dylib\"]\n").unwrap();
        assert!(is_native_source(&native));

        let other = plugin("route_cdylib");
        std::fs::write(other.join("Cargo.toml"), "[lib]\ncrate-type = [\"cdylib\"]\n").unwrap();
        assert!(!is_native_source(&other));

        let _ = std::fs::remove_dir_all(&native);
        let _ = std::fs::remove_dir_all(&other);
    }

    /// A plugin built somewhere else and dropped in: no source, no manifest,
    /// just the library. Nothing to build, and the loader loads it.
    #[test]
    fn a_prebuilt_plugin_needs_no_builder() {
        let dir = plugin("prebuilt");
        std::fs::remove_file(dir.join("src").join("lib.rs")).unwrap();
        assert!(!is_native_source(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// "Is this one of ours" is a question about the file's exports, and it has
    /// to be answerable without mapping it: see the note at the call site on why
    /// declining after `Library::new` leaks an initialised image.
    #[test]
    fn a_library_without_the_ctor_symbol_is_declined() {
        // The name as it appears in an export table: no trailing NUL.
        assert!(exports_ctor_in(b"\x7fELF...renzora_native_plugin_ctor..."));
        assert!(
            !exports_ctor_in(b"\x7fELF...some_other_entry_point..."),
            "a library that is not ours must not be claimed"
        );
    }

    /// With no SDK installed `layout` is asked with `expected: None` — and the
    /// failure record still has to hold, or a plugin that will not compile
    /// reopens the setup window on every launch forever.
    #[test]
    fn an_unstamped_failure_is_not_retried_until_the_source_moves() {
        let dir = plugin("unstamped");
        record_failure(&dir, "");

        let l = layout(&dir, None, None);
        assert!(l.build_failed_before, "the record must still apply");
        assert!(!l.needs_build, "and must stop the retry");

        settle();
        std::fs::write(dir.join("src").join("lib.rs"), "// fixed").expect("edit source");
        let l = layout(&dir, None, None);
        assert!(l.needs_build, "an edit must be retried");
        assert!(!l.build_failed_before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// With nothing to compare against, only a missing artefact or an edited
    /// source may cost a rebuild. Whatever a previous build wrote beside the
    /// library is provenance, not a key.
    #[test]
    fn an_unstamped_artefact_survives_a_changed_toolchain() {
        let dir = plugin("toolchain_moved");
        let build = dir.join("build");
        std::fs::create_dir_all(&build).unwrap();
        std::fs::write(build.join(format!("{}.{}", name_of(&dir), default_lib_ext())), b"lib")
            .unwrap();
        // Whatever a previous build recorded beside it is provenance, not a key.
        std::fs::write(build.join("stamp.txt"), "rustc 1.90.0").unwrap();

        assert!(!layout(&dir, None, None).needs_build);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Bytes shaped like a built plugin: the constructor's name somewhere in
    /// an export table, and the ABI record `plugin!` writes.
    fn fake_library(stamp: Option<&str>) -> Vec<u8> {
        let mut bytes = b"\x7fELF...renzora_native_plugin_ctor...".to_vec();
        if let Some(stamp) = stamp {
            bytes.extend_from_slice(&renzora_platform_api::native_plugin_abi_record(stamp));
        }
        bytes.extend_from_slice(b"...trailing data...");
        bytes
    }

    /// A built library with the given record, written where `layout` and
    /// `load_one` look for it, beside a `stamp.txt` that claims `claimed`.
    fn install_library(dir: &Path, stamp: Option<&str>, claimed: &str) -> PathBuf {
        let build = dir.join("build");
        std::fs::create_dir_all(&build).unwrap();
        let lib = build.join(format!("{}.{}", name_of(dir), default_lib_ext()));
        std::fs::write(&lib, fake_library(stamp)).unwrap();
        std::fs::write(build.join("stamp.txt"), claimed).unwrap();
        lib
    }

    /// The record is marker, stamp, NUL. The parser must stop at the NUL — the
    /// bytes after it belong to whatever the linker put next.
    #[test]
    fn the_abi_record_is_read_off_the_bytes() {
        assert_eq!(
            image_abi(&fake_library(Some("abc123+rustc-1.97.1"))),
            ImageAbi::Stamped("abc123+rustc-1.97.1".into())
        );
        assert_eq!(
            image_abi(&fake_library(Some(""))),
            ImageAbi::Stamped(String::new())
        );
        assert_eq!(image_abi(&fake_library(None)), ImageAbi::Absent);
    }

    /// A marker with no terminator within the record's length is not a record.
    /// The parser must not read past that length into whatever follows, and
    /// must not report the bytes it finds there as a stamp: a real record
    /// later in the file still counts, and with none the image is unrecorded.
    #[test]
    fn a_truncated_abi_record_is_bounded() {
        let mut bytes = renzora_platform_api::NATIVE_PLUGIN_ABI_MARKER.to_vec();
        bytes.extend(std::iter::repeat_n(b'x', 4096));
        assert_eq!(image_abi(&bytes), ImageAbi::Absent, "garbage after a marker is not a stamp");

        // The marker spelled out in the plugin's own code, ahead of the record
        // `plugin!` wrote: the record is the one that is read.
        bytes.extend_from_slice(&renzora_platform_api::native_plugin_abi_record("real-stamp"));
        assert_eq!(image_abi(&bytes), ImageAbi::Stamped("real-stamp".into()));
    }

    /// `stamp.txt` agreeing is not enough: the library beside it may have been
    /// copied in from another install, with its own idea of what it binds to.
    /// The library's record decides, and a library with none is as foreign as
    /// one with the wrong one.
    #[test]
    fn a_library_whose_record_disagrees_with_its_stamp_file_is_stale() {
        let want = "stamp-a";

        let dir = plugin("record_matches");
        install_library(&dir, Some(want), want);
        assert!(
            !layout(&dir, None, Some(want)).needs_build,
            "the record agrees"
        );
        let _ = std::fs::remove_dir_all(&dir);

        let dir = plugin("record_foreign");
        install_library(&dir, Some("stamp-b"), want);
        assert!(
            layout(&dir, None, Some(want)).needs_build,
            "the record names another build"
        );
        let _ = std::fs::remove_dir_all(&dir);

        let dir = plugin("record_absent");
        install_library(&dir, None, want);
        assert!(
            layout(&dir, None, Some(want)).needs_build,
            "no record is no match"
        );
        let _ = std::fs::remove_dir_all(&dir);

        // With nothing to compare against the record is not consulted, same as
        // the stamp file: there is no "right" build to be stale against.
        let dir = plugin("record_unchecked");
        install_library(&dir, Some("stamp-b"), want);
        assert!(!layout(&dir, None, None).needs_build);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A shipped library — no source, so nothing to rebuild — built for another
    /// engine is refused by name, before anything tries to map it. A refusal
    /// from `dlopen` itself would also be an `Err`, so the message is what
    /// proves the check ran first: the fake bytes here are not a loadable
    /// image, and mapping them fails with the loader's own words, not these.
    #[test]
    fn a_foreign_prebuilt_library_is_refused_before_it_is_mapped() {
        let dir = plugin("foreign_prebuilt");
        std::fs::remove_file(dir.join("src").join("lib.rs")).unwrap();
        install_library(&dir, Some("stamp-b"), "stamp-a");
        std::fs::remove_file(dir.join("build").join("stamp.txt")).unwrap();

        let err = match load_one(&dir, None, Some("stamp-a"), false) {
            Err(e) => e,
            Ok(_) => panic!("a library for another engine must not load"),
        };
        assert!(
            err.contains("stamp-b") && err.contains("stamp-a"),
            "names both builds: {err}"
        );

        // Same library, no record at all: still refused, still by the check and
        // not by the OS loader.
        let dir2 = plugin("unrecorded_prebuilt");
        std::fs::remove_file(dir2.join("src").join("lib.rs")).unwrap();
        install_library(&dir2, None, "stamp-a");
        let err = match load_one(&dir2, None, Some("stamp-a"), false) {
            Err(e) => e,
            Ok(_) => panic!("a library with no record must not load"),
        };
        assert!(err.contains("recorded no engine build"), "{err}");

        // A record with an empty stamp: `plugin!` expanded outside the SDK
        // driver. Named as such, not as a mismatch against a blank build.
        let dir3 = plugin("undriven_prebuilt");
        std::fs::remove_file(dir3.join("src").join("lib.rs")).unwrap();
        install_library(&dir3, Some(""), "stamp-a");
        let err = match load_one(&dir3, None, Some("stamp-a"), false) {
            Err(e) => e,
            Ok(_) => panic!("a library with an empty record must not load"),
        };
        assert!(err.contains("without the plugin SDK driver"), "{err}");
        assert!(!err.contains("(;"), "no blank build in the message: {err}");

        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&dir2);
        let _ = std::fs::remove_dir_all(&dir3);
    }

    /// The exporter's list is built from the file bytes before anything is
    /// mapped. The fake libraries here are not loadable at all, so a plugin
    /// can only appear in `foreign` if its record was read and judged first;
    /// had `installed` mapped it to read the scope, it would have been dropped
    /// as "not ours" instead.
    #[test]
    fn a_foreign_library_is_listed_from_its_bytes_and_never_mapped() {
        let root = std::env::temp_dir().join("renzora_native_plugin_installed_foreign");
        let _ = std::fs::remove_dir_all(&root);
        let plugins = root.join("plugins");
        for (name, stamp) in [("other_build", Some("stamp-b")), ("unrecorded", None)] {
            install_library(&plugins.join(name), stamp, "stamp-a");
        }
        // Not a plugin: no constructor. Skipped, not reported.
        let stray = plugins.join("stray").join("build");
        std::fs::create_dir_all(&stray).unwrap();
        let stray_lib = stray.join(format!("stray.{}", default_lib_ext()));
        std::fs::write(stray_lib, b"\x7fELF...").unwrap();

        let found = installed(&plugins, &default_lib_ext(), Some("stamp-a"));
        assert!(found.plugins.is_empty(), "{:?}", found.plugins);
        let foreign: Vec<(&str, &ImageAbi)> =
            found.foreign.iter().map(|p| (p.id.as_str(), &p.abi)).collect();
        assert_eq!(
            foreign,
            [
                ("other_build", &ImageAbi::Stamped("stamp-b".into())),
                ("unrecorded", &ImageAbi::Absent),
            ]
        );

        // With nothing to compare against, nothing is foreign — and the fakes,
        // now mapped, fail to open and are dropped as before.
        let found = installed(&plugins, &default_lib_ext(), None);
        assert!(found.foreign.is_empty());
        assert!(found.plugins.is_empty());

        // The engine's own view, with a shipped stamp and no SDK: same answer.
        std::fs::write(plugins.join(ENGINE_STAMP_FILE), "stamp-a\n").unwrap();
        assert_eq!(installed_for(&root, None, &default_lib_ext()).foreign.len(), 2);

        let _ = std::fs::remove_dir_all(&root);
    }

    /// The exported game's stamp file is how an engine with no SDK knows its own
    /// build. Absent or empty, it knows nothing, and must say so rather than
    /// compare against an empty string that no plugin would match.
    #[test]
    fn a_shipped_engine_stamp_is_read_from_the_plugins_folder() {
        let root = plugin("engine_stamp");
        assert_eq!(shipped_engine_stamp(&root), None);

        std::fs::create_dir_all(root.join("plugins")).unwrap();
        std::fs::write(root.join("plugins").join(ENGINE_STAMP_FILE), "  \n").unwrap();
        assert_eq!(shipped_engine_stamp(&root), None, "blank is not a build");

        std::fs::write(root.join("plugins").join(ENGINE_STAMP_FILE), "stamp-a\n").unwrap();
        assert_eq!(shipped_engine_stamp(&root).as_deref(), Some("stamp-a"));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// `disabled_plugins` is the editor user's preference. A shipped game loads
    /// what it shipped with, and must not even open the editor's settings file
    /// to find out otherwise.
    #[test]
    fn the_disabled_list_is_ignored_outside_an_editor_session() {
        let game = session_disabled_plugins(false, || {
            panic!("a game read the editor's disabled_plugins")
        });
        assert!(game.is_empty());

        let editor = session_disabled_plugins(true, || vec!["noisy".to_string()]);
        assert_eq!(editor, vec!["noisy".to_string()]);
    }
}
