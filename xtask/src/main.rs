//! `cargo renzora` — native build + stage + run, the local mirror of Docker.
//!
//! Docker gives a contributor two things: a pinned toolchain (so everyone
//! compiles with the same rustc) and a build that arranges the output into a
//! runnable `dist/` layout. The toolchain pin is handled by `rust-toolchain.toml`
//! (rustup auto-selects 1.95.0). This binary handles the second half WITHOUT a
//! container, for the host platform only:
//!
//!   1. `cargo build --profile dist --workspace` — compile BOTH executables
//!      (`renzora`, the runtime/shipped game, and `renzora-editor`). One
//!      invocation: the ~700 shared crates compile once and are linked into
//!      both binaries, plugin crates among them.
//!   2. Stage `dist/<platform>/`: the two executables + the shared libraries +
//!      the OpenXR loader beside each other.
//!   3. (`run` only) launch the staged editor.
//!
//! ## The shared libraries
//!
//! `renzora_app`'s default features include `dynamic_linking`, so Bevy lives in
//! one `bevy_dylib` that both executables import rather than a private copy
//! baked into each. Measured on Windows, that took the pair from 460 MB to
//! 397 MB, and it takes relinking the whole of Bevy out of every build.
//!
//! It is also the prerequisite for a plugin ever holding `&mut World`: Rust
//! derives a type's `TypeId` from how it was compiled, so two independently
//! linked copies of Bevy disagree about what `Transform` is. One shared image
//! means one answer.
//!
//! Two files therefore have to land beside the executables, and a missing one
//! is not a clean error — the OS loader refuses the binary before `main`:
//!
//!   * `bevy_dylib.<ext>`, from `target/dist/`.
//!   * `std-<hash>.<ext>`, from the rustc sysroot. This one is easy to forget
//!     because nothing in the workspace asks for it: linking *any* dylib makes
//!     rustc link std dynamically too, so it arrives as a side effect of
//!     `dynamic_linking` rather than of `prefer-dynamic` (which this repo does
//!     not set). The filename hashes the toolchain, so it must be re-staged
//!     whenever `rust-toolchain.toml` moves.
//!
//! The editor is still a second *executable* rather than the removable
//! `renzora_editor.dll` it used to be. That is unrelated to the above and has
//! not changed: `renzora_viewport::external_runtime` spawns `renzora` as a child
//! process for play mode, so both binaries must be staged together regardless.
//!
//! Why a staging step at all: `cargo run` leaves the executables in
//! `target/dist/` with the shared libraries they import scattered among ~700
//! other build artefacts, and nothing arranges the layout the OS loader and the
//! editor both expect — the exe pair, the shared images beside them, `sdk/` and
//! `plugins/` alongside. Step 2 is the one thing `cargo run` can't do, and the
//! only reason `cargo renzora` exists.
//!
//! `plugins/` is NOT staged into. It belongs to the editor: the marketplace
//! installs there, and a plugin is built where it is installed. Nothing in this
//! repository writes to it, which is also why nothing in this repository sweeps
//! it. The one thing a build does there is ask the staged binary to compile
//! what is stale (`build_installed_plugins`), so the editor does not have to on
//! launch.
//!
//! Cross-platform builds stay Docker-only (`renzora build` / `build-all.sh`):
//! this tool only ever produces artifacts for the machine it runs on.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

mod api_docs;
mod bench;
mod bevy_source;
mod bundle;
mod coverage;
mod dlss;
mod sdk;
mod sync;
mod wasm;
mod web_serve;

/// Host-platform naming. Filled at compile time from `cfg!` because xtask is
/// built for — and run on — the very platform it stages for.
pub(crate) struct Platform {
    /// `dist/<dir>` — matches `build-all.sh`'s platform directory names.
    dir: &'static str,
    /// Shared-library extension, no dot (`dll` / `so` / `dylib`).
    pub(crate) ext: &'static str,
    /// `lib` on Unix, empty on Windows — the Cargo dylib filename prefix.
    lib_prefix: &'static str,
    /// `.exe` on Windows, empty elsewhere.
    exe_suffix: &'static str,
}

fn platform() -> Platform {
    // Arch only distinguishes the dist dir name (x64 vs arm64); the binaries are
    // always native, so we never cross-target here.
    let arm = cfg!(target_arch = "aarch64");
    if cfg!(target_os = "windows") {
        Platform {
            dir: if arm { "windows-arm64" } else { "windows-x64" },
            ext: "dll",
            lib_prefix: "",
            exe_suffix: ".exe",
        }
    } else if cfg!(target_os = "macos") {
        Platform {
            dir: if arm { "macos-arm64" } else { "macos-x64" },
            ext: "dylib",
            lib_prefix: "lib",
            exe_suffix: "",
        }
    } else {
        Platform {
            dir: if arm { "linux-arm64" } else { "linux-x64" },
            ext: "so",
            lib_prefix: "lib",
            exe_suffix: "",
        }
    }
}

