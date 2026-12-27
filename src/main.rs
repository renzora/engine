#![allow(unused_imports)]
// LNK4217 from `intel_tex_2`'s prebuilt objects meeting the static C runtime:
// harmless, and printed on every link. See `renzora_editor`'s crate root.
#![allow(linker_messages)]
// The desktop binary is always runtime-shaped: on Windows release it launches
// windowless so shipped games don't pop a console. Editor and server sessions
// grab a console at startup via `attach_console()`; a shipped game stays
// console-free unless `project.toml` opts in (`console_logging`). The editor
// experience is layered on at runtime by the editor bundle dll beside the exe.
#![cfg_attr(
    all(
        target_os = "windows",
        feature = "runtime",
        not(debug_assertions)
    ),
    windows_subsystem = "windows"
)]

// The first-run setup window — unpacking the SDK and building native plugins
// before the editor exists. Editor sessions only; see the call site. Like the
// plugin loader it serves, only in a build with the shared images
// (`dynamic_linking`): a static lean export loads no plugin, so has none to build.
#[cfg(all(not(target_arch = "wasm32"), feature = "dynamic_linking"))]
mod setup_ui;

use bevy::prelude::*;

// ── App setup helpers ────────────────────────────────────────────────────
//
// Most setup lives in `renzora_runtime` (the shared meta-crate). The two
// items below stay here because they are binary-level deployment decisions:
// `add_default_rendering` installs the windowed client plugin set, and
// `build_runtime_app` is the entry point WASM bindings call. The dedicated
// server is no longer a separate binary — it's the runtime launched with
// `--server`, which swaps in a windowless plugin set inline in `main`.

pub fn init_app() -> App {
    renzora_runtime::init_app()
}

pub fn add_engine_plugins(app: &mut App, is_editor: bool) {
    renzora_runtime::add_engine_plugins(app, is_editor);
}

pub fn add_default_rendering(app: &mut App, is_editor: bool) {
    renzora_runtime::add_default_rendering(app, is_editor);
}

/// Build the full runtime app (used by WASM `start`). Always a game.
pub fn build_runtime_app() -> App {
    let mut app = init_app();
    add_default_rendering(&mut app, false);
    add_engine_plugins(&mut app, false);
    app
}

/// Load community plugins from `<exe-dir>/plugins/`.
///
/// The editor is no longer loaded here. It used to arrive as a `dlopen`'d
/// `renzora_editor` cdylib sharing this binary's `bevy_dylib`; it is now a
/// separate executable (`crates/renzora_editor_app`) that links the editor
/// statically. With Bevy statically linked there is nothing for a loadable
/// bundle to share — a cdylib linking static Bevy would carry its own copy of
/// Bevy and therefore its own `World` type.
///
/// The consequence worth stating plainly: **this binary can no longer become
/// the editor under any circumstance.** It is always a game, a dedicated server
/// or a listen server, which is exactly what makes it safe to ship.
///
/// Uncalled on the web: `start` builds the app without it, since a browser has
/// no `plugins/` to scan and a web export compiles no plugins in.
#[cfg_attr(target_arch = "wasm32", allow(dead_code, unused_variables))]
fn load_global_plugins(app: &mut App, is_editor: bool) {
    // A static build with no shipped plugins has nothing to do here: both
    // users of `app` below are compiled out.
    let _ = (&app, is_editor);
    // Plugins a lean export linked INTO this binary rather than leaving on disk.
    // Installed by `add_plugins` like any other Bevy plugin, and it must land
    // AFTER the engine crates, exactly as a loaded one does. Compiled to nothing
    // in every build but a lean export.
    #[cfg(feature = "static_plugins")]
    renzora_static_plugins::native_plugins(app);

    // The pass over `plugins/`, after the engine crates so a plugin's systems
    // land in the same place a statically linked one's would.
    //
    // Only with the shared images, matching the re-export it reaches through:
    // wasm has no dynamic linking at all, and a static lean export turns every
    // plugin down, so neither compiles the loader.
    #[cfg(all(not(target_arch = "wasm32"), feature = "dynamic_linking"))]
    app.add_plugins(renzora_runtime::renzora_native_plugin::NativePluginLoader::default());
}

// ── WASM runtime ─────────────────────────────────────────────────────────

