//! Lean static build backend — compiles the game's `renzora` binary from source
//! into a single stripped executable (static Bevy + static std, no sibling
//! dylibs), instead of copying the dynamically-linked dev runtime.
//!
//! A project is a separate asset folder, NOT a Rust workspace — so this compiles
//! the **engine source checkout** the editor was built from (located by walking
//! up from the editor's `dist/<platform>/` dir, see [`find_engine_source`]) and
//! the project's assets ride along in the rpak the caller appends. It builds via
//! `--no-default-features --features runtime` so the `dynamic_linking` feature is
//! dropped (see root `Cargo.toml`), under `[profile.dist-lean]`.
//!
//! The one subtlety is `prefer-dynamic`: `.cargo/config.toml` pins it per target
//! to make the *dev* build share one `bevy_dylib`. Cargo takes RUSTFLAGS from a
//! single highest-priority source with no merging, so setting
//! `CARGO_ENCODED_RUSTFLAGS` on the child process makes cargo **ignore** the
//! config rustflags for this one invocation — dropping `prefer-dynamic` without
//! editing any file. The separate `linker` config key is *not* rustflags and
//! survives (so Windows keeps `rust-lld`); on Linux we override it to the
//! near-universal `cc` because a freshly provisioned toolchain may lack the
//! repo's pinned `clang`/`mold`.

use std::collections::HashSet;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::templates::Platform;
use crate::toolchain::Toolchain;

/// Per-host RUSTFLAGS for the lean build, encoded for `CARGO_ENCODED_RUSTFLAGS`
/// (`\x1f`-separated args). An *empty* string still counts as "set", so cargo
/// drops the config's `prefer-dynamic` (and the Linux `mold` link-arg) — exactly
/// what we want for a static binary.
fn encoded_rustflags(platform: Platform) -> String {
    match platform {
        // Static-link the MSVC CRT, exactly as the engine build does. Repeated
        // here rather than inherited because setting CARGO_ENCODED_RUSTFLAGS
        // REPLACES the config's rustflags instead of merging with them, so
        // dropping this line would quietly give a lean Windows export the
        // VCRUNTIME140.dll dependency the engine no longer has.
        Platform::WindowsX64 => ["-C", "target-feature=+crt-static"].join("\u{1f}"),
        // Drop prefer-dynamic (+ mold/rpath) by overriding with no flags.
        _ => String::new(),
    }
}

/// Drop `prefer-dynamic` from the export copy's cargo config, for a build that
/// runs in a container.
///
/// The host path does this with `CARGO_ENCODED_RUSTFLAGS`, which cargo treats as
/// a single highest-priority source and does not merge with any config file.
/// That is exactly what makes it work natively — and exactly why it cannot be
/// used in a container. The toolchain images supply the cross-linker's library
/// search paths *as rustflags*:
///
/// ```toml
/// [target.x86_64-pc-windows-msvc]
/// linker = "lld-link"
/// rustflags = ["-Lnative=/xwin/crt/lib/x86_64", …]
/// ```
///
/// Setting the env var would replace those, and the link would fail on missing
/// system libraries with nothing pointing at the cause. Editing the copy's own
/// config instead leaves cargo free to merge the two files' `rustflags` arrays
/// the way it normally does, so the image's paths survive.
///
/// Only the copy is touched — the dev tree is never edited (see
/// [`sync_export_workspace`]).
fn patch_cross_cargo_config(ws: &Path, progress: &mut dyn FnMut(String)) -> Result<(), String> {
    let path = ws.join(".cargo").join("config.toml");
    let Ok(text) = std::fs::read_to_string(&path) else {
        // No config in the copy is fine: the image's own config then applies
        // unopposed, which is already what we want.
        return Ok(());
    };

    // Line-wise rather than a TOML round-trip: `prefer-dynamic` appears inside
    // `rustflags` arrays whose other entries must survive verbatim, and dropping
    // one array element is the whole edit.
    let mut out = String::with_capacity(text.len());
    let mut removed = 0usize;
    for line in text.lines() {
        if line.contains("prefer-dynamic") {
            removed += 1;
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }

    // No Windows section is appended here any more. It used to add one carrying
    // `+crt-static`, from when that flag was a lean-export special case; the
    // engine now sets it in `.cargo/config.toml` for both Windows triples, so
    // the copy this function is editing already has it and appending a second
    // `[target.x86_64-pc-windows-msvc]` would redefine a table TOML does not
    // allow to be redefined.

    std::fs::write(&path, out)
        .map_err(|e| format!("Could not patch {} for a container build: {e}", path.display()))?;
    progress(format!("Prepared cargo config for a container build ({removed} dynamic-link flags removed)"));
    Ok(())
}

/// The lean binary's filename under `target/dist-lean/`.
fn bin_filename(platform: Platform) -> &'static str {
    match platform {
        // Both Windows arches now that a cross build can produce arm64 — the
        // extension follows the target, not the machine doing the compiling.
        Platform::WindowsX64 | Platform::WindowsArm64 => "renzora.exe",
        // A `[[bin]]` compiled for wasm32 is still a bin — rustc just emits a
        // module instead of an executable. This is the raw one, before
        // `wasm-bindgen` splits it into glue plus `<bundle>_bg.wasm`.
        Platform::WebWasm32 => "renzora.wasm",
        _ => "renzora",
    }
}

/// The cargo feature that selects a platform's runtime shape.
///
/// The web needs `wasm` rather than `runtime` — it turns on `bevy/webgpu` and
/// switches `src/main.rs` to the `#[wasm_bindgen]` `set_rpak`/`start` pair
/// instead of a native `main`. `wasm` itself enables `runtime`, so this is a
/// replacement rather than an addition.
fn runtime_feature(platform: Platform) -> &'static str {
    match platform {
        Platform::WebWasm32 => "wasm",
        _ => "runtime",
    }
}

/// Locate the engine source checkout to compile, by walking up from `start`
/// (the editor's runtime dir, e.g. `<engine>/dist/windows-x64/`).
///
/// A lean build recompiles the engine itself — projects are separate asset
/// folders with no Rust source — so we need the workspace root. We identify it by
/// its signature: a `Cargo.toml` plus a `crates/` dir plus `src/main.rs` (so a
/// sub-crate's `Cargo.toml` can't be mistaken for the root). Returns `None` for a
/// canonical editor release with no source beside it — lean builds there will
/// need the engine source fetched first (future work).
/// The directory the running editor lives in — where a lean build looks for the
/// engine source.
///
/// Deliberately NOT the target platform's runtime directory. That is the
/// *template* dir, and for a cross-platform export it is the per-user download
/// store (`~/.renzora/templates/<version>/<platform>/`), which has no engine
/// source anywhere above it:
///
/// ```text
/// Could not find the engine source to compile
/// (searched up from ~/.renzora/templates/r1-alpha7/linux-x64)
/// ```
///
/// That path was harmless while lean builds were host-only, because the host's
/// template dir *is* `<engine>/dist/<platform>/`. Once a lean build could target
/// another platform it stopped being true — and a lean build never reads the
/// template anyway, since it recompiles the engine from source.
/// Where a plugin's SOURCE lives, for the exporter to compile from.
///
/// Beside the editor, not in the engine checkout. Plugins used to live in the
/// repository's `plugins/`, so `engine_src.join("plugins")` was the same
/// directory and the distinction never came up. They are distributed through the
/// marketplace now and installed into `<editor>/plugins/<id>/`, source and all —
/// which is what a lean export has to compile, and it is also the only copy that
/// exists on a machine that installed the editor rather than cloning it.
///
/// The failure this fixes is quiet in the worst way: the plan finds no source,
/// says so in one line among a hundred compiler lines, and ships every plugin as
/// a loose file — producing a "lean" build that is not lean and a single binary
/// that is not single.
///
/// The project's own plugins come before all of those, as they do in the editor.
/// A caller walking these must pass each folder through [`may_build`].
pub fn plugin_source_roots(project: Option<&Path>) -> Vec<PathBuf> {
    // Every root, nearest first. On macOS a marketplace plugin lives in
    // Application Support because the bundled directory is sealed by the app's
    // code signature — looking only beside the editor would find the plugins
    // that shipped with it and none of the ones the user chose.
    let installed = editor_dir()
        .map(|d| renzora_plugin_build::install::plugin_dirs(&d))
        .unwrap_or_default();
    project
        .map(renzora_plugin_build::project::plugins_dir)
        .into_iter()
        .chain(installed)
        .filter(|d| d.is_dir())
        .collect()
}

/// Whether an export may compile the plugin source in this folder.
///
/// False only for a project's plugin the user has not agreed to run. The editor
/// skipped it, so an installed plugin of the same name is what they have been
/// using and what the export has to find instead; and compiling one runs its
/// build scripts, which is what was not agreed to.
fn may_build(plugin_dir: &Path) -> bool {
    use renzora_plugin_build::project;
    project::project_of(plugin_dir).is_none() || project::TrustStore::load().is_trusted(plugin_dir)
}

/// The directory holding the editor's DATA: `plugins/`, `resources/` and the
/// SDK. (The private Rust toolchain used to live here too, as `.toolchain`; it
/// is per user now, see `toolchain::cache_root`.)
///
/// NOT `current_exe().parent()`, which is what this was. Inside a Linux
/// AppImage that parent is a read-only temporary mount under `/tmp`, holding
/// the squashed copy of the tree and nothing else. Every caller here wants the
/// other thing:
///
///   * `plugin_source_root` and `stage_runtime_native_plugins` read `plugins/`,
///     which is where the MARKETPLACE installs, i.e. beside the bundle. From
///     the mount they saw only whatever was squashed in at build time, so a
///     quick export shipped the plugins we bundled and silently dropped every
///     one the user had installed.
///   * `bundle::icon_bytes` reads `resources/icon.png`, and `xtask`'s wrapper
///     moves binaries and shared libraries into the AppDir but leaves
///     `resources/` outside it.
///
/// `install::root()` is the shared answer: it prefers `$APPIMAGE`, which the
/// AppImage runtime sets to the archive's own path, and falls back to
/// `current_exe().parent()` everywhere else. So this is unchanged on Windows,
/// macOS and a plain Linux tree.
pub fn editor_dir() -> Option<PathBuf> {
    renzora_plugin_build::install::root()
}

/// The NVIDIA DLSS files a DLSS-capable build loads from beside its
/// executable: the two runtime libraries and the licence NVIDIA's terms
/// require to travel with them. Written there by `cargo renzora` (see
/// `xtask/src/dlss.rs`), which is also why their presence beside a build is
/// the sign that it was compiled with DLSS.
pub fn dlss_files(platform: Platform) -> &'static [&'static str] {
    match platform {
        Platform::WindowsX64 => &["nvngx_dlss.dll", "nvngx_dlssd.dll", "DLSS_LICENSE.txt"],
        Platform::LinuxX64 => &[
            "libnvidia-ngx-dlss.so.310.9.16",
            "libnvidia-ngx-dlssd.so.310.9.16",
            "DLSS_LICENSE.txt",
        ],
        _ => &[],
    }
}

/// Whether both DLSS runtime libraries for `platform` are in `dir`. The
/// licence is not asked for: the editor's install keeps it elsewhere.
fn libraries_in(platform: Platform, dir: &Path) -> bool {
    let libs: Vec<_> = dlss_files(platform).iter().filter(|f| !f.ends_with(".txt")).collect();
    !libs.is_empty() && libs.iter().all(|f| dir.join(f).is_file())
}

/// Where an export copies the DLSS libraries from: beside the build when a
/// local `cargo renzora` staged them there, otherwise the editor's install.
pub fn dlss_source_dir(platform: Platform, runtime_dir: &Path) -> Option<PathBuf> {
    if libraries_in(platform, runtime_dir) {
        return Some(runtime_dir.to_path_buf());
    }
    renzora_platform_api::dlss_runtime::install_dir().filter(|d| libraries_in(platform, d))
}

/// Whether an export gets DLSS Ray Reconstruction.
///
/// Only a game that uses Solari has anything for DLSS to do, so a Solari-off
/// export never carries NVIDIA's files. Beyond that it takes a build of the
/// engine that has DLSS, recognised by the libraries `cargo renzora` staged
/// beside it in `runtime_dir`:
///
/// * A copy-based export ships that build's own executable, so the files
///   beside it are all it needs.
/// * A lean export compiles a new executable, which only has DLSS if it is
///   built with the `dlss` feature. That needs the DLSS SDK at compile time
///   (`DLSS_SDK`, as for `cargo renzora`) and a native build: the toolchain
///   containers have no SDK in them.
///
/// The official downloads have DLSS compiled in but ship without NVIDIA's
/// libraries, which the Solari inspector installs under `~/.renzora/dlss/`
/// (see `renzora_platform_api::dlss_runtime`). So a build counts as DLSS-capable either way:
/// libraries beside it, or `dlss_compiled` (the editor's own `DlssSupport`)
/// and the editor's install complete. The template a copy-based export ships
/// is cut from that same build, so the editor's answer is the template's.
pub fn export_has_dlss(
    platform: Platform,
    solari: bool,
    lean: bool,
    runtime_dir: &Path,
    dlss_compiled: bool,
) -> bool {
    if !solari {
        return false;
    }
    let beside = libraries_in(platform, runtime_dir);
    let installed = dlss_compiled
        && renzora_platform_api::dlss_runtime::install_dir().is_some_and(|d| libraries_in(platform, &d));
    if !beside && !installed {
        return false;
    }
    if !lean {
        return true;
    }
    // Both SDKs, or the build fails in `dlss_wgpu`'s build script rather than
    // falling back. The DLSS SDK's version is not re-checked here: the
    // libraries beside the editor are the ones `cargo renzora` accepted.
    let sdk_dir = |var: &str| std::env::var_os(var).is_some_and(|d| Path::new(&d).is_dir());
    // `include/` too: `DLSS_SDK` may name the editor's own install of the
    // runtime libraries (`renzora_platform_api::dlss_runtime::point_env_at_install`), which
    // has no headers to compile against.
    let dlss_headers = std::env::var_os("DLSS_SDK").is_some_and(|d| Path::new(&d).join("include").is_dir());
    !crate::docker::needs_container(platform) && dlss_headers && sdk_dir("VULKAN_SDK")
}

/// The engine source a lean build compiles: the checkout the editor runs from
/// if there is one, otherwise a downloaded copy under `~/.renzora/src/<version>/`.
///
/// The checkout wins deliberately. A contributor's tree is the one they are
/// editing, and silently compiling a downloaded copy instead would produce a
/// binary that did not contain their changes — the kind of wrong that looks like
/// the build system lying.
///
/// The download exists so a canonical editor — binaries, no source — can still
/// do a lean export. It is fetched on demand by
/// [`crate::download::spawn_source_download`]; `None` here means neither is
/// present, which the UI turns into a Download offer rather than a dead end.
pub fn resolve_engine_source() -> Option<PathBuf> {
    if let Some(checkout) = editor_dir().and_then(|d| find_engine_source(&d)) {
        return Some(checkout);
    }
    let downloaded = crate::templates::user_source_dir()?;
    // Verified by the same signature rather than mere existence: a half-extracted
    // or emptied directory would otherwise be handed to cargo, which fails much
    // later and much less clearly.
    (is_engine_source(&downloaded)
        && source_is_this_release(&downloaded, renzora_platform_api::version::release_tag()))
    .then_some(downloaded)
}

/// Whether the downloaded tree at `dir` is the source of the release `tag`
/// names, i.e. of this editor.
///
/// The folder is `~/.renzora/src/<version>`, shared by every nightly of a
/// version, so a tree that is there is not necessarily this editor's: after an
/// update it is still the previous nightly's, and a lean build from it would be
/// a game compiled from older engine code than the editor that saved its scenes.
/// Refusing it brings the Download offer back, and downloading replaces it.
///
/// A tree with no stamp predates stamping (or stopped installing before the
/// stamp, which is written last), so it is never trusted when there is a tag to
/// compare. An editor with no tag of its own is a local build from a checkout,
/// which `resolve_engine_source` has normally already returned; with nothing
/// to compare against, it takes what is there.
fn source_is_this_release(dir: &Path, tag: Option<&str>) -> bool {
    let Some(tag) = tag else { return true };
    crate::templates::read_stamp(dir).is_some_and(|stamp| stamp.tag == tag)
}

/// Does this directory look like the engine workspace root?
///
/// `Cargo.toml` + `crates/` + `src/main.rs` together, so a sub-crate's manifest
/// cannot be mistaken for the root.
fn is_engine_source(dir: &Path) -> bool {
    dir.join("Cargo.toml").is_file()
        && dir.join("crates").is_dir()
        && dir.join("src").join("main.rs").is_file()
}

pub fn find_engine_source(start: &Path) -> Option<PathBuf> {
    let mut dir = Some(start);
    while let Some(d) = dir {
        if d.join("Cargo.toml").is_file()
            && d.join("crates").is_dir()
            && d.join("src").join("main.rs").is_file()
        {
            return Some(d.to_path_buf());
        }
        dir = d.parent();
    }
    None
}