fn main() -> ExitCode {
    // Resolve the workspace root from this crate's manifest dir (`<root>/xtask`)
    // so `cargo renzora` works regardless of the caller's cwd.
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives at <repo>/xtask")
        .to_path_buf();

    // A leading flag (`cargo renzora --bundle`) means the default command, not
    // an unknown one.
    let cmd = std::env::args()
        .nth(1)
        .filter(|a| !a.starts_with("--"))
        .unwrap_or_else(|| "run".to_string());
    let plat = platform();

    // `sync` and `remove` REPAIR a workspace (they prune the dangling generated
    // dependency that stops it loading), so they have to keep working on a
    // machine that cannot yet link. `shell` IS the thing that gives a NixOS
    // host the libraries the preflight is looking for, so running it first
    // would reject the one command meant to fix it. Every other command
    // compiles something.
    if !matches!(cmd.as_str(), "sync" | "remove" | "shell") {
        if let Some(code) = maybe_reexec_in_nix_shell(&repo) {
            return code;
        }
        if let Err(code) = preflight_host_deps() {
            return code;
        }
    }

    match cmd.as_str() {
        // Build + stage + launch — the default `cargo renzora`.
        //
        // **Flat, pipelined boot**, because the runtime only takes the XR path
        // when asked with `--xr`. Editing in VR is `cargo renzora xr`; shipping a
        // VR game is unaffected (the runtime binary's `--vr` path is separate).
        "run" => {
            let out = match build_and_stage(&repo, &plat, &[]) {
                Ok(out) => out,
                Err(code) => return code,
            };
            launch(&repo, &out, &plat, false)
        }
        // Build + stage + launch the XR-capable editor.
        //
        // Passes `--xr`, which is the only thing that turns the XR path on.
        // Boots with the XR plugins and *without* pipelined rendering, which is
        // what the headset compositor needs (it wants synchronous submission).
        // Expect a lower flat-screen frame rate — that is inherent to the boot,
        // not a regression.
        "xr" => {
            let out = match build_and_stage(&repo, &plat, &[]) {
                Ok(out) => out,
                Err(code) => return code,
            };
            launch(&repo, &out, &plat, true)
        }
        // Build + stage only — produce the dist/ folder, don't launch.
        //
        // `--bundle` additionally wraps the result in the shape that ships: an
        // AppImage on Linux, a `.app` on macOS, nothing on Windows (where a flat
        // folder already is the shipping layout). Opt-in because wrapping moves
        // the binary out from under the launch step and makes every local build
        // pay for `mksquashfs`; the CI desktop lanes ask for it, a contributor
        // iterating does not. See `bundle.rs` for why it has to exist at all.
        "dist" => match build_and_stage(&repo, &plat, &[]) {
            Ok(out) => {
                if std::env::args().any(|a| a == "--bundle") {
                    if let Err(e) = bundle::wrap(&repo, &out, &plat) {
                        eprintln!("[xtask] error: could not bundle {}: {e}", out.display());
                        return ExitCode::FAILURE;
                    }
                }
                println!("[xtask] staged {}", out.display());
                ExitCode::SUCCESS
            }
            Err(code) => code,
        },
        // Regenerate ONLY the plugin SDK, without rebuilding or restaging
        // anything else. Every staged build already refreshes it (see
        // `build_and_stage`); this is for when that is all you want to redo.
        // Optional flags exist for `docker/build-all.sh`, which stages every
        // platform from one checkout and therefore cannot use any of the
        // defaults: `--target-dir target/editor`, `--target <triple>` for a cross
        // build, and `--out` because the container's layout is its own.
        //
        // Without these the container had no way to stage an SDK at all, so
        // every published release shipped without one — the archive step in
        // `package-release.sh` found no `sdk/` and silently produced nothing.
        "sdk" => {
            let argv: Vec<String> = std::env::args().skip(2).collect();
            // The features the staged build was made with, so this re-reads
            // that build: given on the command line, or else the ones a plain
            // `cargo renzora` build would have picked here.
            let features = match flag_value(&argv, "--features") {
                Some(list) => list.split(',').map(str::to_string).collect(),
                None => dlss::detect().map(|_| vec!["dlss".to_string()]).unwrap_or_default(),
            };
            let from = sdk::From {
                target_dir: flag_value(&argv, "--target-dir"),
                target: flag_value(&argv, "--target"),
                features,
            };
            let out_dir = flag_value(&argv, "--out")
                .map(PathBuf::from)
                .unwrap_or_else(|| repo.join("dist").join(plat.dir));
            match sdk::build_from(&repo, &plat, &out_dir, &from) {
                Ok(out) => {
                    println!("[xtask] staged {}", out.display());
                    ExitCode::SUCCESS
                }
                Err(code) => code,
            }
        }
        // Profiling build + stage + launch — same as `run` but compiles the
        // `profiling` feature in, which re-adds Bevy's Tracy instrumentation
        // (per-system + render-node CPU zones, GPU-pass zones, frame marks). Use
        // it with a running Tracy server to get the full flame graph + per-system
        // Statistics. It recompiles `bevy_dylib` with `trace_tracy`, so prebuilt
        // community plugins won't load against it — everything built here from
        // source still matches (CLAUDE.md §3).
        //
        // Boots flat and pipelined, like every other lane — the XR path is
        // opt-in. Pass `--xr` when the headset is the thing under the
        // microscope, and expect the profile to be dominated by the render
        // sub-app running inline on the main thread (~11.6 ms of a 27 ms frame),
        // which is inherent to that boot rather than something to optimise.
        "profile" => {
            let out = match build_and_stage(&repo, &plat, &["profiling"]) {
                Ok(out) => out,
                Err(code) => return code,
            };
            launch(&repo, &out, &plat, false)
        }
        // Delete a plugin crate and every reference to it, in one process — the
        // only safe way to do it. See `sync::remove`.
        "remove" => {
            let Some(name) = std::env::args().nth(2) else {
                eprintln!("[xtask] usage: cargo renzora remove <crate-name>");
                return ExitCode::from(2);
            };
            match sync::remove(&repo, &name) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("[xtask] {e}");
                    ExitCode::FAILURE
                }
            }
        }
        // Regenerate the plugin wiring from the plugin declarations
        // under `crates/`. Runs automatically before every build; standalone
        // here for the case where you want the diff without a compile, and with
        // `--check` for CI, which must fail if a declaration was added without
        // committing the regenerated files.
        "sync" => {
            let check = std::env::args().any(|a| a == "--check");
            match sync::sync(&repo, check) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("[xtask] {e}");
                    ExitCode::FAILURE
                }
            }
        }
        // Measure line coverage and enforce the per-crate ratchet in
        // `coverage-floors.txt`. See `coverage.rs` for why the gate is per-crate
        // and never a single workspace threshold.
        //
        //   cargo renzora coverage                  workspace, print the table
        //   cargo renzora coverage --check          fail if any crate regressed
        //   cargo renzora coverage --bless          record the current numbers
        //   cargo renzora coverage --report-only    re-read the last run's lcov
        //
        // This is the one command that deliberately builds outside
        // `target/dist`: instrumentation changes the fingerprint of every crate,
        // so cargo-llvm-cov keeps its artifacts in `target/llvm-cov-target/`.
        // That tree is disposable — delete it when you need the disk back.
        "coverage" => {
            let args: Vec<String> = std::env::args().skip(2).collect();
            coverage::run(&repo, &args)
        }
        // Build + stage the two WEB bundles into `dist/web-wasm32/`, the same
        // place and layout the container's `build_wasm` lane produces, then
        // serve them on localhost and open the editor (`--no-serve` stops
        // after staging).
        //
        // The one `cargo renzora` command that cross-compiles — every other
        // builds for the host. Nothing links a host artefact here, so that costs
        // nothing; the point of the target is that it runs in a browser.
        "wasm" => {
            let args: Vec<String> = std::env::args().skip(2).collect();
            wasm::build_and_stage(&repo, &args)
        }
        // Profile the staged engine on a copy of a project, off-screen and
        // unattended, and compare with a saved run. See `bench.rs`.
        "bench" => {
            let argv: Vec<String> = std::env::args().skip(2).collect();
            bench::run(&repo, &plat, &argv)
        }
        // Regenerate the script function reference from the staged engine.
        // See `api_docs.rs`.
        "api-docs" => api_docs::run(&repo, &plat),
        // Drop into an interactive `nix develop` from the repo's flake.nix.
        //
        // The same shell `cargo renzora` enters on NixOS, but held open so the
        // whole workspace is usable from it: `cargo check --profile dist`,
        // `cargo clippy --profile dist`, `cargo test -p <crate>` all find
        // clang / mold / pkg-config and the X11 / Wayland / vulkan / openssl /
        // fontconfig libs the preflight otherwise cannot. The direnv-free
        // equivalent of its "enter the directory, have the shell" flow — one
        // explicit command instead of a `.envrc` + `direnv allow`.
        //
        // No-op off NixOS (the host already provides those libs) and when
        // already inside a shell (every command here would work without it).
        "shell" => enter_nix_shell(&repo),
        // Fail if anything built on Bevy comes from crates.io instead of
        // `bevy/` or `vendor/`. Runs before every build; standalone for CI.
        // See `bevy_source.rs`.
        "check-bevy" => match bevy_source::check(&repo) {
            Ok(()) => {
                println!("[xtask] every Bevy crate in the build comes from bevy/");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("[xtask] error: {e}");
                ExitCode::FAILURE
            }
        },
        other => {
            eprintln!(
                "[xtask] unknown command '{other}' \
                 (expected: run | xr | dist | sdk | wasm [--no-opt] [--no-serve] | profile | \
                 coverage [--check|--bless] | sync [--check] | check-bevy | remove <crate-name> | \
                 bench --project <dir> | api-docs | shell)"
            );
            ExitCode::from(2)
        }
    }
}

fn build_and_stage(repo: &Path, plat: &Platform, features: &[&str]) -> Result<PathBuf, ExitCode> {
    // Wire in any plugin crate whose plugin declaration isn't reflected
    // in the generated lists yet — this is what makes "drop a crate into
    // `crates/`" the whole job. Cheap (a source scan) and a no-op when nothing
    // moved, so it runs before every build rather than being something to
    // remember.
    if let Err(e) = sync::sync(repo, false) {
        eprintln!("[xtask] plugin sync failed: {e}");
        return Err(ExitCode::FAILURE);
    }
    // One Bevy, from `bevy/`: a second one from crates.io builds fine and fails
    // only at runtime, so it is caught here, before the compile. See
    // `bevy_source.rs`.
    if let Err(e) = bevy_source::check(repo) {
        eprintln!("[xtask] error: {e}");
        return Err(ExitCode::FAILURE);
    }
    // DLSS whenever this machine can build it; see `dlss.rs`.
    let dlss_sdk = dlss::detect();
    let mut features = features.to_vec();
    if dlss_sdk.is_some() {
        features.push("dlss");
    }
    if !build(repo, &features) {
        eprintln!("[xtask] cargo build failed");
        return Err(ExitCode::FAILURE);
    }
    match stage(repo, plat) {
        Ok(out) => {
            // `RENZORA_DLSS_LIBS=0` compiles DLSS in but leaves NVIDIA's
            // libraries out: the official downloads, where the Solari
            // inspector fetches them on machines that can run them.
            let stage_libs = std::env::var("RENZORA_DLSS_LIBS").map_or(true, |v| v != "0");
            if let Some(sdk) = dlss_sdk.as_ref().filter(|_| stage_libs) {
                if let Err(e) = dlss::stage(sdk, &out) {
                    eprintln!("[xtask] WARN: could not stage the DLSS libraries: {e}");
                }
            }
            // The plugin SDK, beside the binaries it was cut from. An SDK only
            // works against its own engine build — every metadata filename
            // hashes the build configuration — so regenerating it here is what
            // stops a stale one from ever sitting next to a fresh editor. It hardlinks,
            // so it costs neither disk nor noticeable time (see `sdk.rs`).
            sdk::build(repo, plat, &out, &features)?;
            build_installed_plugins(&out, plat);
            Ok(out)
        }
        Err(e) => {
            eprintln!("[xtask] staging failed: {e}");
            // On Windows this is almost always one thing, and the OS error says
            // nothing about which process. Guessing costs minutes; saying so costs
            // a line.
            if e.kind() == std::io::ErrorKind::PermissionDenied
                || e.raw_os_error() == Some(32)
            {
                eprintln!(
                    "[xtask] a file in dist/ is open in another process — usually a \
                     running editor holding renzora.exe. Close it and re-run.\n\
                     [xtask] to reload just a plugin WITHOUT closing the editor: \
                     cargo renzora plugin <name>"
                );
            }
            Err(ExitCode::FAILURE)
        }
    }
}