#[cfg(all(target_arch = "wasm32", feature = "runtime"))]
fn main() {}

#[cfg(all(target_arch = "wasm32", feature = "runtime"))]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn set_rpak(data: &[u8]) {
    renzora_runtime::renzora_engine::vfs::set_wasm_rpak(data.to_vec());
}

#[cfg(all(target_arch = "wasm32", feature = "runtime"))]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn start() {
    let mut app = build_runtime_app();
    app.run();
}

/// `--build-plugins`: compile every stale installed plugin and exit, printing
/// progress instead of opening the setup window.
///
/// The same pass the setup window drives (`prebuild::run`), so the editor that
/// launches afterwards finds nothing left to build. A plugin that fails is
/// reported and skipped, not fatal: one broken third-party plugin must not fail
/// an engine build, and the editor still names it in Settings.
#[cfg(all(not(target_arch = "wasm32"), feature = "dynamic_linking"))]
fn build_plugins_headless() {
    use renzora_runtime::renzora_native_plugin::prebuild::{self, Progress};
    // Compiles only, no downloads: `cargo renzora` runs this on a build whose
    // stamp no prebuilt carries, and Play runs it on a project plugin somebody
    // has just edited. Neither has anything to find.
    let prepared = prebuild::run(false, &mut |p| match &p {
        Progress::Building { .. }
        | Progress::Built { .. }
        | Progress::Fetched { .. }
        | Progress::Failed(_) => println!("[plugins] {p}"),
        // Per-line compiler output stays out of the build log; a failure's
        // full text arrives in its `Failed`.
        Progress::Compiling { .. } | Progress::Unpacking { .. } | Progress::Fetching { .. } => {}
    });
    if prepared.built == 0 {
        println!("[plugins] nothing to build");
    }
}

/// `--companion`: the process the editor starts beside itself for profiling and
/// background work (see `renzora_companion`). Its code is in the editor image,
/// so a build without one has no companion to run.
#[cfg(not(target_arch = "wasm32"))]
fn run_companion() {
    let mut app = init_app();
    renzora_runtime::add_companion_rendering(&mut app);
    if !renzora_runtime::editor_image::install_companion(&mut app) {
        eprintln!("--companion needs the editor image beside the executable; exiting");
        return;
    }
    app.run();
}

// ── Native entry point ───────────────────────────────────────────────────