/// Compile a lean static `renzora` binary for `platform` from the engine source
/// at `workspace_dir` (the engine checkout, NOT the project). Returns the path to
/// the freshly built binary; the caller embeds the project's rpak into it.
///
/// `static_plugins` is the set the user chose to compile **into** the binary
/// rather than ship as loose libraries beside it (see [`stage_static_plugins`]).
/// Empty means the caller copies the selected plugins into `plugins/` beside the
/// binary instead, which is the copy-based export's normal arrangement.
///
/// Three build shapes, decided by the platform:
///
/// * **the host** — native `toolchain` cargo, no `--target`.
/// * **the web** — native `toolchain` cargo *with* `--target wasm32-unknown-
///   unknown`. Another architecture, but not another OS: rustc carries the
///   linker and (once `rustup target add` has run) the std, so no container is
///   involved. The caller still has to run the bindgen chain over the result —
///   see [`crate::wasm`].
/// * **another OS** — that platform's toolchain container, which is where the
///   cross-linker and its system libraries live.
#[allow(clippy::too_many_arguments)]
pub fn build_lean(
    workspace_dir: &Path,
    // The project being exported — where its `scripts/*.rs` are read from. Not
    // the engine source, which `workspace_dir` points at.
    project_dir: &Path,
    platform: Platform,
    // `None` only for a container build, which carries its own compiler. The web
    // needs one despite not being the host.
    toolchain: Option<&Toolchain>,
    progress: &mut dyn FnMut(String),
    disabled_bevy_features: &[String],
    disabled_runtime_features: &[String],
    profile: LeanProfile,
    static_plugins: &[StaticPluginSrc],
    // The executable's icon and version-info strings. Compile-time only — see
    // [`stage_branding`].
    branding: &LeanBranding,
    // Compile DLSS in. Decided by the caller with [`export_has_dlss`], which
    // also decides whether the DLSS libraries are shipped beside the result.
    dlss: bool,
    // Run cargo in a terminal window of its own (see [`crate::console`]).
    // Ignored for a container build; falls back to the dialog where no
    // terminal can be opened.
    build_console: bool,
    cancel: &Arc<AtomicBool>,
) -> Result<PathBuf, String> {
    // ── Docker only for another OS; the host builds natively ─────────────────
    //
    // A container is a cross-compiler, and there is nothing to cross-compile for
    // the machine you are sitting at. Native is also faster (no image pull, no
    // bind mount) and needs no Docker install at all — so someone exporting for
    // their own platform never has to have it.
    //
    // **"In a container" and "passes `--target`" are two questions, not one.**
    // They coincided for as long as every lean target was a desktop OS, and the
    // web breaks that: `wasm32-unknown-unknown` needs `--target` (it is not the
    // host arch) but not a container (rustc ships its linker and std). Conflating
    // them sent the web build to Docker, which does not even have an image for
    // it. Keep the two `let`s below distinct.
    //
    // Checked up front, before the workspace sync copies the engine source —
    // that takes long enough to look like the build had already started.
    let in_container = crate::docker::needs_container(platform);
    // `Some` whenever cargo must be told the target explicitly: every container
    // build, plus the web on the host.
    let target_triple: Option<&str> = if in_container || matches!(platform, Platform::WebWasm32) {
        Some(crate::docker::rust_triple(platform).ok_or_else(|| {
            format!("No Rust target for {}", platform.display_name())
        })?)
    } else {
        None
    };
    if in_container {
        if !crate::docker::lean_supported(platform) {
            return Err(format!(
                "No lean build is available for {} — it has no toolchain image.",
                platform.display_name(),
            ));
        }
        match crate::docker::probe() {
            crate::docker::DockerStatus::Ready => {}
            crate::docker::DockerStatus::NotInstalled => {
                return Err(format!(
                    "A lean build for {} is compiled in a container, so it needs Docker. \
                     Install it from {} and try again.",
                    platform.display_name(),
                    crate::docker::INSTALL_URL,
                ));
            }
            crate::docker::DockerStatus::NotRunning(why) => {
                return Err(format!(
                    "Docker is installed but not responding, so the {} build cannot start. \
                     Start Docker Desktop and try again.\n{why}",
                    platform.display_name(),
                ));
            }
        }
    }

    if !workspace_dir.join("Cargo.toml").is_file() {
        return Err(format!(
            "No Cargo.toml at {} — a lean build recompiles the engine, so it needs \
             the engine source checkout.",
            workspace_dir.display()
        ));
    }

    // Build from an ISOLATED COPY of the engine source — never the dev tree, so
    // `cargo renzora` / `renzora run` are completely unaffected. The copy can be
    // patched freely with no restore (it's disposable). It has its own `target/`,
    // so the dev cache and locks are untouched and exports stay incremental
    // across runs.
    let ws = workspace_dir.join("target").join("export-src");
    sync_export_workspace(workspace_dir, &ws, &[], progress)?;
    if in_container {
        patch_cross_cargo_config(&ws, progress)?;
    }
    stage_branding(workspace_dir, &ws, branding, progress)?;
    strip_bevy_features(&ws, disabled_bevy_features, progress)?;
    strip_runtime_features(&ws, disabled_runtime_features, progress)?;
    strip_sdk_layers(&ws, disabled_bevy_features)?;
    patch_lean_profile(&ws, profile, progress)?;
    // The plugins' SOURCE, which is beside the editor rather than in the
    // checkout — `workspace_dir` is the engine repo and has held no `plugins/`
    // since they moved to the marketplace. Empty is not an error here: the plan
    // this stages was resolved from the same root, so an empty root produced an
    // empty plan and there is nothing to stage.
    let mut plugins_roots = plugin_source_roots(Some(project_dir));
    if plugins_roots.is_empty() {
        plugins_roots.push(workspace_dir.join("plugins"));
    }
    stage_static_plugins(&plugins_roots, &ws, static_plugins, progress)?;
    // Scripts see the UI framework exactly when the export keeps it: the
    // Interface feature, not anything a script happens to spell.
    let keeps_ui = !disabled_runtime_features.iter().any(|f| f == "ui");
    let has_scripts = stage_static_scripts(project_dir, &ws, keeps_ui, progress)?;
    let mut features = String::from(runtime_feature(platform));
    if !static_plugins.is_empty() {
        features.push_str(",static_plugins");
    }
    // Only when there is something to link. Turning it on with an empty table
    // would compile the aggregator and the `renzora/static_scripts` variant of
    // `script!` for nothing.
    if has_scripts {
        features.push_str(",static_scripts");
    }
    if dlss {
        progress("DLSS Ray Reconstruction: compiling it in".into());
        features.push_str(",dlss");
    }

    // Native cargo for the host; the toolchain container for anything else. The
    // cargo arguments after this are identical either way — a container build is
    // the same build, run somewhere that has the cross-linker.
    let mut cmd = if in_container {
        let image = crate::docker::image_for(platform)
            .ok_or_else(|| format!("No toolchain image for {}", platform.display_name()))?;
        let image_ref = crate::docker::image_ref(workspace_dir, image).ok_or_else(|| {
            format!(
                "Could not read docker/base/Dockerfile and docker/{image}/Dockerfile under {} \
                 to resolve the toolchain image tag.",
                workspace_dir.display()
            )
        })?;
        progress(format!("Building in {image_ref}"));
        let mut c = crate::docker::build_command(&image_ref, &ws);
        c.arg("cargo");
        c
    } else {
        let tc = toolchain.ok_or(
            "Internal error: a native lean build was started without a Rust toolchain.",
        )?;
        // The web is the one native build that targets another architecture, so
        // it is the one that can be missing its standard library. Done here
        // rather than in the caller because this is where the triple is known.
        if let Some(triple) = target_triple {
            crate::toolchain::ensure_target(tc, &ws, triple, progress)?;
        }
        let mut c = tc.cargo_command();
        c.current_dir(&ws);
        c
    };
    if !in_container {
        cmd.env("CARGO_ENCODED_RUSTFLAGS", encoded_rustflags(platform));
    }
    cmd.args([
            "build",
            "--profile",
            "dist-lean",
            "--bin",
            "renzora",
            "--no-default-features",
        ])
        .arg("--features")
        .arg(&features);
    if let Some(triple) = target_triple {
        // `--target` selects the cross-linker (or, for the web, the wasm
        // backend) and nests the output under the triple — which the binary path
        // below accounts for.
        cmd.args(["--target", triple]);
    }
    if !in_container && matches!(platform, Platform::LinuxX64) {
        // The repo config pins linker=clang + `-fuse-ld=mold`; a provisioned
        // minimal toolchain may have neither. `cc` is present on essentially
        // every Linux dev host.
        cmd.args(["--config", "target.x86_64-unknown-linux-gnu.linker=\"cc\""]);
    }

    // A console of its own, or the dialog's log. Not both: a process writes to
    // a console or to a pipe, and the point of the console is that cargo sees a
    // terminal, which is what gives it colours and the redrawn progress bar.
    // A container build has its own output path, and a machine with no
    // terminal to open falls back to the dialog.
    let built: Result<(), String> = 'build: {
        if build_console && !in_container {
            progress("Building in its own console window. It closes on success and stays open if the build fails.".into());
            match crate::console::run(&cmd, &ws.join("target"), cancel)? {
                crate::console::Finished::Code(0) => break 'build Ok(()),
                crate::console::Finished::Code(code) => {
                    break 'build Err(format!(
                        "Lean build failed (cargo exited with {code}). The compiler's output is in the build console."
                    ))
                }
                crate::console::Finished::Cancelled => break 'build Err(crate::overlay::CANCELLED.into()),
                crate::console::Finished::NoTerminal(why) => {
                    progress(format!("{why} Building here instead."));
                }
            }
        }
        run_piped(cmd, cancel, progress)
    };
    built?;

    // `--target` nests the output under the triple; a plain host build has no
    // `--target` and writes straight into `target/<profile>/`. That follows the
    // flag, not the container, which is why the web (native, but targeted)
    // lands in the nested path too.
    let bin = match target_triple {
        Some(triple) => ws
            .join("target")
            .join(triple)
            .join("dist-lean")
            .join(bin_filename(platform)),
        None => ws.join("target").join("dist-lean").join(bin_filename(platform)),
    };
    if !bin.is_file() {
        return Err(format!(
            "Lean build reported success but the binary is missing at {}",
            bin.display()
        ));
    }
    // A lean binary is linked against the glibc of whatever compiled it, which
    // is this machine or the Docker toolchain, never the editor's AlmaLinux 8
    // release build. Read what it actually asks for and say so when that cuts
    // off systems the editor itself runs on. A warning, not an error: a game
    // meant for one machine, or a studio that only targets new distros, is a
    // fine reason to ship it anyway.
    if matches!(platform, Platform::LinuxX64 | Platform::LinuxArm64) {
        if let Some(needed) = std::fs::read(&bin).ok().and_then(|b| crate::glibc::newest_in(&b)) {
            match crate::glibc::warning(needed, &bin) {
                Some(warning) => progress(warning),
                None => progress(format!(
                    "Runs on Linux with glibc {} or newer, which includes every system the editor runs on",
                    crate::glibc::display(needed)
                )),
            }
        }
    }
    Ok(bin)
}

/// The copy of the engine an Android build of `project_dir` compiles, with its
/// plugins and scripts staged in, and the cargo features that link them.
///
/// Same steps as [`build_lean`] with nothing stripped: a phone build is made to
/// be made again after every script edit, and each different set of features
/// would compile Bevy once more. A copy of its own rather than `export-src`, so
/// a lean export and a Play on the phone can run at the same time without
/// rewriting each other's manifests.
pub(crate) fn prepare_android_workspace(
    engine_dir: &Path,
    project_dir: &Path,
    plugins_roots: &[PathBuf],
    static_plugins: &[StaticPluginSrc],
    progress: &mut dyn FnMut(String),
) -> Result<(PathBuf, String), String> {
    let ws = engine_dir.join("target").join("android-play").join("src");
    sync_export_workspace(engine_dir, &ws, &["renzora_android"], progress)?;
    stage_static_plugins(plugins_roots, &ws, static_plugins, progress)?;
    let mut features = String::from("static_plugins");
    if stage_static_scripts(project_dir, &ws, true, progress)? {
        features.push_str(",static_scripts");
    }
    Ok((ws, features))
}

/// Run `cmd` with its output piped into the dialog: each stderr line becomes a
/// progress line, and the last 60 make the error if cargo fails.
pub(crate) fn run_piped(
    mut cmd: std::process::Command,
    cancel: &Arc<AtomicBool>,
    progress: &mut dyn FnMut(String),
) -> Result<(), String> {
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to start cargo: {e}"))?;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    // Share the child so a watcher thread can kill it on cancel. Only ever held
    // briefly (kill / wait), never across a blocking read, so cancel can't dead-
    // lock against the reaper.
    let child = Arc::new(Mutex::new(child));

    // Watcher: when Cancel is clicked, kill the build. Stops itself once the
    // build is done (the `done` flag the main thread sets after wait()).
    let done = Arc::new(AtomicBool::new(false));
    {
        let cancel = cancel.clone();
        let done = done.clone();
        let child = child.clone();
        std::thread::spawn(move || {
            while !done.load(Ordering::Relaxed) {
                if cancel.load(Ordering::Relaxed) {
                    if let Ok(mut c) = child.lock() {
                        let _ = c.kill();
                    }
                    return;
                }
                std::thread::sleep(Duration::from_millis(150));
            }
        });
    }

    // Drain stdout on a side thread so a full pipe can't deadlock the build;
    // cargo's human progress goes to stderr, which we forward live and keep a
    // tail of for error reporting. On cancel the watcher kills the child, the
    // pipes hit EOF, and this read loop ends.
    if let Some(out) = stdout {
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                let _ = line;
            }
        });
    }

    let mut tail: Vec<String> = Vec::new();
    if let Some(err) = stderr {
        for line in BufReader::new(err).lines().map_while(Result::ok) {
            progress(line.clone());
            tail.push(line);
            if tail.len() > 60 {
                tail.remove(0);
            }
        }
    }

    let status = child
        .lock()
        .unwrap()
        .wait()
        .map_err(|e| format!("Failed waiting for cargo: {e}"))?;
    done.store(true, Ordering::Relaxed);

    if cancel.load(Ordering::Relaxed) {
        return Err(crate::overlay::CANCELLED.into());
    }
    if !status.success() {
        return Err(format!(
            "The build failed (exit code {}):\n{}",
            status.code().map(|c| c.to_string()).unwrap_or_else(|| "signal".into()),
            tail.join("\n")
        ));
    }
    Ok(())
}

/// The icon the root `build.rs` embeds into the executable's resource table.
/// The name is not configurable — `build.rs` hardcodes it — so staging a custom
/// icon means writing this exact file into the export copy.
const ICON_FILE: &str = "icon.ico";

/// The version-info overrides the root `build.rs` reads. See `Branding` there.
const BRANDING_FILE: &str = "export-branding.txt";

/// What the exported executable should *say it is* — the parts of the binary
/// that are decided at compile time and so cannot be patched in afterwards.
///
/// Both fields are `None` for a build that wants the engine's own branding,
/// which is what a developer running a plain lean export of an unnamed project
/// gets. There is deliberately no default project name here: a game called
/// "Renzora Engine" in the Properties dialog is wrong, but so is one called
/// "Untitled", and the caller knows which it has.
#[derive(Default, Clone)]
pub struct LeanBranding {
    /// The author's picked icon file, in any format `crate::icon` can decode.
    pub icon: Option<PathBuf>,
    /// Shown as both ProductName and FileDescription in the Properties dialog.
    pub product_name: Option<String>,
}

/// Put the game's icon and version-info strings in front of the compiler.
///
/// Neither can be applied to a finished binary without rewriting its PE resource
/// section, so both have to be staged *before* cargo runs — which is the whole
/// reason this exists as a separate step rather than a post-processing pass.
/// Falls back to the engine's own `icon.ico` when the project has none, so an
/// export never ends up with a blank icon.
///
/// Everything is written only when the bytes actually differ. `build.rs` declares
/// `rerun-if-changed` on both files, so a blind rewrite would rebuild the root
/// crate and relink a 200 MB binary on every export.
fn stage_branding(
    engine_src: &Path,
    ws: &Path,
    branding: &LeanBranding,
    progress: &mut dyn FnMut(String),
) -> Result<(), String> {
    // An icon that cannot be used is a warning, as it is in the asset step that
    // ran before this: the game gets the engine's icon and the export goes on.
    // It used to fail the whole export here, minutes in, over an image moved
    // out of Downloads after it was picked.
    let icon = branding.icon.as_deref().and_then(|src| {
        progress(format!("Embedding {} in the executable…", src.display()));
        match crate::icon::load_square(src).and_then(|base| crate::icon::to_ico(&base)) {
            Ok(ico) => Some(ico),
            Err(e) => {
                progress(format!("WARN: icon skipped, using the engine's: {e}"));
                None
            }
        }
    });
    match icon {
        Some(ico) => write_bytes_if_changed(&ws.join(ICON_FILE), &ico)?,
        None => {
            // No project icon: mirror the engine's, which is what the copy used
            // to get for free from the root-file sync.
            let engine_icon = engine_src.join(ICON_FILE);
            if let Ok(bytes) = std::fs::read(&engine_icon) {
                write_bytes_if_changed(&ws.join(ICON_FILE), &bytes)?;
            }
        }
    }

    let dest = ws.join(BRANDING_FILE);
    match branding.product_name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) => write_if_changed(
            &dest,
            &format!("product_name={name}\nfile_description={name}\n"),
        )?,
        // Written with no overrides rather than deleted. `build.rs` watches the
        // file only when it exists (an absent watched file makes cargo rebuild
        // the root crate on every run), so the export copy must always have
        // one: a file that came and went would go unnoticed. Overwriting also
        // clears a leftover from an earlier export of a differently named
        // project, which would otherwise brand this one.
        None => write_if_changed(&dest, "# engine branding, no overrides\n")?,
    }
    Ok(())
}

/// Byte-level [`write_if_changed`], for the icon (which is not text).
fn write_bytes_if_changed(path: &Path, content: &[u8]) -> Result<(), String> {
    if std::fs::read(path).is_ok_and(|old| old == content) {
        return Ok(());
    }
    std::fs::write(path, content).map_err(|e| format!("write {}: {e}", path.display()))
}