/// Compile the plugins installed in `dist/<platform>/plugins/`, here in the
/// build's terminal, by asking the staged binary to (`--build-plugins`).
///
/// Left to the editor, they were compiled on its first launch: a setup window
/// that built them all, then a restart into the editor. In a source checkout
/// that was every build, since a plugin goes stale whenever the engine moves.
/// The staged binary does it rather than this crate because the compiler
/// invocation lives in `renzora_native_build`, which xtask must not depend on
/// (see `xtask/Cargo.toml`); running the binary keeps one implementation.
///
/// Never fails the build. A plugin that does not compile is reported and
/// skipped, and the editor names it in Settings, exactly as it would have.
fn build_installed_plugins(out: &Path, plat: &Platform) {
    let has_plugins = std::fs::read_dir(out.join("plugins"))
        .map(|mut d| d.next().is_some())
        .unwrap_or(false);
    if !has_plugins {
        return;
    }
    let bin = out.join(format!("renzora{}", plat.exe_suffix));
    println!("[xtask] building installed plugins");
    // Piped and echoed rather than inherited. On Windows `renzora.exe` is a GUI
    // subsystem program, which does not get the console's handles from an
    // inherited stdout, so everything it printed vanished and this step looked
    // like it did nothing. A pipe reaches it whatever its subsystem.
    let child = Command::new(&bin)
        .arg("--build-plugins")
        .current_dir(out)
        .stdout(std::process::Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => {
            eprintln!("[xtask] WARN: could not run {}: {e}; the editor will build plugins on launch", bin.display());
            return;
        }
    };
    if let Some(stdout) = child.stdout.take() {
        use std::io::BufRead;
        for line in std::io::BufReader::new(stdout).lines().map_while(Result::ok) {
            println!("{line}");
        }
    }
    match child.wait() {
        Ok(s) if s.success() => {}
        Ok(s) => eprintln!("[xtask] WARN: plugin build exited {s}; the editor will retry on launch"),
        Err(e) => eprintln!("[xtask] WARN: plugin build: {e}"),
    }
}

