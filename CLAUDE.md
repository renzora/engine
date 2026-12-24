# CLAUDE.md — Renzora Engine

> **This file is the authoritative guide for working in this repository.** It
> overrides assumptions and habits from other Rust/Bevy projects. Read it before
> building, testing, writing plugins, extending the scripting API, or editing
> docs. When something here conflicts with what "usually" works, this file wins.

Renzora is a Bevy-based game engine + editor. The workspace is ~150 `renzora_*`
crates plus a small set of vendored/forked Bevy ecosystem crates. The engine
ships as a **single binary** that runs as the editor when the editor bundle is
present beside it, and as the shipped game/server when it isn't.

---

## 1. The `renzora` CLI

The `renzora` CLI drives a pinned Docker container, and its job is
**cross-compilation** — building for platforms you do not own. To build and run
on the machine you are sitting at, use `cargo renzora` (§2); you do not need any
of this. It is a **separately published tool**, not part of this workspace.

- Install: `cargo install renzora`
- crates.io: <https://crates.io/crates/renzora>
- Source: <https://github.com/renzora/cli>

| Command | What it does |
|---|---|
| `renzora init` | Pull/build the host toolchain image + create/start its container (idempotent) |
| `renzora check` | `cargo check` in the linux container (clippy-style gate) |
| `renzora test [args]` | Run the test suite in the linux container (no args = workspace suite) |
| `renzora build [platforms]` | Cross-build for one or more platforms (no args = all) |
| `renzora run` | Build for this host and launch it (editor by default) |
| `renzora add <name>` | Scaffold a new plugin crate |
| `renzora remove <name>` | Delete a plugin crate |
| `renzora shell` | Interactive shell inside the linux container |
| `renzora destroy` | Remove this checkout's containers + build-cache volumes |
| `renzora prune` | Remove this checkout's stale (non-current) toolchain images |
| `renzora new` | Create a new project by cloning the engine |

**Split toolchain images.** The toolchain is one shared base image
(`base`: rust + Linux deps + LLVM-19) plus one image per platform built
`FROM` it (`linux`, `windows`, `macos`, `ios`,
`android`, `wasm`). `renzora run` pulls only the host platform
image; `renzora build` (no args) pulls all; `renzora build windows` pulls only
Windows. Each platform runs in its own container; Linux-native ops (`test`,
`check`, `shell`, `clean`, `add`/`remove`, `upx`) use the linux container. Tags
are content hashes: `baseTag = sha256(docker/base/Dockerfile)` and
`<plat>Tag = sha256(baseTag + docker/<plat>/Dockerfile)`, so a base edit
cascades to every platform while a platform edit moves only its own tag. Stale
tags are pruned automatically on update.

If you need the user to run an interactive/auth command, suggest they prefix it
with `!` in the prompt so its output lands in the session.

---

## 2. Building & testing — native first, Docker for cross-compilation

**`cargo renzora` is how you install and run Renzora on your own machine.**
It builds the workspace natively, stages `dist/<platform>/` exactly the way the
container's `build-all.sh` does, and launches it; `cargo renzora dist` is the
same up to the launch, and is the form to use from here. No Docker, no image
pull, no container. `rust-toolchain.toml` pins rustc so a native build matches
the images.

**Docker is a cross-compiler, not the install path.** Its job is producing
**export templates for platforms you do not own** — building a macOS or Android
or wasm bundle from a Windows box, or a Windows one from Linux. That is a real
need and the reason the images exist, but it is a *shipping* concern. Reaching
for a container to run the editor on the machine you are sitting at is paying
for cross-compilation you are not doing.

### Why shipping plugins as source settles this

This used to be a genuinely hard call, because the plugin ABI depended on the
build environment. A prebuilt plugin shares one compiled `bevy_dylib` with the
host, and cargo names it `bevy_dylib-<metadata>` from a hash of the whole build —
feature set, profile, `RUSTFLAGS`, target, rustc. Build the engine in a different
environment and a prebuilt plugin imports a filename that is not there, so
"canonical env" meant "the env in which plugins were built", and Docker was the
only way to guarantee it.

**A native plugin (§3) ships as source and is compiled on the machine that
installs it**, against a **staged SDK** cut from the engine sitting right there.
There is no environment to match, because the plugin is always built in the
environment it will run in — and when the engine moves, the recorded stamp stops
matching and the plugin quietly rebuilds itself. That removed the last reason an
ordinary user needed the container, and it is why this section reads the way it
does.

In-workspace plugins are statically linked `rlib`s wired in by a build-time
generator, so they need no canonical build environment either.

### NEVER build the `dev` (debug) profile — one `target/` profile directory only

**Every cargo command in this repo takes `--profile dist`, or goes through
`cargo renzora`. No exceptions.** A bare `cargo build`/`check`/`clippy`/`test`
defaults to the `dev` profile and creates a *second* full set of artefacts under
`target/debug/`, and this workspace is far too large for two of them to coexist.

```sh
cargo renzora dist       # build + stage      ← the normal way to work
cargo renzora            # same, then launches the editor
cargo renzora xr         # launches XR-capable (headset editing; not pipelined)
cargo check  --profile dist [-p <crate>]
cargo clippy --profile dist [-p <crate>]
cargo test   --profile dist -p <crate>
```

**The `dist` profile alone does not keep it to one set.** Cargo keeps a separate
copy of every crate for each different way it is compiled, all inside
`target/dist`: `check` output is stored apart from `build` output, and a
different feature set compiles a second Bevy. `cargo renzora` builds with
`--features dlss` whenever `DLSS_SDK` is set, so a plain `cargo check
--profile dist --workspace` on such a machine is a whole second engine's worth
of artefacts that `cargo renzora` never reuses. That is how `target/` reached
580 GB on 2026-10-30 with no `target/debug` at all. **A whole-workspace build
goes through `cargo renzora dist`**; if you need its errors without the stop at
the first failing crate, run the same command it prints (`[xtask] cargo build
...`) and add only `--keep-going`. Per-crate `check`/`clippy`/`test` are for
iterating on one crate, not for surveying the workspace.

**To build or test, use `cargo renzora dist`, not `cargo renzora`.** The two
build and stage exactly the same thing; the difference is that the plain form
then *launches* the editor. Launching is the user's to do: they are usually
running their own editor already, and a second one started from here fights for
the build lock, opens a window they did not ask for, and takes over a session
they were in the middle of. Build with `dist`, say the build is staged, and let
them run it and look. If a change genuinely needs to be seen running before you
can call it done, ask rather than launching.