/// Sync the engine source into an isolated copy that the export build compiles,
/// so the dev tree is NEVER touched (`cargo renzora` / `renzora run` stay
/// pristine). The copy lives under the gitignored `target/` and has its own build
/// cache, so it's both isolated and incremental. Returns the copy's root.
///
/// This is a copy-if-newer mirror (by size + mtime), not a full re-copy: the
/// first export copies everything, later ones only touch changed files. Files
/// and crates removed from the source are removed from the copy too: when they
/// were not, a module turned from `transport.rs` into `transport/mod.rs` left
/// both in the copy, and every later lean export failed with E0761 ("file for
/// module found at both") in a crate nobody had touched since.
///
/// `dest` must be under `engine_src/target`, which the copy skips. `keep` names
/// the cdylib crates this build does compile, which the copy otherwise drops.
fn sync_export_workspace(
    engine_src: &Path,
    dest: &Path,
    keep: &[&str],
    progress: &mut dyn FnMut(String),
) -> Result<(), String> {
    std::fs::create_dir_all(dest)
        .map_err(|e| format!("create export workspace: {e}"))?;
    progress("Syncing engine source into the isolated export workspace…".into());

    // Top-level dirs that are never part of a build. Matched ONLY at the root, so
    // they can't collide with same-named dirs nested inside `crates/` (e.g. a
    // crate's own `docs/`, or the critical `crates/renzora` vs the stray root
    // `renzora/`). `target` also covers `target/export-src` itself, so the sync
    // can't recurse into its own destination.
    //
    // `plugins` holds installed plugins, never part of the engine build: the
    // ones an export links in are staged, with a patched manifest, by
    // `stage_static_plugins`, and a blanket copy here would keep undoing that.
    const TOP_SKIP: &[&str] = &[
        "target", ".git", ".github", ".vscode", ".idea", "dist", "docs",
        "node_modules", "templates", "disabled", "docker", ".claude", ".devcontainer",
        "plugins",
    ];
    // Root FILES `stage_branding` owns outright. Copying the engine's own
    // `icon.ico` in would put the Renzora logo back on the game's executable
    // every time — and because copy-if-newer fires on any size difference, the
    // two would take turns overwriting each other and relink the binary on every
    // single export even when nothing changed.
    const TOP_FILE_SKIP: &[&str] = &[ICON_FILE, BRANDING_FILE];
    // cdylib crates are never linked into the lean binary, so leave them out of
    // the copy entirely.
    let mut drop_plugins = cdylib_crates(engine_src);
    drop_plugins.retain(|name| !keep.contains(&name.as_str()));
    let mut copied = 0usize;
    for entry in std::fs::read_dir(engine_src).map_err(|e| format!("read {}: {e}", engine_src.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name();
        let ft = entry.file_type().map_err(|e| e.to_string())?;
        let s = entry.path();
        let d = dest.join(&name);
        if ft.is_dir() {
            if TOP_SKIP.contains(&name.to_string_lossy().as_ref()) {
                continue;
            }
            std::fs::create_dir_all(&d).map_err(|e| format!("mkdir {}: {e}", d.display()))?;
            if name.to_string_lossy() == "crates" {
                sync_crates(&s, &d, &drop_plugins, &mut copied)?;
            } else {
                sync_dir(&s, &d, &mut copied)?;
            }
        } else if ft.is_file() {
            if TOP_FILE_SKIP.contains(&name.to_string_lossy().as_ref()) {
                continue;
            }
            if should_copy(&s, &d) {
                std::fs::copy(&s, &d).map_err(|e| format!("copy {}: {e}", s.display()))?;
                copied += 1;
            }
        }
    }
    if !drop_plugins.is_empty() {
        progress(format!(
            "Excluding {} unused plugin crate(s) from the copy",
            drop_plugins.len()
        ));
    }
    progress(format!("Export workspace ready ({copied} file(s) updated)"));
    Ok(())
}

/// Sync `crates/`, but skip (and prune from the copy) the cdylib crates — they
/// are never linked into the lean binary, so copying and resolving them is pure
/// waste. Everything else (core rlib crates, vendored crates) syncs normally.
fn sync_crates(
    src: &Path,
    dest: &Path,
    drop_plugins: &HashSet<String>,
    copied: &mut usize,
) -> Result<(), String> {
    // A crate deleted from the source goes from the copy too: `crates/*` is a
    // workspace members glob, so a leftover would still be built.
    prune_removed(src, dest, &["renzora_static_plugins", "renzora_static_scripts"]);
    for entry in std::fs::read_dir(src).map_err(|e| format!("read {}: {e}", src.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        let ft = entry.file_type().map_err(|e| e.to_string())?;
        let s = entry.path();
        let d = dest.join(&name);
        // Wholly written by `stage_static_plugins`. Copying the checked-in stub
        // over the generated version would undo it — and since the two differ in
        // size, the copy-if-newer test would fire on every export and rebuild the
        // aggregator (and relink the binary) whether or not anything changed.
        if name_str == "renzora_static_plugins" {
            continue;
        }
        // The same for the scripts, once there is a crate to keep: a project
        // with no scripts does not write one, and cargo still has to find it.
        // Resetting it recompiled the scripts on every run, changed or not.
        if name_str == "renzora_static_scripts" && d.join("Cargo.toml").is_file() {
            continue;
        }
        if ft.is_dir() && drop_plugins.contains(name_str.as_ref()) {
            // Pruned: ensure it's absent (a prior export with a different plugin
            // selection may have copied it).
            if d.exists() {
                let _ = std::fs::remove_dir_all(&d);
            }
            continue;
        }
        if ft.is_dir() {
            std::fs::create_dir_all(&d).map_err(|e| format!("mkdir {}: {e}", d.display()))?;
            // `stage_static_scripts` writes generated files into this crate
            // after the sync; pruning it would delete and rewrite them on every
            // export and recompile the crate each time.
            if name_str == "renzora_static_scripts" {
                sync_tree(&s, &d, copied, false)?;
            } else {
                sync_dir(&s, &d, copied)?;
            }
        } else if ft.is_file() && should_copy(&s, &d) {
            std::fs::copy(&s, &d).map_err(|e| format!("copy {}: {e}", s.display()))?;
            *copied += 1;
        }
    }
    Ok(())
}

/// Remove from `dest` every entry `src` does not have, except `keep`. Best
/// effort: a file that will not go is left, and the build reports it if it
/// matters.
fn prune_removed(src: &Path, dest: &Path, keep: &[&str]) {
    let Ok(entries) = std::fs::read_dir(dest) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if keep.contains(&name_str.as_ref()) || src.join(&name).exists() {
            continue;
        }
        let path = entry.path();
        let _ = if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
    }
}

/// Names of `crates/` entries that build a cdylib — never in the lean binary's
/// link closure, so the copy skips them. Core runtime subsystems are rlib
/// libraries (no `cdylib` crate-type) and never match. The game's own plugins
/// live in `plugins/`, not here — they either ship as files beside the binary or
/// are linked in via `stage_static_plugins`, which stages them itself.
fn cdylib_crates(engine_src: &Path) -> HashSet<String> {
    let mut drop = HashSet::new();
    let Ok(rd) = std::fs::read_dir(engine_src.join("crates")) else {
        return drop;
    };
    for entry in rd.flatten() {
        if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Ok(text) = std::fs::read_to_string(entry.path().join("Cargo.toml")) {
            if is_cdylib_crate(&text) {
                drop.insert(name);
            }
        }
    }
    drop
}

/// Whether a manifest declares a `cdylib` crate-type, as opposed to an rlib core
/// library or a `dylib`. Nothing in the lean binary's link closure is a cdylib,
/// so these are skipped by the copy. Ignores commented-out lines.
fn is_cdylib_crate(manifest: &str) -> bool {
    manifest.lines().any(|l| {
        let l = l.trim_start();
        l.starts_with("crate-type") && l.contains("cdylib")
    })
}

/// Recursive mirror of `src` → `dest`: copy-if-newer, and whatever `src` no
/// longer has is removed. Inside the tree only build/vcs noise (never source)
/// is skipped, so no needed crate file is missed.
fn sync_dir(src: &Path, dest: &Path, copied: &mut usize) -> Result<(), String> {
    sync_tree(src, dest, copied, true)
}

/// [`sync_dir`], with pruning optional for a tree that also holds generated
/// files the source does not.
fn sync_tree(src: &Path, dest: &Path, copied: &mut usize, prune: bool) -> Result<(), String> {
    const DEEP_SKIP: &[&str] = &["target", ".git"];
    if prune {
        prune_removed(src, dest, DEEP_SKIP);
    }
    for entry in std::fs::read_dir(src).map_err(|e| format!("read {}: {e}", src.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name();
        let ft = entry.file_type().map_err(|e| e.to_string())?;
        let s = entry.path();
        let d = dest.join(&name);
        if ft.is_dir() {
            if DEEP_SKIP.contains(&name.to_string_lossy().as_ref()) {
                continue;
            }
            std::fs::create_dir_all(&d).map_err(|e| format!("mkdir {}: {e}", d.display()))?;
            sync_tree(&s, &d, copied, prune)?;
        } else if ft.is_file() && should_copy(&s, &d) {
            std::fs::copy(&s, &d).map_err(|e| format!("copy {}: {e}", s.display()))?;
            *copied += 1;
        }
    }
    Ok(())
}

/// Whether `src` should be copied over `dest`: missing, different size, or newer.
fn should_copy(src: &Path, dest: &Path) -> bool {
    let (Ok(sm), Ok(dm)) = (std::fs::metadata(src), std::fs::metadata(dest)) else {
        return true;
    };
    if sm.len() != dm.len() {
        return true;
    }
    match (sm.modified(), dm.modified()) {
        (Ok(st), Ok(dt)) => st > dt,
        _ => true,
    }
}

/// Strip `disabled` Bevy features from the export copy's root `Cargo.toml`
/// (the `[workspace.dependencies] bevy` feature list), so the lean binary doesn't
/// compile capabilities the game doesn't use. Safe because it edits the copy, not
/// the dev source. Format-preserving via `toml_edit`. No-op if `disabled` empty.
fn strip_bevy_features(
    copy_root: &Path,
    disabled: &[String],
    progress: &mut dyn FnMut(String),
) -> Result<(), String> {
    if disabled.is_empty() {
        return Ok(());
    }
    let manifest = copy_root.join("Cargo.toml");
    let text = std::fs::read_to_string(&manifest)
        .map_err(|e| format!("read {}: {e}", manifest.display()))?;
    let mut doc: toml_edit::DocumentMut = text
        .parse()
        .map_err(|e| format!("parse {}: {e}", manifest.display()))?;
    let mut removed = 0usize;
    if doc.get("workspace").is_some() {
        removed += trim_bevy_features(doc.get_mut("workspace"), disabled);
    }
    if doc.get("target").is_some() {
        if let Some(target) = doc.get_mut("target").and_then(|t| t.as_table_like_mut()) {
            for (_cfg, item) in target.iter_mut() {
                removed += trim_bevy_features(Some(item), disabled);
            }
        }
    }
    if removed == 0 {
        return Ok(());
    }
    std::fs::write(&manifest, doc.to_string())
        .map_err(|e| format!("write {}: {e}", manifest.display()))?;
    progress(format!("Stripping {removed} unused Bevy feature(s)"));
    Ok(())
}

/// Trim `disabled` from `table`'s `dependencies.bevy.features`, and report how
/// many entries went. A table with no such list is left completely alone.
///
/// # Why there is more than one such table
///
/// `[workspace.dependencies].bevy` holds the main feature list, and
/// `[target.'cfg(not(target_arch = "wasm32"))'.dependencies].bevy` holds a
/// second — the features the web build cannot have, kept apart so the wasm lane
/// simply never turns them on. Trimming only the first meant three capabilities
/// silently did nothing on every desktop export: "Editor/dev conveniences"
/// removed `file_watcher`, `system_clipboard` and `clipboard_image` from the
/// workspace list and the target block put all three straight back, so
/// `bevy_clipboard`, `arboard` and a second copy of the `image` decoder stack
/// shipped in games whose author had explicitly asked for none of it. The four
/// `pbr_*_textures` entries sat the same way under "Advanced PBR texture maps",
/// and `basis-universal` under the image decoders.
///
/// # Why existence is checked with the immutable `get` first
///
/// Because `toml_edit`'s `get_mut` **creates** a missing key. Walking
/// `dependencies.bevy.features` mutably through a target block that has no
/// `bevy` entry does not simply return `None` — it inserts one, and the manifest
/// gains a bare `bevy = {}` that cargo refuses outright:
///
/// ```text
/// dependency (bevy) specified without providing a local path, Git repository,
/// version, or workspace dependency to use
/// ```
///
/// The root manifest has exactly such a block (`cfg(target_arch = "wasm32")`,
/// for the getrandom backends), so the first version of this walk broke every
/// export the moment it shipped. The immutable pre-check is the whole fix.
fn trim_bevy_features(table: Option<&mut toml_edit::Item>, disabled: &[String]) -> usize {
    let Some(table) = table else { return 0 };
    let present = table
        .get("dependencies")
        .and_then(|d| d.get("bevy"))
        .and_then(|b| b.get("features"))
        .and_then(|f| f.as_array())
        .is_some();
    if !present {
        return 0;
    }
    let Some(arr) = table
        .get_mut("dependencies")
        .and_then(|d| d.get_mut("bevy"))
        .and_then(|b| b.get_mut("features"))
        .and_then(|f| f.as_array_mut())
    else {
        return 0;
    };
    let before = arr.len();
    arr.retain(|v| {
        v.as_str()
            .map(|s| !disabled.iter().any(|d| d == s))
            .unwrap_or(true)
    });
    before - arr.len()
}

/// The `[profile.dist-lean]` knobs the export UI can move.
///
/// All three are size-for-something trades that the dev tree deliberately does
/// NOT take (see the profile's notes in the root `Cargo.toml`), so they live
/// here as per-export choices rather than as edits to the checked-in profile.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LeanProfile {
    /// `panic = "abort"` — trades fault isolation for ~24% off the binary.
    pub panic_abort: bool,
    /// `opt-level = "z"` instead of the profile's `2`: size-first, with loop
    /// vectorization off. Not `"s"`, which is skipped entirely because a lean
    /// game built at `"s"` crashed in Bevy's shadow pass (see the profile's notes
    /// in the root `Cargo.toml`).
    pub opt_level_z: bool,
    /// `codegen-units = 1` instead of the release default of 16 — one LLVM
    /// module per crate, so thin LTO has fewer duplicated inline copies to
    /// merge, at a large cost in build time.
    pub codegen_units_one: bool,
}

/// Patch the export copy's `[profile.dist-lean]` to match `opts`.
///
/// `panic = "abort"` is the largest single lever there is — measured 60.9 MB →
/// 46.7 MB on a cube-and-light project, because dropping unwinding removes the
/// landing pads and cleanup glue from `.text` and the panic message/location
/// strings from `.rdata`, not merely the `.pdata` unwind tables. It is only legal
/// because the copy builds `renzora` as `rlib` only (see
/// `sync_export_workspace`); the dev tree's `dylib` would link the precompiled
/// std's `panic_unwind` and refuse to mix strategies.
///
/// Every key is written on every export, never left to whatever the last one
/// set: the copy persists between exports, so a stale `panic = "abort"` or
/// `codegen-units = 1` would silently apply to a later export that had switched
/// the toggle back off. `opt-level` is always written too, `2` or `"z"`: a copy
/// made before the profile moved off `"s"` still says `"s"`, and that is the
/// level that crashed, so leaving the key alone could rebuild it. Absent
/// `codegen-units` correctly means the release default of 16.
fn patch_lean_profile(
    copy_root: &Path,
    opts: LeanProfile,
    progress: &mut dyn FnMut(String),
) -> Result<(), String> {
    let manifest = copy_root.join("Cargo.toml");
    let text = std::fs::read_to_string(&manifest)
        .map_err(|e| format!("read {}: {e}", manifest.display()))?;
    let mut doc: toml_edit::DocumentMut = text
        .parse()
        .map_err(|e| format!("parse {}: {e}", manifest.display()))?;
    let Some(profile) = doc
        .get_mut("profile")
        .and_then(|p| p.get_mut("dist-lean"))
        .and_then(|p| p.as_table_like_mut())
    else {
        return Ok(());
    };

    if opts.panic_abort {
        profile.insert("panic", toml_edit::value("abort"));
    } else {
        profile.remove("panic");
    }
    profile.insert(
        "opt-level",
        if opts.opt_level_z { toml_edit::value("z") } else { toml_edit::value(2i64) },
    );
    if opts.codegen_units_one {
        profile.insert("codegen-units", toml_edit::value(1i64));
    } else {
        profile.remove("codegen-units");
    }

    // Only rewrite when something actually changed: an untouched manifest keeps
    // its mtime, and cargo fingerprints the whole workspace manifest set — a
    // gratuitous write would rebuild every crate on an otherwise no-op export.
    write_if_changed(&manifest, &doc.to_string())?;

    if opts.panic_abort {
        progress("Building with panic = abort (no unwinding)".to_string());
    }
    if opts.opt_level_z {
        progress("Building with opt-level = z (no loop vectorization)".to_string());
    }
    if opts.codegen_units_one {
        progress("Building with codegen-units = 1 (slower, smaller)".to_string());
    }
    Ok(())
}

/// Strip `disabled` subsystem features from the export copy's
/// `renzora_runtime/Cargo.toml` `[features] default`, so a game that doesn't use
/// (e.g.) the sky or post-FX subsystems doesn't compile/register them. Safe: it
/// edits the copy, not the dev source. No-op if `disabled` empty.
fn strip_runtime_features(
    copy_root: &Path,
    disabled: &[String],
    progress: &mut dyn FnMut(String),
) -> Result<(), String> {
    if disabled.is_empty() {
        return Ok(());
    }
    let manifest = copy_root
        .join("crates")
        .join("renzora_runtime")
        .join("Cargo.toml");
    let text = std::fs::read_to_string(&manifest)
        .map_err(|e| format!("read {}: {e}", manifest.display()))?;
    let mut doc: toml_edit::DocumentMut = text
        .parse()
        .map_err(|e| format!("parse {}: {e}", manifest.display()))?;
    let arr = doc
        .get_mut("features")
        .and_then(|f| f.get_mut("default"))
        .and_then(|d| d.as_array_mut());
    let Some(arr) = arr else {
        return Ok(());
    };
    arr.retain(|v| {
        v.as_str()
            .map(|s| !disabled.iter().any(|d| d == s))
            .unwrap_or(true)
    });
    std::fs::write(&manifest, doc.to_string())
        .map_err(|e| format!("write {}: {e}", manifest.display()))?;
    progress(format!("Stripping {} unused subsystem(s)", disabled.len()));
    Ok(())
}

/// The `renzora_sdk` layers that need a Bevy feature, paired with that feature.
///
/// `renzora_sdk` turns these layers on by default, so a plugin or Rust script
/// compiled into an export sees the same `renzora::...` it was written against.
/// A layer whose Bevy feature this export strips cannot compile, so it is taken
/// out of the default too; the plugin using it could not have worked without
/// that Bevy feature anyway, and every other plugin in the build still compiles.
const SDK_LAYER_NEEDS: &[(&str, &str)] = &[("text_mesh", "bevy_text")];

/// Drop the `renzora_sdk` default layers whose Bevy feature this export strips.
///
/// The sdk is only in the build when a plugin or Rust script is compiled in (the
/// exporter repoints their `renzora` at it), but it is edited either way: a copy
/// left defaulting to a stripped layer would fail the moment one is.
fn strip_sdk_layers(
    copy_root: &Path,
    disabled_bevy_features: &[String],
) -> Result<(), String> {
    let drop: Vec<&str> = SDK_LAYER_NEEDS
        .iter()
        .filter(|(_, bevy)| disabled_bevy_features.iter().any(|d| d == bevy))
        .map(|(layer, _)| *layer)
        .collect();
    if drop.is_empty() {
        return Ok(());
    }
    let manifest = copy_root
        .join("crates")
        .join("shared")
        .join("renzora_sdk")
        .join("Cargo.toml");
    let text = std::fs::read_to_string(&manifest)
        .map_err(|e| format!("read {}: {e}", manifest.display()))?;
    let mut doc: toml_edit::DocumentMut = text
        .parse()
        .map_err(|e| format!("parse {}: {e}", manifest.display()))?;
    if let Some(arr) = doc
        .get_mut("features")
        .and_then(|f| f.get_mut("default"))
        .and_then(|d| d.as_array_mut())
    {
        arr.retain(|v| v.as_str().map(|s| !drop.contains(&s)).unwrap_or(true));
    }
    std::fs::write(&manifest, doc.to_string())
        .map_err(|e| format!("write {}: {e}", manifest.display()))
}

// ── Statically-linked plugins ────────────────────────────────────────────────

/// Which mechanism a linked-in plugin belongs to.
/// One plugin to compile into the binary instead of shipping beside it.
///
/// [`resolve_static_plugins`] builds these by pairing what the export UI listed
/// — which comes from scanning built libraries in `dist/<platform>/plugins/` —
/// with the source directory that produced each one, because linking a plugin in
/// means compiling it, not copying it.
#[derive(Debug, Clone)]
pub struct StaticPluginSrc {
    /// The plugin's crate name — the Rust identifier the generated list names,
    /// and what the host logs the plugin as. Underscored, because that is what
    /// rustc sees; see `package` for what cargo is told.
    pub id: String,
    /// The expression the plugin passes to `renzora::plugin!`.
    ///
    /// An expression rather than a type, because `plugin!` takes one: installing
    /// a linked plugin is `app.add_plugins(<crate>::<expr>)`, and there is
    /// nothing else to call.
    pub expr: String,
    /// The `[package] name` as written, which may contain dashes. Cargo resolves
    /// a dependency by this and rustc then substitutes underscores, so the
    /// generated manifest must use it verbatim and the generated code must not.
    pub package: String,
    /// The library stem the export UI keys its selection on. Differs from `id`
    /// on Unix, where the built library is `lib<crate>.so`, so the two are kept
    /// apart: the caller matches its selection on THIS, and a filter written
    /// against `id` would let every linked plugin be copied beside the binary as
    /// well.
    pub library_stem: String,
    /// Its directory under `plugins/`. Usually the same as `id`, but the two are
    /// resolved separately because a package name need not match its folder.
    pub dir: String,
}

/// What a lean build will actually do with the plugins the user ticked.
///
/// Three outcomes rather than one, because "not linked in" splits into cases
/// that deserve different answers and different words.
pub struct StaticPluginPlan {
    /// Compiled into the binary.
    pub linked: Vec<StaticPluginSrc>,
    /// No source in this checkout, so nothing to compile. Shipped as a file
    /// beside the binary instead — which is a perfectly good outcome on desktop,
    /// and the reason this is not an error.
    pub no_source: Vec<String>,
    /// The source IS here, and the plugin says it cannot be built for this
    /// target. Left out entirely: on the web there is no file to fall back to,
    /// and on desktop a plugin that declares itself unbuildable would only fail
    /// the compile a few minutes later.
    pub unsupported: Vec<String>,
    /// Editor-scope plugins. Never compiled into a game, not even as an unused
    /// dependency: an editor plugin is built on the editor contract, which a
    /// lean binary does not have, so merely compiling it fails the export (this
    /// used to link it and skip only its `add_plugins` call). Nor shipped as a
    /// file, since a game would decline to load it.
    pub editor_only: Vec<String>,
}

/// Where a plugin that is about to be compiled into a game uses the editor
/// contract outside its `src/editor.rs`, as `"<file>:<line> uses <name>"`.
///
/// A lean export compiles a plugin with no editor contract, and `plugin!`'s
/// `editor` form leaves out `src/editor.rs` (and an `src/editor/` directory) for
/// exactly that reason. Editor code anywhere else in the plugin then fails the
/// build minutes in, with "no `AppEditorExt` in the root" from a crate the user
/// never wrote, which reads like an engine bug. This finds it before anything
/// compiles, so the export can stop at once and say which plugin and what to
/// move.
///
/// The names come from the editor contract's own source in the tree being
/// compiled (`crates/api/renzora_editor_api`), not from a list kept here, so the
/// check grows with the contract. A text scan, so a first warning rather than a
/// proof: comments are skipped, a name in a string is not, and the compile
/// remains the real enforcement.
pub fn editor_code_outside_editor_module(plugin_dir: &Path, engine_dir: &Path) -> Option<String> {
    let names = editor_contract_names(&engine_dir.join("crates/api/renzora_editor_api"));
    if names.is_empty() {
        return None;
    }
    let src = plugin_dir.join("src");
    let mut files = Vec::new();
    collect_rs_files(&src, &mut files);
    files.sort();
    // `renzora::plugin!` declares the root `editor` module itself, and leaves it
    // out of a game build. A crate root that also declares it would compile the
    // editor half into the game, and beside the editor it is declared twice.
    for root in ["lib.rs"] {
        let Ok(text) = std::fs::read_to_string(src.join(root)) else { continue };
        for (n, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap_or("").trim();
            let decl = code
                .trim_start_matches("pub(crate) ")
                .trim_start_matches("pub ")
                .replace(' ', "");
            if decl.starts_with("modeditor;") || decl.starts_with("modeditor{") {
                return Some(format!(
                    "src/{root}:{} declares `mod editor` itself; `renzora::plugin!` declares it, \
                     and leaves it out of a game build",
                    n + 1
                ));
            }
        }
    }
    for file in files {
        let rel = file.strip_prefix(&src).unwrap_or(&file);
        if rel == Path::new("editor.rs") || rel.starts_with("editor") && rel.components().count() > 1 {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&file) else { continue };
        let text = blank_editor_blocks(&text);
        for (n, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            for word in code.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
                if names.contains(word) {
                    return Some(format!(
                        "src/{}:{} uses {word}",
                        rel.to_string_lossy().replace('\\', "/"),
                        n + 1
                    ));
                }
            }
        }
    }
    None
}