/// Compile the workspace exactly as the container's editor lane does
/// (`build-all.sh`): the whole workspace on the `dist` profile, minus the
/// mobile crates (cdylib/staticlib targets that don't belong in a desktop
/// build) and minus this helper itself.
fn build(repo: &Path, features: &[&str]) -> bool {
    let profile = profile();
    let mut args: Vec<String> = [
        "build",
        "--profile",
        &profile,
        "--workspace",
        "--exclude",
        "renzora-android",
        "--exclude",
        "renzora-ios",
        // Built below, on its own. See `build_companion`.
        "--exclude",
        COMPANION_PACKAGE,
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    // Enable the requested workspace features (e.g. `profiling`). Applied under
    // `--workspace`, cargo turns the feature on for the members that define it
    // (`renzora_app` + `renzora_runtime`) and leaves the rest alone; feature
    // unification then propagates the Bevy features to the one shared `bevy_dylib`.
    if !features.is_empty() {
        args.push("--features".to_string());
        args.push(features.join(","));
    }
    println!("[xtask] cargo {}", args.join(" "));
    let ok = cargo_command()
        .current_dir(repo)
        .args(&args)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    ok && build_companion(repo, &profile) && build_updater(repo)
}

/// The standalone companion's package; its binary is `renzora-companion`.
const COMPANION_PACKAGE: &str = "renzora_companion_server";

/// Build the standalone companion (`crates/renzora_companion_server`).
///
/// In an invocation of its own because cargo resolves features once per
/// invocation, across every package it selected. The companion uses a few
/// engine crates with their optional `bevy` feature off; built inside the
/// `--workspace` build, the engine's own use of those crates turns `bevy` back
/// on, and the companion links the engine it exists to leave out.
/// `cargo renzora check-bevy` reads its graph the same way, alone.
///
/// Fatal, like the workspace build: the editor starts it when
/// `RENZORA_COMPANION_SERVER` is set, and a stale one beside a new editor
/// would speak an old protocol.
fn build_companion(repo: &Path, profile: &str) -> bool {
    let args = ["build", "--profile", profile, "-p", COMPANION_PACKAGE];
    println!("[xtask] cargo {}", args.join(" "));
    cargo_command()
        .current_dir(repo)
        .args(args)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Build the update sidecar (`tools/updater`).
///
/// Its own workspace, like `plugins/*`, so `--workspace` never sees it — and it
/// has to ship beside the editor or Help ▸ Check for Updates can find and
/// download an update with nothing to install it.
///
/// Never fatal: a missing sidecar costs the in-place update and nothing else.
/// The editor notices it isn't there and tells you to download the new version
/// by hand, which is a fine outcome for a dev build that will be rebuilt in a
/// minute anyway.
fn build_updater(repo: &Path) -> bool {
    let dir = repo.join("tools").join("updater");
    if !dir.join("Cargo.toml").exists() {
        return true;
    }
    println!("[xtask] cargo build --profile dist (updater)");
    let ok = cargo_command()
        .current_dir(&dir)
        .args(["build", "--profile", "dist"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !ok {
        eprintln!("[xtask] WARN: update sidecar failed to build — in-place updates disabled");
    }
    true
}

/// Port of `build-all.sh`'s `copy_shared_libs`: arrange `target/dist/` into a
/// clean, runnable `dist/<platform>/`.
fn stage(repo: &Path, plat: &Platform) -> std::io::Result<PathBuf> {
    // The profile name IS the target-dir subdirectory, so staging follows
    // whatever `build` just produced rather than assuming `dist`.
    let src = repo.join("target").join(profile());
    let out = repo.join("dist").join(plat.dir);
    let plugins = out.join("plugins");
    std::fs::create_dir_all(&plugins)?;

    // Wipe prior artifacts so a removed binary or shared library doesn't linger
    // in dist/. Only the exe + shared libs are swept; any other dist content
    // (configs, assets a packager dropped in) is left alone.
    //
    // NOT `plugins/`. Nothing staged there is ours any more — the directory now
    // holds what the marketplace installed and what a user dropped in, and a
    // sweep of every `.so` in it would delete exactly that. It was swept when
    // xtask put the files there; it must not be now that it doesn't.
    clean_artifacts(&out, plat)?;

    // ── The two executables ──────────────────────────────────────────────────
    // `renzora`        the runtime / shipped game — the ONLY binary an export
    //                  copies. Contains no editor crate.
    // `renzora-editor` the editor. A separate executable rather than a loadable
    //                  bundle because play mode spawns `renzora` as a child
    //                  process, so the pair ships together either way.
    let bin_name = format!("renzora{}", plat.exe_suffix);
    let host_bin = out.join(&bin_name);
    link_or_copy(&src.join(&bin_name), &host_bin)?;
    #[cfg(unix)]
    make_executable(&host_bin)?;

    // The standalone companion, which the editor starts beside itself. Missing
    // is not fatal here: the editor then starts the engine companion instead.
    let companion_name = format!("renzora-companion{}", plat.exe_suffix);
    let companion_src = src.join(&companion_name);
    if companion_src.exists() {
        let companion_bin = out.join(&companion_name);
        link_or_copy(&companion_src, &companion_bin)?;
        #[cfg(unix)]
        make_executable(&companion_bin)?;
    }

    // The update sidecar, from its own target dir (own workspace).
    let updater_name = format!("renzora-update{}", plat.exe_suffix);
    let updater_src = repo
        .join("tools")
        .join("updater")
        .join("target")
        .join("dist")
        .join(&updater_name);
    if updater_src.exists() {
        let updater_bin = out.join(&updater_name);
        link_or_copy(&updater_src, &updater_bin)?;
        #[cfg(unix)]
        make_executable(&updater_bin)?;
    }

    // ── The editor image ─────────────────────────────────────────────────────
    // One binary, and the presence of this file is what makes it the editor.
    // `renzora` looks for it beside itself at startup; without it the same
    // executable is the shipped game, which is why an export simply does not
    // stage it rather than shipping a different binary.
    //
    // A `dylib`, not a second `.exe`. That was possible again the moment Bevy
    // became a shared image: the editor takes `&mut App` across the boundary,
    // which is sound only while both sides link one `bevy_dylib`, one
    // `renzora_dylib` (which carries the UI framework) and one
    // `renzora_runtime_dylib`.
    let editor_name = format!("{}renzora_editor.{}", plat.lib_prefix, plat.ext);
    let editor_src = src.join(&editor_name);
    if editor_src.exists() {
        link_or_copy(&editor_src, &out.join(&editor_name))?;
    } else {
        eprintln!(
            "[xtask] WARN: {} missing — staged a runtime-only tree (build with `cargo dist`)",
            editor_name
        );
    }

    // ── OpenXR loader (VR) ───────────────────────────────────────────────────
    // The Khronos loader every OpenXR app must ship: `openxr::Entry::load()`
    // (the `--vr` boot / XR-capable editor probe) LoadLibrary's it from beside
    // the exe. Vendored under tools/openxr; Windows-only for now.
    if plat.ext == "dll" {
        let loader = repo.join("tools/openxr/openxr_loader.dll");
        if loader.exists() {
            link_or_copy(&loader, &out.join("openxr_loader.dll"))?;
        } else {
            eprintln!("[xtask] WARN: tools/openxr/openxr_loader.dll missing — VR won't initialize");
        }
    }

    // ── The shared libraries ─────────────────────────────────────────────────
    // AFTER the executables, because which ones to stage is read from their
    // import tables — there is nothing to read before they are copied. Getting
    // this order wrong stages no dylibs at all and produces a dist/ that cannot
    // start, which is exactly the failure this approach exists to prevent.
    stage_shared_libs(&src, &out, plat)?;

    // ── Engine resources ─────────────────────────────────────────────────────
    // Under `resources/` rather than at the root, where a loose `icon.png` sits
    // beside `renzora` and the shared libraries and says nothing about which of
    // them it belongs to — the editor's icon, the exported game's default, or
    // something safe to delete. The install's other directories each answer that
    // question by name (`plugins/`, `sdk/`, `tools/`) and this one does too.
    //
    // Staged at all because a DOWNLOADED editor has no repository to read from,
    // and the exporter needs a real icon to fall back on: `appimagetool` refuses
    // an AppDir whose `.desktop` names a file that is not there, and a `.app`
    // with no icon shows the generic application icon, which reads as a broken
    // bundle. The author's own icon still wins; this is the default for a
    // project that set none.
    let icon = repo.join("icon.png");
    if icon.is_file() {
        let resources = out.join("resources");
        std::fs::create_dir_all(&resources)?;
        link_or_copy(&icon, &resources.join("icon.png"))?;
    }

    // No plugin pass. In-workspace plugins are rlibs linked straight into the
    // binaries staged above, and third-party ones arrive through the marketplace
    // into `plugins/`, which the editor owns. A build tool that also wrote there
    // could only fight it.

    // Native macOS dylibs record their absolute build path as the install name;
    // rewrite to @rpath so the relocated dist/ folder actually resolves at run.
    #[cfg(target_os = "macos")]
    fixup_macos(&out);

    let root = std::fs::read_dir(&out)?.flatten().filter(|e| e.path().is_file()).count();
    println!("[xtask] staged {} ({root} root files)", out.display());
    Ok(out)
}

/// Copy the shared libraries both executables import into `dist/<platform>/`.
///
/// Both are hard failures rather than warnings, because a missing one does not
/// produce a clean error at runtime: the OS loader refuses the executable before
/// `main` is reached, and the message names a hashed filename rather than
/// anything a reader can act on. Failing here, with a path, is the only place
/// that mistake is cheap to diagnose.
fn stage_shared_libs(src: &Path, out: &Path, plat: &Platform) -> std::io::Result<()> {
    // WHICH dylibs to stage is read from the executables' own import tables, not
    // by searching `deps/` for a likely-looking name.
    //
    // `deps/` routinely holds several `-C metadata` variants of one crate: a
    // `cargo test -p <package>` resolves features differently from a
    // `--workspace` build and leaves a second `bevy_dylib` behind. Taking "the
    // first one `read_dir` yields" then stages a dylib the binary does not
    // import, producing a dist/ that looks complete and dies before `main` with
    // a Windows dialog naming a hashed file nobody can place:
    //
    //     bevy_dylib-be9a16d285af241b.dll was not found
    //
    // An import table cannot drift from the binary carrying it, so it is the
    // only source that is right by construction. Same lesson as the SDK artifact
    // list, in a different place.
    //
    // Both executables are scanned: they are built from one `--workspace`
    // invocation and so agree today, but staging what each one actually asks for
    // costs nothing and cannot be wrong.
    // The copies cargo leaves in the profile directory itself, not `deps/`. Rust
    // 1.100's cargo stopped writing `deps/` (each crate's output now lives in
    // `build/<crate>/<hash>/out/`), so `deps/` held whatever an older toolchain
    // last put there: a staged tree whose shared images imported the previous
    // `std-<hash>.dll`, and an editor that died before `main` with 0xc0000135.
    // The final dylibs are placed in the profile directory under either layout.
    let mut wanted = std::collections::BTreeSet::new();
    // The executable and the editor image both import shared libraries, and the
    // image imports more of them than the exe does — it is the editor, so it
    // pulls the UI toolkit and every editor crate's dependencies. Asking both is
    // what keeps a staged tree complete now that the editor is a library rather
    // than a second executable that was scanned here.
    let host_binaries = [
        format!("renzora{}", plat.exe_suffix),
        format!("{}renzora_editor.{}", plat.lib_prefix, plat.ext),
    ];
    for name in &host_binaries {
        let path = out.join(name);
        if path.is_file() {
            wanted.extend(imported_libs(&path, plat));
        }
    }
    // The profile directory first, then `deps/`: cargo does not lift every
    // dylib out of `deps/` on every platform, and on macOS `renzora_dylib` was
    // found only there (the SDK stager names it `deps/librenzora_dylib.dylib`).
    for name in &wanted {
        if let Some(from) = [src.join(name), src.join("deps").join(name)]
            .into_iter()
            .find(|p| p.is_file())
        {
            link_or_copy(&from, &out.join(name))?;
        }
    }

    // `std-<hash>` is named by the same import tables, but lives somewhere else:
    // the hash covers the toolchain, and nothing in `target/` holds a copy.
    // `--print target-libdir` resolves to the sysroot's per-target lib dir.
    let libdir = Command::new("rustc")
        .args(["--print", "target-libdir"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim().to_string()))
        .ok_or_else(|| {
            std::io::Error::other("`rustc --print target-libdir` failed — is rustc on PATH?")
        })?;
    for name in &wanted {
        let from = libdir.join(name);
        if from.is_file() {
            // The one source that is routinely on another volume — the rustup
            // sysroot. `link_or_copy` falls back for it without special-casing.
            link_or_copy(&from, &out.join(name))?;
        }
    }

    // Every name the binaries asked for has to have been found somewhere. A miss
    // is fatal rather than a warning, because the alternative is a dist/ that
    // starts no process and prints no error — the OS loader refuses it before
    // `main`, naming only a hashed filename.
    if let Some(missing) = wanted.iter().find(|n| !out.join(n).is_file()) {
        return Err(std::io::Error::other(format!(
            "{missing} is imported by the engine binaries but was found in none of \
             {}, {} and {}",
            src.display(),
            src.join("deps").display(),
            libdir.display()
        )));
    }
    Ok(())
}

/// The Rust shared libraries an executable imports, by exact filename.
///
/// Read by scanning for the literal names rather than by walking the PE/ELF
/// import directory: the names are null-terminated strings in the binary, xtask
/// carries no dependencies to parse object files with, and a false positive
/// would have to be a string that is already the filename we would copy.
///
/// Restricted to the three stems that are ours to stage. System libraries
/// (`KERNEL32`, `VCRUNTIME140`) are the platform's business, and the `windows`
/// crate's import libraries are the SDK's.
fn imported_libs(exe: &Path, plat: &Platform) -> Vec<String> {
    let Ok(bytes) = std::fs::read(exe) else {
        return Vec::new();
    };
    let mut out = std::collections::BTreeSet::new();
    // Every shared image, plus the Rust std the binary imports. A stem missing
    // from this list is not staged, and the binary then fails to start with
    // Windows' "code execution cannot proceed" dialog naming it.
    for stem in ["bevy_dylib", "renzora_dylib", "std"] {
        let prefix = format!("{}{stem}", plat.lib_prefix);
        let suffix = format!(".{}", plat.ext);
        let pat = prefix.as_bytes();
        let mut i = 0;
        while let Some(at) = find_bytes(&bytes[i..], pat) {
            let start = i + at;
            // A filename is short; cap the scan so a stray match cannot run away.
            //
            // Cut at the terminating NUL BEFORE decoding. This used to decode
            // the whole 96-byte window and split afterwards, so whatever binary
            // data followed the name had to be valid UTF-8 too. In a Mach-O
            // the next load command starts right after the padding, and when it
            // held a byte like 0xE8 the decode failed and the import was dropped
            // without a word: macOS staged no `librenzora_dylib.dylib`, and the
            // published app died in dyld with "Library not loaded".
            let end = (start + 96).min(bytes.len());
            let window = &bytes[start..end];
            let window = &window[..window.iter().position(|&b| b == 0).unwrap_or(window.len())];
            if let Some(name) = std::str::from_utf8(window)
                .ok()
                .filter(|s| s.ends_with(&suffix))
                // `std` must not match `std_detect` or similar: after the stem
                // there is either the extension or `-<hash>`.
                .filter(|s| {
                    let rest = &s[prefix.len()..s.len() - suffix.len()];
                    rest.is_empty()
                        || (rest.starts_with('-')
                            && rest[1..].chars().all(|c| c.is_ascii_hexdigit()))
                })
            {
                out.insert(name.to_string());
            }
            i = start + pat.len();
        }
    }
    out.into_iter().collect()
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Launch the staged editor. cwd = repo root so the editor resolves project
/// assets the same way a plain `cargo run` does; plugins resolve via the loader's
/// `<exe-dir>/plugins/` scan, independent of cwd.
///
/// `force_xr` appends `--xr` (the `xr` command). Otherwise the flag is simply
/// forwarded like any other passthrough argument, because the runtime reads it
/// itself: XR-capable boot is opt-in there, so a launch that says nothing gets
/// the flat, pipelined editor.
///
/// This used to work the other way round — the runtime booted XR whenever a
/// runtime was reachable, and every lane here had to inject `RENZORA_NO_XR=1` to
/// get a normal editor. Inverting it in the runtime deleted the workaround.
fn launch(repo: &Path, out: &Path, plat: &Platform, force_xr: bool) -> ExitCode {
    let mut extra: Vec<String> = std::env::args().skip(2).collect();

    // One binary. `renzora` is the editor when `renzora_editor.<dll|so|dylib>`
    // sits beside it and the game when it does not, so there is no second
    // executable to choose between any more — this used to pick between
    // `renzora-editor` and `renzora`, from the years the editor was its own
    // exe.
    //
    // `--server`, `--host` and `--vr` still matter, but to the binary rather
    // than to this: it reads them in `main` to boot headless, as a listen
    // server, or into a headset, and each of those is never an editor session
    // even with the image present. So they are simply forwarded.
    let bin = out.join(format!("renzora{}", plat.exe_suffix));
    if !bin.exists() {
        eprintln!("[xtask] {} was not staged", bin.display());
        return ExitCode::FAILURE;
    }
    println!("[xtask] launching {}", bin.display());
    if force_xr && !extra.iter().any(|a| a == "--xr") {
        extra.push("--xr".to_string());
    }
    let mut cmd = Command::new(&bin);
    cmd.current_dir(repo).args(&extra);
    match cmd.status() {
        Ok(s) => s.code().map(|c| ExitCode::from(c as u8)).unwrap_or(ExitCode::SUCCESS),
        Err(e) => {
            eprintln!("[xtask] failed to launch {}: {e}", bin.display());
            ExitCode::FAILURE
        }
    }
}

// ── small helpers ────────────────────────────────────────────────────────────

/// Honor cargo's chosen toolchain when xtask is itself invoked via cargo.
/// The canonical Linux host build dependencies, per package manager.
///
/// The Debian row is the SECOND SOURCE OF TRUTH — keep it in lockstep with
/// `docker/base/Dockerfile` and the native Linux lane in
/// `.github/workflows/build-engine.yml`. All three describe the same set from a
/// different angle: container, CI runner, contributor's machine.
///
/// Every row holds the same libraries in the same order; only the names differ,
/// and they differ a lot — ALSA's headers are `libasound2-dev` on Debian,
/// `alsa-lib-devel` on Fedora and plain `alsa-lib` on Arch, where the headers
/// ship in the main package rather than a split `-dev` one. That is the whole
/// reason this is a table and not one list with the package manager swapped.
///
/// Only the Debian row is exercised by this repo's CI and container. The others
/// are best-effort: a wrong name makes the install fail and fall back to the
/// printed instructions, which is why nothing here is destructive if it is off.
#[cfg(target_os = "linux")]
const DEBIAN_PACKAGES: &[&str] = &[
    "pkg-config",
    "libx11-dev",
    "libxi-dev",
    "libxcursor-dev",
    "libxrandr-dev",
    "libxinerama-dev",
    "libwayland-dev",
    "libxkbcommon-dev",
    "libasound2-dev",
    "libudev-dev",
    "libvulkan-dev",
    "libssl-dev",
    // Not in `docker/base/Dockerfile` or the CI lane: the `rust:*-bookworm`
    // image and the GitHub runner image both already ship fontconfig, so a
    // missing one is invisible to Docker AND to CI and shows up only on a real
    // host, as a `yeslogic-fontconfig-sys` build-script panic minutes in.
    "libfontconfig1-dev",
    "clang",
    "mold",
];

#[cfg(target_os = "linux")]
const FEDORA_PACKAGES: &[&str] = &[
    "pkgconf-pkg-config",
    "libX11-devel",
    "libXi-devel",
    "libXcursor-devel",
    "libXrandr-devel",
    "libXinerama-devel",
    "wayland-devel",
    "libxkbcommon-devel",
    "alsa-lib-devel",
    "systemd-devel",
    "vulkan-loader-devel",
    "openssl-devel",
    "fontconfig-devel",
    "clang",
    "mold",
];

#[cfg(target_os = "linux")]
const ARCH_PACKAGES: &[&str] = &[
    "pkgconf",
    "libx11",
    "libxi",
    "libxcursor",
    "libxrandr",
    "libxinerama",
    "wayland",
    "libxkbcommon",
    "alsa-lib",
    "systemd-libs",
    "vulkan-icd-loader",
    "openssl",
    "fontconfig",
    "clang",
    "mold",
];

#[cfg(target_os = "linux")]
const SUSE_PACKAGES: &[&str] = &[
    "pkg-config",
    "libX11-devel",
    "libXi-devel",
    "libXcursor-devel",
    "libXrandr-devel",
    "libXinerama-devel",
    "wayland-devel",
    "libxkbcommon-devel",
    "alsa-devel",
    "systemd-devel",
    "vulkan-devel",
    "libopenssl-devel",
    "fontconfig-devel",
    "clang",
    "mold",
];

/// nixpkgs attribute names, for the `nix-shell` line printed on NixOS.
#[cfg(target_os = "linux")]
const NIX_PACKAGES: &[&str] = &[
    "pkg-config",
    "xorg.libX11",
    "xorg.libXi",
    "xorg.libXcursor",
    "xorg.libXrandr",
    "xorg.libXinerama",
    "wayland",
    "libxkbcommon",
    "alsa-lib",
    "systemd",
    "vulkan-loader",
    "openssl",
    "fontconfig",
    "clang",
    "mold",
];

/// Which package manager this machine actually has.
///
/// NixOS is detected FIRST and deliberately never installs. It is declarative:
/// the system profile is built from a committed configuration, so there is no
/// imperative "install this" to call — `nix-env -i` would touch only a user
/// profile and still not put the headers where a build can see them. The
/// correct answer there is a shell that provides them, so that is what gets
/// printed. `.cargo/config.toml` already accounts for NixOS hosts in the
/// `-fuse-ld=mold` comment, so they are an expected audience here.
#[cfg(target_os = "linux")]
#[derive(Clone, Copy, PartialEq)]
enum Distro {
    Nixos,
    Debian,
    Fedora,
    Arch,
    Suse,
    Unknown,
}

#[cfg(target_os = "linux")]
fn detect_distro() -> Distro {
    if Path::new("/etc/NIXOS").exists() || have_bin("nixos-version") {
        return Distro::Nixos;
    }
    for (bin, distro) in [
        ("apt-get", Distro::Debian),
        ("dnf", Distro::Fedora),
        ("pacman", Distro::Arch),
        ("zypper", Distro::Suse),
    ] {
        if have_bin(bin) {
            return distro;
        }
    }
    Distro::Unknown
}

#[cfg(target_os = "linux")]
impl Distro {
    fn packages(self) -> &'static [&'static str] {
        match self {
            Distro::Debian => DEBIAN_PACKAGES,
            Distro::Fedora => FEDORA_PACKAGES,
            Distro::Arch => ARCH_PACKAGES,
            Distro::Suse => SUSE_PACKAGES,
            Distro::Nixos => NIX_PACKAGES,
            Distro::Unknown => DEBIAN_PACKAGES,
        }
    }

    /// The command a human should run, as a single copy-pasteable line.
    fn manual_command(self) -> String {
        let p = self.packages().join(" ");
        match self {
            Distro::Debian => format!("sudo apt install {p}"),
            Distro::Fedora => format!("sudo dnf install {p}"),
            Distro::Arch => format!("sudo pacman -S --needed {p}"),
            Distro::Suse => format!("sudo zypper install {p}"),
            Distro::Nixos => format!("nix-shell -p {p}"),
            Distro::Unknown => format!("<your package manager>: {p}"),
        }
    }

    /// The argv this tool runs to install unattended, or `None` where
    /// installing on the developer's behalf is not a thing that exists.
    fn install_argv(self) -> Option<Vec<String>> {
        let own = |v: &[&str]| -> Vec<String> {
            v.iter()
                .map(|s| (*s).to_string())
                .chain(self.packages().iter().map(|s| (*s).to_string()))
                .collect()
        };
        match self {
            Distro::Debian => Some(own(&["apt-get", "install", "-y", "--no-install-recommends"])),
            Distro::Fedora => Some(own(&["dnf", "install", "-y"])),
            Distro::Arch => Some(own(&["pacman", "-S", "--needed", "--noconfirm"])),
            Distro::Suse => Some(own(&["zypper", "--non-interactive", "install"])),
            // Declarative: nothing to run. See the enum docs.
            Distro::Nixos | Distro::Unknown => None,
        }
    }

    fn why_no_install(self) -> &'static str {
        match self {
            Distro::Nixos => {
                "NixOS is declarative, so nothing can install these imperatively \
                 — enter a shell that provides them"
            }
            _ => "no supported package manager was found",
        }
    }
}

/// `pkg-config` names for the dev libraries above.
///
/// The `-dev` packages install headers and `.pc` files, not binaries, so a PATH
/// lookup cannot see them — asking `pkg-config` is the only honest check.
///
/// Unlike the package tables, this list is the SAME on every distro: a `.pc`
/// file's name is set by the library's own build, not by whoever packaged it.
/// So detection is universal and only the remedy is distro-specific — which is
/// why a NixOS or Fedora host still gets an accurate list of what it is missing
/// even where this tool cannot install anything.
#[cfg(target_os = "linux")]
const LINUX_PROBES: &[&str] = &[
    "x11",
    "xi",
    "xcursor",
    "xrandr",
    "xinerama",
    "wayland-client",
    "xkbcommon",
    "alsa",
    "libudev",
    "vulkan",
    "openssl",
    "fontconfig",
];

/// Whether `tool` runs here. Unix only, like its callers: the Linux preflight
/// and the Nix shell, which macOS has too.
#[cfg(unix)]
fn have_bin(tool: &str) -> bool {
    Command::new(tool)
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Everything from [`LINUX_PACKAGES`] this machine cannot currently satisfy.
#[cfg(target_os = "linux")]
fn linux_missing() -> Vec<String> {
    let mut missing: Vec<String> = ["clang", "mold", "pkg-config"]
        .into_iter()
        .filter(|t| !have_bin(t))
        .map(String::from)
        .collect();

    // Without pkg-config the probes below cannot run at all; it is in the
    // install set, so the next pass sees the real answer.
    if have_bin("pkg-config") {
        for probe in LINUX_PROBES {
            let ok = Command::new("pkg-config")
                .args(["--exists", probe])
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if !ok {
                missing.push((*probe).to_string());
            }
        }
    }
    missing
}

/// Run a package manager, as root directly or via `sudo`, terminal attached.
///
/// stdio is INHERITED rather than captured: `sudo` prompts for a password on
/// the controlling terminal, and a captured prompt is an invisible hang.
#[cfg(target_os = "linux")]
fn run_privileged(root: bool, argv: &[String]) -> bool {
    let (head, tail) = argv.split_first().expect("argv is never empty");
    let mut cmd = if root {
        Command::new(head)
    } else {
        let mut c = Command::new("sudo");
        c.arg(head);
        c
    };
    cmd.args(tail)
        .stdin(std::process::Stdio::inherit())
        .stdout(std::process::Stdio::inherit())
        .stderr(std::process::Stdio::inherit())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Print the RIGHT instructions for this machine and give up.
///
/// The command printed here is the detected distro's, never a hardcoded
/// `apt` line — telling a Fedora or NixOS user to run `sudo apt install` is
/// worse than saying nothing, because it looks authoritative and cannot work.
#[cfg(target_os = "linux")]
fn linux_manual(distro: Distro, missing: &[String], why: &str) -> Result<(), ExitCode> {
    eprintln!("[xtask] {why}, so set them up yourself:");
    eprintln!("[xtask]   {}", distro.manual_command());
    eprintln!("[xtask] missing: {}", missing.join(", "));
    if distro == Distro::Nixos {
        eprintln!(
            "[xtask] (the repo ships a flake.nix — `cargo renzora` normally \
             enters its shell automatically; unset RENZORA_NO_NIX to let it)"
        );
    }
    Err(ExitCode::FAILURE)
}

/// Install the Linux host build dependencies before anything tries to compile.
///
/// `[target.x86_64-unknown-linux-gnu]` in `.cargo/config.toml` links with
/// `clang` driving `mold`, and Bevy needs the X11/Wayland/ALSA/udev/Vulkan dev
/// libraries on top. None of it ships in a stock desktop install, so the first
/// thing a contributor used to see was rustc's bare
///
///     error: linker `clang` not found
///
/// — one of fourteen missing pieces, named after several hundred crates had
/// already compiled, with no package attached. Fixing that one walked into
/// `invalid linker name in argument '-fuse-ld=mold'`, and fixing THAT walked
/// into a `pkg-config` failure from `alsa-sys`. This ends the whole staircase in
/// one step, before the first crate builds.
///
/// This can only run because the `renzora` alias pins xtask's own bootstrap to
/// `cc` + `ld.bfd`; see the comment on that alias for the deadlock it breaks —
/// the tool that installs the linker must not itself need it.
///
/// ## When it declines to install
///
/// Automatic means automatic on a developer's machine, not everywhere:
///
///   * `CI` set, or stdin is not a terminal — `sudo` cannot prompt for a
///     password with nowhere to prompt, so it would hang rather than fail. Both
///     CI and the container install these themselves anyway.
///   * `RENZORA_NO_AUTO_INSTALL` set — the escape hatch, for anyone who wants
///     their package manager left alone.
///   * No `apt-get`. Package names genuinely differ across distros
///     (`libasound2-dev` is `alsa-lib-devel` on Fedora, `alsa-lib` on Arch), and
///     guessing them ships a command that fails halfway. Debian/Ubuntu/Mint is
///     what the container and CI both use, so it is the one set kept honest.
///
/// Each of those prints the exact `apt install` line and stops.
#[cfg(target_os = "linux")]
fn preflight_host_deps() -> Result<(), ExitCode> {
    let missing = linux_missing();
    if missing.is_empty() {
        return Ok(());
    }

    let distro = detect_distro();
    eprintln!("[xtask] missing Linux host build dependencies: {}", missing.join(", "));

    if std::env::var_os("RENZORA_NO_AUTO_INSTALL").is_some() {
        return linux_manual(distro, &missing, "RENZORA_NO_AUTO_INSTALL is set");
    }
    if std::env::var_os("CI").is_some() {
        return linux_manual(distro, &missing, "this is CI");
    }
    let Some(argv) = distro.install_argv() else {
        return linux_manual(distro, &missing, distro.why_no_install());
    };
    {
        use std::io::IsTerminal;
        if !std::io::stdin().is_terminal() {
            return linux_manual(distro, &missing, "there is no terminal for sudo to prompt on");
        }
    }

    let root = Command::new("id")
        .arg("-u")
        .output()
        .map(|o| o.stdout.starts_with(b"0"))
        .unwrap_or(false);

    eprintln!(
        "[xtask] installing them now{}",
        if root { "" } else { " (sudo may ask for your password)" }
    );

    if !run_privileged(root, &argv) {
        // Overwhelmingly a stale index (`404  Not Found` on a moved pool path)
        // rather than a genuinely absent package, and a refresh is slow enough
        // to be worth skipping on the common path.
        if let Some(refresh) = match distro {
            Distro::Debian => Some(vec!["apt-get".to_string(), "update".to_string()]),
            Distro::Arch => Some(vec!["pacman".to_string(), "-Sy".to_string()]),
            Distro::Suse => Some(vec!["zypper".to_string(), "refresh".to_string()]),
            // dnf refreshes its metadata on demand.
            Distro::Fedora | Distro::Nixos | Distro::Unknown => None,
        } {
            eprintln!("[xtask] install failed; refreshing the package index and retrying once");
            run_privileged(root, &refresh);
            if run_privileged(root, &argv) {
                return finish(distro);
            }
        }
        return linux_manual(distro, &missing, "the automatic install failed");
    }

    finish(distro)
}

/// Re-probe after an install: the package manager reporting success is not the
/// same claim as the build now being able to find the libraries.
#[cfg(target_os = "linux")]
fn finish(distro: Distro) -> Result<(), ExitCode> {
    let still = linux_missing();
    if !still.is_empty() {
        return linux_manual(distro, &still, "the install ran but left some unsatisfied");
    }
    eprintln!("[xtask] host dependencies installed; continuing");
    Ok(())
}

/// Windows links with `rust-lld` from the rustc sysroot and macOS with the
/// system `cc`, and both get their platform SDKs from the OS toolchain rather
/// than from packages — so there is nothing to install.
#[cfg(not(target_os = "linux"))]
fn preflight_host_deps() -> Result<(), ExitCode> {
    Ok(())
}

/// On NixOS, re-enter inside `nix develop` so `cargo renzora` is the one
/// command a user runs after `git clone`, matching every other distro.
///
/// NixOS cannot `apt install` the X11/Wayland/alsa/vulkan/openssl/fontconfig
/// libraries [`LINUX_PROBES`] looks for: the stock preflight therefore prints
/// `nix-shell -p ...` and stops, so the real workflow on a vanilla install is
/// two commands (`nix develop`, then `cargo renzora`) instead of one. The
/// flake at the repo root already describes the shell the build needs; this
/// function just drops the user into it automatically when they haven't done
/// it themselves.
///
/// Gating, in order (each returning `None` means "continue the normal path"):
///
///   * `RENZORA_NO_NIX=1` — opt-out for anyone who does not want their
///     `cargo renzora` to shell out to `nix`.
///   * `IN_NIX_SHELL` already set — we are inside the shell this function
///     would have entered, either from this re-exec or from a user who ran
///     `nix develop` themselves. Re-entering would loop.
///   * Not on NixOS — a Nix install on another distro has its system libs
///     from the host package manager, which the normal preflight can see.
///   * `nix` not on PATH — the detection said NixOS but something is wrong
///     with the install; let preflight print its usual guidance.
///   * No `flake.nix` at the repo root — nothing for `nix develop` to enter.
///
/// `--extra-experimental-features 'nix-command flakes'` is passed so the
/// re-exec works even on a stock Nix install that has not enabled flakes in
/// `nix.conf`. Without it the first call would die with "experimental Nix
/// feature 'nix-command' is disabled" and the user would be told to edit a
/// config file to run one command — the opposite of what the integration is
/// for. See `flake.nix` at the repo root.
#[cfg(target_os = "linux")]
fn maybe_reexec_in_nix_shell(repo: &Path) -> Option<ExitCode> {
    if std::env::var_os("RENZORA_NO_NIX").is_some() {
        return None;
    }
    if std::env::var_os("IN_NIX_SHELL").is_some() {
        return None;
    }
    if !Path::new("/etc/NIXOS").exists() && !have_bin("nixos-version") {
        return None;
    }
    if !have_bin("nix") {
        return None;
    }
    if !repo.join("flake.nix").exists() {
        return None;
    }

    eprintln!(
        "[xtask] NixOS detected: entering `nix develop` shell from flake.nix \
         (set RENZORA_NO_NIX=1 to skip)"
    );

    let args: Vec<String> = std::env::args().skip(1).collect();
    let status = Command::new("nix")
        .args([
            "--extra-experimental-features",
            "nix-command flakes",
            "develop",
        ])
        .arg(repo)
        .arg("--command")
        .arg("cargo")
        .arg("renzora")
        .args(&args)
        .stdin(std::process::Stdio::inherit())
        .stdout(std::process::Stdio::inherit())
        .stderr(std::process::Stdio::inherit())
        .status();

    match status {
        Ok(s) if s.success() => Some(ExitCode::SUCCESS),
        Ok(_) => Some(ExitCode::FAILURE),
        Err(e) => {
            eprintln!(
                "[xtask] could not spawn `nix develop`: {e} — continuing without the shell"
            );
            None
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn maybe_reexec_in_nix_shell(_repo: &Path) -> Option<ExitCode> {
    None
}

/// `cargo renzora shell` — enter the flake's devShell interactively.
///
/// Available anywhere Nix is: NixOS, a Nix install on another Linux distro,
/// or Nix on macOS. The intent is "the reproducible toolchain this flake
/// pins, held open", not "the thing that patches around NixOS's missing
/// imperative install" — the auto-entry in [`maybe_reexec_in_nix_shell`]
/// is the one that keys on NixOS, because that is where the preflight has
/// nothing else to fall back to. `shell` is a user asking; the user
/// deciding they want the flake's pinned clang / mold / vulkan over
/// whatever `apt install` gave them is a legitimate answer on any host.
///
/// Guards it still has to carry:
///
///   * Already inside a nix shell — return cleanly; nesting adds nothing.
///   * `nix` not on PATH, or no `flake.nix` — surface the real cause
///     instead of letting nix's own error land without context.
///
/// `--extra-experimental-features 'nix-command flakes'` is passed so it
/// works on a stock Nix install that has not enabled flakes in `nix.conf`.
#[cfg(unix)]
fn enter_nix_shell(repo: &Path) -> ExitCode {
    if std::env::var_os("IN_NIX_SHELL").is_some() {
        eprintln!("[xtask] already inside a nix shell; nothing to do");
        return ExitCode::SUCCESS;
    }
    if !have_bin("nix") {
        eprintln!(
            "[xtask] `nix` is not on PATH; install it from https://nixos.org/download"
        );
        return ExitCode::FAILURE;
    }
    if !repo.join("flake.nix").exists() {
        eprintln!("[xtask] no flake.nix at {}", repo.display());
        return ExitCode::FAILURE;
    }

    let status = Command::new("nix")
        .args([
            "--extra-experimental-features",
            "nix-command flakes",
            "develop",
        ])
        .arg(repo)
        .stdin(std::process::Stdio::inherit())
        .stdout(std::process::Stdio::inherit())
        .stderr(std::process::Stdio::inherit())
        .status();
    match status {
        Ok(s) if s.success() => ExitCode::SUCCESS,
        Ok(_) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("[xtask] could not spawn `nix develop`: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(unix))]
fn enter_nix_shell(_repo: &Path) -> ExitCode {
    eprintln!("[xtask] `shell` is Unix-only (Nix does not run natively on Windows)");
    ExitCode::SUCCESS
}

fn cargo() -> String {
    std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string())
}

/// A `cargo` command for building the engine, without the variables
/// `cargo run` set for xtask itself.
///
/// `cargo renzora` is `cargo run` of this crate, so this process holds
/// `CARGO_MANIFEST_DIR=<repo>/xtask` and the `CARGO_PKG_*` of xtask, and every
/// cargo it spawns inherited them. A build script that fingerprints one of
/// those (`ring`'s does `CARGO_MANIFEST_DIR`) then saw a different value than
/// under a plain `cargo build` or `cargo test` from a shell, and every switch
/// between the two rebuilt `ring`, `rustls`, `ureq` and everything above them
/// up to the editor.
pub(crate) fn cargo_command() -> Command {
    let mut cmd = Command::new(cargo());
    for (key, _) in std::env::vars_os() {
        let Some(key) = key.to_str() else { continue };
        if key == "CARGO_MANIFEST_DIR"
            || key == "CARGO_MANIFEST_PATH"
            || key == "CARGO_PRIMARY_PACKAGE"
            || key == "CARGO_CRATE_NAME"
            || key == "CARGO_BIN_NAME"
            || key.starts_with("CARGO_PKG_")
        {
            cmd.env_remove(key);
        }
    }
    cmd
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The value after `flag` in `argv`, as `--flag value`.
///
/// Only the separated form, not `--flag=value`: these are passed by
/// `docker/build-all.sh`, which writes them separated, and accepting a second
/// spelling would be untested surface.
fn flag_value(argv: &[String], flag: &str) -> Option<String> {
    argv.iter().position(|a| a == flag).and_then(|i| argv.get(i + 1)).cloned()
}

/// Which cargo profile the ENGINE is built with.
///
/// `dist` by default — the fast-link profile a contributor iterates with, and
/// the reason `[profile.dist]` exists at all.
///
/// `RENZORA_PROFILE=release` selects the size-optimised profile that actually
/// ships. `docker/build-all.sh` already reads the same variable, so the two
/// entry points now agree on one name rather than each holding its own idea of
/// what "the shipping build" is.
///
/// # Why this exists
///
/// The `windows-arm64` lane used to approximate `release` by setting
/// `CARGO_PROFILE_DIST_OPT_LEVEL` and `CARGO_PROFILE_DIST_LTO` on top of `dist`,
/// with a comment asking whoever edits `[profile.release]` to keep them in step.
/// Nothing enforced that, and the drift was invisible: a config that ships was
/// never built anywhere else, so `bevy_dylib` exceeding the PE export cap at
/// `opt-level = "s"` could only surface in CI, after a full cross-compile.
///
/// Naming the profile instead of reconstructing it removes that whole class —
/// and makes the shipping build reproducible locally with one variable.
///
/// The profile name doubles as cargo's target-dir subdirectory, so this also
/// moves where [`stage`] reads from. Plugin and updater builds deliberately do
/// NOT use it: each is its own workspace with its own tuned `[profile.dist]`,
/// exactly as `build-all.sh` documents.
pub(crate) fn profile() -> String {
    std::env::var("RENZORA_PROFILE").unwrap_or_else(|_| "dist".to_string())
}

/// Copy, naming the destination on failure.
///
/// `std::io::Error` from `fs::copy` carries no path, so a locked file surfaced as
/// a bare "The process cannot access the file because it is being used by another
/// process. (os error 32)" with nothing to act on. On Windows that error almost
/// always means the editor is still running and holding `renzora.exe`, which is
/// worth being told rather than guessing.
pub(crate) fn copy(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::copy(src, dst).map(|_| ()).map_err(|e| {
        std::io::Error::new(
            e.kind(),
            format!("{} -> {}: {e}", src.display(), dst.display()),
        )
    })
}

/// Hardlink `src` into `dst`, copying only if that fails.
///
/// Staging is a *view* of `target/dist/`, not a second set of the bytes.
/// `target/` and `dist/` are normally the same volume, so a link is instant and
/// consumes no additional disk — which is what lets the SDK stage ~1050 files on
/// every build, and what keeps `dist/<platform>/` from being a 389 MB duplicate
/// of files that already exist a directory away. (Measured: before this,
/// `renzora-editor.exe` at 155 MB, `bevy_dylib` at 124 MB and every plugin cdylib
/// were each stored twice.)
///
/// Deleting `target/` later does not break the staged tree — a hardlink is not a
/// reference to a file but one of its names, so the data survives while any name
/// remains.
///
/// # Why this is safe for the staged binaries and not merely for the SDK
///
/// A hardlink is only wrong if something rewrites the staged file **in place**,
/// which would reach back through the link and corrupt `target/`. Exactly one
/// step does that — UPX, in `docker/build-all.sh` — and it cannot collide here:
/// it runs only in the container, only on the three executables, and against a
/// tree that script staged itself with `cp`. Nothing on the native path modifies
/// a staged artifact after it lands; a rebuild replaces it, and
/// `clean_artifacts` + the `remove_file` below relink it from scratch.
///
/// The fallback matters for the cases where linking cannot work: `dist/` on a
/// different drive (or `std-<hash>.dll`, which comes from the rustup sysroot and
/// may be on another volume), or a filesystem without hardlinks. Those pay the
/// copy, which is what the code did before and is merely slow rather than wrong.
pub(crate) fn link_or_copy(src: &Path, dst: &Path) -> std::io::Result<()> {
    // A leftover from a previous stage would make `hard_link` fail with
    // AlreadyExists and silently fall through to a copy, so clear it first. This
    // is also what refreshes the link when a rebuild gave `src` a new inode.
    let _ = std::fs::remove_file(dst);
    match std::fs::hard_link(src, dst) {
        Ok(()) => Ok(()),
        Err(_) => copy(src, dst),
    }
}

/// Remove only exe + shared-lib artifacts from a dir (keep everything else).
fn clean_artifacts(dir: &Path, plat: &Platform) -> std::io::Result<()> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Ok(());
    };
    for entry in rd.flatten() {
        let name = file_name(&entry.path());
        // On Unix the executables have no extension, so the suffix tests above
        // miss them and a renamed/removed binary would linger. Name them
        // explicitly.
        let is_unix_exe = plat.exe_suffix.is_empty()
            && matches!(
                name.as_str(),
                "renzora" | "renzora-editor" | "renzora-update"
            );
        if name.ends_with(&format!(".{}", plat.ext))
            || (!plat.exe_suffix.is_empty() && name.ends_with(plat.exe_suffix))
            || is_unix_exe
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    Ok(())
}




#[cfg(unix)]
fn make_executable(p: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = std::fs::metadata(p)?.permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(p, perms)
}

/// Rewrite native-build absolute install names to `@rpath/<name>` so the staged
/// `dist/` resolves at runtime: the exe carries an `@loader_path` rpath (from
/// `.cargo/config.toml`), and plugins get `@loader_path/..` so their deps
/// resolve in the exe dir one level up. Best-effort — warns if Xcode's
/// `install_name_tool`/`codesign` aren't present.
#[cfg(target_os = "macos")]
fn fixup_macos(out: &Path) {
    let mut files: Vec<PathBuf> = Vec::new();
    let push_dylibs = |dir: &Path, files: &mut Vec<PathBuf>| {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let p = e.path();
                if file_name(&p).ends_with(".dylib") {
                    files.push(p);
                }
            }
        }
    };
    files.push(out.join("renzora"));
    push_dylibs(out, &mut files);
    let plugins = out.join("plugins");
    push_dylibs(&plugins, &mut files);

    for f in &files {
        if !f.exists() {
            continue;
        }
        let name = file_name(f);
        if name.ends_with(".dylib") {
            let _ = Command::new("install_name_tool")
                .args(["-id", &format!("@rpath/{name}")])
                .arg(f)
                .status();
        }
        // Rewrite any dependency recorded as an absolute build path under target/.
        if let Ok(o) = Command::new("otool").arg("-L").arg(f).output() {
            for line in String::from_utf8_lossy(&o.stdout).lines().skip(1) {
                let dep = line.split_whitespace().next().unwrap_or("");
                if dep.contains("/target/") && dep.starts_with('/') {
                    let base = dep.rsplit('/').next().unwrap_or(dep);
                    let _ = Command::new("install_name_tool")
                        .args(["-change", dep, &format!("@rpath/{base}")])
                        .arg(f)
                        .status();
                }
            }
        }
        if f.starts_with(&plugins) {
            let _ = Command::new("install_name_tool")
                .args(["-add_rpath", "@loader_path/.."])
                .arg(f)
                .status();
        }
        // install_name_tool invalidates the ad-hoc signature; arm64 macOS refuses
        // invalid signatures, so re-sign each touched file ad-hoc.
        let _ = Command::new("codesign").args(["-s", "-", "-f"]).arg(f).status();
    }
}