**Why this is a hard rule and not a preference.** On 2026-08-11 `target/` reached
**314.5 GB** and filled a 929 GB disk to 1.38 GB free, because `dev` and `dist`
artefacts had both accumulated. A full disk does not fail cleanly here — rustc
writes **truncated `.rmeta`/`.rlib` files** and the next crate to read them fails
with errors that look like source bugs in code nobody touched:

- `renzora_inspector`: 1323 errors, every `bevy::prelude` item "not found in this
  scope" (`default`, `BackgroundColor`, `TextColor`, `in_state`)
- `renzora_import`: 302 errors, `cannot find module or crate 'validation'` — the
  `gltf` submodules
- `renzora_mixer`: a phantom `E0061` wrong-argument-count
- `rust-lld` crashing with a stack dump instead of a diagnostic

All of them vanished on a re-run once a little space came back, which is the
tell: **a compile error in a crate you did not touch, that disappears when you
run again, is a disk-space error.** Check `Get-PSDrive C` before believing it.

If `target/` has already grown a `debug/` directory, delete it —
`Remove-Item -Recurse -Force target\debug`. Nothing needs it.

### What runs where

- ✅ **`cargo renzora dist`** — native build + stage on the host platform, the
  normal way to work. Uses `--profile dist`. Stops before launching, which is
  what you want: see the note above.
- ✅ **`cargo renzora`** — the same build, then runs it. The user's command, not
  yours. **Boots flat and pipelined**: the XR-capable boot is opt-in via `--xr`
  (or `RENZORA_XR=1`), because it disables `PipelinedRenderingPlugin` and
  serializes the render sub-app onto the main thread (~11.6 ms of a 27 ms
  frame). Use `cargo renzora xr` to edit in a headset. This used to key on
  whether an OpenXR runtime was merely *installed*, which made the same build
  run at different speeds on two machines with nothing in the command to say why.
