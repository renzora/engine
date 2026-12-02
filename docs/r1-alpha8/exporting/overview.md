# Export Overview

Exporting turns your project into a shippable game — the same `renzora` engine binary with the editor bundle removed, plus your packed assets.

## The shipped game is the engine without the editor

Renzora is one binary. The editor is **not** a compile-time build — it ships as a removable cdylib (`renzora_editor.dll` / `librenzora_editor.so` / `.dylib`) that sits **beside the exe**. The runtime shape is decided at launch:

- Bundle present → the binary runs as the **editor**.
- Delete that one file (or pass `--no-editor`) → the **same** binary is your **shipped game**.

So an "export" is really: take the already-built game binary for a target platform, leave out `renzora_editor.*`, and ship it next to your project's assets. There is no separate "game build" of the engine to compile.

> The export scanner only offers **Runtime-scope** plugins from the editor's `plugins/` folder. An Editor-scope plugin is left out entirely, and so is the editor image itself, so the editor can never be accidentally shipped inside a game.

## Exporting from the editor

Export is driven by the editor's `renzora_export` crate (`ExportPlugin`, editor-only). Triggering Export from the editor opens a modal in three columns:

- **Presets** on the left, listed under their platform family (Desktop, Mobile, TV, Web). Each says in words whether it can export as it stands: *Lean build*, *Template installed*, *Template available to download*, or *No template yet*. Press **+** to add one for a platform.
- **Settings** in the middle, in five tabs: **Output** (binary name, export directory, icon, window, console logging, profiling, dedicated server), **Packaging** (packaging mode, runtime template, app bundle, modding, size and compression), **Features** (the lean engine-feature strip), **Plugins**, and **Files** (what goes into the archive). The last three show a count beside their name: features switched on, plugins shipping, files shipping.
- **This build** on the right: a summary of the platform, packaging mode, engine features, plugins, files and output folder, and under it **Before you export**, a list of checks. Each one that is a problem has a button that fixes it: **Download** or **Install from file** for a missing runtime template, **Retry** when GitHub could not be reached, **Choose folder**, **Use lean build**, or **Review** to jump to the tab the problem is on. The footer says which release templates come from.

The **Export** button in the header names its target (*Export Web*). While anything in the checks list blocks the export, the button is grey and carries the number of blocking items; the list and the button use the same checks, so a grey button always has its reason listed beside it.

Packaging modes are picked from option cards rather than radio buttons. The release mode is first and marked **For release**; the copy-based modes are marked **Quick test**. The runtime-template row only appears for modes that use a template, and options appear only where they apply: **Enable modding** is not offered on the web, and **Pack executable with UPX** only for Windows and Linux.

**Enable modding** is off by default. Turned on, it copies the plugin SDK (about 1.5 GB) into the export so players can add their own plugins and Rust scripts; left off, the export carries no `sdk` folder and the game loads only what you shipped.