// One binary, three runtime-decided modes:
//   editor    : the editor bundle dll is present beside the exe (default dev
//               build). The runtime app boots; `load_global_plugins` dlopens
//               the bundle, which layers the splash + editor plugins on top.
//   game      : no bundle (or `--no-editor`). The same binary runs as the
//               exported game — windowed client, OS title bar.
//   server    : `--server` (headless, no GPU) or `--host` (windowed listen
//               server). Never an editor session.
// The single binary IS the exported game; removing the editor bundle is the
// only difference between shipping the editor and shipping the game.
#[cfg(not(all(target_arch = "wasm32", feature = "runtime")))]
fn main() {
    // First, before any thread exists: DLSS reads `DLSS_SDK` when the GPU is
    // set up, and the libraries the Solari inspector installs are found
    // through it. See `renzora::dlss_runtime`.
    #[cfg(not(target_arch = "wasm32"))]
    renzora_platform_api::dlss_runtime::point_env_at_install();

    // `cargo renzora api-docs`: write the script function reference and exit.
    // Before everything below, which is about running a session; this only
    // assembles the engine to read what it declares.
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(out) = renzora_runtime::script_api_doc::requested() {
        return match renzora_runtime::script_api_doc::write(&out) {
            Ok(()) => println!("[script-api] wrote {}", out.display()),
            Err(e) => {
                eprintln!("[script-api] could not write {}: {e}", out.display());
                std::process::exit(1);
            }
        };
    }

    // `cargo renzora` runs this straight after staging, so a source checkout
    // compiles its installed plugins in the build's own terminal. Without it the
    // editor found them stale on launch, opened the setup window to compile
    // them and then restarted, which made every engine build two waits.
    #[cfg(all(not(target_arch = "wasm32"), feature = "dynamic_linking"))]
    if std::env::args().any(|a| a == "--build-plugins") {
        build_plugins_headless();
        return;
    }

    // The editor's companion: a small app of its own, so none of the engine,
    // the scene or the editor below is assembled. Before the first-run setup,
    // because the editor that starts it has already done that work.
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::args().any(|a| a == "--companion") {
        run_companion();
        return;
    }

    // `--host` wins if both are passed. A server/host launch is never an
    // editor session even if the bundle dll happens to sit beside the exe.
    let host_mode = std::env::args().any(|a| a == "--host");
    let server_mode = !host_mode && std::env::args().any(|a| a == "--server");
    // `--vr` boots the game into the headset (OpenXR owns render init, so the
    // decision must be made here, before plugins assemble). VR implies game
    // mode — the editor never runs in-headset; its "VR Headset" play target
    // launches this exact flag on a child process. Ignored for server/host.
    let vr_mode =
        !host_mode && !server_mode && std::env::args().any(|a| a == "--vr");
    // Is this the editor? Decided by whether `renzora_editor.<dll|so|dylib>`
    // sits beside the executable — one binary, and the presence of one file is
    // the whole difference between shipping the editor and shipping the game.
    //
    // Answered HERE, before anything is assembled, because `is_editor` is
    // threaded through `add_default_rendering` and `add_engine_plugins` and
    // changes what they add. It is a single `is_file`; the image itself is not
    // loaded until after the engine foundation exists.
    //
    // A server or host launch is never an editor session, even with the image
    // present — the editor spawns those as child processes for Play.
    let is_editor = !server_mode
        && !host_mode
        && !vr_mode
        && !std::env::args().any(|a| a == "--no-editor")
        && renzora_runtime::editor_image::present();
    let _ = (server_mode, host_mode, vr_mode);

    // A `renzora://` link from the website. The OS answers one by starting a new
    // process, so if an editor is already open this one hands it the link and
    // leaves before anything else happens: a click must not open a second
    // editor, nor sit through the first-run check below. Otherwise this process
    // becomes the editor, keeps the link for the marketplace, and listens for
    // the next one. See `renzora_platform_api::app_link`.
    #[cfg(not(target_arch = "wasm32"))]
    if is_editor {
        use renzora_platform_api::app_link;
        if let Some(url) = app_link::from_args() {
            if app_link::forward(&url) {
                return;
            }
            app_link::push(&url);
        }
        app_link::listen();
        app_link::register_scheme();
    }

    // Install the panic hook now that we know the session kind — it picks the
    // crash-file location + dialog from `is_editor` (it can't read the World).
    renzora_runtime::renzora_engine::crash::install_panic_hook(is_editor);

    // An unsupported Linux machine is told so here, in words, before the
    // first-run window or winit try to open a window and panic without naming
    // the library that was missing. A dedicated server opens no window and
    // needs no GPU, so it is not checked. See `linux_support`.
    #[cfg(target_os = "linux")]
    renzora_runtime::linux_support::check_or_exit(is_editor, !server_mode);

    // ── First-run setup, before Bevy ─────────────────────────────────────────
    // A downloaded release arrives with the SDK still compressed and every
    // native plugin still source-only, so the first launch after an install or
    // an update has real work to do. It has to happen HERE, before `App`
    // assembly: that is when `NativePluginLoader` loads plugins, so unpacking
    // any later would be too late for the very thing that needed it.
    //
    // Not gated on `is_editor`, deliberately. A game exported WITH MODDING ships
    // the SDK and accepts source plugins, so it has the same work to do and the
    // same reason to say so — a first launch that silently compiles for a minute
    // looks like a hang. A game exported without modding has no SDK at all, so
    // `needed()` answers false after a couple of directory stats and no window
    // ever appears. The condition is "is there work", not "who am I".
    //
    // Closing that window means stop, not start over. The restart is only for
    // the run that finished: an interrupted build leaves `needed()` true, so
    // relaunching would open the same window again — which is what pressing ×
    // during a build used to do, over and over.
    //
    // A game started by the editor's Play builds without the window, because
    // the window ends in a restart and the editor is holding on to this very
    // process: it would report the game as closed while a new one, which Stop
    // could no longer reach, opened in its place. The window is unneeded there
    // anyway. All there can be to build is a project plugin edited a moment ago.
    #[cfg(all(not(target_arch = "wasm32"), feature = "dynamic_linking"))]
    if renzora_runtime::renzora_native_plugin::prebuild::needed() {
        let has = |flag: &str| std::env::args().any(|a| a == flag);
        if has("--no-editor") && has("--project") {
            build_plugins_headless();
        } else {
            match setup_ui::run() {
                setup_ui::Outcome::Finished => {
                    renzora_runtime::renzora_native_plugin::prebuild::restart()
                }
                setup_ui::Outcome::Cancelled => return,
            }
        }
    }

    // Windows release is `windows_subsystem = "windows"` (no console). Editor
    // sessions grab one so their log output is visible; a shipped game stays
    // console-free unless `project.toml` opts in. (The dedicated server grabs
    // its own below.)
    if is_editor {
        renzora_runtime::attach_console();
    }

    let mut app = init_app();

    // Load the network config up front so the headless runner and the network
    // server plugin share one tick rate.
    //
    // `None` also means "this build has no networking" — a lean export whose
    // project never uses multiplayer strips the whole stack. Saying so is the
    // point: booting as a silent client would look like the server flag was
    // ignored.
    let server_config = (server_mode || host_mode)
        .then(renzora_runtime::server::config_from_args)
        .flatten();
    if (server_mode || host_mode) && server_config.is_none() {
        warn!("[server] this build was exported without networking — starting as a client");
    }

    if let Some(net_config) = &server_config {
        if host_mode {
            // Host/listen-server: windowed client + server in one process.
            // Mark host mode before engine plugins build so NetworkPlugin wires
            // the client half and lets the server plugin own the protocol. The
            // host renders, so it is NOT headless (and is never the editor).
            app.init_resource::<renzora_runtime::renzora::HostServer>();
            add_default_rendering(&mut app, false);
        } else {
            // Dedicated server: grab a console for its log output, then boot
            // headless — no GPU, no window, no winit — driven by a fixed-rate
            // runner at the network tick. See `add_headless_rendering`.
            renzora_runtime::attach_console();
            app.init_resource::<renzora_runtime::renzora::DedicatedServer>();
            renzora_runtime::add_headless_rendering(&mut app, net_config.tick_rate());
        }
    } else if vr_mode {
        #[cfg(feature = "xr")]
        {
            // VR sessions keep a console: OpenXR runtime discovery failures
            // (no headset, runtime not installed) surface as log lines that
            // would otherwise vanish with the windowless subsystem.
            renzora_runtime::attach_console();
            renzora_runtime::add_xr_rendering(&mut app);
        }
        #[cfg(not(feature = "xr"))]
        {
            eprintln!(
                "--vr requested but this build has no XR support (built without \
                 the `xr` feature); starting flat."
            );
            add_default_rendering(&mut app, is_editor);
        }
    } else {
        add_default_rendering(&mut app, is_editor);
    }

    add_engine_plugins(&mut app, is_editor);
    app.add_plugins(renzora_runtime::renzora_engine::crash::CrashReportPlugin);

    if let Some(net_config) = server_config {
        info!(
            "[server] Starting {} on {}",
            if host_mode { "host server" } else { "dedicated server" },
            net_config.endpoint()
        );
        renzora_runtime::server::install(&mut app, net_config);
    }

    // The editor image, if this is an editor session. AFTER the engine
    // foundation, so the editor layers on top of the runtime plugins rather than
    // racing them — the ordering the static call site used to guarantee.
    if is_editor {
        renzora_runtime::editor_image::install(&mut app);
    }

    // Plugins from `<exe-dir>/plugins/`, after both.
    load_global_plugins(&mut app, is_editor);

    // Last, so the seed reaches every schedule the plugins above created.
    renzora_runtime::schedule_shuffle::install(&mut app);

    // In the editor the panic hook holds back a panic on a system thread, since
    // Bevy usually catches it and the editor carries on. One that unwinds all
    // the way out here was caught by nothing: report it as the crash it is.
    if let Err(payload) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| app.run())) {
        renzora_runtime::renzora_engine::crash::report_uncaught();
        std::panic::resume_unwind(payload);
    }
}

// Server config moved to `renzora_runtime::server`, so its `#[cfg]` could live
// with the `networking` feature that owns it — see that module's docs.