- ✅ `cargo check --profile dist` natively / via the editor — the fast gate while
  editing (doesn't link).
- ✅ `cargo clippy --profile dist` natively — links nothing, so it reproduces the
  CI gate exactly. Mirror CI's exclude list from `.github/workflows/test.yml`
  (notably `polyanya`), and don't add `--all-targets` — CI doesn't, and the extra
  test targets pull in vendored crates CI never lints.
- ✅ **`cargo test --profile dist -p <crate>` links and runs natively on
  Windows.** This used to be false: the test harness pushed the `renzora` dylib's
  export count to ~875k against the PE format's 65,535 ceiling and rust-lld
  hard-errored (`too many exported symbols`). The dylib that caused it is gone,
  so the cap is no longer reached. Verified 2026-08
  (`cargo test -p renzora_ui` → links, runs, ~20 s warm). Prefer it for
  iterating — it is an order of magnitude faster than a container round-trip.
- ⚠️ **`cargo test --workspace` still fails**, but not on the export cap — on two
  vendored XR crates whose *examples* never got the Bevy 0.19 `shadows_enabled`
  → `shadow_maps_enabled` rename (`bevy_oxr`'s `3d_scene`, `bevy_xr_utils`'
  `tracking_utils`). `--workspace` builds example targets; CI does not hit this
  because it excludes those crates. Test per-crate, or use `renzora test`.
- ✅ `renzora build [platform]` — **cross-compilation, the reason Docker is
  here.** Required for export templates and release artefacts.
- ✅ `renzora check` / `renzora test` — reproduce CI exactly. Use when a result
  must match what CI will say, not as the default way to build. They run in the
  container, so they cost nothing in the host's `target/`.
- ❌ Don't "fix" a perceived link error by disabling `prefer-dynamic` or dropping
  `dynamic_linking` from the default features. Turning it off relinks the whole
  of Bevy statically into every build, costs minutes per iteration, and (§3) is
  the switch that arms the plugin loader: a build without the shared images
  declines every plugin rather than corrupting the `World` with one.

A note on the old "native can't link" claim: the shared `renzora` dylib plus the
full plugin set exceeds the PE 65,535 exported-symbol cap, which MSVC `link.exe`
refuses. That is not a blocker, because `.cargo/config.toml` pins the linker to
**`rust-lld`** for `x86_64-pc-windows-msvc` (host and container alike), which
raises the cap far enough for the normal build. Native links succeed; we simply
never use `link.exe`.

Pinned toolchain: **Rust 1.100.0**, **Bevy 0.20-dev** (Bevy `main`, which needs
at least Rust 1.100.0). The wind plugin's prepass vertex shader reads the material bind group,
which only works because bevy_pbr has the `prepass_reads_material()` escape hatch
(added in 0.19.1, still there in 0.20); a Bevy without it brings back a wgpu
validation crash, "group 3 binding 100 is not available in the pipeline layout",
the moment a swaying mesh renders. The Rust version lives in TWO
files kept in lockstep: `docker/base/Dockerfile` (`FROM rust:1.100.0`, the
container) and `rust-toolchain.toml` (native `cargo renzora` / `cargo check`); a
bump must edit both.

**Shaders are WESL.** Bevy 0.20 replaced the naga_oil preprocessor with WESL, so
`#import`, `#ifdef` and `#{NAME}` mean nothing to it any more. Write new shaders
as `.wesl` (`import bevy_pbr::render::forward_io::VertexOutput;`, `@if(FLAG)`,
`constants::NAME`). Old-dialect text still works, by translation: build a shader
from a string with `renzora::shader_source::shader(source, path)` (never
`Shader::from_wgsl` on text that might carry directives), and `.wgsl` files load
through `renzora_shader`'s `LegacyWgslLoader`. Both run `renzora_legacy_shaders`.
Material codegen writes WESL; only `.material` files saved before 0.20 still need
the translation. The base image is the foundation every platform image builds
`FROM`, so a container bump cascades to all platforms — see §3. CI
(`.github/workflows/test.yml`) runs `cargo test` + `cargo clippy -D warnings` in
the `base` image, excluding the vendored `bevy_*` / `vleue_navigator` crates. Keep
clippy green; the vendored crates must stay excluded.

---

## 3. Plugin mechanisms — two of them, for two deployments

Every plugin is an ordinary Bevy plugin with full `&mut World` access. There is
no FFI anywhere: the old `plugin_bevy_hash()` export, the `World` `TypeId` gate
enforced by a `dynamic_plugin_loader` crate, and the later C-ABI function table
are all gone. The one question about a plugin is whether it is compiled into the
engine or installed beside it.

| | Crate type | Compiled | Ships in |
|---|---|---|---|
| **In-workspace** | `rlib` + plugin table in `crates/` | with the engine, statically | the engine binary |
| **Native** | `dylib` in `<project>/plugins/<name>/` (the default), or `<exe dir>/plugins/<name>/` for all projects | on the machine that uses it, against the staged SDK | the project or the editor, as source |

An in-workspace plugin is an engine feature; a native plugin is something a user
installs. A native plugin reaches a shipped **game** two ways: copied beside the
binary, or compiled into it by a lean export (§ `renzora_export::build`).

**There is no third kind.** Something that ships with the engine is a crate in
`crates/`, made strippable from game exports by an optional dependency behind a
`renzora_runtime` feature and an export capability (`renzora_clouds` and
`renzora_physics` are both done this way). Something standalone is a
native plugin, installed beside the editor. The engine checkout has no
`plugins/` folder: a "bundled plugin" linked in from there was tried and
removed on 2026-10-30, because it was a crate in all but name and made the
engine name the plugin anyway.

### In-workspace plugins are statically linked, via a build-time generator

A crate declares each plugin in its own `Cargo.toml`:

```toml
[[package.metadata.renzora.plugin]]
type = "ParticlesPlugin"   # path from the crate root, e.g. "material::MaterialPlugin"
scope = "Editor"           # optional; "Runtime" (the default) or "Editor"
priority = -100            # optional; default 0, lower installs earlier
```

This is **not** a runtime registry: it is configuration read only by the build
generator (`cargo renzora sync`, `manifest_plugins` in `xtask/src/sync.rs`),
never code the crate compiles, so a crate needs no contract dependency just to
be a plugin. The generator reads every table and writes two committed files,
`crates/renzora_runtime/src/plugins.rs` and
`crates/renzora_editor/src/plugins.rs`, each an ordinary list of
`app.add_plugins(...)` calls, plus the dependency entries. Dropping a crate into
`crates/` with a `[[package.metadata.renzora.plugin]]` table is the whole job.

Because both lists are committed, a plain `cargo build` needs no generator run;
CI checks that regenerating produces no diff, which is what stops a stale list
from shipping. The parser is strict: an unknown key, an unknown scope or a table
without `type` is an error. Keep every module on the `type` path `pub`;
module-level `#[cfg(feature = "x")] pub mod y;` gates on it are detected and
reproduced. The type must implement `Plugin + Default`, and a wrong type name or
a missing `Default` impl is a compile error in the generated `plugins.rs` (not in
the crate's own source), never a silently missing plugin.

Transitional: a single-line `renzora::add!(MyPlugin, Editor);` in source is still
accepted by the generator (the external `renzora add` scaffolder still writes
one), but the manifest table is the documented form. Declaring the same plugin
both ways is reported as a duplicate.

There is no ABI here at all: a named type in a generated list is just a linker
symbol. Deleting the old `inventory` registry also deleted the three dead-strip
workarounds that existed only to keep its constructors alive.

### Native plugins are Bevy plugins shipped as source, built against a staged SDK

A `plugins/<name>/` **directory** holding `src/lib.rs` and a `crate-type =
["dylib"]` manifest. It exports one symbol, `renzora_native_plugin_ctor`
(`fn() -> Box<dyn Plugin>`, written by `renzora::plugin!`), and it links the real
Bevy and the real contract crate — so it takes `&mut World`, calls
`app.add_systems`, and sees the same `Transform` the engine does.

That is sound **only** because of the shared images. `dynamic_linking` is in the
default feature set and pulls two: `bevy_dylib` and `renzora_dylib`, which
holds the contract layers and, under its `ui` feature, the UI framework
(`renzora_ui`). Both are process-global-state problems, not merely
size ones — the contract crate owns the translation table, the Problems and
Console buffers and the asset loader; ember owns the theme palette, the
stylesheet, the UI font scale and the viewport-toolbar lists. A privately linked
copy of either gives a plugin its own set and every one of them then fails
**silently**. The loader declines to load anything at all when
`dynamic_linking` is off, because there is no runtime check available.

It is also **symbol-dispatched, before the image is mapped**: a library is a
plugin only if a byte search of its export table finds
`renzora_native_plugin_ctor`, and anything else is skipped silently. Deciding
after `Library::new` would mean leaking every declined image, because the loader
**never drops a loaded `Library`** — every function pointer a plugin registered
points into that image, a retired system is still *in* the schedule merely
returning early, and dropping the handle has deadlocked in `FreeLibrary` here
before. A reload therefore leaks one image; a restart reclaims it.

- `crates/renzora_native_plugin` — the loader. One pass over `plugins/`,
  rebuilding what is stale and `ManuallyDrop`ping every image.
- `crates/renzora_plugin_build` — the compiler driver. Invokes `rustc` directly,
  not cargo: a plugin is one crate whose dependencies are already compiled, so
  there is no graph to resolve and nothing to get `-C metadata` wrong.
- `xtask/src/sdk.rs` — stages `dist/<platform>/sdk/` on every build. The file
  list comes from `cargo --message-format=json`, **never** a directory scan;
  `deps/` holds many `-C metadata` variants of the same crate and name-matching
  produces a set that looks complete and fails to compile.

**The stamp is a content hash**, recorded beside a built plugin and compared on
load. It has to be: cargo derives a `-C metadata` filename hash from the build
*configuration*, never from source, so an earlier filename-based stamp did not
move when `crates/shared/renzora` changed — and Rust mangles symbols from a crate's
stable id rather than its contents, so nothing downstream caught it either.

**A plugin in a project** (`renzora_plugin_build::project`) differs in three
ways, and each is a rule. The project holds source only: builds go to a per-user
cache, in a folder named after a hash of the source and the engine build, so
never write a build into a project. Nothing in it is compiled or loaded until
the user has trusted that exact source; the answer lives in
`~/.renzora/trusted_plugins.json`, never in the project, and `--project` must not
skip the check. And editor code that changes a file which may be in a plugin
goes through `project::editing` (or `carrying`, for a move or copy), or the
user's own edit makes their plugin untrusted. Plugins load during `App`
assembly, so opening a project that has any restarts the editor with
`--project`.

File > New Plugin copies a folder of `crates/renzora_plugin_build/templates/`.
Each is a plugin that compiles as it stands. After changing one, run
`cargo check-plugins --sdk dist/<platform>/sdk --plugins
crates/renzora_plugin_build/templates --strict`.

Never run `cargo build` inside a native plugin's directory. Its `plugins/`
folder is outside the workspace, so cargo resolves it a fresh Bevy
from crates.io; the result builds, loads, and corrupts the World.

A native plugin's third-party dependencies are ordinary crates it compiles
for itself (`rapier3d`, `sysinfo`, `mlua`). It must not depend on a crate built
on Bevy (avian, bevy_rapier): that crate would bring a second Bevy and corrupt
the World. A `RUSTC_WRAPPER` shim that substituted the engine's own copies of
such crates was tried and removed on 2026-10-24: no plugin needed it, it broke
six that use plain crates, and the `shared.tsv` it read made every SDK staging
walk all of cargo's fingerprints, minutes per build. Bevy-based functionality
belongs in the engine, as a crate.

Rust **scripts** (`crates/renzora_rust_script`) are the same mechanism with a
per-entity convention on top — same driver, same SDK, same loading. See §7.

### `trace_tracy` still stays out of the normal build

Bevy installs its Tracy layer in `LogPlugin` at boot whenever that feature is
compiled in, with no runtime off-switch, so it would arm Tracy (and grow RAM) on
every launch. Tracy is opt-in via the Tracy plugin from the marketplace (frame
marks + diagnostic plots, started on its own Settings toggle); per-system CPU
zones need a dedicated profiling build that re-adds `trace_tracy`.

---

## 4. Versioning & documentation

- **Current dev version: `r1-alpha9`.** From now on, **only edit
  `docs/r1-alpha9/`.** `docs/r1-alpha8/` is released and **frozen** (its frozen
  ABI hash + release commit are recorded in `releases.json` at the repo root):
  do not mirror changes into it, nor into the older frozen `docs/r1-alpha7/`,
  `docs/r1-alpha6/` and `docs/r1-alpha5/`. Top-level non-versioned `docs/*.md` are still fair game.
- **The next version is opened after its predecessor's tag is pushed, not
  before.** `ENGINE_VERSION` is what the release workflow compares against the
  tag to decide whether it is building a release or a nightly, so the constant
  cannot run ahead of the tag — and `docs/_versions.json` must not run ahead of
  the constant. Bump, fork `docs/<next>/` and reset `RELEASE_NOTES.md` in one
  commit *after* the tag. `scripts/check-versions.sh` enforces the agreement.
- **Always update the docs after adding or changing a feature.** Stale docs are
  treated as a bug. If you ship a feature (new scripting function, new inspector
  field, new plugin capability, new editor panel), update the matching page under
  `docs/r1-alpha9/` in the same change.
- Docs are also published at <https://renzora.com/docs>. Pushing `docs/r1-alpha*`
  changes to `main` auto-publishes via `.github/workflows/sync-docs.yml` (rsync
  into the website repo, which redeploys). You do not copy anything by hand.

`docs/r1-alpha9/` sections include: `getting-started`, `setup`, `scripting`,
`api`, `editor`, `editor-dev`, `engine-core`, `rendering`, `extending`,
`exporting`, `packaging`, `multiplayer`, `marketplace`, `platform-api`,
`contributing`.

### Release notes

- **Every new feature and every fix adds its line to `RELEASE_NOTES.md`** at the
  repo root, in the same change that ships it. Treat a missing note exactly like
  a missing docs update: the change is unfinished.
- **Keep it to one short sentence.** What was added, changed or fixed — nothing
  else. No root cause, no measurements, no rationale, no explanation of the
  mechanism. This is a changelog a user skims, not a commit message and not a
  post-mortem; the reasoning belongs in the commit body and the doc-comments,
  where the people who need it will actually look.

  ```markdown
  - fix(editor): the viewport works again after opening a project from the File menu
  - feat(export): a plugin can add its own export capability
  ```

  If a line needs a second sentence, it is usually two changes and should be two
  lines.
- This is not bookkeeping for its own sake. **A nightly publishes every day
  something lands on `main`**, so these notes are the only record of what any
  given nightly actually contains. Reconstructing that afterwards means reading
  the commit range by hand — `r1-alpha7` was 700 commits, and that is the work
  this rule exists to stop repeating.
- **Each change gets its own heading: the date and time it was made**, in
  `YYYY-MM-DD HH:MM`, newest first at the top of the file. Below the timestamped
  sections the file is a history of one section per published nightly:

```markdown
# Renzora Engine `r1-alpha9`

## 2026-09-15 14:32
- feat(editor): what it does, in the commit-subject voice

## 2026-09-15 11:46
- fix(plugin): what broke, and what now happens instead

## r1-alpha9-nightly-06sep26
- ...
```

  Several lines may share a heading when they land together; a change made at a
  different time gets its own. Read the clock, do not guess the time.
- **A nightly's page lists only the lines that are new since the previous
  nightly**, under *Since the last nightly*, with their timestamp headings so it
  says when each landed. `scripts/nightly-notes.sh` works that out by diffing
  the file against the copy at the previous nightly's tag, so there is no manual
  step after a publish. Preview a page with `scripts/nightly-notes.sh
  RELEASE_NOTES.md <(git show <last-nightly-tag>:RELEASE_NOTES.md)`.
- It reads the current file only down to the first `##` heading that does not
  begin with a digit: a hand-added tag heading, or the prose headings of a
  curated release document. Nothing keys on a fixed section name, which is what
  lets the headings carry a date. Adding a tag heading after a nightly is no
  longer needed; old ones are harmless.
- No timestamped section at all is fine: the nightly falls back to the asset
  boilerplate on its own, which is what it published before these notes existed.
- **A major release overwrites the file.** Cutting `r1-alphaN` replaces
  `RELEASE_NOTES.md` with the curated notes for that version — prose, not the
  running list, since the running list has by then done its job. The notes it
  replaced stay published on each nightly's GitHub page, which is the permanent
  copy. Prose headings are not timestamps, so a nightly cut in that window
  correctly finds nothing to report.
- **The first line must name the version being released.** The `setup` job
  refuses to start a release whose `RELEASE_NOTES.md` still names the previous
  one — the failure mode of a hand-written file is a stale one, not a missing
  one. See `docs/<version>/contributing/releases.md`.

---

## 5. Architecture (orientation)

- **The contract is a hierarchy, like Bevy's, in two folders.** `crates/api/`
  holds the contracts, one `renzora_*_api` crate per job; engine crates build on
  these, never on each other. `crates/shared/` holds what hands them out:
  `renzora` and `renzora_sdk` (what plugins import), the shared image
  `renzora_dylib` (the contract layers plus the UI framework, which plugins
  import as `renzora::ui`), plus `renzora_text_mesh`, a shared library; none of
  these is a contract. Every subject is its own layer
  (`renzora_log_api`, `renzora_lang_api`, `renzora_project_api`,
  `renzora_scene_api`, `renzora_viewport_api`, `renzora_crash_api`,
  `renzora_shell_api`, `renzora_editor_api`, `renzora_platform_api`,
  `renzora_diagnostics_api`, `renzora_save_api`, `renzora_bus_api`, `renzora_scripting_api`,
  `renzora_net_api`, `renzora_audio_api`, `renzora_animation_api`,
  `renzora_physics_api`, `renzora_world_api`, `renzora_render_api`,
  `renzora_solari_api`, `renzora_material_api`, `renzora_shader_api`), so an
  edit to one rebuilds only the crates that use it. `crates/shared/renzora` holds
  no code of its own beyond the legacy `add!`: it re-exports the lowest layers
  at the paths plugins have always used (the editor contract under its
  `editor` feature). Only 19 of 175 crates still depend on it. The table of
  what each layer holds is in the architecture doc.
  `renzora_sdk` sits on top and re-exports every layer under the one name
  `renzora`; it is what plugins and Rust scripts get (via `renzora_dylib`, and
  via the lean exporter's repointed dependency), so `renzora::net` still works
  for them. **Engine crates depend on the layers they use, never on
  `renzora_sdk`.** A layer must never depend on `renzora` or `renzora_sdk` (that
  is a cycle waiting to happen), and any crate holding a static must be
  reachable from `renzora_sdk`, so that
  `renzora_dylib` embeds it once. See `docs/r1-alpha9/setup/architecture.md`.
  `renzora` keeps its name because saved scenes carry it in their type paths.
  A new layer goes in `crates/api/`, named `renzora_<job>_api`, and the members
  glob `crates/api/*` picks it up. A layer's proc-macro crate nests inside it
  (`crates/api/renzora_editor_api/macros`, picked up by `crates/api/*/macros`).
- **Plugin declaration:** every in-workspace plugin declares itself with a
  `[[package.metadata.renzora.plugin]]` table (`type`, optional `scope`, optional
  `priority`) in its crate's `Cargo.toml`. This is read at build time by a
  generator that writes the committed `plugins.rs` lists; it emits no `inventory`
  entry and no FFI (§3). See `manifest_plugins` in `xtask/src/sync.rs`.
- **Editor / runtime split.** A plugin's scope is exclusively `Runtime` or
  `Editor` (there is no "both"). Runtime plugins run in the editor viewport AND
  the shipped game; Editor plugins run only when the editor bundle is present.
  A feature needing editor tooling on top of runtime behaviour ships **two**
  plugins. The lean pattern is `renzora_<name>` (runtime, in the binary) +
  `renzora_<name>/editor/` (`renzora_<name>_editor`, linked only by the editor
  bundle).
- **One binary; the editor is a loadable image.** `renzora` (package
  `renzora_app`) is the runtime *and* the editor: it looks for
  `renzora_editor.<dll|so|dylib>` beside itself at startup and installs it if it
  is there. Present → the binary is the editor; absent → the same binary is the
  shipped game, so "remove the editor" is deleting one file. See
  `renzora_runtime::editor_image`.

  It was a second executable for exactly as long as Bevy was statically linked,
  when a loadable editor would have carried its own copy of Bevy and therefore
  its own `World` type. `dynamic_linking` is back on by default, so that
  constraint is gone.

  **A loadable image must have every shared image in its link graph** —
  `renzora_editor` depends on `renzora_dylib` for its side effect only. Without them it embeds a private copy of the contract crate,
  gets its own translation table, Console buffer and theme palette, and every one
  of them fails **silently**: the whole UI renders raw keys (`menu.file`,
  `common.settings`) with nothing logged, because a missing translation is not an
  error. Crates that hold no process-global state may be duplicated freely — a
  `TypeId` comes from a crate's stable id, not from which artifact swallowed it.

  `renzora_editor_app` survives for **wasm only** (`required-features = ["wasm"]`),
  which has no dynamic linking and builds the editor into a second `.wasm`
  bundle.
- **Building also builds the runtime** by design — an editor build always
  produces the runtime too. Don't propose editor-only scoping of a build.

---

## 6. Writing plugins

**Before creating or modifying a plugin, ALWAYS research the plugin API first.**
Read `docs/r1-alpha9/extending/plugins.md` and `xtask/src/sync.rs` (`manifest_plugins`),
and look at an existing in-workspace plugin (`renzora_cloth`, `renzora_oit`)
as a template. Use `renzora add <name>` to scaffold.

Principles (in priority order):

1. **Make plugins as modular as possible.** One plugin = one cohesive feature.
   Prefer a self-contained plugin over wiring a feature deep into the host.
2. **Pick the right of the two kinds.** An optional or third-party feature belongs
   in `plugins/` as a **`dylib` directory shipped as source**, which installs and
   ships independently of the engine. An engine feature belongs in `crates/` as
   an **`rlib` with a `[[package.metadata.renzora.plugin]]` table**, statically linked by the generator (§3).
3. **Refrain from linking crates as much as possible.** Minimize a plugin's
   dependency on other `renzora_*` crates. When a type must cross a crate
   boundary, **move it into the contract** rather than depending on the crate
   that defines it: into `renzora` if it is core vocabulary, or into (or as)
   a subject crate above it if only a few crates use it, re-exported from
   `renzora_sdk` so plugins reach it. This is the established pattern (Solari's
   settings, etc. live in `renzora`, not in their plugin).
4. **Multiple plugin tables per crate are fine** (`renzora_ui` has four), one
   `[[package.metadata.renzora.plugin]]` per plugin. The old one-per-crate rule
   died with the FFI exports.
5. A plugin that mutates files in parallel with others, or that must initialize
   before another, is the rare case — most ordering should use Bevy's own system
   sets, not plugin `priority`.
6. **A native plugin's `[package.metadata.renzora] tags` holds at most 5
   entries.** `renzora publish` rejects a sixth (`at most 5 tags (found 6)`)
   before uploading anything, and the check only runs when the plugin is
   actually published, so nothing catches it while you develop. On 2026-11-29
   `mongodb_plugin` and `mysql_plugin` each carried 6 and failed their first
   publish; it went unnoticed for days because no publish had run since
   2026-11-23 (the engine's `PLUGINS_DISPATCH_TOKEN` could not reach
   renzora/plugins, and the dispatch step's `continue-on-error` kept the
   `plugins` job green). Count the tags whenever you write or edit a plugin's
   manifest.

---

## 7. Extending the scripting API

**The scripting system is statically linked; the interpreter is a plugin.**
`crates/renzora_scripting` owns the hooks, the command vocabulary, the context
and the queue that applies commands to the world. It contains no interpreter: a
language backend is a plugin installed from the marketplace, which calls
`App::add_script_backend` with an impl of `renzora_scripting::ScriptBackend`. So
which language a game can be scripted in is decided by which plugin is present,
not by how the engine was compiled. **Rust is the primary scripting language**
(see below); Rhai is gone.

Scripts live in `<project>/scripts/*.lua`, attach via `ScriptComponent`, and run
through hooks: `on_ready`, `on_update`, `on_rpc`, `on_ui`, `on_draw`,
`on_animation_event`, `on_http`, `on_player_joined`, `on_player_left`. Hooks are
selected by op code across the boundary, so adding a tenth is not an ABI break.

**`.rs` is the exception, and it deliberately bypasses that model.**
`crates/renzora_rust_script` compiles a `<project>/scripts/*.rs` into a native
plugin (§3) and calls it once per frame per entity with `&mut World`. It splits
the two jobs a backend usually does together: `RustScriptBackend` **claims** the
extension so the Scripts component accepts one and the execution loop does not
flag it as broken, and `dispatch` **runs** it from an exclusive system. It
returns no `ScriptCommand`s because there genuinely are none — the whole reason
to write Rust is the `&mut World` no command vocabulary can stand in for. Gated
on play mode exactly like Lua; recompiles on save, off the main thread.

**When writing scripts, refer to the scripting API first**
(`docs/r1-alpha9/scripting/` + `docs/r1-alpha9/gameplay/rust-scripts.md`). The
interpreter itself is not in this repository — see the note on plugins in §3.

**If a script needs a function that doesn't exist yet:**

1. Tell the user the function isn't in the API and explain how to proceed.
2. If feasible, **extend the scripting API** rather than working around it.
3. **Always prefer declaring new script functions from the owning `renzora`
   crate**, via the `ScriptExtension` trait — not by bolting them into the
   interpreter. The trait is now purely declarative: the crate says what a
   function is called and what arguments it takes, and *every* language backend
   builds it. A domain crate therefore links no interpreter at all.

   ```rust
   impl ScriptExtension for MyScriptExtension {
       fn name(&self) -> &str { "combat" }
       fn bindings(&self) -> Vec<Binding> {
           vec![Bind::action("deal_damage", "deal_damage")
               .arg("amount", ParamKind::Float)
               .build()]
       }
   }

   let mut extensions = app.world_mut().get_resource_or_insert_with(
       renzora_scripting::extension::ScriptExtensions::default,
   );
   extensions.register(my_crate::script_extension::MyScriptExtension);
   ```

   See `renzora_animation`, `renzora_physics`, `renzora_navmesh`,
   `renzora_ragdoll`, `renzora_lang` for real examples.
4. **Update `docs/r1-alpha9/` for the new function** (see §4). The function
   list itself, `docs/r1-alpha9/api/script-functions.md`, is generated: give
   the binding a `.doc(...)`, then `cargo renzora dist` and
   `cargo renzora api-docs`. Never edit that page by hand. A name moved or
   added under `renzora::` goes on `api/namespace.md`, whose every path
   `crates/shared/renzora_sdk/tests/namespace.rs` compiles. Every
   `crates/api/renzora_<x>_api` crate has its own page, `api/<x>.md`, with a
   matching `renzora_sdk/tests/api_<x>.rs` that compiles its paths and
   examples: a public item added to a layer goes on its page too.

Core/engine-wide primitives (`set_position`, `play_sound`, `spawn_entity`, the
reflection `set`/`get`/`set_on`, …) live in the language plugin's
`register_api()`. Domain functions belong in that domain crate's declaration.

**Adding a language** is a plugin: implement
`renzora_scripting::ScriptBackend`, install it with
`App::add_script_backend`, and the engine routes to you by file extension.
Several may be registered, and two languages coexist in one project. See
`docs/r1-alpha9/extending/script-backends.md`.

## 8. Code conventions

- **NEVER edit anything in the `bevy/` directory.** It is Bevy's own source,
  pulled from bevyengine/bevy's `main` as a git subtree, and only the project
  maintainer changes it: they decide when Bevy is updated and which patches it
  carries. No edits, no reformatting, no "small fixes", no moved or deleted
  files, no running scripts or tools that write into it. If a task seems to need
  a change in Bevy (a bug, a missing hook, an API that is in the way), stop and
  tell the user what the change would be and why; do not make it. Work around it
  from Renzora's side, or wait for the maintainer.
- **Pulling Bevy means fixing everything Bevy changed, in the same piece of
  work.** When the maintainer asks for the latest Bevy, pull it with
  `git subtree pull --prefix=bevy https://github.com/bevyengine/bevy.git main
  --squash`, then make the whole workspace build and pass again. A broken build
  after the pull is the expected starting point, not a reason to stop or to
  offer to undo it. That covers removed and renamed APIs across `crates/` and
  `vendor/`, a raised `rust-version` (bump both toolchain pins, see §2), new
  lints, and behaviour changes the tests catch. The fixes go on Renzora's side;
  the carried patches inside `bevy/` (the Solari and DLSS ones in memory and in
  the commit log) must still be there afterwards, so check them, and if the
  merge conflicts on one, keep the patch's intent on top of the new upstream
  code. Release notes and docs describe what changed for the user, as for any
  other change.
- **When Bevy removes something, move to what Bevy offers instead; never
  re-create the removed API on Renzora's side.** A port of deleted Bevy code is
  a fork we then carry forever, drifting further from everything around it. Read
  the deprecation note or the removing PR for the intended replacement and
  migrate every caller onto it. Where Bevy offers no one-for-one replacement
  (`RelativeCursorPosition` went with the focus system that wrote it), build the
  missing piece on top of what Bevy does provide (picking's hover state and
  pointer location, plus `ComputedNode`'s own geometry), not as a copy of the
  old system.
- **Everything built on Bevy comes from this repo, never from crates.io.** Bevy
  is `bevy/`; every third-party crate that depends on Bevy (avian, gaussian
  splatting, the XR crates, navigation, ...) lives in `vendor/` and points at
  `bevy/` **by path**. Never add a crates.io dependency on a Bevy crate, or on
  any crate that itself pulls one in: Cargo would build a second Bevy beside
  ours, and two Bevys in one program corrupt the `World`. crates.io is still
  right for everything not built on Bevy (serde, wgpu, image, glam, ...).
  - **Adding a Bevy-based crate:** copy it into `vendor/<name>/`, change its
    Bevy dependency (and any `bevy_*` sub-crate dependency) to the path in
    `bevy/`, add it to the workspace members, then fix whatever does not compile
    against Bevy `main`.
  - **Updating one:** bring in the new upstream version, re-point its Bevy
    dependency if the update changed that line, and fix what breaks.
  - **`crates/` is Renzora's crates only**; third-party code never goes there.
  - `cargo renzora check-bevy` (run before every `cargo renzora` build, and in
    CI) fails if the build graph holds a Bevy crate from anywhere but `bevy/`,
    naming the crate that pulled it in. That means a dependency needs vendoring,
    not that the check needs loosening. It reads `cargo tree`, not `Cargo.lock`:
    the lockfile also lists optional dependencies nobody enables, such as the
    registry `bevy_reflect` behind `rerecast`'s off-by-default feature.

- **Edit source files with the Edit/Write tools — never through the shell.**
  No `python - <<'EOF'` heredocs, no `sed -i`, no `perl -pi`, no "write a patch
  script and run it". Those rewrites are **invisible**: the transcript shows a
  shell command and `ok`, so the change cannot be reviewed as it happens, a
  wrong edit is not caught early, and there is no diff to read. Read the file,
  then `Edit` with a unique `old_string` (or `replace_all` for a repeated
  change); use `Write` for a genuinely new file. If a change feels too fiddly
  for `Edit`, that is a signal it is too large for one step — split it, don't
  reach for a script. Shell remains correct for building, testing, searching,
  inspecting binaries and running probes; the rule is about *mutating source*.
- **Never use an em dash. Anywhere.** Not in code, comments, doc-comments,
  markdown, commit messages, release notes, UI strings, log lines, error text or
  panic messages. This is absolute: there is no context in this repository where
  `—` is the right character, and "it reads better here" is not an exception.
  The same goes for an en dash (`–`) used as punctuation; `-` in identifiers,
  flags and ranges is fine, and `−` in a numeric diff is a minus sign, not
  punctuation.
  Reach for a colon when the second half explains the first, a comma or
  parentheses for an aside, a semicolon for two joined clauses, or a full stop
  and a new sentence. Almost every em dash is one of those four wearing a
  costume, and picking the right one says what the dash left ambiguous.
- **Comment the WHY, not the what.** This codebase's hallmark is doc-comments
  (`//!` module, `///` item) that explain *why* the code is shaped this way, what
  edge case it handles, and what previously went wrong. Match that density and
  voice. Don't add narration that just restates the code.
- **Module layout:** `lib.rs` (module doc + plugin), `systems.rs` (systems),
  and one module per thing the crate builds — `panel.rs`, `graph.rs`,
  `inspector.rs`, `drawer.rs`. Types → systems → helpers.
  **Name a module for what it is, never for what it is not.** Every editor
  crate used to carry a `native.rs` / `native_*.rs`, from when each was a
  bevy_ui port sitting beside an egui original; the originals are gone, so the
  prefix distinguished a module from nothing. Same for a `Native*` type — it is
  a `FoliagePanel`, not a `NativeFoliage`. The one place `native` still means
  something is a `#[cfg(not(target_arch = "wasm32"))]` gate, and that is a
  platform, not a UI toolkit.
- **A file past about 1500 lines wants splitting**, into a directory of modules
  named for the sections it already has — `foo.rs` becomes `foo/mod.rs` plus
  siblings, with a flat `pub use` so every path a caller writes still resolves.
  The exception is worth knowing: a **single exhaustive `match`** over a large
  enum (`renzora_scripting`'s command-apply pass) is long because the compiler is
  proving every variant is handled, and splitting it into per-group functions
  would need a `_ =>` arm in each — turning a compile error into a silent
  runtime one. Length there is the price of the proof, not a defect.
- **Naming:** `PascalCase` types, `snake_case` fns/modules, `SCREAMING_SNAKE`
  consts. Crates are `renzora_<name>`.
- Follow Bevy ECS idioms. Avoid `unwrap()` in production paths. Default rustfmt.
- **Commits:** Conventional style — `feat:`, `fix:`, `docs:`, `refactor:`,
  `security:`, with optional scope, e.g. `feat(plugin): …`. Imperative mood,
  no trailing period.

---

## 9. Best practices (audit summary)

- **Edit files with `Edit`/`Write`, never a shell heredoc or `sed -i`** (§8).
  A change nobody can see in the transcript is a change nobody reviewed.
- **Trust the constraints.** The one-definition contract crate, the content-hash
  plugin stamp, and the frozen-vs-current docs split are all load-bearing.
  Work *with* them.
- **`cargo renzora dist` to build, `cargo check --profile dist` /
  `cargo clippy --profile dist` to iterate, `renzora test` to verify.** Docker is
  for cross-compiling export templates, not for installing the engine on your own
  machine. Building means **`cargo renzora dist`**, never plain `cargo renzora`:
  that one launches the editor, which is the user's to start and not yours to
  take over (§2).
- **Never build the `dev` profile.** Every cargo command takes `--profile dist`;
  a bare one creates a second 300 GB `target/debug/` and a full disk shows up as
  nonsense compile errors in untouched crates, not as a disk error (§2).
- **Put shared types in the contract.** Any type two crates both need must have
  one definition: in `renzora`, or in a subject crate layered above it and
  re-exported from `renzora_sdk` (§5).
- **Two plugins, not one "both" plugin,** when a feature needs editor tooling +
  runtime behaviour.
- **A `dlopen`'d plugin shares the engine's Bevy, or is not loaded at all.**
  In-workspace plugins are statically linked `rlib`s; a native plugin is built
  from source against the staged SDK and gated on `dynamic_linking`, which is the
  same switch that puts the shared images in the build (§3). There is no ABI
  version and no hash to maintain — the stamp is a content hash, and it rebuilds
  rather than negotiates.
- **Docs are part of "done."** A feature without its `docs/r1-alpha9/` update is
  unfinished.
- **Verify before contradicting the user** about working-tree state; check the
  actual files.

---

## 10. Key file map

| Path | What it is |
|---|---|
| `crates/shared/renzora/` | Bottom layer of the contract (`rlib`): shared types/events/components, editor contract. Being split into `_api` layers |
| `crates/api/` | The contract layers, every one named `renzora_<job>_api` (log, lang, project, scene, viewport, crash, shell, editor, platform, diagnostics, save, net, audio, scripting, render, material, world, physics, animation, ...). The table is in `docs/r1-alpha9/setup/architecture.md` |
| `crates/shared/renzora_sdk/` | Top of the contract: every layer re-exported as `renzora`, for plugins and scripts only |
| `xtask/src/sync.rs` | The plugin generator (`cargo renzora sync`); `manifest_plugins` reads every crate's `[[package.metadata.renzora.plugin]]` tables |
| `crates/api/renzora_platform_api/src/native_plugin.rs` | `plugin!` + `NativePluginScope` and the native plugin ABI record (`NATIVE_PLUGIN_ABI_MARKER`, `NATIVE_PLUGIN_ABI_RECORD_LEN`, `native_plugin_abi_record`); re-exported so `renzora::plugin!` works |
| `crates/renzora_runtime/src/plugins.rs`, `crates/renzora_editor/src/plugins.rs` | **Generated + committed.** The static plugin lists the generator writes from the manifest tables; CI fails if regenerating them diffs |
| `crates/renzora_plugin_build/src/project.rs`, `src/templates.rs` | Plugins that belong to a project (trust, build cache) and the New Plugin templates |
| `crates/renzora_native_plugin/` | The plugin loader: one pass over `plugins/<name>/`, the project's before the editor's, rebuilding stale ones and `ManuallyDrop`ping every image. `prebuild.rs` compiles before the `App` exists |
| `crates/renzora_plugin_build/` | The compiler driver — reads `sdk/manifest.json` and invokes `rustc` directly. Shared by the loader and by xtask |
| `crates/shared/renzora_dylib/` | The shared **contract and UI** image (ember is embedded under its `ui` feature). Holds no code of its own; it exists so the process-global statics in `renzora` / `renzora_ui` are singular |
| `crates/renzora_rust_script/` | `.rs` scripts — a native plugin per script, dispatched per entity with `&mut World` |
| `xtask/src/sdk.rs` | Stages the plugin SDK. (`xtask/src/native_plugin.rs` is gone: the first-party plugins left for the marketplace and everything that existed only to build them went with them) |
| `crates/renzora_plugin_build/examples/check_plugins.rs` | Compiles a directory of native plugins against a staged SDK, the way a user's machine builds an installed one. `cargo check-plugins`; every desktop lane runs it over github.com/renzora/plugins |
| `crates/renzora_scripting/` | Scripting system: hooks, the `ScriptCommand` vocabulary, context, declarative `ScriptExtension`, and the `ScriptBackend` trait a language plugin implements |
| `crates/renzora_companion_server/` | **The companion the editor launches by default**: a Bevy-free, egui-based `renzora-companion` binary that runs thumbnails, Rust script builds, the profiler and its render-pass UI. Lightweight (a few MB at rest) and must stay Bevy-free — adding a `bevy` line or a `renzora_*` dependency that pulls one in would quietly weigh a gigabyte again. See `docs/r1-alpha9/editor-dev/companion.md` |
| `crates/renzora_companion/` | The **engine-side** companion: both the editor's host (`CompanionHostPlugin` — starts the companion, routes jobs) and the legacy `renzora --companion` fallback (the engine in companion mode, with Bevy). The fallback is picked only when `renzora-companion` is missing beside the editor, or `RENZORA_COMPANION_SERVER=0` is set. For new companion panels edit `renzora_companion_server`, not this crate |
| `crates/renzora_companion_proto` | The protocol both companions speak + shared job argument types. Bevy-free |
| `bevy/` | **Bevy's own source**, a git subtree of bevyengine/bevy `main`. **Never edit anything in it** (see §8); only the maintainer updates or patches it |
| `vendor/` | **Every third-party crate built on Bevy**, each pointing at `bevy/` by path (see §8). `crates/` is Renzora's own crates only; crates.io supplies only crates that are not built on Bevy |
| `crates/renzora_static_plugins/` | **Generated.** The plugins a lean export compiled into the binary. The checked-in copy is an empty stub; `renzora_export::build::stage_static_plugins` rewrites it inside `target/export-src/`. Editing it by hand changes nothing about an export |
| `crates/renzora_cloth`, `crates/renzora_oit` | In-workspace `rlib` plugin templates (manifest-declared, statically linked) |
| `docker/base/Dockerfile` | Shared base image (rust + Linux deps + LLVM-19); the Rust/Bevy pin |
| `docker/<platform>/Dockerfile` | Per-platform toolchain image, `FROM base` (linux/windows/macos/ios/android/wasm) |
| `docker/build-all.sh` | In-container build orchestrator (run once per platform container) |
| `.github/workflows/docker-image.yml` | Publishes base + each <platform> image to GHCR |
| `docs/r1-alpha9/` | Current docs (edit here); `extending/plugins.md` for the plugin API |
| `.github/workflows/test.yml` | CI: container test + clippy gate |
| `.github/workflows/sync-docs.yml` | Auto-publish docs to renzora.com |
</content>
</invoke>