| Setting | What it controls |
|---|---|
| **Platform** | Target platform (see the table below) |
| **Packaging mode** | Separate files, single self-contained binary, or a **lean** recompiled-from-source single binary |
| **Window mode / size** | Default `Windowed` / `Fullscreen` and resolution (e.g. `1280×720`) |
| **Icon** | Optional icon for the window and (lean mode only) the executable — see [Icons](#icons) |
| **Compression level** | Zstd level used when packing the `.rpak` |
| **Compress binary with UPX** | Pack the shipped executable and libraries with UPX (see [below](#compressing-the-binary-with-upx)) |
| **Console logging** | Whether the shipped build keeps a console/log |
| **Allow profiling** | The game announces itself on your network so the editor's companion can profile it on any device. Only your editor can connect. Leave off for builds you ship. See [The Companion](../editor/companion) |
| **Include server** | Also emit a dedicated-server bundle (desktop only) |
| **Mesh optimization** | Optional simplify / quantize / LOD generation while packing |
| **Plugins** | Which Runtime-scope plugins to include, and whether they ship as files or are linked into the binary |
| **Files** | Exactly which project files go into the `.rpak` — see [What goes in the archive](#what-goes-in-the-archive) |

Pressing **Export** asks one question first: *Save the project before exporting?* The build reads what is on disk, not what is open in the editor, so the prompt offers **Save and export** (the recommended action) or **Export without saving**; Escape, the ×, or a click outside it abandons the export. It appears every time rather than only when a scene is dirty — the question is whether what is on disk is what you want built, and a prompt that only sometimes appears is one you learn to click through without reading.

The actual packing runs on a background thread; the modal polls its progress while open.

## Supported platforms

`renzora_export` produces builds for the targets the cross-compile toolchain can actually build (`docker/build-all.sh`):

| Platform | Output | Devices |
|---|---|---|
| **Windows (x64)** | `.exe` (+ shared libs) | Desktop PCs, laptops |
| **Linux (x64)** | ELF binary (+ shared libs) | Desktop PCs, Steam Deck |
| **macOS (x64)** | binary | Intel Macs |
| **macOS (ARM64)** | binary | Apple Silicon Macs |
| **Android (ARM64)** | `.apk` | Phones, tablets, Quest/Pico |
| **Android (x86_64)** | `.apk` | Android emulators |
| **iOS (ARM64)** | `.ipa` | iPhone, iPad |
| **Web (WASM)** | `.wasm` + `.js` + `game.rpak` + `index.html` | Modern browsers (WebGPU) |

> ⚠️ The export dialog also lists **Fire TV** and **Apple TV (tvOS)** entries, but there is **no working build toolchain** for them today — the Docker image installs no tvOS rustup target and `build-all.sh` has no Fire TV or tvOS lane, so no template is ever produced. Treat both as aspirational, not shippable.

## How assets ship — the `.rpak` archive

Your project's assets are packed into a single **`.rpak`** archive (Renzora's own v2 format): a 32-byte header, a data section of per-entry payloads each stored or Zstd-compressed independently, and a tail index. When the archive is appended to an executable it gains a 16-byte footer so the binary can find its own embedded data.

At launch the runtime's VFS looks for assets in this order:

1. An explicit `--rpak <path>` override
2. A `.rpak` **embedded in the executable**
3. An **adjacent** `<exe-stem>.rpak` beside the binary
4. Platform containers (Android APK asset, iOS app bundle, WASM-injected bytes)
5. The raw filesystem (loose `assets/`)

That ordering is what makes both packaging modes work without any code changes in your game.

## Packaging modes

| Mode | Layout | Use it for |
|---|---|---|
| **Separate files** (`SeparateFiles`) | game binary + a sibling `.rpak` | Development, quick re-packs, web/mobile (where the `.rpak` is injected into the container) |
| **Single binary** (`SingleBinary`) | one self-contained executable (with sibling dylibs) and the `.rpak` appended | Clean desktop distribution, fast to produce |
| **Lean single binary** (`LeanSingleBinary`) | one **statically linked, stripped** executable with the `.rpak` appended — **no** sibling dylibs at all | Lean release builds (see below) |

The first two modes **copy** the already-built dev runtime, so they ship the engine as separate dylibs (`bevy_dylib`, `renzora`, a dynamic `std`) beside the exe — fast to produce, but bloated. The lean mode instead **recompiles** the game from source into a single static file. See the next section.

Per platform, packing produces:

- **Desktop** — the game binary (named after your project) with either a sibling `.rpak` or the `.rpak` appended, no `renzora_editor.*` beside it.
- **Android** — the template `.apk` with the project packed in as `assets/game.rpak`.
- **iOS** — the template `.app` bundle with `game.rpak` injected, re-zipped into an `.ipa`.
- **Web** — a zip containing `renzora-runtime.js`, `renzora-runtime_bg.wasm`, `game.rpak`, and a generated `index.html` that fetches the `.rpak` and starts the runtime. The web offers two packaging modes rather than three — see [Web packaging](#web-packaging).

### Web packaging

The web's Packaging tab offers **Prebuilt template** and **Lean recompile**,
because the other distinction does not exist there: a `.wasm` module has nothing
to append an rpak to, so "separate files" and "single binary" would produce the
same zip.

**Prebuilt template** unzips the web runtime built by `cargo renzora wasm` (or by
CI) and adds your `game.rpak`. It is quick, and it ships the whole engine to
every player — the template was compiled once, for no game in particular.

**Lean recompile** compiles the module for this project, with the capabilities
your game does not use stripped out and the plugins you selected linked in. It
takes the same route as a desktop lean build, and needs no Docker: `wasm32-
unknown-unknown` is another architecture but not another OS, so rustc's own
linker handles it.

Three pieces are fetched for you if you don't have them: the `wasm32-unknown-
unknown` standard library (`rustup target add`), a `wasm-bindgen` CLI matching
the version in the engine's lockfile, and binaryen for `wasm-opt`. The first two
are required; **binaryen is not** — `-Oz` is a size pass, so if it cannot be
downloaded the export still succeeds and simply ships a bundle several times
larger, saying so in the log. A `wasm-opt` already on your `PATH` is preferred
over anything the exporter fetches.

> **Plugins on the web only work in lean mode.** A browser has no `dlopen`, so a
> `plugins/` folder beside the bundle is never read. A lean web export therefore
> always links the selected plugins into the module, whatever the Plugins tab's
> radio says; the template mode ships none, and tells you how many it left out.
> Plugins with a C build (`lua`, `tracy`) or a native-only dependency (`http`)
> cannot cross to the web at all.

## Icons

Pick one on the **Output** tab. It feeds two completely separate places, and it
is worth knowing which, because they do not both work in every packaging mode.

**The window icon** — what the running game shows in its title bar, the taskbar
button and Alt-Tab. The picked image is re-encoded to a 256×256 PNG, packed into
the `.rpak` as `assets/icon.png`, and applied at startup by the runtime. This
works in **every** packaging mode.

**The executable's icon** — what a file manager, a desktop shortcut and the
Windows Properties dialog show for the file itself. This is a Win32 resource
compiled *into* the binary, so it can only be set while the binary is being
built. That makes it **lean mode only**: the two copy-based modes ship a
pre-built template executable that already carries the engine's own icon, and
nothing rewrites it afterwards. A lean export also stamps your project's name
into the ProductName and FileDescription fields, which the copy-based modes leave
reading "Renzora Engine".

> If your game's exe must carry its own icon, use **Lean single binary**.

Any raster format the editor can read is accepted — `png`, `ico`, `jpg`, `jpeg`,
`bmp`, `webp`, `tga`. SVG is not supported. Non-square images are centred on a
transparent square rather than stretched, and the generated `.ico` carries the
full 16/32/48/64/128/256 set so Windows never has to rescale one for you.

## Lean single binary (compiled from source)

The two copy-based modes are great for development but ship the **whole engine** as
separate dynamic libraries next to the exe (a `bevy_dylib`, the `renzora` SDK
dylib, and a dynamically-linked `std`). That sharing is exactly what makes the
dev/editor build fast and keeps the plugin ABI stable — but it bloats a release.

**Lean single binary** mode produces a release build the right way: it
**recompiles your game's `renzora` binary from source**, statically, into one
self-contained file with the `.rpak` embedded — no sibling dylibs.

What it strips/changes versus the copy modes:

- **Static Bevy + static `std`** — `bevy_dylib` and the dynamic `std` are gone;
  everything is linked into the one executable (`--no-default-features --features
  runtime`, which drops the `dynamic_linking` feature).
- **Thin LTO + `opt-level = 2` + symbol strip** (the `dist-lean` cargo
  profile): dead code is eliminated across crates and symbols are stripped.
  Thin rather than fat because fat LTO merges the whole program into one link
  unit, which on a graph this size made the linker fail. It used to build at
  `opt-level = "s"`, but a game built at that level crashed in the renderer's
  shadow pass right after its scene loaded, while `2` (what every editor build
  uses) and `"z"` ran it cleanly. Three of the profile's settings are yours to
  move per export: see [Build-profile knobs](#build-profile-knobs).
- **Engine features you don't use are never compiled** — see
  [Engine features](#engine-features-the-features-tab) below.
- On Windows it also static-links the MSVC runtime (no `VCRUNTIME140.dll`
  dependency), which is safe here precisely because a lean binary has no dynamic
  plugin ABI to preserve.
- **No plugin loader, no script compiler, no live link.** A static binary cannot
  load a plugin or a script library from disk, so it carries neither the loader
  nor the compiler behind them: the plugins you ship and your Rust scripts are
  compiled into it instead. The live link, which only serves a game Play starts,
  is left out too.

### Watching the build in a console

A lean build compiles in a terminal window of its own, so you see cargo as it
shows itself, with colours and the live progress bar. While any export runs, the
export dialog shrinks to a small card showing **Exporting project…** and the step
it is on, with one **Cancel**. When it ends, the card says where the export went
(or why it failed), the export's folder opens in your file manager, and the card
offers **Open folder**, **Back** (to the settings) and **Close**. **Copy log**
copies everything the export printed. The editor viewport pauses while the
export dialog is open, as it does while a game runs, so the build is not
competing with a scene nobody can see under the dialog.

The window closes by itself when the build succeeds and stays open after a
failure, so the errors are still there to read. **Cancel** in the dialog stops
the build either way. Closing the window yourself mid-build fails the export.

- **Windows** opens a console window (in Windows Terminal, if that is your
  default terminal).
- **macOS** opens Terminal. Depending on your Terminal profile, the window may
  stay open after a successful build, marked *Process completed*.
- **Linux** opens `$TERMINAL` if you have set it, otherwise the first of
  `x-terminal-emulator`, `gnome-terminal`, `konsole`, `xfce4-terminal`, `kitty`,
  `alacritty`, `wezterm`, `foot` and `xterm` that is installed. With no desktop
  (an SSH session) or no terminal found, the build runs in the dialog instead and
  the dialog says why.

It is on by default. Turn off **Show the build in a console** under the
packaging mode to build inside the dialog instead, which also shows cargo's
output when the build fails. The choice is saved with the preset.

### It needs a Rust toolchain — installed automatically

Because it compiles, lean mode needs `cargo`. If Rust is already on your `PATH`
it's used directly. If not — e.g. on a canonical editor release where the user has
no Rust — the editor **provisions `rustup` automatically** into a private cache
at `~/.renzora/toolchain` (its own `CARGO_HOME`/`RUSTUP_HOME`, the toolchain
`rust-toolchain.toml` pins, minimal profile). This **never touches your global
environment** or any existing Rust install. The cache is per user, not inside the
editor's folder, so it is reused across exports and across editor updates, and
its crates.io cache comes along with it. The first lean export therefore does a
one-time toolchain download plus a full from-scratch compile, so it takes several
minutes; subsequent ones are incremental.

The first lean export needs an internet connection: for the engine source, for
Rust when it has to be provisioned, and for the crates the engine depends on.
Later exports reuse all three.

### Where a lean build runs

Three shapes, decided by the target:

| Target | Runs | Needs |
|---|---|---|
| Your own platform | native `cargo`, no `--target` | Rust (provisioned if absent) |
| **Web** | native `cargo --target wasm32-unknown-unknown` | Rust + the wasm32 target + `wasm-bindgen` (all provisioned) |
| Another desktop OS | that platform's toolchain container | Docker |

The web is the case worth understanding, because it looks like a cross-build and
is not treated as one. A container is a **cross-linker** — the reason a Windows
host cannot produce a macOS binary is that it has no `ld64` and no Apple SDK.
`wasm32-unknown-unknown` has neither problem: rustc ships the linker and, once
`rustup target add` has run, the standard library. So the web needs `--target`
but no image, and sending it to Docker would mean demanding a container install
for a compile the host can already do.

Every lean build needs the **engine source**, which is what the mode recompiles.
A canonical editor download does not ship it; the Packaging tab offers a
**Download engine source** button when that is what is missing. It installs
into `~/.renzora/src/<version>/` with a note of the release it came from, and
it has to be the source of this exact editor: after you update to a newer
nightly the button comes back, and downloading again replaces the old tree.

### Plugins

Engine plugins (the post-process effects, GI, terrain and the rest) are ordinary
crates linked into the binary, so a lean build simply doesn't compile the ones
you switch off in the Features tab. Nothing special happens at export time.

**Installed plugins** (`plugins/`) are a different mechanism, and a lean export
gives you a choice about them — see
[Plugin linking](#plugin-linking-the-plugins-tab) below.

The whole lean build runs in an **isolated copy** of the engine source (synced
into the gitignored `target/export-src/`), so your dev tree is never touched —
`cargo renzora` and `renzora run` are completely unaffected. The copy is patched
freely (e.g. `renzora` is built rlib-only to dodge the Windows PE 65535-export
cap) because it's disposable; the first export copies the source and the rest are
incremental.

A lean build recompiles the **engine source** the editor was built from — your
project is just assets that ride along in the rpak — so it's available whenever
you run the editor from a source checkout. **Marketplace plugins** ship as source
too, which is what lets a lean export compile them into the binary.

## Plugin linking (the Plugins tab)

Installed plugins can reach the exported game two ways. The **Plugins** tab picks
which, and the plugin checkboxes below it pick *what* either way.

Those checkboxes are pre-ticked from the same project scan the Features tab uses,
so a fresh open lists the plugins your content actually references — a plugin's
components carry its crate name (`renzora_matrix::MatrixSettings`), and the scan
now looks in scripts and markup as well as scenes. A language plugin is ticked
when the project has its script files (`.cs` for C#, `.py` for Python), which the
plugin declares itself, since a scene names a script by its path and never by the
plugin. A plugin nothing references is left unticked rather than shipped by
default; tick it if you load it some way the scan can't see.

A plugin can also ship files of its own with the game, such as C#'s compiled
scripts. They go into its folder, `plugins/<id>/`, in every desktop packaging
mode, and the export log says what each plugin added. A plugin's own switches
(C#'s *Bundle the .NET runtime*) appear below the plugin cards while it is
ticked, and are saved with the preset. See *Shipping with an
exported game* in [Native plugins](../extending/native-plugins.md).

| Mode | What you ship | Works with |
|---|---|---|
| **Ship as files** (default) | A `plugins/` folder beside the executable, one library per plugin, loaded at startup | every packaging mode |
| **Link into the binary** | Nothing — the plugins are compiled into the executable | **Lean single binary** only; forced on the web |

A **Ship as files** export also writes `plugins/engine-stamp.txt`: the build
stamp of the engine it ships. A game has no SDK, so this is how it knows its
own build — every library it finds in `plugins/` carries the stamp it was
compiled against, and one that names any other build is refused at startup
rather than loaded into memory it would corrupt (see
[Staleness and rebuilds](../extending/native-plugins.md#staleness-and-rebuilds)).
The export applies the same test on the way out, from the file and without
opening it: a plugin whose library was built for a different engine than the
one being shipped is left out with a warning, since the game would only refuse
it later with less context. Patch a shipped game as a whole, not just its
executable: the stamp file describes the binaries it was written beside, and a
game whose executable and shared images were replaced without it would check
every plugin against the wrong build.

Neither is more capable than the other: a linked-in plugin registers exactly the
same components, systems, panels and render passes as a loaded one. A plugin is
an ordinary Bevy plugin either way, and the only difference is whether the
binary calls `add_plugins` on a type it linked or on one it read out of a library
at startup.

**Link them in when** you want one file to ship. A lean export is already a
single binary with its assets appended; a `plugins/` folder next to it puts you
back to a directory a player can break by deleting the wrong thing. It also
removes the startup directory scan and the per-plugin load.

**Ship files when** you want the set to stay open after release — mods, DLC
effects, a plugin you patch without reshipping the game — or when you're not
using lean mode.

### Stale plugins

An export copies or compiles each plugin directory exactly as it sits on disk, so
a plugin you never updated ships as it is. Any plugin with a newer version
published carries an amber arrow on its card, and an amber line above the grid
says so before you build.

Nothing is blocked. Shipping a known-good older version is a reasonable thing to
do, and the export is not the place to argue about it. It is said out loud here
because this is the last screen before a build, and the alternative is finding
out from a player. Update them from the marketplace's **Updates** view (see
[Browsing & Installing](/docs/r1-alpha8/marketplace/browsing)) and re-open the
exporter.

### The web has no choice

A browser has no `dlopen`, so a `plugins/` folder beside the bundle is never
read — shipping files there means shipping nothing. A lean web export therefore
links the ticked plugins in whatever this tab says, and the prebuilt-template
mode reports how many it had to leave out rather than dropping them silently.

Some plugins cannot cross at all, and no packaging mode changes that: anything
built on a native audio device, anything that compiles C (`wasm32-unknown-unknown`
has no libc sysroot for it), and anything built on a blocking socket client. Each
says so in its own manifest —

```toml
[package.metadata.renzora]
unsupported-targets = ["wasm32"]
```

— so the Plugins tab names them for the selected platform and the export leaves
them out with a note, rather than failing minutes into the compile. Each entry is
matched as a substring of the Rust target triple, so `"wasm32"` covers
`wasm32-unknown-unknown`. Absent means "builds anywhere", which is true of nearly
every plugin.

Note what `audio` being on that list means in practice: **a web export has no
sound today**, plugin or not — the engine's own audio runtime is compiled out on
wasm as well.

One consequence worth knowing: the host adopts a **linked-in script backend**
exactly as it would a loaded one, so scripting on the web is waiting on a
language backend written in pure Rust rather than on any missing plumbing.

### Why lean only

Linking a plugin in means *compiling* it, and lean mode is the only one that
compiles anything. The other two copy an already-built runtime binary; no amount
of packaging can put new code inside it. If you leave the toggle on **Link into
the binary** and switch packaging to a copy-based mode, the export says so and
ships the plugins as files instead of failing.

### What it needs, and what happens without it

A linked plugin is built from source, so the exporter looks for its crate under
the engine checkout's `plugins/` directory, matched by package name. A plugin
that has no source there — a **marketplace download**, which arrives as a
prebuilt library — is reported in the build log and shipped as a file beside the
binary. Mixing is fine and needs no thought: the game links in what it can and
still reads `plugins/` at startup for the rest.

### What you give up

**Hot reload.** The editor watches `plugins/` and swaps a rebuilt library in
without a restart; there is no file to watch inside a binary and no way to
replace code in a running one. This is why linking in is an export-time choice
and never how the editor itself runs — the editor always loads from files.

### Under the hood

The exporter writes a `renzora_static_plugins` crate into its disposable source
copy: one path dependency per plugin, and one `app.add_plugins(...)` call per
plugin naming the type its `renzora::plugin!` declared. Each plugin's manifest is
patched to build as an `rlib` rather than a `dylib` — a `dylib` cannot be a Rust
dependency — and its engine path dependencies are repointed at the copied
workspace. Editor-scope plugins are not emitted at all: a lean binary is a game,
and an editor plugin compiled into one would run its editor systems there.

## Engine features (the Features tab)

A lean export only compiles the engine your game actually uses. The **Features**
tab lists every strippable subsystem as a checkbox; unticking one removes its
Cargo features from the disposable source copy, so the code is never built rather
than built and dead-stripped. This is the single biggest lever on binary size —
much larger than LTO or symbol stripping.

### The tab opens on what your project actually uses

Every time you open the export dialog it reads the project — the scenes first,
then the scripts, the markup templates and the authored assets — and ticks the
features that content needs. A 2D game opens with the 3D pipeline already off; a
game with no terrain opens with terrain off; the plugin list beside it is
pre-ticked the same way.

It can be exact about this because a `.bsn` scene names every component by its
full Rust path, so `renzora_terrain::data::TerrainData` sitting in a scene is
proof that terrain is used, and its absence from every scene is proof that it
isn't. Subsystems a script can reach without naming a type are matched on the
script API instead: a Lua file calling `play_sound` keeps audio, one calling
`nav_set_destination` keeps navigation.

A few features ride on others or on one component. **IK**, constraints and spring
bones belong to **Skeletal animation**: an IK component in a scene or an IK call in
a script keeps animation on, and a game without either drops both. **Planar
reflections** (mirrors) are their own toggle, kept exactly when a scene has a
`PlanarReflection`.

The scan runs on **every** fresh open, so editing a scene and re-opening the
dialog changes what it offers — saved presets included. A preset stores the
platform, packaging, output path, window settings and plugin choice; the feature
toggles are re-read from the project each time, because a preset's copy of them
is captured automatically when you close or export rather than chosen. (Switching
preset *while the dialog is open* does restore that preset's toggles, which is
the case where you did pick them.)

### Finding a feature, and seeing what you changed

The tab has a search box and three filters: **All**, **Enabled**, and **Changed**.
A row whose switch differs from what the project scan chose carries a small
**changed** tag, and the **Changed** filter shows only those rows. **Reset to
detected** puts every switch back to the scan's answer.

When a feature the scan turned on has been switched off, the **Before you
export** list says how many, and its **Review** button opens this tab on the
**Changed** filter. Each section is a card that folds from its header, with a
switch for the whole section and a count of how many of its features are on.

Outside a lean build none of this applies, and the tab says so at the top with a
**Use lean build** button.

**A camera on its own is not evidence.** Every scene camera carries the effects
the camera preset gives it (bloom, anti-aliasing, a tonemapping curve, contact
shadows), and UI is drawn after all of them. So 3D rendering, 2D sprites, the
post-process stack and the tonemapping tables need something in the world for
the camera to draw: a mesh, a sprite, a 2D node, a model file, a physics body, a
subsystem that draws (terrain, sky, particles, tilemaps), or a script call that
spawns one (`spawn_entity`, `spawn_model`, `spawn_primitive`,
`spawn_scene_instance`). A project whose scenes hold only UI and cameras exports
with all of them off.

**UI built in a Rust script counts.** A scene names UI by its type, but a HUD
spawned from a `.rs` script reaches the same types through the Bevy prelude, so
the scan also looks for what such code writes: a `Node { .. }` literal,
`Text::new(`, `ImageNode`, `TextFont`, `UiRect::`. Any of them keeps the
**Interface** toggle on.

Three things it deliberately won't decide, because "no evidence" isn't the same
as "not used":

- **A project with no scenes**: everything falls back to the engine defaults, so
  a freshly created project doesn't export as an empty shell.
- **World content with no pipeline in evidence** (a script building its level
  from calls the scan can't place) keeps *both* pipelines. A game a few MB
  larger beats a game that can't draw.
- **Which physics world**: the 2D and 3D worlds share their components and
  their script API, so the scene genuinely doesn't record the answer. Physics
  follows the pipeline, which is what the engine does at runtime anyway.

**Which physics engine** is not a scene question, so the scan reads it from
Project Settings > Physics instead. The engine's own Renzora Physics is its own
toggle, **Renzora physics engine**, ticked while any world with physics
simulates with it (the default, and what a project still naming the removed
avian falls back to). A project that picked a plugin's engine for every world
(Rapier, say) exports without it, and that engine's plugin ships with the game
like any installed plugin; tick it in the Plugins list. Turning both physics
toggles off turns Renzora Physics off with them.

Everything is still a toggle. If the scan gets a call wrong for your project —
you spawn a terrain from a script that names nothing, say — untick or tick it and
carry on, and save that as a preset if you want it to stick.

The two kinds of default still apply to whatever the scan can't speak to:

- **Structural subsystems** (localisation, gamepad input, …) default to **on**.
- **Safe leaves** (raytraced lighting, debug gizmos, system diagnostics, editor
  conveniences) default to **off**, because nothing needs them unless you say so.

Three small pieces follow other signals:

- **SVG images** ships only when the project contains an `.svg` or `.svgz` file.
- **Script HTTP** also carries the engine's request pump, so a game that never
  calls `http_get` / `http_post` ships without it.
- The **companion profiler** ships only when **Allow profiling** is on, since
  without the key it bakes in nothing can reach it. So do the per-system timing
  spans it records and the real names of systems and components. Without them
  an error from a system names it `<Enable the debug feature to see the name>`,
  and `RENZORA_SHUFFLE_SEED` is ignored. On a UI-only game this is about 8% of
  the binary.

**Heavy UI widgets** each have a switch of their own under **Interface**. Most
widgets cost tens of KB and always ship, but a few draw with a shader of their
own, which brings a whole render pipeline: 150 to 600 KB each. Each is kept
when the project uses it:

| Switch | Kept when the project has |
|---|---|
| Gauge and knob | `<gauge>`, `<knob>`, `vector="gauge"` (or `arc`, `ring`, `speedometer`, `dial`), or a script calling `gauge(` / `knob(` |
| Charts | `<line_chart>`, `<bar_chart>`, `<sparkline>`, `vector="line"` / `vector="bars"`, or their builders |
| Waveform and audio player | `<waveform>`, `vector="waveform"`, `waveform(` or `audio_player(` |
| Colour picker | `<hsv_picker>` or `hsv_picker(` |
| Curve editor, Gradient editor, Code editor, Timeline, Node graph | their tag or builder in markup or a script |
| Script drawing canvas | a script with `on_draw` (it also keeps the five shapes it draws with) |
| Circle, Arc, Radial progress, Line, Triangle, Polygon, Rectangle, Wedge, Filled triangle | that shape placed in a scene |

A tag whose widget was left out shows *"&lt;tag&gt; is not in this build"* in
the game, and the log names the switch to turn on.

The editor's own themed chrome (top bar, tabs, status bar, panel shaders) never
ships in a game.

> A game that makes any network request also needs `plugins/http` staged beside
> it — the engine carries no HTTP client. See
> [Network backends](../extending/network-backends.md). Leaving it out is how a
> fully offline game drops the TLS stack entirely.

### Sections

The list is grouped so the two rendering pipelines sit next to each other — a
game is usually one or the other, and deciding which half to drop is the main
thing the tab is for:

**3D rendering** · **2D rendering** · **Post-processing** · **Sky & environment** ·
**Simulation** · **Systems & gameplay** · **Interface** · **Assets** ·
**Build & diagnostics**

Each header carries a **checkbox** that turns the whole section on or off at once
— nested children included, since a child is meaningless without its parent.
Clicking the **title** folds the section shut. Unticking 3D rendering and ticking
2D rendering is a complete 2D game in two clicks.

### Three that need the right question asked

Some capabilities look used when they are not, because what a scene records is
not what the game does. These three had been on for every project:

**Picking** is not implied by a HUD. `bevy_ui` inserts `Pickable` and
`PickingInteraction` on every UI node as required components, so a project with a
menu saved hundreds of them into its scenes. What the toggle actually controls is
*world* raycasting, so it now follows a `Pointer<…>` observer or a picking
settings component instead. UI hit-testing is a separate bevy feature that rides
the UI capability and is unaffected.

**Tonemapping lookup tables** follow the curve your scene names. Most of Bevy's
tone curves need no tables at all; only AgX, TonyMcMapface and
BlenderFilmic sample them. If the tables turn out to be wanted after all, the
engine substitutes a table-free curve rather than failing — so the worst case
here is a slightly different picture, not a broken build.

**Translation packs** — about 2.4 MB of `languages/*.toml` compiled in as data —
follow a real `renzora::lang::t(…)` call in your project, or a `languages/`
folder of your own packs beside it. There is no project-level language field to
read: the active language is a *per-user* preference in
`~/.renzora/editor.toml`. Without the packs every `t()` returns its key's own
English text, which is what a build with no packs has always done.

### Nested features

Some entries have children, shown indented. A child is always a strict subset of
its parent, so turning the parent off takes every child with it — leaving, say,
"advanced PBR texture maps" on while 3D rendering is off would pull the whole PBR
pipeline back in and undo the saving. Current groups:

| Parent | Children |
|---|---|
| **3D rendering** | graph materials, glTF loading, morph targets, advanced PBR texture maps, lighting lookup tables |
| **Post-processing** | bloom, auto exposure, SSAO, SSR, SSIL, depth of field, motion blur, distance fog, volumetric fog, lens distortion, order-independent transparency, anti-aliasing |
| **User interface** | Bevy's built-in font, Game UI (markup) |

Turning a parent off switches its children off **in the list**, not just at build
time. So does turning **3D rendering** off, which takes terrain, water, the sky
set, every post-process effect, forward decals and raytraced
lighting with it — all of them are
`bevy_pbr` underneath, so keeping one is not a bigger binary, it is a build that
does not compile. The build has always enforced that; the list now shows it,
instead of leaving twenty green toggles for features about to be dropped.

The cascade only ever switches things **off**. Turning 3D rendering back on
grants permission rather than restoring a guess about what you wanted, so the
subsystems stay off until you tick the ones you need.

**Graph materials** is the biggest of those — about 1 MiB for the `renzora_shader`
node-graph system that compiles `.material` assets into custom PBR shaders. A
game whose meshes all use plain StandardMaterial never touches it, so it's
detected from whether the project contains `.material` files.

### Dependencies between features

A few features need another one and will pull it back in automatically — Cargo
resolves this, so you can't produce a broken combination by unticking things:

- **Game UI** needs both **User interface** and **Scripting**.
- **Script HTTP** needs **Scripting**.
- **3D text** needs **User interface** (its glyph outlines come from Bevy's text
  crate), so switching UI off switches 3D text off too.
- Turning **3D rendering** off also strips the subsystems built on it — terrain,
  water, splines, particles, wind, the sky set and the post-process effects — and
  the world-space UI, which draws a canvas onto a quad in the 3D scene. A
  fullscreen canvas is unaffected; a canvas whose render space is `world` simply
  has nothing to draw onto in a 2D build.
- Turning **Debug gizmos** off (the default) removes the immediate-mode drawing
  API *and* the engine code that calls it, such as the 2D-light selection
  outlines. Nothing a shipped game shows depends on it.

### Build-profile knobs

Three toggles in the **Build & diagnostics** section aren't features at all —
nothing is stripped from the build when they're off. They edit the `dist-lean`
cargo profile for that one export. All three are phrased as the thing you *keep*,
so leaving them ticked reproduces exactly the profile that ships in the repo.

| Toggle | On (default) | Off |
|---|---|---|
| **Panic unwinding** | `panic = "unwind"` | `panic = "abort"` — see below |
| **Loop vectorization** | `opt-level = 2` | `opt-level = "z"` |
| **Parallel code generation** | `codegen-units = 16` | `codegen-units = 1` |

**`opt-level = "z"`** optimises for size first and switches loop vectorization
off. On a test game it took the binary from 120.2 MB to 89.7 MB, but the
trade is speed: hot per-vertex or per-pixel CPU work loses its SIMD widening, and
a size-first inliner keeps more calls out of line. Export once each way and
compare both size and frame time before shipping `z`. The in-between size level,
`"s"`, is not offered: it is the one that crashed.

**`codegen-units = 1`** gives LLVM one module per crate instead of 16, so thin
LTO sees whole crates at once and has fewer duplicated inline copies left to
merge. It's the classic size trick, but it overlaps with what LTO already does
here rather than adding to it, and it removes the parallelism that makes a lean
export take minutes instead of the better part of an hour. Measure before you
pay for it.

### Panic unwinding — the largest single lever

**Panic unwinding** is on by default and is not a subsystem: turning it off
builds with `panic = "abort"`. Measured on a cube-and-light project, that took
the binary from **60.9 MB to 46.7 MB — about 24%**. The saving is much larger
than the unwind tables alone, because dropping unwinding also removes the
landing pads and cleanup glue from the code section and the panic message and
source-location strings from the data section (`.text` −6.9 MB, `.rdata` −6.9 MB,
`.pdata` −1.1 MB).

**It has a real cost.** The engine wraps each script call and each network
request in `catch_unwind`, so that a panicking script or a malformed response is
caught and logged instead of killing the process. With `abort` nothing is caught
— one bad script takes the whole game down. Crash reporting still works, because
the panic hook runs before the abort. Ship it only once you've tested your game's
scripts and plugins.

(This is available to a lean export and not to the dev build for a concrete
reason: the dev build's `renzora` crate is a `dylib`, which links the precompiled
`std`'s unwinding runtime and cannot be mixed with `abort`. The export copy
builds it as an `rlib` only, so the restriction doesn't apply.)

### Compressing the binary with UPX

**Compression → Compress binary with UPX** packs the shipped executable — and,
for the two copy-based modes, the sibling `bevy_dylib` / `renzora` / `std`
libraries and any plugins in `plugins/` — with [UPX](https://upx.github.io/).
Packed files carry a small decompressor stub and unpack themselves into memory at
launch, which cuts what your players download by more than half.

Measured on the engine's own Windows runtime (`dist/windows-x64/renzora.exe`,
already built with the stripped `dist` profile): **187.3 MB → 31.7 MB, an 83%
saving, in 82 seconds.** The packed binary boots normally — it was run headless
with `--server` and came up through the full plugin and scripting startup. Expect
a smaller ratio on a lean binary, which is already LTO'd and stripped of most of
what compresses best, but the same order of win.

Unlike everything else on this page, it is **post-build**: it changes nothing
about what was compiled, so it stacks on top of the feature strip and the profile
knobs, and it is the only size lever that helps the **Separate files** and
**Single binary** modes at all — those ship an already-built runtime that no
cargo setting can reach any more.

What to know before ticking it:

- **It needs `upx` on the machine.** Install it (`scoop install upx`,
  `apt install upx-ucl`, `brew install upx`) or point `RENZORA_UPX` at the
  executable. If it isn't found the export says so in the log and **continues
  uncompressed** — it never fails the export over this.
- **Windows and Linux exports only.** UPX supports Mach-O, but packing
  invalidates the code signature and Gatekeeper refuses the result, so macOS is
  excluded. Android ships a `.so` inside an already-compressed APK, iOS ships a
  static library, and `.wasm` isn't an executable format UPX knows — for the web,
  your server's gzip/brotli is the equivalent lever.
- **It costs a little startup time**, since the whole executable is decompressed
  before `main` runs, and it costs some memory (the unpacked image can't be paged
  from disk the way a normal executable's code is).
- **Some antivirus heuristics distrust packed executables.** Self-extracting
  binaries are a malware idiom as well as a legitimate one, so a packed game is
  more likely to be flagged, especially unsigned. If you ship signed builds or
  have had SmartScreen trouble, leave it off.

The engine's own release artefacts are compressed separately, by
`renzora upx [dist/<platform>]`, which uses the much slower `--brute`. An export
uses `--best --lzma`: within a few percent of brute force for a fraction of the
time, which matters when the input is a 50–200 MB game and someone is waiting.

### Where the size actually goes

Worth knowing before hunting for savings, measured on that same project:

| Section | Size | Share |
|---|---|---|
| `.text` (code) | 38.9 MiB | 64% |
| `.rdata` (read-only data) | 18.3 MiB | 30% |
| `.pdata` (unwind tables) | 2.3 MiB | 4% |
| everything else | 1.4 MiB | 2% |

**Roughly a third of the binary is data, not code** — embedded lookup tables
(the blue-noise texture alone is 1.57 MiB), shader source, and reflection type
information. That is why the LUT capabilities and `panic = "abort"` pay off out
of proportion to how small they look.

On the code side the largest crates are `bevy_pbr` (3.3 MiB), `std` (2.8),
`bevy_ecs` (2.6), `bevy_reflect` (2.2) and `naga` (2.1, the shader compiler wgpu
needs at runtime). Those are the engine itself; a 3D game needs them, so there is
no large saving left in code beyond switching off subsystems you don't use.

### What "User interface" off actually removes

Worth calling out because it's the largest single saving available: unticking it
drops `bevy_ui`, `bevy_ui_render`, `bevy_ui_widgets`, `bevy_text` and the
`renzora_ember` widget framework — and with `bevy_text` goes the entire text
shaping and font stack (parley, swash, harfrust, fontique, skrifa, read-fonts),
several MB that a game drawing no text has no use for. Only do it for a game with
genuinely no on-screen text or UI.

## Where templates come from

For your **current desktop platform**, no download is needed — the editor's own binary *is* the game template, so export just copies what's already in `dist/<platform>/`.

For platforms you have **not built locally**, the editor can fetch a prebuilt runtime template from the engine's GitHub releases (`renzora/engine`) and cache it. Alternatively, build every target yourself with the container (see below).

### Building the templates yourself

Cross-platform templates are built with `renzora build [platforms...]` (inside the engine's Docker image), which writes **arch-suffixed** output directories into `dist/`. Windows lands a flat exe; macOS/Linux wrap the binary in a `.app` / AppImage `.AppDir`; web and mobile drop their artifact directly in the platform dir:

```bash
renzora build windows linux wasm android ios
```

| Token | Output directory |
|---|---|
| `windows` | `dist/windows-x64/` |
| `linux` | `dist/linux-x64/` |
| `macos` (= `macos-x64` + `macos-arm64`) | `dist/macos-x64/`, `dist/macos-arm64/` |
| `wasm` | `dist/web-wasm32/` |
| `android` (= `android-arm64` + `android-x86`) | `dist/android-arm64/`, `dist/android-x86/` |
| `ios` | `dist/ios-arm64/` |

> macOS lanes build only when osxcross is present; the Android and iOS lanes are best-effort (a failure there does not fail the whole build). See [Exporting to Other Platforms](cross-platform.md) for the three ways to get a template, and [Cross-Compilation](../packaging/cross-compilation.md) for toolchain details.

## Dedicated server export

Enabling **Include server** (desktop only) writes a small server bundle alongside the game export:

- `server.rpak` — the project assets stripped for server use (visual-only assets dropped).
- `server.bat` / `server.sh` — launchers that run the **same game binary** in server mode and point it at `server.rpak`.

There is **no separate server executable** — the dedicated server is the shipped game binary launched with `--server`:

```bash
renzora --server --rpak server.rpak --port 7636 --tick-rate 64 --max-clients 32
```

`--host` instead runs a windowed listen server (client + server in one process). See [Server setup](/docs/r1-alpha8/multiplayer/server-setup) for the full flag list and deployment notes.

> The current networking handshake is insecure (`Authentication::Manual` with a zero key) and the only working transport is native **UDP** — multiplayer exports are LAN/dev-grade today.

**Multiplayer is a strippable feature now.** The `Multiplayer (networking)` toggle
in the Features tab drops the UDP transport, replication, script RPC and both
server startup paths, and the scan turns it off for a project with no replicated
entities and no `rpc` / `net_*` calls in its scripts — which is most single-player
games. It was compiled into every export until this became a toggle. Ticking
**Include dedicated server** turns it back on, since a server with no transport
would be a file that cannot do anything; and a lean binary built without it says
so and starts as an ordinary client if you pass `--server`, rather than looking
like the flag was ignored.

## What goes in the archive

The `.rpak` does not hold your whole project. It holds what the game needs, found
by starting at `project.toml`'s `main_scene` and following every **quoted asset
path** outwards — a scene names its sprites, a sprite names its texture, a
markup template names its images — until nothing new turns up. Rust scripts are
read in place for the same references: they are compiled into the binary rather
than packed, so nothing else would ever have opened them.

That is a good default and it cannot be a complete one. A path a script builds at
runtime — `format!("levels/{n}.bsn")` — is not a literal anywhere, so nothing can
find it. A file the crawl misses is a game that runs and then logs
`Path not found: …` once a frame, which is a poor way to discover it.

### The Files tab

So the **Files** tab shows every file in the project as a folder tree, ticked as
the crawl would pack it, and lets you settle it yourself. The top of the tab says
how many files will ship. Folders tick and untick everything beneath them; a
folder reads as ticked only when all of its files are, and shows how many of its
files ship (`9 / 164`) so a partly shipped folder looks different from an
empty one.

From the moment you open the tab it is **authoritative** — the archive holds what
the list shows and nothing else. That is deliberate: a tab that merely *added* to
an invisible automatic set could not explain what it was going to ship, and could
not be used to leave something out.

- **Select all** / **Select none** for the broad strokes.
- **Reset to detected** goes back to the crawl's answer, re-running it — so it
  also picks up anything you have added since the dialog opened.

The ticks are worked out the first time you open the tab, not when the dialog
opens: it means reading the project, and that is not a cost to pay for a dialog
you opened to change the output path.

The selection is **per session**, not saved into a preset. A file list goes stale
in a way a feature toggle does not — you add and delete files as you work — and a
saved list would quietly stop shipping something you added. Every fresh open
starts from what the project says today.

## Platform notes

### Web (WASM)

The web build is **game-runtime only** — there is no WebAssembly editor. It runs on **WebGPU**, and several native-only subsystems compile to no-ops in the browser:

- **An interpreted language backend that compiles C does not run** on `wasm32`: `wasm32-unknown-unknown` has no libc sysroot for that C to compile against. The obstacle is not `dlopen` — a lean web export links its plugins into the module, and a linked-in language backend registers exactly as a loaded one would. A backend written in pure Rust works on the web today. **Rust scripts work everywhere**, because a lean export compiles them into the binary rather than loading them.
- The DAW and the mixer are editor-only. Audio itself needs a browser backend built against WebAudio: the bundled `renzora_audio_backend` is native, because cpal cannot capture on the web, and it registers nothing on `wasm32`. See [Audio backends](../extending/audio-backends.md).
- Networking is a no-op stub (no native UDP), so multiplayer is unavailable on web.

### Android / iOS

Android and iOS export by injecting your `game.rpak` into a prebuilt template (`.apk` for Android, `.app`/`.ipa` for iOS). The runtime is a thin platform shim around the engine — `renzora-android` produces `libmain.so`; `renzora-ios` produces a `librenzora_ios.a` staticlib. Signing and store submission are handled with the platform's own tooling (a keystore for Android, an Apple Developer account + Xcode/TestFlight for iOS).

## What's next

- [Installation → Working from a checkout](/docs/r1-alpha8/getting-started/installation) — the `renzora` CLI and Docker cross-compile setup behind these builds.
- [Multiplayer → Server setup](/docs/r1-alpha8/multiplayer/server-setup) — running the exported dedicated server.