/// `text` with every `editor! { ... }` block (any bracket kind) turned to spaces,
/// newlines kept so line numbers still match the file.
///
/// What is inside one is the plugin's inline editor code, which `renzora::editor!`
/// leaves out of a game build exactly as it does the editor folder, so the scan
/// must not count it. Brackets are matched by counting the opening kind only,
/// which a string or comment holding an unbalanced one could fool; that errs
/// toward a false alarm, which the compile would then settle.
fn blank_editor_blocks(text: &str) -> String {
    let mut out: Vec<char> = text.chars().collect();
    let chars = out.clone();
    let mut i = 0;
    while i + 7 <= chars.len() {
        let at_word_start = i == 0 || !(chars[i - 1].is_alphanumeric() || chars[i - 1] == '_');
        if at_word_start && chars[i..i + 7].iter().collect::<String>() == "editor!" {
            let mut j = i + 7;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            let close = match chars.get(j) {
                Some('{') => '}',
                Some('(') => ')',
                Some('[') => ']',
                _ => {
                    i += 7;
                    continue;
                }
            };
            let open = chars[j];
            let mut depth = 0usize;
            let mut end = j;
            while end < chars.len() {
                if chars[end] == open {
                    depth += 1;
                } else if chars[end] == close {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                end += 1;
            }
            for c in out.iter_mut().take(end.min(chars.len() - 1) + 1).skip(i) {
                if *c != '\n' {
                    *c = ' ';
                }
            }
            i = end + 1;
        } else {
            i += 1;
        }
    }
    out.into_iter().collect()
}

/// The editor contract's public names: its top-level types and traits, its
/// exported field macros, the `AppEditorExt` methods a plugin calls, and the
/// `Inspectable` derive.
fn editor_contract_names(api_dir: &Path) -> std::collections::HashSet<String> {
    let mut names = std::collections::HashSet::new();
    let mut files = Vec::new();
    collect_rs_files(&api_dir.join("src"), &mut files);
    for file in files {
        let Ok(text) = std::fs::read_to_string(&file) else { continue };
        let mut in_ext_trait = false;
        for line in text.lines() {
            let rest = line.trim_start();
            if line.starts_with("pub ") {
                let mut words = line.split_whitespace().skip(1);
                if let (Some("struct" | "enum" | "trait" | "type"), Some(name)) = (words.next(), words.next()) {
                    let name: String = name.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                    if !name.is_empty() {
                        names.insert(name);
                    }
                }
            }
            if let Some(name) = rest.strip_prefix("macro_rules! ") {
                names.insert(name.trim_end_matches(|c: char| !(c.is_alphanumeric() || c == '_')).to_string());
            }
            if line.starts_with("pub trait AppEditorExt") {
                in_ext_trait = true;
            } else if in_ext_trait && line.starts_with('}') {
                in_ext_trait = false;
            } else if in_ext_trait {
                if let Some(after) = rest.strip_prefix("fn ") {
                    let name: String = after.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                    names.insert(name);
                }
            }
        }
    }
    names.insert("Inspectable".to_string());
    names.retain(|n| !n.is_empty());
    names
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rs_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// Pair each wanted plugin id with the source directory that builds it, and drop
/// the ones that cannot be built for `target_triple`.
///
/// # Why a plugin can be unbuildable for a target
///
/// Most of `plugins/` is pure Rust with no dependencies at all and goes
/// anywhere. A few are not: a plugin that compiles C through `cc` has no libc
/// sysroot on wasm32-unknown-unknown, and one built on a socket stack has
/// nothing to build on in a browser.
///
/// Without this filter the export ticks along happily — syncing the workspace,
/// stripping features, compiling for minutes — and then dies inside the
/// GENERATED aggregator with a message about a crate the user never asked about.
///
/// A plugin declares this itself, because the plugin author is the one who
/// knows, in its own `Cargo.toml`:
///
/// ```toml
/// [package.metadata.renzora]
/// unsupported-targets = ["wasm32"]
/// ```
///
/// Each entry is matched as a **substring of the Rust target triple**, so
/// `"wasm32"` covers `wasm32-unknown-unknown` and `"apple-darwin"` would cover
/// both macOS arches. Absent means "builds anywhere", which is true of nearly
/// every plugin and is why the default has to be the permissive one.
pub fn resolve_static_plugins(
    // Directories holding one source directory per plugin — see
    // `plugin_source_roots`. Plural, and in precedence order: a macOS install
    // keeps the plugins that shipped with it inside the signed bundle and the
    // ones the user installed outside it, so there is no single root to name.
    plugins_roots: &[PathBuf],
    wanted: &[(String, bool)],
    // `None` for a host build with no `--target`, which is the host triple by
    // definition; a plugin cannot be unsupported on the platform whose editor is
    // listing it, so nothing is filtered.
    target_triple: Option<&str>,
) -> StaticPluginPlan {
    // Package name → directory, read from the manifests rather than assumed from
    // the folder names: the library a plugin produces is named after its
    // `[package] name` (with dashes underscored), and that is what the scan sees.
    // Underscored package name → (package name as written, directory, buildable,
    // the `plugin!` expression).
    let mut by_package: std::collections::HashMap<String, (String, String, bool, String)> =
        Default::default();
    // Nearest root first, and `or_insert` rather than `insert` so the first one
    // holding a package keeps it — the same precedence the loader applies, so an
    // export links what the editor is running.
    for plugins_root in plugins_roots {
    if let Ok(entries) = std::fs::read_dir(plugins_root) {
        for entry in entries.flatten() {
            if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) || !may_build(&entry.path()) {
                continue;
            }
            let dir = entry.file_name().to_string_lossy().into_owned();
            let Ok(text) = std::fs::read_to_string(entry.path().join("Cargo.toml")) else {
                continue;
            };
            if let Some(name) = package_name(&text) {
                let buildable = match target_triple {
                    Some(triple) => supports_target(&text, triple),
                    None => true,
                };
                // `None` when the directory is not a plugin this can link: not a
                // `dylib` at all, or one declaring a plugin this cannot name —
                // `plugin!(MyPlugin { size: 4 }, Runtime)` is legal and is not a
                // path. Left unlinked and shipped as a file instead, which is
                // what a copy-based export does anyway.
                let expr = declares_dylib(&text)
                    .then(|| native_plugin_expr(&entry.path()))
                    .flatten();
                if let Some(expr) = expr {
                    by_package
                        .entry(name.replace('-', "_"))
                        .or_insert((name, dir, buildable, expr));
                }
            }
        }
    }
    }

    let mut plan = StaticPluginPlan {
        linked: Vec::new(),
        no_source: Vec::new(),
        unsupported: Vec::new(),
        editor_only: Vec::new(),
    };
    for (id, editor_scope) in wanted {
        // Unix libraries are `lib<crate>.so`; the scan keeps the stem verbatim,
        // so strip the prefix before matching a crate name against it.
        let crate_name = id.strip_prefix("lib").unwrap_or(id.as_str());
        if *editor_scope {
            plan.editor_only.push(crate_name.to_string());
            continue;
        }
        match by_package
            .get(id.as_str())
            .or_else(|| by_package.get(crate_name))
        {
            Some((_, _, false, _)) => plan.unsupported.push(crate_name.to_string()),
            Some((package, dir, true, expr)) => plan.linked.push(StaticPluginSrc {
                id: crate_name.to_string(),
                expr: expr.clone(),
                package: package.clone(),
                library_stem: id.clone(),
                dir: dir.clone(),
            }),
            None => plan.no_source.push(id.clone()),
        }
    }
    plan.linked.sort_by(|a, b| a.id.cmp(&b.id));
    plan.unsupported.sort();
    plan.editor_only.sort();
    plan
}

/// Does this manifest declare a `dylib` — a Bevy-linking plugin?
///
/// Checks the quoted `"dylib"`: `"cdylib"` also ends in `dylib`, and matching
/// loosely would claim a directory the driver cannot compile.
fn declares_dylib(manifest: &str) -> bool {
    manifest
        .lines()
        .filter(|l| l.trim_start().starts_with("crate-type"))
        .any(|l| l.contains("\"dylib\""))
}

/// The expression a native plugin passes to `renzora::plugin!`.
///
/// `plugin!` takes an expression rather than a type — `Box::new($plugin)` — so
/// `plugin!(SplinePlugin, Runtime)` names a unit struct's value. Linking one in
/// is `app.add_plugins(spline::SplinePlugin)`, which needs that text prefixed
/// with the crate name, and that is only sound when the expression is a bare
/// identifier.
///
/// Anything else — `MyPlugin::default()`, `MyPlugin { size: 4 }` — returns
/// `None` rather than being pasted after a `::` to produce a syntax error inside
/// generated code the author never wrote. Such a plugin ships as a file instead.
fn native_plugin_expr(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join("src").join("lib.rs")).ok()?;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with("//") {
            continue;
        }
        let Some(rest) = t.split_once("plugin!(").map(|(_, r)| r) else { continue };
        // Only `renzora::plugin!` and a bare `plugin!`, never `__native_plugin_entry!`
        // or another crate's macro that happens to end in the same characters.
        let head = t.split("plugin!(").next().unwrap_or_default().trim_end_matches('!');
        if !(head.is_empty() || head.ends_with("renzora::") || head == "plugin") {
            continue;
        }
        let expr = rest.split([',', ')']).next()?.trim();
        let is_ident = !expr.is_empty()
            && expr.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && expr.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if is_ident {
            return Some(expr.to_string());
        }
    }
    None
}

/// Every plugin under `plugins/` that declares it cannot build for `triple`.
///
/// For the export dialog, which lists plugins before anything is compiled and
/// would otherwise let someone tick one that the build then leaves out. Reading
/// the manifests is a few dozen small file reads, so call it when the selected
/// platform changes — not per frame.
pub fn unsupported_plugins_for(plugins_roots: &[PathBuf], triple: &str) -> Vec<String> {
    let mut out = Vec::new();
    // Every root, and each plugin considered once: a user's copy shadowing a
    // bundled one of the same name must not be listed twice, and the shadowing
    // copy is the one whose manifest decides.
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for entry in plugins_roots
        .iter()
        .flat_map(|r| std::fs::read_dir(r).into_iter().flatten().flatten())
    {
        if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) || !may_build(&entry.path()) {
            continue;
        }
        if !seen.insert(entry.file_name().to_string_lossy().into_owned()) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(entry.path().join("Cargo.toml")) else {
            continue;
        };
        if let Some(name) = package_name(&text) {
            if !supports_target(&text, triple) {
                out.push(name);
            }
        }
    }
    out.sort();
    out
}

/// Whether a plugin manifest allows being built for `triple`.
///
/// Reads `[package.metadata.renzora] unsupported-targets`, a list of substrings
/// matched against the Rust target triple. Anything unparseable or absent means
/// yes: the permissive answer has to be the default, because nearly every plugin
/// builds anywhere and none of them will ever carry this key.
fn supports_target(manifest: &str, triple: &str) -> bool {
    let Ok(doc) = manifest.parse::<toml_edit::DocumentMut>() else {
        return true;
    };
    doc.get("package")
        .and_then(|p| p.get("metadata"))
        .and_then(|m| m.get("renzora"))
        .and_then(|r| r.get("unsupported-targets"))
        .and_then(|t| t.as_array())
        .map(|list| {
            !list
                .iter()
                .filter_map(|v| v.as_str())
                .any(|pat| triple.contains(pat))
        })
        // No key at all: builds anywhere.
        .unwrap_or(true)
}

/// The `[package] name` of a manifest, without pulling in a full parse.
fn package_name(manifest: &str) -> Option<String> {
    manifest
        .lines()
        .find(|l| l.trim_start().starts_with("name = "))
        .and_then(|l| l.split('"').nth(1))
        .map(str::to_string)
}

