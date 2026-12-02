# Native Plugins (full World)

A **native plugin** is an ordinary Bevy plugin, shipped as Rust source, compiled on the machine that installs it, and loaded by the editor at startup. It gets `&mut World`. Not a filtered view of it, not a command vocabulary — the same access an exclusive system has.

```rust
use bevy::prelude::*;

pub struct MyPlugin;

impl Plugin for MyPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, my_system);
    }
}

fn my_system(mut q: Query<&mut Transform>) { /* … */ }

renzora::plugin!(MyPlugin);
```

That last line is the only Renzora-specific thing about it. Everything above it is a Bevy plugin you could have written for any Bevy app.

## Native, or in the engine?

This is the plugin you write unless you are working on the engine itself. The
other kind is an **in-workspace plugin**: a crate under `crates/` with a
`[[package.metadata.renzora.plugin]]` table in its `Cargo.toml`, compiled
straight into the binary. That one is for engine
features and needs an engine checkout; see [Building Plugins](plugins.md).

**A native plugin is not editor-only.** Declare it `Runtime` (see
[Scope](#scope-editor-or-the-game-too)) and the export ships it with the game.

Something that should ship *with the engine* is not a native plugin at all but
an engine crate under `crates/`, which a game export can still leave out when
the project does not use it. The engine's physics (`renzora_physics`) and
its volumetric clouds (`renzora_clouds`) are both crates for that reason.

Where a native plugin cannot go:

- **wasm and mobile**, which have no dylibs to load at all. A
  [lean single-binary export](../exporting/overview.md) compiles your plugin
  *into* the binary instead, which covers the web; there is nothing to do but
  pick that packaging mode.
- **Another platform.** Staged libraries are host-shaped, so a copy-based export
  for a platform you are not sitting on ships no plugin libraries. Cross-compile
  a lean export for that platform instead.

## Scope: editor, or the game too

A native plugin says where it may load, the same way an in-workspace plugin does:

```rust
renzora::plugin!(MyTool);            // Editor only — the default
renzora::plugin!(MySystems, Runtime); // Also loaded by a shipped game
```

`Runtime` works for the reason the editor's own loading works: a game exported by the copy-based modes ships the very `bevy_dylib` and `renzora_dylib` the plugin was compiled against, so the `World` on both sides of the boundary is one type. The export copies the library the editor already built, so the player needs no SDK and no Rust toolchain — only the game.

Only the library ships, not `src/`. The loader treats a directory holding a built library and nothing else as a plugin it can load but not rebuild, which is exactly a shipped game's situation — so a plugin author's source does not end up inside every game that uses their plugin.

The scope is read from the **built library**, not from the source. A `plugin!(.., Runtime)` in `src/lib.rs` describes what the source would build to; what ships is the library, and the two disagree whenever one was edited without rebuilding. An editor-only plugin is named in the export log rather than quietly left out, since "my plugin is missing from the build" is otherwise indistinguishable from a bug.

A **lean single-binary** export takes a different route. It links Bevy statically and shares no image, so there is nothing for a plugin library to bind to — so the export compiles your plugin *into* the binary instead of copying it beside one. That is the same thing it does with Rust scripts (see [Rust Scripts](../scripting/rust-scripts.md)), and it needs nothing from you but the source the plugin already ships with.

`Editor` is the default deliberately. It is what every native plugin written before scopes existed was, so those keep behaving as they did; and it is the safe way to guess, because an editor plugin missing from a game is an absence, while a runtime plugin that should not have shipped is in the player's hands. A plugin built before this existed exports no scope symbol at all, and the loader reads that as `Editor` for the same reason.

An `Editor` plugin is never part of a game in any form: a lean export leaves it out of the build entirely, and says so in the export log.

### The editor half of a runtime plugin

A plugin that adds editor surface (an inspector section, an entity preset, a panel, a tool or a shortcut) keeps **all** of it in `src/editor.rs`, or in a folder `src/editor/` with a `mod.rs` and as many modules below it as it needs, with one entry point. The declaration does not change:

```rust
// src/lib.rs: runtime only. No `mod editor;`, no editor imports.
#[derive(Default)]
pub struct VignettePlugin;

impl Plugin for VignettePlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<VignetteSettings>();
        app.add_systems(Update, (sync_vignette, cleanup_vignette));
    }
}

renzora::plugin!(VignettePlugin, Runtime);
```

```rust
// src/editor.rs: everything that touches the editor contract.
use renzora::{AppEditorExt, InspectorEntry};
use crate::VignetteSettings;

pub(crate) fn register(app: &mut App) {
    app.register_inspector(inspector_entry());
}
```

`renzora::plugin!` owns that module, and the plugin build finds it: the folder is the whole declaration. Where the plugin is loaded as a library (the editor, and a copy-based export) the macro declares `mod editor;` and runs `editor::register` right after the plugin's `build`. Where the plugin is compiled **into** a game (a lean export) it declares nothing, so the editor folder is never compiled and none of it reaches the player. A lean build has no editor contract at all, which is why this is the rule and not a nicety: editor code anywhere else in the plugin does not compile there.

| Plugin | Editor | Copy-based export | Lean export |
|---|---|---|---|
| `Editor` scope (the default) | loads | not loaded | left out of the build |
| `Runtime`, no editor folder | loads | loads | compiled in; must contain no editor code |
| `Runtime`, with `src/editor.rs` or `src/editor/` | loads, with its editor half | loads, with its editor half | compiled in **without** its editor half |

For a line or two that reads better where it is, there is an inline form of the same thing. Whatever is inside `renzora::editor! { ... }`, items or statements, is compiled beside the editor and left out of a lean game build, exactly like the editor folder:

```rust
renzora::editor! {
    use renzora::{AppEditorExt, InspectorEntry};

    fn inspector_entry() -> InspectorEntry { /* ... */ }
}

impl Plugin for VignettePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, (sync_vignette, cleanup_vignette));
        renzora::editor! { app.register_inspector(inspector_entry()); }
    }
}
```

Imports used only by editor code go inside a block too: a game build has no editor contract, so a `use` outside would name nothing. Anything larger than a few lines belongs in the folder, where it is one place to read rather than many.

The folder is the rule for one kind of plugin only: a `Runtime` plugin that also adds editor content, since that is the one crate that has to compile both with the editor and without it. An `Editor`-scope plugin is editor code from end to end and never reaches a game, so it can keep its panels, inspectors and tools wherever it likes, and an editor folder is optional there. Engine crates in `crates/` are not native plugins and are not affected: they keep their own split, a runtime crate plus an `_editor` subcrate.

Do not write `mod editor;` yourself: the macro declares it, and a second declaration is an error. A cargo feature could not do this job, since a native plugin is compiled with no features of its own and `#[cfg(feature = "editor")]` in it is always false.

The lean export checks this before it compiles anything. A ticked plugin with editor-contract code outside its editor folder and outside any `renzora::editor!` block, or a crate root declaring `mod editor` itself, stops the export with a message naming the file and line, rather than failing minutes later with "no `AppEditorExt` in the root" from inside the build.

### Your IDE, and why `cargo build` refuses

A plugin is never built by cargo: every build compiles it against the engine it is installed in (the SDK), and where the `bevy` and `renzora` entries in its `Cargo.toml` point is not read for that. They are there for your IDE, which needs the engine's source to resolve `bevy::` and `renzora::`. Keep a `bevy` entry all the same: Bevy's derive macros (`#[derive(Component)]`, `Reflect` and the rest) look for one by name to decide how to write Bevy's paths, and fail without it. They never read its version or source. The plugins repository names the engine repository at an engine tag:

```toml
[dependencies]
bevy = { git = "https://github.com/renzora/engine", tag = "r1-alpha8" }
renzora = { git = "https://github.com/renzora/engine", tag = "r1-alpha8", package = "renzora_sdk" }
```

Cargo finds both crates inside that one repository by package name, so a single clone (about 400 MB, once per machine, kept in `~/.cargo/git`) serves every plugin. A stale tag only makes the IDE show slightly older APIs.

Running `cargo build` (or `cargo run`, `cargo test`) in a plugin's folder would compile those entries into a second Bevy, a different `World` from the engine's. So `renzora::plugin!` refuses: unless the Renzora build compiles it (which passes `--cfg renzora_build`), the plugin stops at a `compile_error!` that says why. rust-analyzer shows that one diagnostic and otherwise works. Cargo builds a crate's dependencies first, so the refusal comes after it has compiled Bevy once; nothing built from it can be loaded.

## Layout

Every plugin is a **directory** under `plugins/`, named by its id.

```
<editor dir>/
  bevy_dylib-<hash>.dll     renzora_dylib.dll
  sdk/                                            the plugin SDK
  plugins/
    my-plugin/                                    shipped as source
      Cargo.toml
      src/lib.rs
      build/my_plugin.dll                         what rustc produced
      build/stamp.txt                             what it was built against
      build/deps/                                 its third-party crates, built once
```

A plugin with third-party dependencies keeps their build in `build/deps/`, so
when the engine is rebuilt and the plugin goes stale only the plugin itself
recompiles, in a few seconds, rather than its whole dependency tree. Deleting
the folder is safe: the next build makes it again.

`src/lib.rs` is what makes a directory a plugin. Submodules work — `src/ui/panel.rs` and deeper are staged and watched.

## Building

The editor compiles a plugin the first time it sees one, and again whenever the engine moves under it. One installed from the Marketplace is compiled during the install itself, so the restart that loads it has nothing to build. That is the only build path, and it is the same from a source checkout as from a downloaded editor. In a source checkout `cargo renzora` also runs it at the end of the build, printing progress in the same terminal, so the editor it launches has nothing left to compile. Drop a plugin directory in and launch.

That build happens before the editor exists, so it gets a window of its own: the setup window, titled with the engine's name and version like the editor's own window, with a progress bar and the build log underneath it. It says which plugin is compiling and what the compiler said, and it closes into the editor on its own when the work is done. A plugin that failed to compile is skipped rather than holding the window open, and is waiting for you in **Settings ▸ Editor ▸ Plugins**. The one thing it stops for is a missing Rust toolchain, which it offers to install.

Closing that window ends the launch. Nothing is lost — the plugins it had not reached are simply still unbuilt, so the next launch opens it again and picks up where it left off — but it does mean × is a way out of a long build, not a way to skip it.

**Do not run `cargo build` in an installed plugin's directory.** The editor's `plugins/` sits outside the engine workspace, so cargo would resolve it a fresh Bevy from crates.io: a different compilation with different `TypeId`s. The result builds cleanly, loads, and corrupts the World. The `bevy` and `renzora` entries in your `Cargo.toml` are there so rust-analyzer can resolve them while you author, and so Bevy's derive macros can read the manifest; the plugin itself is compiled by `rustc` against the SDK, and cargo is never pointed at those entries. (Your *other* dependencies are built by cargo, from a stripped manifest that takes every Bevy crate from the SDK. See [Crates from crates.io](#crates-from-cratesio).)

### The SDK

Compiling against the engine you already have needs what `rustc` reads at compile time — crate metadata, proc-macro dylibs, native import libraries. That is the **plugin SDK**.

It rides inside the engine download as a single compressed `sdk.tar.zst` (~444 MB) beside the executables, and is unpacked to `sdk/` once per update. Rust scripts need it as much as plugins do, so that unpack is part of setting the engine up rather than an optional extra. Bundling it rather than fetching it from somewhere is deliberate: there is no URL, no resume, no checksum and no offline case to handle, and a version mismatch is structurally impossible because the SDK in the folder is by construction the one that built the editor next to it.

The two shared images (`bevy_dylib` and `renzora_dylib`) are not in the archive. They are the same files the engine runs from, so the manifest lists them as `shared_images` and the unpacker hardlinks each one in from beside the running executable (or copies it where a hardlink cannot be made). It looks there first because that is where the images are on every platform: on Linux they live inside the AppImage, not in the directory holding the `.AppImage` and `sdk.tar.zst`. The archive and the install each hold them once, not twice. A tool that unpacks the SDK for an engine it is not running inside, such as CI's `unpack_sdk`, places the images in the `--root` it passes, which is searched next.

zstd rather than xz, even though xz is 103 MB smaller: unpacking is on everyone's path now, so its cost is paid by every user while the download's is paid once. Measured, that trade buys a 29.8 s unpack down to ~2 s of decode, and removes a 1.9 GB temporary file along the way.

The metadata is staged as `.rmeta` files rather than the `.rlib` archives cargo produced. An `.rlib` holds two things — the crate's metadata and its compiled object code — and a plugin build consumes only the first: it typechecks against the metadata and takes the *code* from the two shared images (`bevy_dylib`, and `renzora_dylib`, which carries the contract and the UI framework), which is what those exist for. Dropping the object half is what takes the extracted SDK from 3.3 GB to 1.5 GB, with byte-identical plugins out the other end.

The SDK also holds only what a plugin can reach. A plugin is handed `bevy` and `renzora` and nothing else, so the editor, its panels and the engine's implementation crates are left out, and of each crate that remains only the build `renzora_dylib` was actually linked against is staged (cargo builds some crates several times, for other feature sets or for build scripts). The stager reads that from cargo's own fingerprints. Together these bring the SDK to about 1.2 GB.

This is safe because `rustc` will not link a crate's code from thin air. Under `-C prefer-dynamic` a crate whose objects are already inside a dylib being linked is taken from there; anything else demands its archive and says so — `error[E0461]: crate 'X' required to be available in rlib format`. There is no quiet failure. The one crate staged whole is the `bevy` facade itself: it lives inside `renzora_dylib` rather than `bevy_dylib`, so a plugin that imported `bevy` and touched nothing else would hit E0461 from metadata alone. That plugin could never load anyway — `renzora::plugin!` writes the symbol the loader looks for — but 42 KB buys the simpler rule, so `bevy` keeps its `.rlib`.

Without it, an already-built plugin still loads. What is lost is the ability to build or rebuild one.

The SDK is pinned to one exact `rustc` — Rust's crate metadata format is versioned and the compiler refuses another version's. The editor checks this before compiling and tells you which toolchain to install, rather than letting you find out from `error[E0514]`.

### The SDK cannot be cross-built

An SDK for a platform is only correct when it was built **on** that platform. This is a property of how Rust compiles, not a gap in the tooling, and it is the one thing to know before you distribute an editor you built for somebody else's operating system.

The reason is proc-macro dylibs. A proc macro runs *inside* `rustc`, so it is compiled for the machine running the compiler rather than for the machine the code is aimed at. Cross-compile the engine for Windows from a Linux box and cargo does exactly what it should: it emits Windows metadata for every ordinary crate, and Linux `.so` proc macros, because Linux is where the compiler ran. Ship that pair to a Windows user and their `rustc` cannot load half of it.

What they see is a wall of errors that looks like the script is wrong. It is not. The first line is the only real one:

```
error[E0463]: can't find crate for `bevy_derive` which `bevy_app` depends on
```

`bevy_derive` is a proc macro, so it is missing; `bevy_app` therefore will not load; `bevy` will not load either — and everything behind `bevy::prelude` disappears at once. `cannot find macro info`, `cannot find derive macro Component`, `cannot find type Transform`, and so on for every name the script used.

You cannot repair such an SDK by dropping in proc macros from a real Windows build. Each `.rmeta` records the exact hash of the dependencies it was compiled against, so `rustc` rejects a proc macro that did not come out of the same compilation. One of them is the engine's own, `renzora_macros`, so a fork's macros differ from anyone else's and no shared or downloaded set could stand in. The metadata and the proc macros have to come from one build, on one machine, whose own platform is the platform being built for.

Rather than ship an editor that fails this way, the build system does not produce one. Each of the three ways to build has a job it can actually do:

| | Builds | Editor + SDK |
|---|---|---|
| `cargo renzora` | the platform you are sitting on | yes, and correct by construction |
| Docker (`renzora build <platform>`) | runtimes / export templates, any platform | no — never staged |
| CI native lanes | one runner per platform | yes, one per platform |

So a container's desktop lane now stages the game runtime and stops. The editor binary is still compiled — it comes along with `--workspace` — and then deliberately left behind. macOS from Linux was always affected exactly as Windows was; there is nothing Windows-specific here beyond it being the case people hit first.

**This costs the export path nothing**, which matters if you maintain a fork. A game needs no SDK — it ships plugins that were already compiled — so cross-built runtimes are correct, and those runtimes *are* the export templates `renzora_export` looks for. Building your own templates for platforms you do not own is exactly what Docker is for, and it works.

**What you cannot do is hand someone an editor for an operating system you do not have.** For that, use a hosted runner — free on a public repository, and no container involved: the lane runs `cargo renzora dist` natively, exactly as you would locally. `windows-arm64` in `.github/workflows/build-engine.yml` is the working template, and a fork inherits it with the repository.

### Staleness and rebuilds

A plugin is bound to one engine build. Its metadata, its `TypeId`s and its imports all come from that build's artifacts, so a plugin built against a different engine is not "probably fine" — it is memory corruption with no diagnostic.

So each build records a **stamp**: a content hash of the shared images the plugin links, plus the rustc version. On load the editor compares. A mismatch rebuilds — about a second, and invisible — rather than loading.

This is the property that makes source-shipped plugins better than prebuilt ones. Update the engine and every installed plugin quietly rebuilds itself against the new one. Nothing has to be republished, and no plugin silently rots.

Editing `src/` rebuilds too, on the next launch. That is the whole iteration loop for someone working from a downloaded editor with no repository and no `cargo`.

**The stamp is also inside the library.** `build/stamp.txt` is what the build step compares, but a text file only describes whatever happens to sit beside it, and a library copied in from another install brings its own. So `renzora::plugin!` writes the stamp into the image as well (the compiler driver hands it over as `RENZORA_PLUGIN_ABI`), and the loader reads it off the file bytes before `dlopen` — the same way it finds the constructor symbol, and for the same reason: an image built for another engine is unsafe the moment it is mapped, so the question has to be settled from the file. A library whose record names any other build is refused with a line in the Console naming both builds, never mapped; one with no record (built by an SDK older than this check) or an empty one (a bare `rustc` without the variable) is refused the same way, each message saying which, since nothing can say what it matches. In the editor this rarely shows: a stale plugin with source is rebuilt first. The exporter and its plugin picker make the same check from the file before opening a library to read its scope, so a plugin built for another engine is never mapped by the editor either. It is the check a **shipped game** relies on, where there is no source and no SDK — see [Export Overview](../exporting/overview.md#plugin-linking-the-plugins-tab) for the `engine-stamp.txt` an export writes so the game knows its own build.

## Turning plugins on and off

**Settings → Editor → Plugins** lists every plugin the engine found this launch — both kinds, in one list — with a switch each and a line saying what actually happened to it: *Active*, *Disabled*, a reason it was skipped, or the error it failed with.

The list is built from what the loaders reported, not from a directory scan, so it always matches what the engine really did. A plugin that failed to compile shows the first line of the error there and the whole thing in the Console.

**Every failed build is also written to `plugins/<name>/build/build.log`.** The places a build failure is *shown* are all temporary (the setup window closes, the Console scrolls, a script's error arrives as a toast), and the compiler's own diagnostic is the part worth keeping. The file sits beside the library the build was trying to produce, next to the stamp and the record of the last failure, so a plugin's diagnostics are with that plugin rather than interleaved with every other one's. A Rust script's log lands the same way, in its build directory under `<project>/.renzora/scripts/<name>/`.

Each entry records a timestamp, which plugin it was, the source directory, the pinned rustc and target, and rustc's output verbatim. It covers all three build paths (first-run setup, installing a plugin, saving a Rust script), it appends rather than replacing, and it rotates to `build.log.old` once it passes a megabyte. Set `RENZORA_BUILD_LOG` to a path to collect every failure into that one file instead, or to `off` to switch logging off.

**Changes take effect at the next launch.** That is structural rather than unfinished: a plugin adds systems, resources and function pointers to the `App` while it is being assembled, and Bevy cannot withdraw them. Unmapping the image is worse — a retired system is still *in* the schedule, merely returning early. So the switch records intent, and the loader acts on it at startup.

A disabled plugin costs nothing at all: it is skipped before the directory is touched, so there is no rebuild if its stamp is stale, no `dlopen`, and none of its static initializers run. That matters when you are disabling one to find out whether it is the plugin breaking your editor — half-running it would tell you nothing.

The list lives in `~/.renzora/settings.toml`, in the `[app]` section under `disabled_plugins`, keyed by the plugin's directory name. It is hand-editable if you have managed to disable the plugin that draws the settings panel.

**The list is an editor preference, so only the editor reads it.** A shipped game loads every plugin it was shipped with, whatever the machine's `settings.toml` says: a game exported with a plugin beside it, run on the developer's own machine where that plugin happens to be switched off in the editor, still has it. The first-run plugin build follows the same rule, deciding by whether the editor image is beside the executable.

## What you can reach

Two crates, and they are enough for almost anything:

- **`bevy`** — all of it. Queries, assets, schedules, render, UI, gizmos, `bsn!`.
- **`renzora`** — the contract crate. Every type that crosses a boundary in this engine lives here on purpose, so a plugin shares them rather than mirroring them: `EditorSelection`, `PlayModeState`, `SplashState`, `CurrentProject`, `lang::t()`, the Console buffer, the post-process framework, the shell registries. See **[Editor Features from Code](editor-api.md)** for what each of those registries does.
  - **`renzora::ui`** is the editor's UI framework (ember): panels, widgets, theme, reactive bindings, fonts. See **[Editor Panels from a Plugin](panels.md)**.

The UI framework is `renzora::ui`. Plugins written before it existed imported a separate `renzora_ember` crate; that name is no longer offered, so such a plugin needs its `renzora_ember::` paths changed to `renzora::ui::` (the items are the same).

Anything else in the workspace is not reachable. If your plugin needs a type from another `renzora_*` crate, that type belongs in `renzora` — that is the rule the engine's own crates follow.

Another native plugin's types are not reachable either, because each plugin is compiled on its own. To talk to another plugin, use **[the plugin bus](plugin-bus.md)** (`renzora::bus`): named events and services whose payloads are contract types both sides already have.

### Undo works from a plugin

Worth stating because the crate name misleads: `UndoCommand`, `record`, `UndoContext`, `UndoStacks`, `undo_once` and `redo_once` all live in **`renzora::undo`**. `renzora_undo` is a thin crate that re-exports them and owns the stack plugin, so a native plugin implements the trait and records against the same history the rest of the editor uses — Ctrl+Z crosses the plugin boundary without knowing it did.

```rust
struct MoveThing { entity: Entity, from: Vec3, to: Vec3 }

impl renzora::undo::UndoCommand for MoveThing {
    fn label(&self) -> &str { "move thing" }
    fn execute(&mut self, world: &mut World) { set_position(world, self.entity, self.to); }
    fn undo(&mut self, world: &mut World) { set_position(world, self.entity, self.from); }
}

renzora::undo::record(world, renzora::undo::UndoContext::Scene, Box::new(cmd));
```

Record, don't mutate: an edit applied directly is one the user cannot take back, and in an editor that is a bug rather than a shortcut. `undo_once` is there for the case where your own operation has to roll itself back — an op that records a topology change and then lets the user drag the result must undo that record if the drag is cancelled.

### What "belongs in `renzora`" actually means

The **vocabulary** moves; the **implementation** stays. That distinction is what
keeps the contract crate from swallowing the engine, and it is worth internalising
before proposing a move.

`renzora::net` is the model. The `Request`/`Response` types and the submission
queue are in the contract crate, so anything can *ask* for an HTTP call — but no
socket is opened there. The client lives behind a
[network backend](network-backends.md). Same shape, one subsystem over: `renzora::audio` holds `AudioLink`
and the play/stop request types, while Kira stays in an audio backend plugin and
the mixer, emitters and timeline stay in `renzora_audio`. `renzora::grid` holds
the two grid components; the render pipeline stays in `renzora_grid`.

So the test for a candidate is:

- **Does a second consumer exist, or does a plugin genuinely need it?** A contract
  is a public API you cannot cheaply change. Do not design one speculatively.
- **Can it move without bringing dependencies?** The contract crate's dep list is
  `bevy` + serialization, deliberately, so that adding a feature crate can never
  introduce a cycle. If the move would drag Kira or a shader compiler in, you are
  moving an implementation and should stop.
- **Is it feature-gated?** Domain modules here (`text_mesh`, `grid`, `audio`) sit
  behind a cargo feature so a lean export compiles only what it uses.

If the answer to the second question is no but a plugin still needs the capability,
the shape you want is usually a **request type in the contract plus a system in the
owning crate that services it** — the plugin posts, the subsystem performs.

`renzora::ImportInPlaceQueue` is the smallest complete example of that shape:

```rust
// Downloaded a model into the project? Ask for a real import.
fn finish(mut imports: ResMut<renzora::core::ImportInPlaceQueue>) {
    imports.0.push(folder);
}
```

Every model at or under each queued path is converted to a `.glb` with its
textures extracted into `textures/` and a `.material` written per material, and
the source is removed. That is the layout the engine loads, and it is the same
treatment a model dropped into the viewport gets.

It exists because the pipeline cannot move. `renzora_import::run_import_pipeline`
takes `&mut World`, writes assets and fires events, and drags a converter for
every model format behind it — an implementation by any measure, so it stays in
its own crate and a path crosses instead. The failure it prevents is the quiet
kind: a plugin that writes a glTF into the project and stops has produced a model
that loads *untextured*, with every file present and the import simply never run.

#### Building a model file yourself

A plugin that generates models of its own (the Blender live link writes one per
linked object) wants the model file an import stores: an `.rvg`, the model's
scene and its virtual geometry in one file. The builder compiles meshoptimizer,
so it cannot ship inside a plugin built from source; the editor installs it into
the contract instead, and a plugin calls it:

```rust
// Off the main thread: a dense model takes seconds.
let (bytes, extension) = match renzora::build_model_file(&glb) {
    Some(Ok(rvg)) => (rvg, "rvg"),
    // No builder in this build (a shipped game, the web editor), or geometry
    // it refused: keep the GLB, which loads as a model the same way.
    _ => (glb, "glb"),
};
```

Write the result where the model belongs and point `MeshInstanceData` at it. A
plugin that writes a `.glb` and stops gets two files per model instead: the
editor builds an `.rvg` of virtual geometry beside any `.glb` it finds.

#### Teaching the importer a file format

The importer converts every source format to a GLB, then runs one shared
pipeline on it: the preview, texture baking, `.material` extraction, animations
and the stored `.rvg`. A plugin adds a format by supplying that GLB:

```rust
fn build(&self, _app: &mut App) {
    renzora::register_import_format(renzora::ImportFormat {
        name: "3MF (3D Manufacturing Format)",
        extensions: &["3mf"],
        convert: my_3mf_to_glb,
    });
}

fn my_3mf_to_glb(
    path: &std::path::Path,
    options: &renzora::ImportConvertOptions,
) -> Result<renzora::ConvertedModel, String> {
    // Read `path`, build a GLB in Y-up metres with named materials, apply
    // `options.scale` (and `options.z_up` / `options.flip_uvs` where the
    // format leaves those open), and return it with any warnings.
    Ok(renzora::ConvertedModel { glb, warnings })
}
```

From then on the format is importable everywhere a built-in one is: the Import
dialog's file filter, files dropped on the editor from the desktop, and an
import into the project in place. Its models get the same treatment as an FBX,
and each glTF material becomes an editable `.material` named after it.

| `ImportConvertOptions` | What it carries |
|---|---|
| `scale` | The Import window's scale, on top of the format's own units |
| `z_up` | The user said the source is Z up; a format that defines its up axis can ignore it |
| `flip_uvs` | Flip V (`1 - v`) |
| `generate_normals` | Make normals for geometry that has none |

The converter runs on the importer's worker thread, so it gets a path rather
than the world. A format registered later for an extension takes it over from
an earlier plugin's, but never from a built-in format. Plugin formats always
convert in the editor process: the companion process that converts large
built-in formats loads no plugins. The `format_3mf` plugin is a complete
example.

#### Shipping with an exported game

The exporter ships a plugin's library, and knows nothing else about it. A
plugin that needs more in a game, or that a project needs without any scene
naming it, says so with `register_plugin_export`:

```rust
fn build(&self, _app: &mut App) {
    renzora::register_plugin_export(renzora::PluginExport {
        plugin: "my_lang".into(),               // the plugin's folder name
        script_extensions: vec!["mls".into()],  // its script files, if it runs any
        stage: Some(stage),                     // or None: nothing beyond the library
        options: vec![renzora::PluginExportOption {
            id: "bundle_runtime".into(),
            label: "Bundle the My Lang runtime".into(),
            help: "Players install nothing; adds 20 MB.".into(),
            default: true,
        }],
    });
}

fn stage(target: &renzora::PluginExportTarget) -> Result<renzora::PluginExportFiles, String> {
    let mut out = renzora::PluginExportFiles::default();
    if target.option("bundle_runtime") {
        out.copy("export/runtime/mylang.dll", "/where/it/is/mylang.dll");
    }
    out.copy("export/compiled.bin", target.project_root.join(".cache/compiled.bin"));
    out.bytes("export/manifest.txt", "version=1\n");
    out.notes.push("players need the My Lang runtime".into());
    Ok(out)
}
```

- **`script_extensions`**: a project with files of these extensions needs the
  plugin. The Export window ticks it in the Plugins tab and keeps the Scripting
  feature on, even when no scene names the plugin, which a scene never does for
  a script: it refers to `scripts/player.mls` by path.
- **`stage`** runs in the editor when an export starts, with the project folder,
  the platform's folder name (`windows-x64`, `linux-x64`, `macos-arm64`,
  `web-wasm32`, ...) and whether the plugin is linked into a lean binary. The
  files it lists are written into the plugin's own folder in the game,
  `plugins/<id>/`, in every desktop packaging mode, lean included; at run time
  `renzora::plugin_dir("<id>")` finds them. A path that would leave that folder
  (`..`, an absolute path) is refused. An `Err` stops the export with its
  message, for a plugin that cannot ship a working game (scripts that do not
  compile); `notes` go to the export log.
- **Into the archive, for a single-file game:** `out.archive_copy(path, src)`
  and `out.archive_bytes(path, bytes)` pack a file into the game's `.rpak`
  instead of writing it beside the game, at
  `renzora::plugin_archive_path("<id>", path)`. At run time
  `renzora::game_archive_read(key)` reads it back as bytes and
  `renzora::game_archive_paths(prefix)` lists a tree; both are empty outside an
  exported game. A plugin that needs real files (a native library, assemblies)
  writes them out itself, as the `csharp` plugin does into the player's cache.
- **`options`** are switches the Export window shows in the Plugins tab, under a
  heading with the plugin's id, while the plugin is ticked. Their values are
  saved with the export preset and reach `stage` as `target.option("id")`.
  Write the label and help in the plugin; the engine shows them as given.

End a declaration with `..Default::default()` when you leave fields out, so it
still builds when a later engine adds one.

`stage` runs on the editor's main thread, so reuse work already done rather than
starting long builds. It runs there rather than in the export worker because the
worker may be the companion process, which loads no plugins; what it returns is
plain data and travels with the export. A web export writes no plugin files,
since a browser reads none, and says so in the log. The `csharp` plugin is a
complete example: it ships its compiled scripts and the C# host, bundles the
.NET runtime behind an option, and its game loads them instead of compiling.

### Crates from crates.io

Add them to your plugin's `Cargo.toml` like any Rust project:

```toml
[dependencies]
bevy = "0.20"
renzora = { path = "../../crates/renzora" }

noise = "0.9"        # ← an ordinary crates.io dependency
```

That is all.

**How it can be that simple, given `cargo build` here would corrupt the World.** It would — and nothing here runs cargo on your manifest. The build reads your `[dependencies]`, strips `bevy` and every `renzora*`, and writes what is left into a **separate manifest that mentions no Bevy**. Cargo builds *that*, and the resulting rlibs are handed to your plugin's `rustc` as extra `--extern`s, alongside Bevy and the contract crate which still come from the SDK. Cargo resolves `noise`; cargo never resolves Bevy. The hazard isn't avoided by discipline, it is unreachable.

**A dependency built on Bevy works too**, as long as it targets the engine's Bevy (a physics engine like avian, say). Every Bevy crate in its graph is taken from the SDK instead of being compiled again, so the dependency is compiled against the engine's own Bevy and shares its `World`. The SDK carries a table of the crates the engine's shared images contain (`sdk/shared.tsv`) and the engine's `Cargo.lock`, so cargo picks the same versions the engine did.

What is refused, with a message naming it, is a dependency that would need a Bevy crate *different* from the engine's: another version, or a cargo feature the engine was not built with. The graph is checked before anything compiles, so that costs seconds rather than a half-hour build of a Bevy that must not exist. A second Bevy is not a size problem: its types have different `TypeId`s from the engine's, so the plugin would build, load, and then read the `World` through the wrong layouts. A dependency on the engine's own `renzora_*` crates is refused too; reach those types through `renzora::`.

**A duplicate crate is usually harmless.** Depend on something the engine also links and you get a second, privately linked copy. That matters only for crates holding process-global state — which is exactly why `renzora` and its UI framework live in a shared image and are not ordinary dependencies. And if such a type tried to cross into an engine API, the two copies are different types to the compiler: a compile error, not silent corruption.

**`serde` is the exception, and it will bite you.** Write `serde = "1"` in your manifest and derive `Serialize` on a component holding any Bevy type, and it does not compile:

```
error[E0277]: the trait bound `bevy::prelude::Vec3: serde::Deserialize<'de>`
              is not satisfied
```

`Vec3` implements the *engine's* `Serialize`, not the copy cargo just resolved for you. Use the contract crate's re-export instead, and point the derive at it:

```rust
use renzora::serde::{Deserialize, Serialize};

#[derive(Component, Reflect, Serialize, Deserialize)]
#[serde(crate = "renzora::serde")]
#[reflect(Component, Serialize, Deserialize)]
pub struct MySettings { pub tint: Vec3 }
```

The `#[serde(crate = ...)]` line is required: the derive emits absolute paths, and without it they point at a `serde` your plugin does not have. A plugin whose only third-party need was serde then declares **no** dependencies at all, so cargo is never invoked for it and the build stays offline and about a second long.

**`bytemuck` and `indexmap` are the same kind of exception**, for GPU code. Bevy's buffer types are bounded on `bytemuck`'s traits (`RawBufferVec<T: NoUninit>`), and its sorted render phases take an `IndexMap` in a trait method you implement, so a copy of either from your own manifest is a different crate and nothing type-checks. Use the engine's copies instead, and point the derives at them:

```rust
use renzora::bytemuck::{Pod, Zeroable};
use renzora::indexmap::IndexMap;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
#[bytemuck(crate = "renzora::bytemuck")]
struct Instance { position: [f32; 4] }
```

Two things to know. Dependencies must be written **one per line** (`foo = { version = "1" }`); the `[dependencies.foo]` sub-table form is refused rather than silently ignored. And this is the one part of plugin building that needs a **network** — the SDK is otherwise entirely offline. A plugin that declares no third-party crates never invokes cargo at all and keeps the offline, one-second build.

## Things that will catch you once

**Spawn on `OnEnter(SplashState::Editor)`, not `Startup`.** The project-load teardown despawns everything carrying a `Name`, and it runs *after* `Startup`. A named entity spawned in `Startup` appears and then vanishes.

**But do give scene content a `Name`.** The hierarchy panel queries `(Entity, &Name)` — no name, no row, nothing to click, no selection and no gizmo. And the scene serializer only writes named entities, so an unnamed mesh is gone after a reload.

**An unnamed entity with a `Transform` is despawned in a shipped game.** `reject_unnamed_entities` treats "has a `Transform`, has no `Name`" as the definition of scene content that lost track of itself, and despawns it. It enforces **always** in an exported game — `EditorSession` is absent, which is how the engine knows it is a game — but in the editor only during play mode.

That asymmetry is what makes this expensive to find: a plugin that spawns a helper mesh works perfectly while you author, and the same plugin flickers in the export, because the guard despawns the helper and your system rebuilds it every frame.

If the thing you spawned is **chrome** rather than scene content — a camera-centred dome, a debug volume, a generated helper that is rebuilt from scratch each run — mark it and it is left alone:

```rust
commands.spawn((
    Mesh3d(mesh),
    MeshMaterial3d(material),
    transform,
    renzora::HideInHierarchy,   // ← or the guard will despawn this in a game
));
```

Prefer `HideInHierarchy` over giving it a `Name`: a name silences the guard too, but names are what `save_scene` serialises, so a transient helper would be written into every saved scene. `Persistent` is the other sanctioned opt-out, for entities on a global scene that *should* appear in the hierarchy.

**`bsn!` parses component arguments as literal values.** `Mesh3d(mesh.clone())` fails with "Unexpected input after function name". Clone into a named binding first.

**The editor contract is glob-re-exported at the crate root.** Write `renzora::EditorSelection`, never `renzora::editor_contract::EditorSelection`.

**rustc's diagnostics name `renzora_dylib`.** Those are the real crate names; the `--extern` alias hides them everywhere except error messages.

**On macOS the build rewrites your plugin's install names, and it has to.** Linux and Windows identify a shared library by name — a SONAME, or a bare filename in an import table — so a plugin and its host land on one image no matter which copy each of them linked. Mach-O records the dependency's *install name*, and dyld keys images by the path that resolves to. The SDK stages the shared dylibs as hardlinks carrying the build tree's absolute path, so an untreated plugin asks for `/…/target/dist/deps/libbevy_dylib-<hash>.dylib` while the engine asks for `@rpath/libbevy_dylib-<hash>.dylib` beside itself: two paths, two images, and two of every process-global static in 118 MB of Bevy. The plugin gets the half nobody initialised, and the first symptom is a panic accusing Bevy of an ordering bug the engine does not have — `The IoTaskPool has not been initialized yet`, from a `Plugin::finish` that only loaded an asset.

`rustc::fixup_install_names` runs after every link and points those at `@rpath`, which resolves against the executable's own rpath. You do not call it; it is worth knowing about because it is the reason a plugin you built by hand with a bare `rustc` will load and then behave as though the engine around it never started.

## Limits

- **Nothing is ever unloaded.** Every system a plugin registered is a function pointer into its image, and a Bevy schedule holds those for the life of the `App`. Unmapping the image turns them into dangling pointers, so a reload leaks the old one (a few hundred KB) and a restart reclaims it.
- **Loading is synchronous.** A stale plugin rebuilds during app assembly, holding startup for about a second each.
- **No undo integration yet.** A plugin can mutate the World freely but cannot push onto the editor's undo stack — that lives outside the contract crate.
- **A plugin can crash the editor.** A panic while constructing or during load is caught; a segfault is not. Installing a plugin runs its code, and the source is on disk to read.

## Where to look for examples

Native plugins are distributed through the marketplace and built where they are installed, so the plugins repository (`github.com/renzora/plugins`) holds the real examples.

The engine's own crates are a good reference too: an in-workspace plugin under `crates/` is an ordinary Bevy plugin declared by a `[[package.metadata.renzora.plugin]]` table in its `Cargo.toml`, and everything inside it (the systems, the resources, the `&mut World` access, the contract-crate calls) is written exactly as a native plugin writes it. The only differences are that table in place of the `plugin!` line, and how it gets linked.

- The `cloth` plugin in the plugins repository carries a third-party Bevy crate (bevy_silk) as source, which is how a plugin uses one: a Bevy-based crate cannot be a dependency.
- The built-in panels are the model for [panel code](panels.md); `crates/renzora_ember/src/widgets/gallery.rs` is the shortest complete example of building a large ember tree from one `build` function.
- `crates/renzora_rust_script` is the same loading mechanism used a second way, if you want to see the host side.

Start from the skeleton at the top of this page rather than from a copied example — it is four lines plus a `Cargo.toml`, and `renzora add <name>` scaffolds it.