/// Write the generated `renzora_static_plugins` crate and make each linked
/// plugin buildable as a dependency of it.
///
/// Called on EVERY lean build, including ones linking nothing — the export
/// workspace persists between exports, so a list left over from a previous run
/// would otherwise link plugins the user had since unticked, and the binary
/// would contain code no setting in front of them explained.
///
/// Three edits per plugin, all to the disposable copy:
///
/// 1. **`crate-type` → `rlib`.** A `cdylib` cannot be a Rust dependency; cargo
///    refuses with "found staticlib/cdylib, expected rlib". The cdylib artifact
///    is also pure waste here, so it is replaced rather than appended to.
/// 2. **Drop `[workspace]`.** Each plugin declares itself a workspace root so a
///    standalone `cargo build` in its folder does not inherit the engine's
///    feature unification. As a path dependency that is fatal — cargo reports
///    "multiple workspace roots found in the same workspace" and stops. The root
///    manifest's `exclude = ["plugins"]` keeps them out of the member set anyway,
///    so removing the marker changes nothing except that this now resolves.
/// 3. **Drop `[profile.*]`.** Profiles outside a workspace root are ignored with
///    a warning, and sixty of those warnings buries the build log.
fn stage_static_plugins(
    plugins_roots: &[PathBuf],
    copy_root: &Path,
    plugins: &[StaticPluginSrc],
    progress: &mut dyn FnMut(String),
) -> Result<(), String> {
    let crate_dir = copy_root.join("crates").join("renzora_static_plugins");
    std::fs::create_dir_all(crate_dir.join("src"))
        .map_err(|e| format!("create {}: {e}", crate_dir.display()))?;

    let mut copied = 0usize;
    for p in plugins {
        // The root that actually holds it, searched in the same order
        // `resolve_static_plugins` used — otherwise a plan built from the user's
        // copy could stage the bundled one's source.
        let Some(src) = plugins_roots.iter().map(|r| r.join(&p.dir)).find(|d| d.is_dir() && may_build(d)) else {
            return Err(format!("plugin source for {} is no longer on disk", p.dir));
        };
        let dest = copy_root.join("plugins").join(&p.dir);
        std::fs::create_dir_all(&dest).map_err(|e| format!("mkdir {}: {e}", dest.display()))?;
        // Everything but the manifest, which is written patched below. A plugin
        // that stops being linked leaves its copy behind; nothing references it,
        // and deleting directories a later export may want back is a worse
        // trade than a few hundred KB in a disposable tree.
        sync_dir_except(&src, &dest, "Cargo.toml", &mut copied)?;
        patch_plugin_manifest(&src, &dest.join("Cargo.toml"))?;
    }

    let mut deps = String::new();
    let mut native_calls = String::new();
    for p in plugins {
        deps.push_str(&format!(
            "{name} = {{ path = \"../../plugins/{dir}\" }}\n",
            name = p.package,
            dir = p.dir
        ));
        // A plugin is an ordinary `impl Plugin`, and the only way to install one
        // is to hand `add_plugins` its type. There is no symbol to look up and
        // nothing to describe. Its editor half, if it declared one, is not part
        // of that type and is never compiled here (see `renzora::plugin!`).
        // Editor-scope plugins never reach this list: `resolve_static_plugins`
        // leaves them out of the build entirely.
        native_calls.push_str(&format!(
            "    app.add_plugins({krate}::{expr});\n",
            krate = p.id,
            expr = p.expr,
        ));
    }

    let manifest = format!(
        "# GENERATED by the lean exporter — see `renzora_export::build`.\n\
         # Lists the native plugins compiled into this build's binary.\n\
         [package]\n\
         name = \"renzora_static_plugins\"\n\
         version = \"0.1.0\"\n\
         edition = \"2021\"\n\
         \n\
         [dependencies]\n\
         # `plugin!` emits `#[no_mangle] renzora_native_plugin_ctor`, and fifty\n\
         # of those in one binary do not link. Cargo unifies features per\n\
         # package, so naming it on `renzora_platform_api`, where `plugin!` lives,\n\
         # turns it off for every plugin in the build.\n\
         renzora_platform_api = {{ path = \"../api/renzora_platform_api\", features = [\"static_plugins\"] }}\n\
         bevy = {{ workspace = true }}\n\
         {deps}\n\
         # Like the checked-in stub this replaces: without it cargo warns on\n\
         # every lean build that the crate does not inherit the workspace lints.\n\
         [lints]\n\
         workspace = true\n"
    );
    write_if_changed(&crate_dir.join("Cargo.toml"), &manifest)?;

    let lib = format!(
        "//! GENERATED by the lean exporter — see `renzora_export::build`.\n\
         //!\n\
         //! The plugins this build compiled in rather than shipping as files.\n\
         //! Overwritten on every lean export; edits here do not survive one.\n\
         \n\
         #[allow(unused_variables)]\n\
         pub fn native_plugins(app: &mut bevy::app::App) {{\n{native_calls}}}\n"
    );
    write_if_changed(&crate_dir.join("src").join("lib.rs"), &lib)?;

    if !plugins.is_empty() {
        progress(format!(
            "Linking {} plugin(s) into the binary: {}",
            plugins.len(),
            plugins
                .iter()
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    Ok(())
}

/// Write only when the content differs, so an unchanged plugin selection does
/// not touch the mtime and force cargo to rebuild the aggregator (and relink the
/// whole binary) on every export.
/// Generate the crate that compiles the project's `.rs` scripts into the binary.
///
/// A lean binary links Bevy statically, so there is no shared image for a script
/// dylib to bind to — `RustScriptPlugin` refuses to register a backend and the
/// exported game reports `No backend for Some("rs")`. Compiling the sources in
/// removes the boundary rather than trying to make it safe: no library, no symbol
/// lookup, no second `World` type, because the script is part of the same
/// compilation as everything it touches.
///
/// Each script becomes a `#[path]` module of `renzora_static_scripts`, which is
/// what keeps fifty of them from colliding. Two things would otherwise collide:
///
/// - `renzora::script!` emits `#[unsafe(no_mangle)] fn renzora_script_update`,
///   and fifty of those do not link. The `renzora/static_scripts` feature that
///   the generated manifest turns on drops the attribute; the aggregator then
///   names each entry point by path instead of by symbol.
/// - a script's own items (`#[derive(Component)] struct Spin`) would clash with
///   another script's. Modules namespace them, so two scripts may both define a
///   `Spin` and neither knows.
///
/// Returns whether anything was generated, so the caller only adds the feature
/// when there is something to link.
/// Ship the plugin SDK so the exported game can compile plugins of its own.
///
/// This is what "enable modding" buys. Without it a game loads only the
/// prebuilt libraries the export staged; with it, a player can drop a native
/// plugin's SOURCE into `plugins/` and the game builds it on next launch,
/// exactly as the editor does — same compiler driver, same SDK, same loading.
///
/// Copied rather than repacked. A release ships `sdk.tar.zst` and unpacks it on
/// first run, deleting the archive, so an editor that has been started once has
/// only the extracted tree — and repacking 1.5 GB at `zstd -19` would add
/// minutes to every export to save space in a directory the player never
/// downloads over a network. Whichever form is present is what ships: the
/// archive if the editor has not unpacked it yet, the tree otherwise, and the
/// game's own first-run step handles the archive case.
///
/// Host platform only. An SDK is only correct on the platform it was built for —
/// its proc-macro dylibs belong to whatever ran the compiler — so shipping this
/// editor's SDK inside a game for another OS would hand a player a compiler that
/// cannot run. That is the same rule that makes a cross-built editor unable to
/// compile scripts.
pub fn stage_modding_sdk(
    editor_dir: &Path,
    output_dir: &Path,
    progress: &mut dyn FnMut(String),
) -> Result<bool, String> {
    // Somewhere to put a mod, even when the game shipped no plugins of its own.
    // An empty directory is the instruction: a player who opens the folder can
    // see where a plugin goes, where otherwise they would have to know to create
    // it — and a game with modding enabled and no `plugins/` anywhere looks like
    // modding was not enabled at all.
    let plugins = output_dir.join("plugins");
    std::fs::create_dir_all(&plugins)
        .map_err(|e| format!("create {}: {e}", plugins.display()))?;

    // The archive first: smaller, and the game unpacks it on first launch behind
    // the same progress window the editor uses.
    let archive = editor_dir.join("sdk.tar.zst");
    if archive.is_file() {
        std::fs::copy(&archive, output_dir.join("sdk.tar.zst"))
            .map_err(|e| format!("copy sdk.tar.zst: {e}"))?;
        progress("Shipped the plugin SDK (compressed) for modding".to_string());
        return Ok(true);
    }

    // Not `editor_dir.join("sdk")`: a macOS editor keeps its extracted tree
    // under Application Support, because unpacking into its own signed `.app`
    // would break the bundle's seal. In practice the archive branch above
    // catches nearly every macOS export — it is never deleted there, so it is
    // always present and always the cheaper path — but an editor built from a
    // checkout has a tree and no archive, and this is what finds it.
    let sdk = renzora_plugin_build::install::sdk_dir(editor_dir);
    if !sdk.join("manifest.json").is_file() {
        progress(
            "WARN: modding is on but this editor has no plugin SDK — the game will ship \
             without one and can load only prebuilt plugins."
                .to_string(),
        );
        return Ok(false);
    }

    progress("Copying the plugin SDK for modding (this is ~1.5 GB)…".to_string());
    let copied = copy_dir(&sdk, &output_dir.join("sdk"))?;
    progress(format!("Shipped the plugin SDK for modding ({copied} files)"));
    Ok(true)
}

/// Recursive copy, returning how many files landed.
fn copy_dir(from: &Path, to: &Path) -> Result<usize, String> {
    std::fs::create_dir_all(to).map_err(|e| format!("create {}: {e}", to.display()))?;
    let mut count = 0;
    let entries =
        std::fs::read_dir(from).map_err(|e| format!("read {}: {e}", from.display()))?;
    for entry in entries.flatten() {
        let src = entry.path();
        let Some(name) = src.file_name() else { continue };
        let dst = to.join(name);
        if src.is_dir() {
            count += copy_dir(&src, &dst)?;
        } else {
            std::fs::copy(&src, &dst)
                .map_err(|e| format!("copy {} → {}: {e}", src.display(), dst.display()))?;
            count += 1;
        }
    }
    Ok(count)
}

/// Ship the `Runtime`-scope native plugins the editor already built, beside a
/// copy-based export.
///
/// A native plugin links the real Bevy, so it can only load into a host that
/// shares the same image — which a copy-based export does, since it carries the
/// very `bevy_dylib` and `renzora_dylib` the plugin was compiled against. (A
/// lean export links Bevy statically and shares nothing, so it takes no native
/// plugins at all.)
///
/// **Scope is read from the built library, not the source.** A
/// `plugin!(.., Runtime)` in `src/lib.rs` describes what the source would build
/// to; what ships is the library, and the two disagree whenever one was edited
/// without rebuilding. Asking the artefact removes the discrepancy.
///
/// Only the library is staged — no `src/`, no stamp. The loader treats a
/// directory holding a built library and nothing else as a plugin it can load
/// but not rebuild, which is exactly a shipped game's situation. Shipping the
/// source would put a plugin author's code inside every game that uses it to
/// satisfy a marker nothing reads.
///
/// Host platform only, for the same reason as the scripts: these libraries are
/// host-shaped.
pub fn stage_runtime_native_plugins(
    editor_dir: &Path,
    project_dir: &Path,
    output_dir: &Path,
    lib_ext: &str,
    // What the exporter's plugin picker has ticked. `None` means the picker
    // never ran, in which case every eligible plugin ships — the behaviour
    // before it listed native plugins at all.
    selected: Option<&std::collections::HashSet<String>>,
    progress: &mut dyn FnMut(String),
) -> Result<usize, String> {
    // Every root, not just `<editor>/plugins`: a plugin the user installed on
    // macOS lives in Application Support, because the bundled directory is
    // sealed by the app's code signature. Missing it would silently drop that
    // plugin from the export while the editor kept running it.

    // A plugin switched off in Settings → Editor → Plugins must not ship. It is
    // off because the user turned it off, and an export is the last moment that
    // choice can still be honoured — after this it is in a player's hands with
    // no switch at all.
    // A project's own plugins are switched off in its `project.toml` instead.
    let project_plugins: Vec<String> = renzora_plugin_build::project::plugins_in(project_dir)
        .iter()
        .filter(|dir| may_build(dir))
        .filter_map(|dir| Some(dir.file_name()?.to_str()?.to_string()))
        .collect();
    let mut disabled = renzora_project_api::load_disabled_plugins();
    disabled.retain(|id| !project_plugins.contains(id));
    disabled.extend(renzora_project_api::project_disabled_plugins(project_dir));

    // The build this editor is, so the game can refuse a plugin built for any
    // other — it has no SDK of its own to ask. The same answer the loader and
    // `installed_for` compare against. Absent only when this editor does not
    // know its own build either, in which case nothing was checked against it
    // and the game is left as it was: loading what it finds on trust.
    let engine_stamp = renzora_native_plugin::expected_stamp(editor_dir);

    let installed = renzora_native_plugin::installed_for(editor_dir, Some(project_dir), lib_ext);

    // A project plugin with no library for its current source: edited since the
    // last build, or that build failed. The picker cannot list one, so without
    // this the game would quietly come out missing a piece of itself.
    let unbuilt: Vec<&str> = project_plugins
        .iter()
        .filter(|id| !disabled.contains(id))
        .filter(|id| !installed.plugins.iter().any(|p| p.id == **id))
        .filter(|id| !installed.foreign.iter().any(|p| p.id == **id))
        .map(String::as_str)
        .collect();
    if !unbuilt.is_empty() {
        progress(format!(
            "WARN: this project's plugin(s) {} have no finished build and were not shipped. Build \
             them in the code editor and export again.",
            unbuilt.join(", ")
        ));
    }
    // Built for another engine than the one being shipped, by their own record,
    // and never mapped to learn more. The game would refuse one at startup
    // anyway; saying so here puts the message in front of the person who can
    // fix it, rather than in a player's log. Not filtered by the picker, which
    // never listed them: a plugin that silently vanishes from a build is the
    // thing this warning exists to prevent.
    let skipped_foreign: Vec<String> = installed
        .foreign
        .into_iter()
        .filter(|p| !disabled.iter().any(|d| d == &p.id))
        .map(|p| {
            // Same distinctions the loader draws in the Console, so the two
            // logs describe one plugin the same way.
            let why = match &p.abi {
                renzora_native_plugin::ImageAbi::Stamped(have) if have.is_empty() => {
                    "built without the plugin SDK driver".to_string()
                }
                renzora_native_plugin::ImageAbi::Stamped(have) => format!("built for {have}"),
                renzora_native_plugin::ImageAbi::Absent => "no engine build recorded".to_string(),
            };
            format!("{} ({why})", p.id)
        })
        .collect();

    let mut shipped: Vec<String> = Vec::new();
    let mut skipped_editor: Vec<String> = Vec::new();
    for plugin in installed.plugins {
        let name = plugin.id;
        if disabled.iter().any(|d| d == &name) {
            continue;
        }
        // Unticked in the picker. Distinct from `disabled` above: that is "not
        // in my editor", this is "not in this build".
        if selected.is_some_and(|s| !s.contains(&name)) {
            continue;
        }
        if plugin.scope != renzora_platform_api::NativePluginScope::Runtime {
            // Editor-only: belongs in no game, and worth saying so.
            skipped_editor.push(name);
            continue;
        }
        let dest = output_dir.join("plugins").join(&name).join("build");
        std::fs::create_dir_all(&dest).map_err(|e| format!("create {}: {e}", dest.display()))?;
        let dest_lib = dest.join(format!("{}.{lib_ext}", name.replace('-', "_")));
        std::fs::copy(&plugin.lib, &dest_lib)
            .map_err(|e| format!("copy {} → {}: {e}", plugin.lib.display(), dest_lib.display()))?;
        shipped.push(name);
    }

    // Written whether or not anything shipped: a player may add a plugin
    // later, and the game needs to know its own build to check that one too.
    if let Some(stamp) = &engine_stamp {
        let plugins = output_dir.join("plugins");
        std::fs::create_dir_all(&plugins)
            .map_err(|e| format!("create {}: {e}", plugins.display()))?;
        let path = plugins.join(renzora_native_plugin::ENGINE_STAMP_FILE);
        std::fs::write(&path, format!("{stamp}\n"))
            .map_err(|e| format!("write {}: {e}", path.display()))?;
    }

    if !shipped.is_empty() {
        progress(format!(
            "Shipped {} runtime native plugin(s): {}",
            shipped.len(),
            shipped.join(", ")
        ));
    }
    if !skipped_foreign.is_empty() {
        progress(format!(
            "WARN: {} native plugin(s) were not built for this engine build ({engine}) and were \
             not shipped: {}. Rebuild them in this editor and export again.",
            skipped_foreign.len(),
            skipped_foreign.join(", "),
            engine = engine_stamp.as_deref().unwrap_or("unknown"),
        ));
    }
    // Said out loud, because "my plugin is missing from the build" is otherwise
    // indistinguishable from a bug — and the fix is one word in the source.
    if !skipped_editor.is_empty() {
        progress(format!(
            "{} native plugin(s) are editor-only and were not shipped ({}). Declare \
             `renzora::plugin!(.., Runtime)` to include one in a game.",
            skipped_editor.len(),
            skipped_editor.join(", ")
        ));
    }
    Ok(shipped.len())
}

/// Ship the script libraries the editor already built, beside a copy-based
/// export.
///
/// A copy-based export carries the same `bevy_dylib` and `renzora_dylib` the
/// editor compiled these against, so the `World` on both sides of the `dlopen`
/// boundary is one type and they load exactly as they do in the editor. The
/// player needs no SDK and no Rust toolchain — the compiling already happened.
///
/// Copies rather than recompiles. The editor builds every script on project open
/// and again on save, so `<project>/.renzora/scripts/<stem>/` already holds a
/// current library; building a second time would only produce the same bytes
/// more slowly. A script that never compiled has nothing there and is reported
/// rather than silently omitted.
///
/// **Host platform only.** These are host-shaped libraries, so they belong with
/// an export for the machine that built them. Staging them into an export for
/// another OS would ship a `.dll` to a Linux player — silently useless. A
/// cross-platform copy export therefore has no Rust scripts, which is a real
/// gap and the reason the lean path compiles them in instead.
///
/// Returns how many were staged.
pub fn stage_prebuilt_scripts(
    project_dir: &Path,
    output_dir: &Path,
    lib_ext: &str,
    progress: &mut dyn FnMut(String),
) -> Result<usize, String> {
    let mut sources: Vec<PathBuf> = Vec::new();
    collect_scripts(project_dir, &mut sources)?;
    sources.sort();
    if sources.is_empty() {
        return Ok(0);
    }

    let dest = output_dir.join("scripts");
    std::fs::create_dir_all(&dest).map_err(|e| format!("create {}: {e}", dest.display()))?;

    // Same dual-key scheme the compiled-in path uses, for the same reason: the
    // dispatcher resolves by leaf, but leaves are not unique once scripts may
    // live in any folder.
    let mut leaf_counts: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    for src in &sources {
        if let Some(leaf) = src.file_name().and_then(|n| n.to_str()) {
            *leaf_counts.entry(leaf.to_string()).or_default() += 1;
        }
    }

    let mut index = String::new();
    let mut staged = 0usize;
    let mut missing: Vec<String> = Vec::new();
    for (i, src) in sources.iter().enumerate() {
        let leaf = src.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let stem = src.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
        let rel =
            src.strip_prefix(project_dir).unwrap_or(src).to_string_lossy().replace('\\', "/");

        // The editor writes a NEW file per rebuild (a mapped library cannot be
        // overwritten on Windows), so the directory accumulates generations and
        // the newest is the current one.
        let build_dir = project_dir.join(".renzora").join("scripts").join(stem);
        let newest = std::fs::read_dir(&build_dir)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some(lib_ext))
            .max_by_key(|p| p.metadata().and_then(|m| m.modified()).ok());

        let Some(lib) = newest else {
            missing.push(rel);
            continue;
        };

        // Named by index, not by stem: two scripts in different folders may share
        // a stem, and one would overwrite the other.
        let file = format!("script_{i}.{lib_ext}");
        std::fs::copy(&lib, dest.join(&file))
            .map_err(|e| format!("copy {} → {}: {e}", lib.display(), file))?;
        index.push_str(&format!("{rel}\t{file}\n"));
        if leaf_counts.get(leaf).copied().unwrap_or(0) == 1 {
            index.push_str(&format!("{leaf}\t{file}\n"));
        }
        staged += 1;
    }

    if !missing.is_empty() {
        progress(format!(
            "WARN: {} script(s) have no compiled library and were not shipped ({}). \
             Open the project in the editor so they build, then export again.",
            missing.len(),
            missing.join(", ")
        ));
    }
    if staged == 0 {
        let _ = std::fs::remove_dir_all(&dest);
        return Ok(0);
    }
    std::fs::write(dest.join(renzora_rust_script::PREBUILT_MANIFEST), index)
        .map_err(|e| format!("write script index: {e}"))?;
    progress(format!("Shipped {staged} compiled Rust script(s)"));
    Ok(staged)
}

/// The project's scripts, as the EDITOR defines them.
///
/// Delegated rather than reimplemented. The two had their own scans for a while
/// and disagreed — the editor read `<project>/scripts/` flat, this walked the
/// whole tree — so a script in a subfolder was compiled into a lean export
/// having never run in the editor once. Sharing the definition means an export
/// can only ever ship what the editor would have built.
fn collect_scripts(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    out.extend(renzora_rust_script::collect_project_scripts(dir));
    Ok(())
}

/// Whether a script's source asks `renzora::script!` for a hook entry point.
///
/// Text, not syntax, for the same reason the `add!` plugin generator reads text:
/// `script!` is a macro, so at staging time there is nothing but the call. The
/// match is deliberately narrow — the `hooks =` must sit inside a `script!(…)`
/// argument list — so a script that merely has a function called `hooks`, or the
/// word in a comment, does not get a table row pointing at a symbol its macro
/// never generated. That would be a link error rather than a silent problem, but
/// a link error in generated code nobody wrote is a bad way to find out.
fn declares_hooks(source: &str) -> bool {
    source.split("script!").skip(1).any(|rest| {
        rest.split_once(')')
            .is_some_and(|(args, _)| args.contains("hooks") && args.contains('='))
    })
}

fn stage_static_scripts(
    project_dir: &Path,
    copy_root: &Path,
    keeps_ui: bool,
    progress: &mut dyn FnMut(String),
) -> Result<bool, String> {
    let crate_dir = copy_root.join("crates").join("renzora_static_scripts");

    // The WHOLE project, recursively — not just `scripts/`. A script is attached
    // by path, and nothing requires that path to live in one directory: a project
    // may keep them beside the scenes that use them, or grouped under
    // `scripts/enemies/`. Scanning one folder would omit the rest and the export
    // would build cleanly, ship, and report `No backend` for exactly the scripts
    // that were somewhere else.
    let mut sources: Vec<PathBuf> = Vec::new();
    collect_scripts(project_dir, &mut sources)?;
    // Sorted so a rebuild with no source change produces byte-identical output
    // and `write_if_changed` keeps cargo from recompiling the crate.
    sources.sort();

    if sources.is_empty() {
        return Ok(false);
    }

    std::fs::create_dir_all(crate_dir.join("src"))
        .map_err(|e| format!("create {}: {e}", crate_dir.display()))?;

    // Copied beside the generated lib rather than referenced where they live:
    // a `#[path]` pointing outside the workspace works, but then the export's
    // build depends on the project directory staying put mid-compile, and the
    // throwaway copy stops being self-contained.
    // Leaf names are no longer unique now the scan is recursive — a project may
    // hold `enemies/spin.rs` and `props/spin.rs`. Count them so an ambiguous leaf
    // can be left out of the table rather than silently resolving to whichever
    // was written last.
    let mut leaf_counts: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    for src in &sources {
        if let Some(leaf) = src.file_name().and_then(|n| n.to_str()) {
            *leaf_counts.entry(leaf.to_string()).or_default() += 1;
        }
    }

    let mut mods = String::new();
    let mut entries = String::new();
    let mut ambiguous: Vec<String> = Vec::new();
    // Does any script name the UI crate? The SDK a script is normally compiled
    // against hands it three crates — `bevy`, `renzora` and `renzora_ui` —
    // so a script reading a HUD widget or a markup name index is perfectly
    // legal, and used to fail this build with "unlinked crate renzora_ui"
    // because the generated manifest below only ever listed two of the three.
    // On exactly when the export keeps the Interface feature (`keeps_ui`): a
    // game exported with UI gets the whole UI system in its scripts, as the
    // shared image hands it to them everywhere else, and a game with UI turned
    // off strips ember entirely, which this must not compile back in. It used
    // to be decided by searching the scripts for `renzora::ui`, which tied what
    // a game could do to how its code happened to be spelled.
    // The scripts that also exported a lifecycle hook, as table rows.
    //
    // `renzora::script!(update, hooks = …)` emits a second entry point beside
    // `update`. The dylib path finds it by symbol lookup, which a static build
    // has no equivalent of — so before this table a script's `on_scene_loaded`
    // fired in the editor and silently never fired in a lean export. A loading
    // screen is exactly that hook, so the difference was not academic.
    let mut hook_entries = String::new();
    for (i, src) in sources.iter().enumerate() {
        let leaf = src
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| format!("unreadable script name: {}", src.display()))?;
        // Project-relative, forward-slashed: the spelling a `ScriptComponent`
        // holds, and unique by construction where a leaf is not.
        let rel = src
            .strip_prefix(project_dir)
            .unwrap_or(src)
            .to_string_lossy()
            .replace('\\', "/");

        // Staged under an index, not its leaf, or two `spin.rs` would overwrite
        // each other in `src/` and one script would silently become the other.
        let staged_name = format!("script_{i}.rs");
        let text = std::fs::read_to_string(src)
            .map_err(|e| format!("read {}: {e}", src.display()))?;
        write_if_changed(&crate_dir.join("src").join(&staged_name), &text)?;

        mods.push_str(&format!("#[path = \"{staged_name}\"]\nmod script_{i};\n"));
        // Registered under the relative path always…
        entries.push_str(&format!(
            "        (\"{rel}\", script_{i}::renzora_script_update as ScriptFn),\n"
        ));
        // …and under the bare leaf too when that is unambiguous, because the
        // dispatcher resolves by leaf: a `ScriptComponent` entry may hold either
        // spelling depending on how it was added. Registering both keys means
        // neither lookup has to change.
        // The hook table, under the same keys, for the scripts that have one.
        // Read from the source rather than from a symbol: `script!` is a macro,
        // so the only thing that exists at this point is the text that will
        // expand into `renzora_script_hook`.
        if declares_hooks(&text) {
            hook_entries.push_str(&format!(
                "        (\"{rel}\", script_{i}::renzora_script_hook as HookFn),\n"
            ));
            if leaf_counts.get(leaf).copied().unwrap_or(0) == 1 {
                hook_entries.push_str(&format!(
                    "        (\"{leaf}\", script_{i}::renzora_script_hook as HookFn),\n"
                ));
            }
        }
        if leaf_counts.get(leaf).copied().unwrap_or(0) == 1 {
            entries.push_str(&format!(
                "        (\"{leaf}\", script_{i}::renzora_script_update as ScriptFn),\n"
            ));
        } else if !ambiguous.contains(&leaf.to_string()) {
            ambiguous.push(leaf.to_string());
        }
    }

    // Named rather than silently dropped: a script attached by bare leaf that
    // now resolves to nothing would otherwise look like the export lost it.
    if !ambiguous.is_empty() {
        progress(format!(
            "Note: {} script name(s) appear in more than one folder ({}). Those are \
             reachable only by their full project-relative path — attaching one by \
             file name alone is ambiguous and will not resolve.",
            ambiguous.len(),
            ambiguous.join(", ")
        ));
    }

    // A plain literal — nothing is substituted. The braces below are single now:
    // they were doubled to escape them for `format!`, and reading them literally
    // would have emitted `renzora = {{ path = … }}` into the manifest.
    let mut manifest = String::from(
        "# GENERATED by the lean exporter — see `renzora_export::build`.\n\
         # The project's Rust scripts, compiled into this build's binary.\n\
         [package]\n\
         name = \"renzora_static_scripts\"\n\
         version = \"0.1.0\"\n\
         edition = \"2021\"\n\
         \n\
         [dependencies]\n\
         # `static_scripts` drops `#[no_mangle]` from what `renzora::script!`\n\
         # emits, so the scripts below can share one binary. Cargo unifies\n\
         # features per package, so naming it once here applies it to all.\n\
         # `renzora_sdk` under the name `renzora`: what a script is compiled\n\
         # against everywhere else, so `renzora::net` and the rest resolve.\n\
         renzora = { path = \"../shared/renzora_sdk\", package = \"renzora_sdk\", features = [\"static_scripts\"] }\n\
         bevy = { workspace = true }\n"
    );
    if keeps_ui {
        // The export keeps its UI: turn on the SDK's `ui`, which brings ember
        // in with its default features off, for the same reason
        // `renzora_runtime` deps it that way: which of ember's features are on is
        // the export's decision, not this crate's, and turning them on here would
        // quietly un-strip `game_ui` (and the world-space 3D UI) in a build that
        // dropped them.
        manifest = manifest.replace(
            "features = [\"static_scripts\"] }",
            "features = [\"static_scripts\", \"ui\"] }",
        );
    }
    manifest.push_str(
        "\n\
         [lints]\n\
         workspace = true\n",
    );
    write_if_changed(&crate_dir.join("Cargo.toml"), &manifest)?;

    let lib = format!(
        "//! GENERATED by the lean exporter — see `renzora_export::build`.\n\
         //!\n\
         //! The project's Rust scripts, compiled into this binary. Overwritten on\n\
         //! every lean export; edits here do not survive one.\n\
         \n\
         use bevy::ecs::entity::Entity;\n\
         use bevy::ecs::world::World;\n\
         \n\
         pub type ScriptFn = fn(&mut World, Entity);\n\
         pub type HookFn = fn(&mut World, Entity, &renzora::ScriptHook<'_>);\n\
         \n\
         {mods}\n\
         /// Every script compiled in, as `(file name, entry point)`.\n\
         pub fn scripts() -> Vec<(&'static str, ScriptFn)> {{\n\
         \x20   vec![\n{entries}    ]\n\
         }}\n\
         \n\
         /// Every script compiled in that also exported a lifecycle hook.\n\
         pub fn hooks() -> Vec<(&'static str, HookFn)> {{\n\
         \x20   vec![\n{hook_entries}    ]\n\
         }}\n"
    );
    write_if_changed(&crate_dir.join("src").join("lib.rs"), &lib)?;

    progress(format!(
        "Compiling {} Rust script(s) into the binary: {}",
        sources.len(),
        sources
            .iter()
            .filter_map(|p| p.file_name().and_then(|n| n.to_str()))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    Ok(true)
}

fn write_if_changed(path: &Path, content: &str) -> Result<(), String> {
    if std::fs::read_to_string(path).is_ok_and(|old| old == content) {
        return Ok(());
    }
    std::fs::write(path, content).map_err(|e| format!("write {}: {e}", path.display()))
}

/// Copy-if-newer of `src` → `dest`, skipping build/vcs noise and one named file
/// (the manifest, which [`stage_static_plugins`] writes patched instead).
///
/// `Cargo.lock` rides along harmlessly: a path dependency's lockfile is ignored,
/// the workspace's own is what resolves the build.
fn sync_dir_except(
    src: &Path,
    dest: &Path,
    skip_file: &str,
    copied: &mut usize,
) -> Result<(), String> {
    const DEEP_SKIP: &[&str] = &["target", ".git"];
    for entry in std::fs::read_dir(src).map_err(|e| format!("read {}: {e}", src.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name();
        let ft = entry.file_type().map_err(|e| e.to_string())?;
        let s = entry.path();
        let d = dest.join(&name);
        if ft.is_dir() {
            if DEEP_SKIP.contains(&name.to_string_lossy().as_ref()) {
                continue;
            }
            std::fs::create_dir_all(&d).map_err(|e| format!("mkdir {}: {e}", d.display()))?;
            sync_dir(&s, &d, copied)?;
        } else if ft.is_file() && name.to_string_lossy() != skip_file && should_copy(&s, &d) {
            std::fs::copy(&s, &d).map_err(|e| format!("copy {}: {e}", s.display()))?;
            *copied += 1;
        }
    }
    Ok(())
}

/// Read the plugin's real manifest, apply the three edits described on
/// [`stage_static_plugins`], and write the result into the copy.
///
/// Reads the pristine source and writes only on a difference, so an unchanged
/// plugin selection leaves the copied manifest's mtime alone — patching in place
/// over a synced file could not do that, because the patched and pristine
/// versions differ in size and the sync would keep clobbering it.
fn patch_plugin_manifest(src_dir: &Path, dest_manifest: &Path) -> Result<(), String> {
    let src = src_dir.join("Cargo.toml");
    let text = std::fs::read_to_string(&src)
        .map_err(|e| format!("read {}: {e}", src.display()))?;
    let mut doc: toml_edit::DocumentMut = text
        .parse()
        .map_err(|e| format!("parse {}: {e}", src.display()))?;

    doc.remove("workspace");
    doc.remove("profile");

    // Repoint the engine dependencies at THIS workspace's copies.
    //
    // A plugin's manifest names them by relative path, and the path that is
    // correct where the plugin is installed is wrong here: an installed plugin
    // points at the staged SDK, which the export workspace has never had, and
    // cargo refuses the whole workspace before compiling a line.
    //
    // Rewriting rather than assuming is what makes this hold for a plugin from
    // anywhere. A marketplace download and a plugin developed in its author's own
    // checkout name those crates differently, and both are correct where they
    // came from.
    //
    // `bevy` and `renzora` are rewritten whatever form they are in, and added
    // when they are missing. Every build of a plugin takes both from the engine
    // it is built in, never from these entries, so in a plugin's manifest they
    // only serve its author's IDE: a path to a checkout, a git dependency on the
    // engine repo, or nothing at all. Left as written, a git entry would make
    // this build clone a second engine from GitHub, and a version would fetch a
    // `renzora` from crates.io that is not the engine.
    if doc.get("dependencies").is_none() {
        doc.insert("dependencies", toml_edit::Item::Table(toml_edit::Table::new()));
    }
    if let Some(deps) = doc.get_mut("dependencies").and_then(|d| d.as_table_like_mut()) {
        // A plugin's `renzora` is `renzora_sdk`, not the contract crate: the
        // contract is a hierarchy, and `renzora_sdk` is the top of it, putting
        // every subject crate (`renzora::net`, ...) back under the one name. The
        // staged SDK hands a plugin the same thing through `renzora_dylib`, so a
        // plugin compiled in here sees exactly the API it was written against.
        // `package` keeps the dependency's name `renzora`, so its code and its
        // feature list need no change. A plugin that draws UI lists `ui` among
        // its `renzora` features (the framework is `renzora::ui`), and that list
        // is kept, which is what brings ember into this build.
        let mut renzora = toml_edit::InlineTable::new();
        renzora.insert("path", "../../crates/shared/renzora_sdk".into());
        renzora.insert("package", "renzora_sdk".into());
        if let Some(table) = deps.get("renzora").and_then(|d| d.as_table_like()) {
            for key in ["features", "default-features", "optional"] {
                if let Some(v) = table.get(key).and_then(|v| v.as_value()) {
                    renzora.insert(key, v.clone());
                }
            }
        }
        deps.insert("renzora", toml_edit::Item::Value(renzora.into()));
        // Bevy's derive macros need a `bevy` entry to name Bevy's paths, so a
        // manifest without one gets it; the loop below then repoints it.
        if deps.get("bevy").is_none() {
            deps.insert("bevy", toml_edit::value("*"));
        }

        // Bevy, unlike `renzora`, is named by VERSION, and that version has to
        // be replaced too. A native plugin never reaches cargo (the build driver
        // calls rustc against the staged SDK), so `bevy = "0.19"` in its manifest
        // is decoration there. Here it is the opposite: cargo honours it, fetches
        // that Bevy from crates.io beside the one in `bevy/`, and every engine
        // type the plugin touches stops being a `Component` or a `Resource`
        // ("multiple different versions of crate `bevy_ecs`"), 36 errors deep in
        // a plugin nobody changed.
        let bevy_names: Vec<String> = deps
            .iter()
            .map(|(name, _)| name.to_string())
            .filter(|name| name == "bevy" || name.starts_with("bevy_"))
            .collect();
        for name in bevy_names {
            let Some(item) = deps.get(&name) else { continue };
            // A path, never `workspace = true`: the copy is not a workspace
            // member (the root excludes `plugins/`), and cargo refuses to
            // inherit into a package outside the workspace. The same path is
            // the same package, so it still unifies with the engine's Bevy.
            let path = if name == "bevy" {
                "../../bevy".to_string()
            } else {
                format!("../../bevy/crates/{name}")
            };
            let mut repointed = toml_edit::InlineTable::new();
            repointed.insert("path", path.into());
            // `bevy` always goes in with its defaults off. Feature unification
            // would otherwise turn every Bevy default back on in the engine
            // too, undoing what the Features tab stripped; the engine's own
            // feature list already covers what the plugin was written against.
            if name == "bevy" {
                repointed.insert("default-features", false.into());
            }
            // Keep what the plugin chose to turn on. Nothing else survives,
            // `git`, `tag`, `branch` and `version` included: the source is
            // always the engine's own `bevy/`.
            if let Some(table) = item.as_table_like() {
                for key in ["features", "optional"] {
                    if let Some(v) = table.get(key).and_then(|v| v.as_value()) {
                        repointed.insert(key, v.clone());
                    }
                }
                if name != "bevy" {
                    if let Some(v) = table.get("default-features").and_then(|v| v.as_value()) {
                        repointed.insert("default-features", v.clone());
                    }
                }
            }
            deps.insert(&name, toml_edit::Item::Value(repointed.into()));
        }
    }
    let lib = doc
        .entry("lib")
        .or_insert(toml_edit::Item::Table(toml_edit::Table::new()));
    if let Some(lib) = lib.as_table_like_mut() {
        let mut kinds = toml_edit::Array::new();
        kinds.push("rlib");
        lib.insert("crate-type", toml_edit::value(kinds));
    }
    // An empty `[lints]` says the plugin keeps its own lint settings. The copy
    // sits under the export workspace's root, so without it cargo printed a
    // `missing [lints] to inherit [workspace.lints]` warning per plugin on every
    // lean export. Inheriting instead would hold a marketplace plugin to the
    // engine's own lints, which its author never built against.
    if doc.get("lints").is_none() {
        doc.insert("lints", toml_edit::Item::Table(toml_edit::Table::new()));
    }

    write_if_changed(dest_manifest, &doc.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The minimum that counts as a script: it calls `renzora::script!`, which
    /// is what `collect_project_scripts` looks for.
    const SCRIPT: &str = "fn update(_c: &mut ScriptCtx) {}\nrenzora::script!(update);\n";

    /// A module that became a folder leaves no old file behind in the copy, and
    /// a crate removed from the source leaves the copy, while the generated
    /// scripts crate keeps what export staging wrote into it.
    #[test]
    fn the_export_copy_drops_what_the_source_no_longer_has() {
        let root = std::env::temp_dir().join(format!("renzora_sync_prune_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (src, dest) = (root.join("src"), root.join("dest"));
        let write = |p: &Path, s: &str| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, s).unwrap();
        };
        // What an earlier export copied: `transport.rs`, and a crate since deleted.
        write(&dest.join("net/src/transport.rs"), "old");
        write(&dest.join("gone/Cargo.toml"), "old");
        write(&dest.join("renzora_static_scripts/src/generated.rs"), "staged");
        // The source now.
        write(&src.join("net/src/transport/mod.rs"), "new");
        write(&src.join("net/src/lib.rs"), "pub mod transport;");
        write(&src.join("renzora_static_scripts/Cargo.toml"), "stub");

        let mut copied = 0;
        sync_crates(&src, &dest, &HashSet::new(), &mut copied).unwrap();

        assert!(!dest.join("net/src/transport.rs").exists(), "the old module file was left behind");
        assert!(dest.join("net/src/transport/mod.rs").is_file());
        assert!(!dest.join("gone").exists(), "a deleted crate stayed in the copy");
        assert!(dest.join("renzora_static_scripts/src/generated.rs").is_file(), "generated scripts were pruned");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A project with two scripts produces a module and a table entry for each,
    /// and copies the sources beside the generated lib.
    ///
    /// The module-per-script is what keeps them from colliding: both may define
    /// a `renzora_script_update` (the `no_mangle` is dropped under
    /// `static_scripts`) and both may define their own `Spin` component.
    #[test]
    fn static_scripts_generate_a_module_and_entry_per_file() {
        let project = std::env::temp_dir()
            .join(format!("renzora_static_scripts_{}", std::process::id()));
        let scripts = project.join("scripts");
        std::fs::create_dir_all(&scripts).unwrap();
        // Written out of order to prove the sort: `orbit` must come first, so a
        // rebuild with no source change regenerates byte-identical output.
        std::fs::write(scripts.join("spin.rs"), SCRIPT).unwrap();
        std::fs::write(scripts.join("orbit.rs"), SCRIPT).unwrap();
        // Not a script — must not be compiled in.
        std::fs::write(scripts.join("notes.txt"), "ignore me").unwrap();
        // Rust, but not a script: no `script!`, so nothing to call. Compiling it
        // would fail on a file its author never called a script.
        std::fs::write(scripts.join("helper.rs"), "pub fn helper() {}").unwrap();

        let ws = project.join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        let staged = stage_static_scripts(&project, &ws, false, &mut |_| {}).unwrap();
        assert!(staged, "two scripts is something to link");

        let crate_dir = ws.join("crates").join("renzora_static_scripts");
        let lib = std::fs::read_to_string(crate_dir.join("src").join("lib.rs")).unwrap();
        assert!(lib.contains("#[path = \"script_0.rs\"]\nmod script_0;"), "{lib}");
        assert!(lib.contains("#[path = \"script_1.rs\"]\nmod script_1;"), "{lib}");
        // Both spellings: the relative path, and the leaf while it is unique.
        assert!(lib.contains("(\"scripts/orbit.rs\", script_0::"), "{lib}");
        assert!(lib.contains("(\"orbit.rs\", script_0::"), "{lib}");
        assert!(lib.contains("(\"scripts/spin.rs\", script_1::"), "{lib}");
        assert!(!lib.contains("notes"), "non-scripts must not be linked in: {lib}");

        // Sources copied beside the generated lib under their index, so the
        // export copy stays self-contained and two same-named scripts in
        // different folders cannot overwrite each other.
        assert_eq!(
            std::fs::read_to_string(crate_dir.join("src").join("script_1.rs")).unwrap(),
            SCRIPT
        );
        // Rust that is not a script stays out — a lean export compiles every
        // collected file into the binary, so one non-script would fail the whole
        // build rather than be skipped.
        assert!(!lib.contains("helper"), "non-scripts must not be linked in: {lib}");

        // The manifest must turn the feature on, or every script keeps its
        // `#[no_mangle]` and the binary fails to link.
        let manifest = std::fs::read_to_string(crate_dir.join("Cargo.toml")).unwrap();
        assert!(manifest.contains("features = [\"static_scripts\"]"), "{manifest}");
        // Staged as for an export without UI, so it must not be linked: a game
        // with no UI strips ember, and the feature would compile it back.
        assert!(!manifest.contains("\"ui\""), "{manifest}");

        let _ = std::fs::remove_dir_all(&project);
    }

    /// The stripper must trim EVERY bevy feature list in the root manifest, not
    /// just the workspace one.
    ///
    /// The root manifest carries a second, target-gated list — the features the
    /// web build cannot have. Trimming only the first made three capabilities
    /// no-ops on every desktop export: "Editor/dev conveniences" removed
    /// `file_watcher`, `system_clipboard` and `clipboard_image` from the
    /// workspace list and the target block put all three back, taking
    /// `bevy_clipboard`, `arboard` and a second `image` decoder stack into games
    /// that had explicitly asked for none of it.
    #[test]
    fn every_bevy_feature_list_in_the_root_manifest_is_stripped() {
        let dir = std::env::temp_dir().join(format!("renzora_strip_bevy_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // The real manifest's shape: a workspace list, a desktop-only block that
        // ADDS to it, a web-only block that does the same for the web, and a
        // block with dependencies but NO bevy entry. The last one is the trap —
        // walking it mutably vivifies `bevy = {}` and cargo then refuses the
        // whole file.
        std::fs::write(
            dir.join("Cargo.toml"),
            "[workspace.dependencies]\n\
             bevy = { version = \"0.19\", features = [\"bevy_ui\", \"file_watcher\", \"bevy_pbr\"] }\n\
             \n\
             [target.'cfg(not(target_arch = \"wasm32\"))'.dependencies]\n\
             bevy = { workspace = true, features = [\"file_watcher\", \"system_clipboard\"] }\n\
             \n\
             [target.'cfg(target_arch = \"wasm32\")'.dependencies]\n\
             bevy = { workspace = true, features = [\"webgpu\", \"system_clipboard\"] }\n\
             wasm-bindgen = \"0.2\"\n\
             \n\
             [target.'cfg(unix)'.dependencies]\n\
             libc = \"0.2\"\n",
        )
        .unwrap();

        strip_bevy_features(
            &dir,
            &["file_watcher".into(), "system_clipboard".into()],
            &mut |_| {},
        )
        .unwrap();

        let out = std::fs::read_to_string(dir.join("Cargo.toml")).unwrap();
        assert!(!out.contains("file_watcher"), "{out}");
        // Twice over: the desktop block AND the web one had it.
        assert!(!out.contains("system_clipboard"), "{out}");
        // Untouched features survive in every list.
        assert!(out.contains("bevy_ui") && out.contains("bevy_pbr"), "{out}");
        assert!(out.contains("webgpu"), "the web's own entry was lost: {out}");
        // And the bevy-less target block is untouched — no invented entry.
        assert!(!out.contains("bevy = {}"), "vivified a bevy key: {out}");
        assert!(out.contains("wasm-bindgen") && out.contains("libc"), "{out}");
        // The strongest check: cargo must still be able to parse what we wrote.
        assert!(
            out.parse::<toml_edit::DocumentMut>().is_ok(),
            "result is not valid TOML: {out}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A script's lifecycle hook reaches the binary too.
    ///
    /// The generated table used to be `(name, update_fn)` only, so a lean export
    /// ran `update` and delivered no events — a loading screen's
    /// `on_scene_loaded` fired in the editor and never fired in the shipped
    /// game. Only scripts that actually asked for a hook get a row: the symbol
    /// the row names does not exist otherwise.
    #[test]
    fn a_script_with_lifecycle_hooks_gets_a_hook_table_row() {
        let project =
            std::env::temp_dir().join(format!("renzora_static_hooks_{}", std::process::id()));
        let scripts = project.join("scripts");
        std::fs::create_dir_all(&scripts).unwrap();
        std::fs::write(
            scripts.join("curtain.rs"),
            "fn update(_c: &mut ScriptCtx) {}\n\
             fn hooks(_c: &mut ScriptCtx, _h: &ScriptHook) {}\n\
             renzora::script!(update, hooks = hooks);\n",
        )
        .unwrap();
        std::fs::write(scripts.join("plain.rs"), SCRIPT).unwrap();

        let ws = project.join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        assert!(stage_static_scripts(&project, &ws, false, &mut |_| {}).unwrap());

        let lib = std::fs::read_to_string(
            ws.join("crates")
                .join("renzora_static_scripts")
                .join("src")
                .join("lib.rs"),
        )
        .unwrap();
        assert!(lib.contains("pub fn hooks() -> Vec<(&'static str, HookFn)>"), "{lib}");
        assert!(lib.contains("(\"curtain.rs\", script_0::renzora_script_hook"), "{lib}");
        // `plain.rs` never asked for one, so naming its symbol would not link.
        assert!(!lib.contains("script_1::renzora_script_hook"), "{lib}");

        let _ = std::fs::remove_dir_all(&project);
    }

    /// Only a `hooks =` inside a `script!` argument list counts.
    #[test]
    fn hook_detection_ignores_lookalikes() {
        assert!(declares_hooks("renzora::script!(update, hooks = my_hooks);"));
        assert!(declares_hooks("script!( update , hooks=h );"));
        // A function named `hooks`, or the word in prose, is not a declaration.
        assert!(!declares_hooks("fn hooks() {}\nrenzora::script!(update);"));
        assert!(!declares_hooks("// hooks = something\nrenzora::script!(update);"));
        assert!(!declares_hooks(SCRIPT));
    }

    /// A script that imports `renzora_ui` gets the dependency it needs.
    ///
    /// The SDK a script is normally compiled against hands it three crates —
    /// `bevy`, `renzora` and `renzora_ui` — so reading a HUD widget from a
    /// script is ordinary. The generated manifest listed only two of the three,
    /// and such a script failed the lean build on "unlinked crate renzora_ui"
    /// after having run fine in the editor for as long as the author had been
    /// writing it.
    /// Build a `plugins/` tree: one directory per entry, with a manifest and a
    /// `src/lib.rs` so both kinds are readable.
    fn plugin_tree(tag: &str, entries: &[(&str, &str, &str)]) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("renzora_plan_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (name, manifest, lib) in entries {
            let dir = root.join("plugins").join(name);
            std::fs::create_dir_all(dir.join("src")).unwrap();
            std::fs::write(dir.join("Cargo.toml"), manifest).unwrap();
            std::fs::write(dir.join("src").join("lib.rs"), lib).unwrap();
        }
        root
    }

    fn manifest(name: &str, unsupported: &str) -> String {
        format!(
            "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n{unsupported}\n\
             [lib]\ncrate-type = [\"dylib\"]\n"
        )
    }

    fn declares(name: &str) -> String {
        format!("renzora::plugin!({name}, Runtime);\n")
    }

    /// The exporter must not try to link a plugin that cannot build for the
    /// target.
    ///
    /// Fixtures rather than the repository's own plugins, which this used to
    /// read: they no longer live here — they are distributed through the
    /// marketplace and installed beside the editor — so a test pinned to their
    /// manifests was asserting on a directory that no longer exists. What is
    /// left is the rule itself, which is what the exporter actually implements.
    #[test]
    fn a_plugin_that_cannot_cross_to_the_target_is_not_linked() {
        let gate = "[package.metadata.renzora]\nunsupported-targets = [\"wasm32\"]\n";
        let repo = plugin_tree(
            "web",
            &[
                ("audio", &manifest("audio", gate), &declares("AudioPlugin")),
                ("grayscale", &manifest("grayscale", ""), &declares("GrayscalePlugin")),
            ],
        );
        let wanted: Vec<(String, bool)> =
            ["audio", "grayscale"].iter().map(|id| (id.to_string(), false)).collect();

        let web = resolve_static_plugins(&[repo.join("plugins")], &wanted, Some("wasm32-unknown-unknown"));
        assert_eq!(web.unsupported, ["audio"]);
        assert_eq!(web.linked.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["grayscale"]);
        assert!(web.no_source.is_empty(), "{:?}", web.no_source);

        // The same set on a desktop triple clears the gate, so both link: the
        // key is per-target, not a blanket exclusion.
        let desktop = resolve_static_plugins(&[repo.join("plugins")], &wanted, Some("x86_64-pc-windows-msvc"));
        assert!(desktop.unsupported.is_empty());
        assert_eq!(
            desktop.linked.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            ["audio", "grayscale"]
        );
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// No `--target` means the host, where nothing is filtered.
    #[test]
    fn no_target_filters_nothing() {
        let gate = "[package.metadata.renzora]\nunsupported-targets = [\"wasm32\"]\n";
        let repo =
            plugin_tree("hosttriple", &[("audio", &manifest("audio", gate), &declares("AudioPlugin"))]);
        let plan = resolve_static_plugins(&[repo.join("plugins")], &[("audio".to_string(), false)], None);
        assert!(plan.unsupported.is_empty());
        assert_eq!(plan.linked.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["audio"]);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// A plugin is described by CODE rather than by a table: the plan carries the
    /// expression `plugin!` was given, since installing one is
    /// `add_plugins(<crate>::<expr>)` and there is no symbol to look up.
    ///
    /// The `cdylib` fixture beside it is the control — same directory, same scan,
    /// and it must be reported as having no source rather than planned. Nothing
    /// in the driver can compile one, so linking it in would fail minutes later
    /// inside the generated aggregator.
    #[test]
    fn a_plugin_is_planned_with_its_type() {
        let repo = plugin_tree(
            "native",
            &[
                (
                    "spline",
                    &manifest("spline", ""),
                    "renzora::plugin!(SplinePlugin, Runtime);\n",
                ),
                (
                    "grayscale",
                    "[package]\nname = \"grayscale\"\nversion = \"0.1.0\"\n\
                     [lib]\ncrate-type = [\"cdylib\"]\n",
                    "",
                ),
            ],
        );
        let wanted: Vec<(String, bool)> =
            ["spline", "grayscale"].iter().map(|id| (id.to_string(), false)).collect();
        let plan = resolve_static_plugins(&[repo.join("plugins")], &wanted, None);

        let spline = plan.linked.iter().find(|p| p.id == "spline").expect("spline linked");
        assert_eq!(spline.expr, "SplinePlugin");
        assert!(
            !plan.linked.iter().any(|p| p.id == "grayscale"),
            "a cdylib must not be planned into a lean binary"
        );
        assert_eq!(plan.no_source, ["grayscale"]);
        let _ = std::fs::remove_dir_all(&repo);
    }

    /// A manifest with no `[package.metadata.renzora]` — nearly all of them —
    /// must read as "builds anywhere", and so must an unparseable one.
    #[test]
    fn an_absent_or_broken_key_means_buildable() {
        assert!(supports_target("[package]\nname = \"x\"\n", "wasm32-unknown-unknown"));
        assert!(supports_target("this is not toml {{{", "wasm32-unknown-unknown"));
        assert!(supports_target(
            "[package.metadata.renzora]\nunsupported-targets = [\"wasm32\"]\n",
            "x86_64-pc-windows-msvc"
        ));
        assert!(!supports_target(
            "[package.metadata.renzora]\nunsupported-targets = [\"apple-darwin\"]\n",
            "aarch64-apple-darwin"
        ));
    }

    /// Scripts get the UI framework when the export keeps its Interface
    /// feature, and not when it strips it, whatever the scripts say: a script
    /// that never names `renzora::ui` still gets it, and one that does gets
    /// nothing from a build without UI.
    #[test]
    fn scripts_get_the_ui_crate_when_the_export_keeps_ui() {
        let project =
            std::env::temp_dir().join(format!("renzora_static_ember_{}", std::process::id()));
        let scripts = project.join("scripts");
        std::fs::create_dir_all(&scripts).unwrap();
        // No mention of `renzora::ui` at all.
        std::fs::write(scripts.join("hud.rs"), SCRIPT).unwrap();

        let ws = project.join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        let manifest_path = ws.join("crates").join("renzora_static_scripts").join("Cargo.toml");

        assert!(stage_static_scripts(&project, &ws, true, &mut |_| {}).unwrap());
        let kept = std::fs::read_to_string(&manifest_path).unwrap();
        assert!(stage_static_scripts(&project, &ws, false, &mut |_| {}).unwrap());
        let stripped = std::fs::read_to_string(&manifest_path).unwrap();

        // The SDK's `ui` feature, which brings ember in with its own features
        // left to the export (it deps ember with default features off), so a
        // build that dropped `game_ui` keeps it dropped.
        assert!(kept.contains("features = [\"static_scripts\", \"ui\"]"), "{kept}");
        assert!(!kept.contains("renzora_ui"), "{kept}");
        assert!(stripped.contains("features = [\"static_scripts\"]"), "{stripped}");

        let _ = std::fs::remove_dir_all(&project);
    }

    /// Scripts are found anywhere in the project, build output is skipped, and a
    /// name used in two folders stays reachable by path without either script
    /// silently becoming the other.
    #[test]
    fn static_scripts_scan_the_whole_project() {
        let project = std::env::temp_dir()
            .join(format!("renzora_scan_project_{}", std::process::id()));
        for sub in ["scripts", "enemies", "props", ".renzora/scripts", "target"] {
            std::fs::create_dir_all(project.join(sub)).unwrap();
        }
        std::fs::write(project.join("scripts/orbit.rs"), SCRIPT).unwrap();
        // Same leaf in two different folders — legal, and ambiguous by leaf.
        std::fs::write(project.join("enemies/spin.rs"), SCRIPT).unwrap();
        std::fs::write(project.join("props/spin.rs"), SCRIPT).unwrap();
        // Build output must never be compiled in: `.renzora/` holds the editor's
        // own staged copies, and `target/` is cargo's.
        std::fs::write(project.join(".renzora/scripts/orbit.rs"), SCRIPT).unwrap();
        std::fs::write(project.join("target/leftover.rs"), SCRIPT).unwrap();

        let ws = project.join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        assert!(stage_static_scripts(&project, &ws, false, &mut |_| {}).unwrap());

        let lib = std::fs::read_to_string(
            ws.join("crates/renzora_static_scripts/src/lib.rs"),
        )
        .unwrap();

        // Found outside `scripts/`.
        assert!(lib.contains("(\"enemies/spin.rs\""), "{lib}");
        assert!(lib.contains("(\"props/spin.rs\""), "{lib}");
        // Ambiguous leaf registered under neither bare name.
        assert!(!lib.contains("(\"spin.rs\""), "ambiguous leaf must not resolve: {lib}");
        // Unique leaf still gets its shorthand.
        assert!(lib.contains("(\"orbit.rs\""), "{lib}");
        // Build output excluded.
        assert!(!lib.contains("leftover"), "{lib}");
        assert!(!lib.contains(".renzora"), "{lib}");

        let _ = std::fs::remove_dir_all(&project);
    }

    /// A project with no scripts generates nothing, so the caller leaves the
    /// feature off rather than compiling an empty aggregator.
    #[test]
    fn no_scripts_generates_nothing() {
        let project = std::env::temp_dir()
            .join(format!("renzora_no_scripts_{}", std::process::id()));
        std::fs::create_dir_all(project.join("scripts")).unwrap();
        let ws = project.join("ws");
        std::fs::create_dir_all(&ws).unwrap();

        assert!(!stage_static_scripts(&project, &ws, false, &mut |_| {}).unwrap());
        assert!(!ws.join("crates").join("renzora_static_scripts").exists());

        let _ = std::fs::remove_dir_all(&project);
    }

    /// The two lines of `[profile.dist-lean]` the patcher edits, as they appear
    /// in the real root manifest.
    const MANIFEST: &str = "\
[profile.dist-lean]
inherits = \"dist\"
lto = \"thin\"
opt-level = 2
strip = \"symbols\"
";

    fn patch(opts: LeanProfile) -> String {
        // Unique per test so a parallel run can't share a manifest. No tempfile
        // dev-dependency in this crate, and one directory per (pid, opts) is
        // enough — the values differ in every call site below.
        let dir = std::env::temp_dir().join(format!(
            "renzora_lean_profile_{}_{}{}{}",
            std::process::id(),
            opts.panic_abort as u8,
            opts.opt_level_z as u8,
            opts.codegen_units_one as u8,
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Cargo.toml"), MANIFEST).unwrap();
        patch_lean_profile(&dir, opts, &mut |_| {}).unwrap();
        let out = std::fs::read_to_string(dir.join("Cargo.toml")).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        out
    }

    #[test]
    fn all_off_leaves_the_profile_at_its_checked_in_settings() {
        let out = patch(LeanProfile::default());
        assert!(out.contains("opt-level = 2"), "{out}");
        assert!(!out.contains("panic"), "{out}");
        assert!(!out.contains("codegen-units"), "{out}");
        // The knobs must not disturb what the profile already says.
        assert!(out.contains("lto = \"thin\""), "{out}");
        assert!(out.contains("strip = \"symbols\""), "{out}");
    }

    #[test]
    fn all_on_writes_every_knob() {
        let out = patch(LeanProfile {
            panic_abort: true,
            opt_level_z: true,
            codegen_units_one: true,
        });
        assert!(out.contains("panic = \"abort\""), "{out}");
        assert!(out.contains("opt-level = \"z\""), "{out}");
        assert!(out.contains("codegen-units = 1"), "{out}");
    }

    /// The export copy persists between exports, so turning a knob back off has
    /// to actually remove what the last export wrote — otherwise a stale
    /// `panic = "abort"` silently applies to a build that asked for unwinding.
    #[test]
    fn turning_a_knob_back_off_reverts_the_manifest() {
        let dir = std::env::temp_dir()
            .join(format!("renzora_lean_profile_revert_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Cargo.toml"), MANIFEST).unwrap();

        let on = LeanProfile {
            panic_abort: true,
            opt_level_z: true,
            codegen_units_one: true,
        };
        patch_lean_profile(&dir, on, &mut |_| {}).unwrap();
        patch_lean_profile(&dir, LeanProfile::default(), &mut |_| {}).unwrap();

        let out = std::fs::read_to_string(dir.join("Cargo.toml")).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!out.contains("panic"), "{out}");
        assert!(!out.contains("codegen-units"), "{out}");
        assert!(out.contains("opt-level = 2"), "{out}");
    }

    /// An export copy made before the profile moved off `"s"` still says `"s"`,
    /// the level that crashed lean games in the shadow pass. A default export
    /// must rewrite it rather than build at it.
    #[test]
    fn a_copy_left_at_opt_level_s_is_moved_to_2() {
        let dir = std::env::temp_dir()
            .join(format!("renzora_lean_profile_from_s_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Cargo.toml"), MANIFEST.replace("opt-level = 2", "opt-level = \"s\""))
            .unwrap();

        patch_lean_profile(&dir, LeanProfile::default(), &mut |_| {}).unwrap();

        let out = std::fs::read_to_string(dir.join("Cargo.toml")).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(out.contains("opt-level = 2"), "{out}");
        assert!(!out.contains("\"s\""), "{out}");
    }
}

#[cfg(test)]
mod native_static_tests {
    use super::{declares_dylib, native_plugin_expr};

    #[test]
    fn only_a_dylib_crate_type_is_claimed() {
        assert!(declares_dylib("[lib]\ncrate-type = [\"dylib\"]\n"));
        // `"cdylib"` ends in `dylib`; a loose match would claim a directory the
        // driver cannot compile, and generate an `add_plugins` call for a type
        // that does not exist.
        assert!(!declares_dylib("[lib]\ncrate-type = [\"cdylib\"]\n"));
        assert!(!declares_dylib("[lib]\ncrate-type = [\"cdylib\", \"rlib\"]\n"));
    }

    fn plugin_dir(tag: &str, body: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("renzora_expr_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("src")).unwrap();
        std::fs::write(d.join("src").join("lib.rs"), body).unwrap();
        d
    }

    /// The shape every native plugin in the repository uses.
    #[test]
    fn a_bare_identifier_is_linkable() {
        let d = plugin_dir("bare", "use bevy::prelude::*;\nrenzora::plugin!(SplinePlugin, Runtime);\n");
        assert_eq!(native_plugin_expr(&d).as_deref(), Some("SplinePlugin"));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// `plugin!` takes an EXPRESSION, so these are legal and cannot be pasted
    /// after a `::`. Refusing them here ships the plugin as a file; accepting
    /// them would put a syntax error in generated code the author never wrote.
    #[test]
    fn an_expression_that_is_not_a_path_is_refused() {
        for body in [
            "renzora::plugin!(MyPlugin::default(), Runtime);",
            "renzora::plugin!(MyPlugin { size: 4 }, Runtime);",
            "// renzora::plugin!(Commented, Runtime);",
            "fn main() {}",
        ] {
            let d = plugin_dir("expr", body);
            assert_eq!(native_plugin_expr(&d), None, "accepted {body:?}");
            let _ = std::fs::remove_dir_all(&d);
        }
    }

    /// The single-argument form defaults to `Editor`, and still names a type.
    #[test]
    fn the_scopeless_form_is_read_too() {
        let d = plugin_dir("scopeless", "renzora::plugin!(ToolPlugin);\n");
        assert_eq!(native_plugin_expr(&d).as_deref(), Some("ToolPlugin"));
        let _ = std::fs::remove_dir_all(&d);
    }
}

#[cfg(test)]
mod manifest_patch_tests {
    use super::patch_plugin_manifest;

    fn patched(manifest: &str) -> String {
        let src = std::env::temp_dir()
            .join(format!("renzora_patch_{}_{:?}", std::process::id(), std::thread::current().id()));
        let _ = std::fs::remove_dir_all(&src);
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("Cargo.toml"), manifest).unwrap();
        let dest = src.join("out.toml");
        patch_plugin_manifest(&src, &dest).unwrap();
        let out = std::fs::read_to_string(&dest).unwrap();
        let _ = std::fs::remove_dir_all(&src);
        out
    }

    /// The copy declares its own lints, so cargo does not warn that it inherits
    /// none from the export workspace; a plugin's own `[lints]` is kept.
    #[test]
    fn a_plugin_declares_its_own_lints() {
        let out = patched("[package]\nname = \"p\"\nversion = \"0.1.0\"\n");
        assert!(out.contains("[lints]"), "{out}");
        assert!(!out.contains("workspace = true"), "{out}");
        let own = patched("[package]\nname = \"p\"\nversion = \"0.1.0\"\n\n[lints.rust]\nunused = \"allow\"\n");
        assert!(own.contains("unused = \"allow\""), "{own}");
    }

    /// A plugin names `renzora` by path, and the path that is correct beside the
    /// editor names nothing inside the export workspace: cargo refuses the
    /// entire workspace over it before compiling anything. `bevy` is named by
    /// version, and left alone that pulls a second Bevy from crates.io.
    #[test]
    fn a_plugins_engine_paths_are_repointed() {
        let out = patched(
            "[package]\nname = \"clouds\"\nversion = \"0.1.0\"\n\n             [lib]\ncrate-type = [\"dylib\"]\n\n             [dependencies]\n             bevy = \"0.19\"\n             renzora = { path = \"/somewhere/else/crates/renzora\" }\n",
        );
        // The top of the contract hierarchy, still named `renzora` for the
        // plugin's code, so a plugin using `renzora::net` builds linked in.
        assert!(out.contains("../../crates/shared/renzora_sdk"), "{out}");
        assert!(out.contains("package = \"renzora_sdk\""), "{out}");
        assert!(!out.contains("/somewhere/else"), "{out}");
        assert!(!out.contains("\"0.19\""), "{out}");
        assert!(out.contains("bevy = { path = \"../../bevy\", default-features = false }"), "{out}");
        // The copy is outside the workspace, so inheriting would not resolve.
        assert!(!out.contains("workspace = true"), "{out}");
        // And the crate type has to become an rlib to be linked in.
        assert!(out.contains("rlib"), "{out}");
    }

    /// A Bevy sub-crate goes to its copy in `bevy/`, and the features a plugin
    /// asked for, on either, survive the move.
    #[test]
    fn bevy_dependencies_point_at_the_engines_bevy() {
        let out = patched(
            "[package]\nname = \"x\"\nversion = \"0.1.0\"\n\n             [dependencies]\n             bevy = { version = \"0.19\", default-features = false, features = [\"bevy_pbr\"] }\n             bevy_picking = { version = \"0.19\", default-features = false }\n",
        );
        assert!(!out.contains("0.19"), "{out}");
        assert!(out.contains("path = \"../../bevy\""), "{out}");
        assert!(out.contains("\"bevy_pbr\""), "{out}");
        assert!(out.contains("../../bevy/crates/bevy_picking"), "{out}");
    }

    /// Every other key of the dependency survives the rewrite. Dropping the
    /// features a plugin selected would trade one failure for a stranger one.
    #[test]
    fn repointing_keeps_the_rest_of_the_dependency() {
        let out = patched(
            "[package]\nname = \"panelish\"\nversion = \"0.1.0\"\n\n             [lib]\ncrate-type = [\"dylib\"]\n\n             [dependencies]\n             renzora = { path = \"../../sdk/renzora\", default-features = false,              features = [\"editor\", \"ui\"] }\n",
        );
        assert!(out.contains("../../crates/shared/renzora_sdk"), "{out}");
        assert!(!out.contains("sdk/renzora\""), "{out}");
        assert!(out.contains("renzora_sdk"), "{out}");
        assert!(out.contains("default-features = false"), "{out}");
        // The `ui` feature is what brings the UI framework into a static build.
        assert!(out.contains("\"ui\""), "{out}");
    }

    /// Whatever form the IDE entries take (git, version, or none at all), the
    /// build gets the engine's own crates, and an unrelated dependency is left
    /// exactly as written.
    #[test]
    fn engine_entries_are_replaced_in_every_form() {
        let git = patched(
            "[package]\nname = \"x\"\nversion = \"0.1.0\"\n\n             [dependencies]\n             bevy = { git = \"https://github.com/renzora/engine\", tag = \"r1-alpha8\" }\n             renzora = { git = \"https://github.com/renzora/engine\", tag = \"r1-alpha8\", package = \"renzora_sdk\", features = [\"ui\"] }\n             fastrand = \"2\"\n",
        );
        assert!(!git.contains("github.com"), "{git}");
        assert!(git.contains("path = \"../../bevy\""), "{git}");
        assert!(git.contains("../../crates/shared/renzora_sdk"), "{git}");
        assert!(git.contains("\"ui\""), "{git}");
        assert!(git.contains("fastrand = \"2\""), "{git}");

        let version = patched("[package]\nname = \"x\"\nversion = \"0.1.0\"\n\n[dependencies]\nrenzora = \"1\"\n");
        assert!(!version.contains("renzora = \"1\""), "{version}");
        assert!(version.contains("../../crates/shared/renzora_sdk"), "{version}");

        let none = patched("[package]\nname = \"x\"\nversion = \"0.1.0\"\n");
        assert!(none.contains("path = \"../../bevy\""), "{none}");
        assert!(none.contains("../../crates/shared/renzora_sdk"), "{none}");
    }
}

#[cfg(test)]
mod editor_code_check_tests {
    use super::*;

    fn engine_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    fn plugin(name: &str, files: &[(&str, &str)]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("renzora_editor_check_{}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (path, text) in files {
            let file = dir.join("src").join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        dir
    }

    /// Editor code beside the runtime code (the shape `procedural_tree` and
    /// `vignette` had) is found, with its file and line; the same code moved
    /// into `src/editor.rs` passes; and a name only mentioned in a comment does
    /// not count.
    #[test]
    fn editor_code_is_found_only_outside_the_editor_module() {
        let mixed = plugin(
            "mixed",
            &[("lib.rs", "use bevy::prelude::*;\nuse renzora::{AppEditorExt, InspectorEntry};\n")],
        );
        let split = plugin(
            "split",
            &[
                ("lib.rs", "// Registered from editor.rs, not with register_inspector here.\nuse bevy::prelude::*;\nrenzora::plugin!(P, Runtime);\n"),
                ("editor.rs", "use renzora::{AppEditorExt, InspectorEntry};\n"),
            ],
        );
        // The old shape of water/wind: the code is in editor.rs, but the plugin
        // declares the module itself, so a game build would still compile it.
        let self_declared = plugin(
            "self_declared",
            &[
                ("lib.rs", "mod editor;\nrenzora::plugin!(P, Runtime);\n"),
                ("editor.rs", "use renzora::AppEditorExt;\n"),
            ],
        );
        // Inline editor code inside `renzora::editor!` blocks counts as gated;
        // the same name after the block does not.
        let inline = plugin(
            "inline",
            &[(
                "lib.rs",
                "renzora::editor! {\n    use renzora::{AppEditorExt, InspectorEntry};\n}\nfn build(app: &mut App) {\n    renzora::editor! { app.register_inspector(entry()); }\n}\n",
            )],
        );
        let inline_then_leak = plugin(
            "inline_leak",
            &[("lib.rs", "renzora::editor! { use renzora::AppEditorExt; }\nfn f() -> renzora::InspectorEntry { todo!() }\n")],
        );
        let results = (
            editor_code_outside_editor_module(&mixed, &engine_dir()),
            editor_code_outside_editor_module(&split, &engine_dir()),
            editor_code_outside_editor_module(&self_declared, &engine_dir()),
            editor_code_outside_editor_module(&inline, &engine_dir()),
            editor_code_outside_editor_module(&inline_then_leak, &engine_dir()),
        );
        for dir in [&mixed, &split, &self_declared, &inline, &inline_then_leak] {
            let _ = std::fs::remove_dir_all(dir);
        }
        assert_eq!(results.3, None);
        assert_eq!(results.4.as_deref(), Some("src/lib.rs:2 uses InspectorEntry"));
        assert_eq!(results.0.as_deref(), Some("src/lib.rs:2 uses AppEditorExt"));
        assert_eq!(results.1, None);
        assert_eq!(
            results.2.as_deref(),
            Some("src/lib.rs:1 declares `mod editor` itself; `renzora::plugin!` declares it, and leaves it out of a game build")
        );
    }

    /// The names are read from the contract itself, and include the trait
    /// methods and macros a plugin actually writes.
    #[test]
    fn the_contract_names_come_from_its_source() {
        let names = editor_contract_names(&engine_dir().join("crates/api/renzora_editor_api"));
        for name in ["AppEditorExt", "InspectorEntry", "EditorSelection", "register_inspector", "float_field"] {
            assert!(names.contains(name), "{name} missing from {names:?}");
        }
    }
}

#[cfg(test)]
mod source_release_tests {
    use super::*;

    fn tree_stamped(tag: Option<&str>) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "renzora_src_stamp_{}_{}",
            std::process::id(),
            tag.unwrap_or("none")
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        if let Some(tag) = tag {
            let stamp = crate::templates::TemplateStamp { tag: tag.into(), sha256: String::new() };
            std::fs::write(
                dir.join(crate::templates::TEMPLATE_STAMP),
                serde_json::to_string(&stamp).unwrap(),
            )
            .unwrap();
        }
        dir
    }

    /// The previous nightly's source is refused after an update; this one's is
    /// taken; an unstamped tree is refused whenever there is a tag to compare.
    #[test]
    fn downloaded_source_must_be_this_nightlys() {
        let old = tree_stamped(Some("r1-alpha8-nightly-23nov26"));
        let unstamped = tree_stamped(None);
        let newer = Some("r1-alpha8-nightly-24nov26");
        let results = (
            source_is_this_release(&old, newer),
            source_is_this_release(&old, Some("r1-alpha8-nightly-23nov26")),
            source_is_this_release(&unstamped, newer),
            source_is_this_release(&unstamped, None),
        );
        let _ = std::fs::remove_dir_all(&old);
        let _ = std::fs::remove_dir_all(&unstamped);
        assert_eq!(results, (false, true, false, true));
    }
}

