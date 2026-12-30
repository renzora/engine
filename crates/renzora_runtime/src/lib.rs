//! Renzora Runtime — shared engine library used by every Renzora binary.
//!
//! `add_engine_plugins(app)` installs the foundation in an explicit order and
//! then everything in [`plugins::add_runtime_plugins`], the Runtime-scope
//! plugin list. Editor-scope plugins are the matching list in `renzora_editor`.
//!
//! Adding a new plugin:
//! - Write the plugin crate as an ordinary Bevy plugin — no registration macro.
//! - Add it as a `[dependencies]` entry here (optional + in `default` if the
//!   lean exporter should be able to strip it), and add a line to `plugins.rs`
//!   under the matching feature gate. Editor-only crates go in `renzora_editor`
//!   instead.
//! - Third-party: ship a plugin as source in `plugins/<name>/`, compiled against
//!   the staged SDK and loaded by `renzora_native_plugin`. No engine source
//!   edits required.

use bevy::prelude::*;

// The shared contract image. Linked for its side effect ONLY — nothing here
// calls into it, and `renzora` is still imported normally everywhere. Its
// presence in the link graph is what makes rustc resolve `renzora`'s code to one
// dylib rather than embedding a private copy in each binary and each plugin,
// which is what keeps the contract crate's process-global statics (translations,
// the Problems and Console buffers, the asset loader) singular. See
// `crates/shared/renzora_dylib/src/lib.rs` for why a second copy fails silently.
//
// It lives here rather than in either `main.rs` because both binaries depend on
// this crate and only one of them has a feature table to gate on.
#[cfg(feature = "dynamic_linking")]
extern crate renzora_dylib;

// The UI framework (`renzora_ui`, `renzora::ui`) is inside that same image:
// `dynamic_linking` turns on `renzora_dylib/ui`. So the line above is also what
// makes rustc resolve `renzora_ui` to the shared copy, and a native plugin
// drawing a panel shares the editor's theme palette, stylesheet, UI font scale
// and viewport-toolbar lists instead of getting a private set that fails
// silently. It used to be a second image, `renzora_ember_dylib`.

pub use renzora;

// Re-exported for the binaries: `src/main.rs` reaches the crash hook and the
// server plugin through `renzora_runtime::` rather than depending on them
// directly. These two lines are all that survives of the generated keepalive
// `pub use` block — with `inventory` gone there are no ctors to keep alive, so
// a plugin crate no longer needs a link edge for its own sake.
pub use renzora_engine;
// Not re-exported any more: `renzora_network` is optional under `networking`, and
// the binary's `--server`/`--host` path — the only thing that used it through
// here — moved into `server` below so the `#[cfg]` lives with the feature.
// The same, for the first-run setup the binary runs before Bevy starts. It
// moved out of the editor executable when the editor became a loadable image
// and there was only one binary left to run it.
// Only with `dynamic_linking`: everything it loads links the shared images, so a
// static build (a lean export) has nothing to load and does not compile it.
#[cfg(all(not(target_arch = "wasm32"), feature = "dynamic_linking"))]
pub use renzora_native_plugin;

// Always compiled now. Whether it's added is decided at RUNTIME by the
// `is_editor` arg to `add_engine_plugins` (the editor renders to its own
// offscreen image, so viewport stretch only applies to a shipped game).
/// Loading the editor image beside the executable — see the module docs for why
/// one binary can be both the editor and the game.
pub mod editor_image;
/// The game's `project.toml`, read before the `App` exists, for the renderer
/// backend and the server's `[network]` section.
#[cfg(not(target_arch = "wasm32"))]
pub mod early_project;
/// A game played inside the editor's Game panel: its window made a child of
/// the editor's. See the module.
pub mod embed;
/// `[window] max_fps`: the game's frame-rate limit. Desktop only: on the web
/// the browser paces frames, and a page cannot block its thread to wait.
#[cfg(not(target_arch = "wasm32"))]
mod frame_limit;
/// Dedicated-server / host-server startup, behind the `networking` feature.
pub mod server;
mod plugins;
mod render_scale;
/// The shader that stretches a picture drawn smaller than the window.
mod upscale;
pub mod script_hold;
/// While a scene loads only global (`Persistent`) content is drawn.
pub mod load_cover;
/// Retarget a camera so Bevy recomputes its size; see the module doc.
mod camera_target;
/// `set_setting` / `get_setting` for scripts: the generic route into the
/// runtime's game settings.
#[cfg(feature = "scripting")]
mod settings_actions;
/// `--script-api <file>`: write the script function reference and exit.
/// Ungated, so `main` can call it in every build; a build without scripting
/// writes a page saying no functions are declared.
#[cfg(not(target_arch = "wasm32"))]
pub mod script_api_doc;
/// Which graphics backend this process asks wgpu for: the editor's preference
/// in the editor, the project's `[rendering] backend` in a game.
#[cfg(all(not(target_os = "android"), not(target_arch = "wasm32")))]
pub mod renderer_backend;
#[cfg(all(not(target_os = "android"), not(target_arch = "wasm32")))]
use renderer_backend::requested_backends;
/// Explain an unsupported Linux machine (no display, no Vulkan, missing
/// windowing libraries) in a sentence and a dialog, before winit or wgpu panic.
#[cfg(target_os = "linux")]
pub mod linux_support;
#[cfg(all(feature = "virtual_geometry", feature = "terrain"))]
mod terrain_vg;
/// `RENZORA_SHUFFLE_SEED`: shuffle system order to expose ordering bugs.
pub mod schedule_shuffle;
/// The hierarchy's eye: hidden while editing, and in the game when the
/// project's `editor_hidden_in_game` asks.
mod editor_hidden;
/// Cameras inactive a while give back their render-world textures.
mod idle_cameras;
/// `[rendering_2d] image_filter`, applied live to sprite textures.
#[cfg(feature = "render_2d")]
mod sprite_filter;
mod viewport_stretch;
/// `[window]`: the game window's size, mode and vsync, applied live.
mod window_config;

// ── App setup (single source of truth for engine plugin registration) ────

pub fn platform_wgpu_settings() -> bevy::render::settings::WgpuSettings {
    #[cfg(target_os = "android")]
    {
        use bevy::render::settings::{Backends, WgpuLimits, WgpuSettings};
        WgpuSettings {
            backends: Some(Backends::VULKAN),
            // Bevy spaces per-view data by the uniform alignment, but auto
            // exposure binds that same buffer as storage. Desktop GPUs want the
            // same spacing for both; a Mali wants 16 bytes for uniforms and 64
            // for storage, so the second view's offset was refused and the game
            // panicked. 256 is WebGPU's baseline and satisfies either.
            // `unlimited` leaves every other limit at what the GPU offers.
            constrained_limits: Some(WgpuLimits {
                min_uniform_buffer_offset_alignment: 256,
                min_storage_buffer_offset_alignment: 256,
                ..WgpuLimits::unlimited()
            }),
            ..default()
        }
    }

    // Web: let Bevy's wasm defaults select WebGPU/WebGL. Pinning a native
    // backend (or requesting native-only features like POLYGON_MODE_LINE) here
    // would break the browser build.
    //
    // The limits, though, are worth raising. `Limits::default()` is the
    // conservative WebGPU baseline every implementation must meet — 12 uniform
    // buffers per shader stage, among others — and Bevy's forward mesh view
    // bind group wants 13 on a camera with this project's feature set. The
    // result is not a degraded pipeline but no `alpha_blend_mesh_pipeline` at
    // all, so nothing transparent draws.
    //
    // `using_alignment` / `using_resolution` take the ADAPTER's actual figures
    // where they exceed the baseline, which on any desktop GPU they do by a wide
    // margin. This asks for what the hardware has rather than what the spec
    // guarantees; an adapter that really only offers the baseline is unchanged
    // by it, and would need features trimmed instead.
    #[cfg(all(not(target_os = "android"), target_arch = "wasm32"))]
    {
        use bevy::render::settings::{WgpuSettings, WgpuSettingsPriority};
        WgpuSettings {
            priority: WgpuSettingsPriority::Functionality,
            ..default()
        }
    }

    // Desktop (Windows / macOS / Linux / BSD).
    #[cfg(all(not(target_os = "android"), not(target_arch = "wasm32")))]
    {
        use bevy::render::settings::{Backends, WgpuFeatures, WgpuSettings};

        let backends = requested_backends();

        // Wireframe (`PolygonMode::Line`) for the editor viewport — supported on
        // DX12, Vulkan and Metal but NOT OpenGL, so requesting it as a *required*
        // feature on the GL backend would leave wgpu unable to create a device.
        // Skip it there; GL users simply don't get wireframe.
        // Only the `solari` block below reassigns this, so without that feature
        // the binding is never mutated — which a lean export hits every time.
        #[cfg_attr(not(feature = "solari"), allow(unused_mut))]
        let mut features = if backends == Backends::GL {
            WgpuFeatures::empty()
        } else {
            WgpuFeatures::POLYGON_MODE_LINE
        };

        // Request Solari's hardware ray-tracing features when the adapter
        // supports them, so the `renzora_solari` plugin can build its RT
        // pipelines. Probed once (cached). On a non-RT GPU this is a no-op and
        // the engine boots exactly as before; requesting an
        // unsupported feature here would otherwise fail device creation, since
        // Bevy ORs `features` into `required_features` without intersecting.
        #[cfg(feature = "solari")]
        if raytracing_supported() {
            features |= bevy::solari::SolariPlugins::required_wgpu_features();
        }

        WgpuSettings {
            backends: Some(backends),
            features,
            // wgpu's default (`Performance`) carves GPU memory out of 128 to
            // 256 MB blocks and keeps a block while anything at all is left in
            // it. With the Bistro open the editor had 3.46 GB of blocks
            // reserved for 1.78 GB of allocations, and Windows charges every
            // reserved block to the process: half its VRAM was empty space.
            // `MemoryUsage` uses 8 to 64 MB blocks, which empty and return far
            // sooner; allocating more often costs nothing anyone can see next
            // to a frame.
            memory_hints: bevy::render::settings::MemoryHints::MemoryUsage,
            ..default()
        }
    }
}

/// Whether the GPU + selected backend support the wgpu ray-tracing features
/// `bevy_solari` (Solari) needs. Probed ONCE at startup and cached.
///
/// Why a standalone probe instead of reading the live `RenderDevice`: the device
/// is created, with its feature set frozen, *before* any plugin builds, so the
/// only way the `renzora_solari` plugin can know in time to gate
/// `SolariPlugins` in its `build()` is for the host to find out first and stash
/// it in [`renzora_render_api::GpuRaytracing`]. We spin up a throwaway wgpu adapter on the
/// same backend the renderer will use and check it reports
/// `SolariPlugins::required_wgpu_features()`. Any failure ⇒ `false` (Solari
/// stays inert; the engine boots normally on non-RT GPUs).
#[cfg(all(not(target_os = "android"), not(target_arch = "wasm32"), feature = "solari"))]
pub fn raytracing_supported() -> bool {
    use std::sync::OnceLock;
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    *SUPPORTED.get_or_init(|| {
        use wgpu::Backends;

        // The same backend `platform_wgpu_settings` asks for, so the probe sees
        // the adapter the renderer will.
        let backends = requested_backends();
        // OpenGL has no ray-tracing path — skip the probe entirely.
        if backends == Backends::GL {
            return false;
        }

        let required = bevy::solari::SolariPlugins::required_wgpu_features();
        // wgpu 29's `InstanceDescriptor` has no `Default`; start from its
        // defaults constructor and override only the backend.
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = bevy::tasks::block_on(instance.request_adapter(
            &wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                ..Default::default()
            },
        ));
        match adapter {
            Ok(adapter) => {
                let ok = adapter.features().contains(required);
                if ok {
                    info!("[runtime] GPU ray tracing supported — Solari can run if its plugin is present");
                } else {
                    info!("[runtime] GPU ray tracing unsupported by adapter — Solari will stay inert");
                }
                ok
            }
            Err(e) => {
                info!("[runtime] ray-tracing probe found no adapter ({e}) — Solari will stay inert");
                false
            }
        }
    })
}

/// Is the adapter the renderer will pick an integrated GPU (or a software
/// fallback) rather than a discrete card?
///
/// Cached in a `OnceLock` and mirroring `platform_wgpu_settings()`' backend
/// selection for the same reason `raytracing_supported` does: the probe must see
/// the same adapter the renderer will, or the answer is about the wrong GPU.
///
/// Used only as a hint — see [`renzora_render_api::GpuIsIntegrated`]. `Other` is treated as
/// *not* integrated: it usually means a driver that did not report a type, and
/// wrongly nudging a discrete-GPU user toward `Low` is worse than staying quiet.
#[cfg(all(not(target_os = "android"), not(target_arch = "wasm32")))]
pub fn gpu_is_integrated() -> bool {
    use std::sync::OnceLock;
    static INTEGRATED: OnceLock<bool> = OnceLock::new();
    *INTEGRATED.get_or_init(|| {
        let backends = requested_backends();

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = bevy::tasks::block_on(instance.request_adapter(
            &wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                ..Default::default()
            },
        ));
        match adapter {
            Ok(adapter) => {
                let info = adapter.get_info();
                let integrated = matches!(
                    info.device_type,
                    wgpu::DeviceType::IntegratedGpu | wgpu::DeviceType::Cpu
                );
                if integrated {
                    info!(
                        "[runtime] integrated/software adapter detected ({}) — the editor \
                         will suggest the Low graphics tier",
                        info.name
                    );
                }
                integrated
            }
            // No adapter means rendering is about to fail for bigger reasons;
            // don't add a misleading performance hint on top.
            Err(_) => false,
        }
    })
}

/// Non-desktop targets have no meaningful discrete/integrated distinction here.
#[cfg(any(target_os = "android", target_arch = "wasm32"))]
pub fn gpu_is_integrated() -> bool {
    false
}

/// Non-desktop targets (Android / wasm), or a build with Solari stripped, have no
/// ray-tracing path here.
#[cfg(any(target_os = "android", target_arch = "wasm32", not(feature = "solari")))]
pub fn raytracing_supported() -> bool {
    false
}

pub fn init_app() -> App {
    let mut app = App::new();
    // Commands that fail (most commonly: a queued command targeting an entity
    // another system despawned in the same frame — overlays, live-rebuilt UI,
    // chrome rebuilds on theme switch) log a WARN and keep running instead of
    // taking the whole editor down. Bevy's default handler panics.
    app.set_error_handler(bevy::ecs::error::warn);
    renzora_engine::setup_asset_reader(&mut app);
    app
}

/// One log line: `TIMESTAMP LEVEL target: message fields`, and no span context.
///
/// Every system runs inside a span (Bevy's `trace` feature, which the profiler
/// needs), and tracing's own formatters print the spans an event happened in:
/// the full one as a `system{name="…"}:` prefix, the compact one as fields
/// appended after the message. Either way every line the engine logs carried
/// the name of the system that logged it, which is noise in a terminal and in
/// the editor's Console (which reads a game's output line by line).
struct PlainLine {
    ansi: bool,
}

impl<S, N> bevy::log::tracing_subscriber::fmt::FormatEvent<S, N> for PlainLine
where
    S: bevy::log::tracing::Subscriber + for<'a> bevy::log::tracing_subscriber::registry::LookupSpan<'a>,
    N: for<'a> bevy::log::tracing_subscriber::fmt::FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        ctx: &bevy::log::tracing_subscriber::fmt::FmtContext<'_, S, N>,
        mut writer: bevy::log::tracing_subscriber::fmt::format::Writer<'_>,
        event: &bevy::log::tracing::Event<'_>,
    ) -> std::fmt::Result {
        use bevy::log::tracing::Level;
        use bevy::log::tracing_subscriber::fmt::time::{FormatTime, SystemTime};
        let meta = event.metadata();
        if self.ansi {
            write!(writer, "\x1b[2m")?;
        }
        SystemTime.format_time(&mut writer)?;
        let (color, level) = match *meta.level() {
            Level::ERROR => ("\x1b[31m", "ERROR"),
            Level::WARN => ("\x1b[33m", " WARN"),
            Level::INFO => ("\x1b[32m", " INFO"),
            Level::DEBUG => ("\x1b[34m", "DEBUG"),
            Level::TRACE => ("\x1b[35m", "TRACE"),
        };
        if self.ansi {
            write!(writer, "\x1b[0m {color}{level}\x1b[0m \x1b[2m{}\x1b[0m: ", meta.target())?;
        } else {
            write!(writer, " {level} {}: ", meta.target())?;
        }
        ctx.field_format().format_fields(writer.by_ref(), event)?;
        writeln!(writer)
    }
}

/// Log formatter for the exported (standalone) game and the companion.
///
/// Their output is usually read from a pipe or a log file that does not
/// interpret ANSI, where colour codes dump raw escape sequences (`←[2m`,
/// `←[32m`, …) on every line, so this one is plain. See [`PlainLine`].
fn runtime_fmt_layer(_app: &mut App) -> Option<bevy::log::BoxedFmtLayer> {
    use bevy::log::tracing_subscriber::fmt;
    Some(Box::new(
        fmt::Layer::default()
            .with_writer(std::io::stderr)
            .with_ansi(false)
            .event_format(PlainLine { ansi: false }),
    ))
}

/// The extra log layers a desktop session installs: the warning capture behind
/// Scene Diagnostics, and the profiler's recorder.
///
/// The recorder has to be installed here, with the subscriber, because a log
/// layer cannot be added later; and it has to see each span being created,
/// which for a system happens once, at setup. It costs one atomic load per span
/// until `renzora_diagnostics_api::profiling::set_recording` turns it on.
#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
fn engine_log_layers(app: &mut App) -> Option<bevy::log::BoxedLayer> {
    use bevy::log::tracing_subscriber::Layer;
    let recorder = renzora_diagnostics_api::profiling::ProfileLayer;
    Some(match renzora_diagnostics_api::runtime_warnings::runtime_warnings_layer(app) {
        Some(warnings) => Box::new(warnings.and_then(recorder)),
        None => Box::new(recorder),
    })
}

/// Editor fmt layer: coloured, since the editor runs in a real terminal, and
/// without span context, for the reason on [`PlainLine`].
fn editor_fmt_layer(_app: &mut App) -> Option<bevy::log::BoxedFmtLayer> {
    use bevy::log::tracing_subscriber::fmt;
    Some(Box::new(
        fmt::Layer::default()
            .with_writer(std::io::stderr)
            .event_format(PlainLine { ansi: true }),
    ))
}

/// Pre-initialize Bevy's IO task pool with a large per-thread stack **before**
/// `DefaultPlugins` (and its `TaskPoolPlugin`) runs.
///
/// Why: Bevy's async executor runs ready tasks *nested* inside a worker
/// thread's `block_on` call stack. While an IO worker is part-way through one
/// `bevy_gltf` load and that load awaits a sub-asset (image/buffer), the
/// executor will tick *another* queued GLTF load on the same call stack — and
/// `bevy_gltf`'s scene/node builder is itself recursive. Drop a handful of
/// models and the worst case is bounded; drag in *dozens* at once and a single
/// IO worker accumulates many recursive loads on one stack and overflows the
/// default 2 MiB thread stack ("IO Task Pool (N) has overflowed its stack").
/// The main thread never hit it because Windows gives it an 8 MiB stack.
///
/// `TaskPoolPlugin`/`TaskPoolOptions` (Bevy 0.18) does not plumb `stack_size`
/// through to the pool builders, so the supported way to set it is to win the
/// `get_or_init` race: initialize the pool ourselves here, and Bevy's later
/// `IoTaskPool::get_or_init` in `create_default_pools` becomes a no-op. We
/// mirror Bevy's default IO thread count (25% of cores, clamped to 1..=4) so
/// the compute/async split is unchanged — only the stack size differs.
fn init_io_task_pool_with_large_stack() {
    use bevy::tasks::{available_parallelism, IoTaskPool, TaskPoolBuilder};

    // 32 MiB: comfortable headroom for deeply-nested concurrent GLTF loads.
    // On 64-bit this is reserved address space, committed lazily per page, so
    // the real cost is only what the loads actually touch.
    const IO_STACK_SIZE: usize = 32 * 1024 * 1024;

    let cores = available_parallelism();
    // Match Bevy's default `io` policy: 25% of cores, at least 1, at most 4.
    let io_threads = ((cores as f32 * 0.25).round() as usize).clamp(1, 4);

    IoTaskPool::get_or_init(|| {
        TaskPoolBuilder::default()
            .num_threads(io_threads)
            .stack_size(IO_STACK_SIZE)
            .thread_name("IO Task Pool".to_string())
            .build()
    });
}

/// Size the editor window opens at, in logical pixels: big enough for the splash
/// dashboard's rail plus a page of plugin listings, small enough to read as a
/// launcher sitting on the desktop rather than as the editor.
///
/// It stops being the window size the moment a project is opened —
/// `renzora_splash` maximizes on `OnEnter(SplashState::Loading)`. Chosen to fit
/// a 1280x800 laptop with room around it.
#[cfg(not(target_arch = "wasm32"))]
pub const SPLASH_WINDOW: (u32, u32) = (1040, 740);

/// The window name a desktop shell matches against a launcher entry, or `None`
/// for a window that should claim no launcher identity.
///
/// On Wayland this becomes the `app_id`, on X11 the `WM_CLASS`, and on Windows
/// the window class name. A shell matches a running window to its `.desktop`
/// file by exactly this string (COSMIC and GNOME against `<name>.desktop`), so
/// without one the `renzora-engine.desktop` entry the linux staging writes into
/// the AppDir has nothing to match: a generic dock icon, and a pin that never
/// merges with the running window. It has to be set at window creation, because
/// Bevy documents it as having no effect afterwards.
///
/// # Why the editor only
///
/// `renzora-engine` is the editor's identity: `docker/build-all.sh` writes
/// `renzora-engine.desktop` with `Icon=renzora-engine` beside a matching PNG.
/// The window setup here is shared with the shipped game, so handing a game the
/// same string would have it claim the *editor's* launcher: a player who has
/// Renzora installed would find their game grouped under the engine's dock icon,
/// which is a worse answer than the generic icon it gets with no name at all.
///
/// A game wants its own app id, from its own project config, once the exporter
/// generates a `.desktop` to go with it. Until it does, claiming nothing is the
/// honest thing for it to claim.
fn launcher_app_id(is_editor: bool) -> Option<String> {
    is_editor.then(|| "renzora-engine".to_string())
}

/// The project id DLSS is initialised with: one fixed id for every game made
/// with Renzora, which is what NVIDIA's guide asks of an engine.
///
/// A build with the `dlss` feature has Bevy's `DlssInitPlugin` inside
/// `DefaultPlugins`, and that plugin panics at build if this resource is not
/// already in the app. So every path that adds `DefaultPlugins` calls this
/// first; without the feature it does nothing. Public for the one `App` built
/// outside this crate, the first-run setup window (`src/setup_ui.rs`), which
/// crashed every DLSS build's first launch for want of it.
pub fn insert_dlss_project_id(app: &mut App) {
    #[cfg(feature = "dlss")]
    app.insert_resource(bevy::anti_alias::dlss::DlssProjectId(
        bevy::asset::uuid::Uuid::from_u128(0x0364273c_a645_40f3_b774_74a7377b0c10),
    ));
    #[cfg(not(feature = "dlss"))]
    let _ = app;
}

pub fn add_default_rendering(app: &mut App, is_editor: bool) {
    use bevy::render::{settings::RenderCreation, RenderPlugin};
    use bevy::window::{Window, WindowPlugin};
    // Must run before `DefaultPlugins` so we win the `IoTaskPool::get_or_init`
    // race — see the function doc for why the IO workers need a larger stack.
    init_io_task_pool_with_large_stack();
    insert_dlss_project_id(app);
    // Before `platform_wgpu_settings` below, which reads it: the editor asks for
    // its user's backend, a game for its project's. See `renderer_backend`.
    #[cfg(all(not(target_os = "android"), not(target_arch = "wasm32")))]
    let backend_choice = renderer_backend::select(is_editor);
    #[cfg(not(target_arch = "wasm32"))]
    use renzora_diagnostics_api::bench::{BenchArgs, OFFSCREEN as BENCH_AT, SIZE as BENCH_SIZE};
    #[cfg(not(target_arch = "wasm32"))]
    let bench = BenchArgs::active();
    let plugins = DefaultPlugins
            .set(RenderPlugin {
                render_creation: RenderCreation::Automatic(Box::new(platform_wgpu_settings())),
                ..default()
            })
            .set(ImagePlugin {
                default_sampler: bevy::image::ImageSamplerDescriptor {
                    address_mode_u: bevy::image::ImageAddressMode::Repeat,
                    address_mode_v: bevy::image::ImageAddressMode::Repeat,
                    address_mode_w: bevy::image::ImageAddressMode::Repeat,
                    // Trilinear + 16x anisotropic filtering by default. Bevy's
                    // default sampler runs with `anisotropy_clamp = 1` which
                    // looks blocky on textures viewed at oblique angles
                    // (brick walls, ground planes). Most assets here come from
                    // Sketchfab GLBs without baked mipmaps — anisotropy alone
                    // already cleans up the worst aliasing; full mipmap
                    // generation is a separate piece of work.
                    mag_filter: bevy::image::ImageFilterMode::Linear,
                    min_filter: bevy::image::ImageFilterMode::Linear,
                    mipmap_filter: bevy::image::ImageFilterMode::Linear,
                    anisotropy_clamp: 16,
                    ..default()
                },
            })
            // Allow loading assets from absolute paths outside a registered
            // source. Bevy's default (`Deny`) blocks it as a path-traversal
            // guard, but the editor legitimately loads absolute paths (the
            // custom `EmbeddedAssetReader` resolves them) — e.g. the marketplace
            // 3D preview stages a downloaded `.glb` into a temp cache and loads
            // it by absolute path. Mirrors `renzora_xr`.
            .set(bevy::asset::AssetPlugin {
                unapproved_path_mode: bevy::asset::UnapprovedPathMode::Allow,
                ..default()
            })
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: if is_editor { editor_title(None) } else { "Renzora".into() },
                    name: launcher_app_id(is_editor),
                    // Initial values — `apply_window_config` overwrites these
                    // from `CurrentProject` once the project is loaded. The
                    // editor wears the OS frame unless
                    // `renzora_shell_api::EDITOR_OS_FRAME` says it draws its own; the
                    // runtime uses the OS title
                    // bar and needs decorations on **at creation time** so
                    // winit sizes the inner (renderable) area correctly.
                    // Flipping decorations on after the window exists makes
                    // Windows eat the title-bar height from the existing
                    // outer size, shrinking the render surface and causing
                    // sprites authored against window.width/height to clip
                    // off the right/bottom.
                    // Runtime: true (OS title bar). Editor: whatever
                    // `EDITOR_OS_FRAME` asks for. Decided at runtime via
                    // `is_editor`.
                    decorations: (!is_editor || renzora_shell_api::EDITOR_OS_FRAME)
                        && embed::embed_parent().is_none(),
                    resizable: true,
                    // A game going into the editor's Game panel starts hidden,
                    // so it never flashes up as a window of its own before
                    // `embed` makes it a child; the editor shows it.
                    visible: embed::embed_parent().is_none(),
                    // The editor opens on the splash dashboard, which is a
                    // launcher and not a workspace: it wants a window you can
                    // see your desktop around, not the whole screen. So the
                    // editor window is created at [`SPLASH_WINDOW`], centred,
                    // and `renzora_splash` maximizes it on the way into a
                    // project (`OnEnter(SplashState::Loading)`).
                    //
                    // Set here, at creation, rather than resized on the first
                    // frame: a window that appears full-screen and then snaps
                    // down to a launcher is a visible flinch, and on Windows a
                    // post-creation resize of an undecorated window has its own
                    // outer-vs-inner size problems (see `decorations` above).
                    //
                    // A bench run (`--bench`) instead gets a fixed size in a
                    // shown window beyond every monitor, from its first frame:
                    // see `renzora_diagnostics_api::bench` for why shown and
                    // not hidden. `renzora_profiler::bench` keeps it there when
                    // the splash maximizes it or a saved layout moves it.
                    #[cfg(not(target_arch = "wasm32"))]
                    resolution: if bench {
                        bevy::window::WindowResolution::new(BENCH_SIZE.0, BENCH_SIZE.1)
                    } else if is_editor {
                        bevy::window::WindowResolution::new(SPLASH_WINDOW.0, SPLASH_WINDOW.1)
                    } else {
                        default()
                    },
                    #[cfg(not(target_arch = "wasm32"))]
                    position: if bench {
                        bevy::window::WindowPosition::At(IVec2::new(BENCH_AT.0, BENCH_AT.1))
                    } else if is_editor {
                        bevy::window::WindowPosition::Centered(
                            bevy::window::MonitorSelection::Primary,
                        )
                    } else {
                        default()
                    },
                    #[cfg(not(target_arch = "wasm32"))]
                    skip_taskbar: bench,
                    #[cfg(not(target_arch = "wasm32"))]
                    present_mode: if bench {
                        bevy::window::PresentMode::AutoNoVsync
                    } else {
                        default()
                    },
                    // Web: bind to the canvas in the page and track its size.
                    //
                    // Without `canvas` winit creates its OWN canvas and appends
                    // it, so the page's stylesheet never reaches the surface
                    // Bevy actually draws to. Without `fit_canvas_to_parent`
                    // (default false) the surface keeps its default resolution
                    // regardless of the viewport — the first browser run
                    // rendered the whole editor into a ~1280x720 box in the
                    // corner of a black page.
                    //
                    // The selector must match the `<canvas id="bevy">` the
                    // shell writes (see `xtask::wasm::write_shell` and
                    // `build-all.sh`'s `write_web_shell` — both, they are
                    // duplicated on purpose).
                    #[cfg(target_arch = "wasm32")]
                    canvas: Some("#bevy".into()),
                    #[cfg(target_arch = "wasm32")]
                    fit_canvas_to_parent: true,
                    ..default()
                }),
                // The editor answers an OS close request itself; the shipped
                // game lets Bevy do it.
                //
                // Bevy's own handler despawns the window and nothing else, so an
                // Alt+F4 (or a taskbar Close, or the WM's ×) reached neither the
                // unsaved-changes prompt nor the fast exit: it discarded edits
                // silently and then took the slow way out, unwinding the World
                // and running every DSO destructor on the way. The editor's own
                // × has always routed through `ExitRequest`; this makes the OS
                // request the same request. `renzora_shell::exit_on_os_close`
                // is the other half, and `renzora_ui`'s dock already handles
                // its float windows' close requests for its own reasons.
                close_when_requested: !is_editor,
                ..default()
            });
    // Log layer:
    // - Desktop ALWAYS installs the Scene Diagnostics capture layer so the
    //   editor's "Recent Runtime Warnings" feed works. In a shipped game the
    //   buffer is simply never read (negligible cost) — installing it
    //   unconditionally avoids branching the `custom_layer` fn pointer on
    //   `is_editor`. The layer lives in `renzora` core (shared dylib) so the
    //   binary's writer and the bundle's reader touch one buffer.
    // - The fmt layer is the editor's default ANSI formatter (real terminal)
    //   or the exported game's plain, span-free formatter.
    let fmt_layer: fn(&mut App) -> Option<bevy::log::BoxedFmtLayer> =
        if is_editor { editor_fmt_layer } else { runtime_fmt_layer };
    let plugins = plugins.set(bevy::log::LogPlugin {
        #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
        custom_layer: engine_log_layers,
        fmt_layer,
        // Web: silence Bevy's own per-error line from the render error handler.
        //
        // It logs unconditionally, once per error per frame, and a single
        // uncreatable pipeline generates a cascade of "[Invalid CommandBuffer]
        // is invalid due to a previous error" behind it. The result is
        // thousands of lines a second — enough to bury the one message naming
        // the actual cause, and enough console traffic to lock up devtools.
        //
        // Nothing is lost: `render_error_policy` below is handed every one of
        // these errors and reports each distinct cause itself, once.
        //
        // Appended to `DEFAULT_FILTER` rather than replacing it: that default
        // carries `wgpu=error` among others, and dropping it would swap this
        // flood for a louder one.
        #[cfg(target_arch = "wasm32")]
        filter: format!("{},bevy_render::error_handler=off", bevy::log::DEFAULT_FILTER),
        ..default()
    });

    // XR-capable editor boot, **opt-in**: `--xr` (or `RENZORA_XR=1`) renders on
    // the OpenXR-created device with the headset SESSION dormant, so flat
    // editing is unchanged (same windows, same RTT viewports; the XR Vulkan init
    // requests full adapter features, so wireframe etc. survive) and the "VR
    // Headset" play target can light the headset up in-process, on demand, with
    // the live scene. Games opt into VR with `--vr` instead
    // (`add_xr_rendering`), which auto-starts the session.
    // The decision is made here but ANNOUNCED after `app.add_plugins(plugins)`,
    // and that split is the whole point of carrying a string out of this block.
    //
    // `LogPlugin` is only *configured* into the group above; the tracing
    // subscriber it installs does not exist until the group is built. Every
    // `info!` / `warn!` before that line is therefore formatted, handed to a
    // global subscriber that is still the no-op default, and dropped. That is
    // what happened to this very message: the XR state was logged from inside
    // the block, nothing was ever printed in either direction, and the silence
    // read as "XR is secretly on" rather than "the line never reached a
    // subscriber". Two separate sessions were spent chasing a frame-rate ghost
    // on the strength of a missing line. Decide early, log late.
    #[cfg(feature = "xr")]
    let (plugins, xr_capable, xr_boot_note) = {
        // Asked for, never inferred. Booting XR-capable disables
        // `PipelinedRenderingPlugin` (the headset compositor wants synchronous
        // submission), which serializes the main-world sim and the render
        // sub-app onto one thread — measured at ~11.6 ms of a 27 ms frame.
        //
        // This used to key on `renzora_xr::runtime_available()` and opt *out*
        // with `RENZORA_NO_XR`. Merely having a runtime installed and set as the
        // system default — Meta Horizon, SteamVR — is not evidence anyone wants
        // to edit in a headset, so the common case paid a third of its frame
        // budget for a session that stays dormant. Worse, it depended on machine
        // state rather than on the command, so the same build ran at different
        // speeds on two desks with no flag to explain why.
        //
        // A missing runtime is now an error rather than a silent flat boot: if
        // you typed `--xr` you meant it, and saying nothing would look like the
        // flag did nothing.
        let want_xr = std::env::var_os("RENZORA_XR").is_some()
            || std::env::args().any(|a| a == "--xr");
        if is_editor && want_xr {
            if renzora_xr::runtime_available() {
                let base = plugins
                    .disable::<bevy::render::pipelined_rendering::PipelinedRenderingPlugin>();
                (
                    renzora_xr::xr_plugins(base, false),
                    true,
                    "XR: ON. --xr was given and an OpenXR runtime is reachable, so \
                     this is the XR-capable boot and pipelined rendering is DISABLED. \
                     Drop the flag for a flat, pipelined boot."
                        .to_string(),
                )
            } else {
                (
                    plugins,
                    false,
                    "XR: OFF. --xr was given but no OpenXR runtime is reachable, so \
                     this is the flat editor with pipelined rendering ON. Check that \
                     a runtime is installed and set as the system default."
                        .to_string(),
                )
            }
        } else {
            // Said out loud on EVERY editor boot, reachable runtime or not.
            // This used to be gated on `runtime_available()`, so a machine with
            // no runtime got no line at all and "is XR on?" could only be
            // answered by the absence of something. An absent line is not an
            // answer: it reads exactly like a line that was never written, which
            // is the other half of the bug described above. Reachability is now
            // reported as part of the message rather than as the condition for
            // printing it.
            let note = if is_editor {
                format!(
                    "XR: OFF. --xr was not given, so this is the flat editor with \
                     pipelined rendering ON (an OpenXR runtime is {}). Pass --xr to \
                     edit in a headset.",
                    if renzora_xr::runtime_available() {
                        "installed and reachable, and is being left alone"
                    } else {
                        "not reachable"
                    }
                )
            } else {
                String::new()
            };
            (plugins, false, note)
        }
    };

    app.add_plugins(plugins);

    // From here the subscriber exists, so these lines actually appear.
    #[cfg(feature = "xr")]
    if !xr_boot_note.is_empty() {
        info!("[runtime] {xr_boot_note}");
    }
    #[cfg(all(not(target_os = "android"), not(target_arch = "wasm32")))]
    renderer_backend::log(backend_choice);

    // The direct measurement, not the inference. Disabling this plugin is the
    // ONLY thing the XR boot does that costs a flat editor frames: it serializes
    // the main-world sim and the render sub-app onto one thread, measured at
    // ~11.6 ms of a 27 ms frame. Reading it back out of the built `App` answers
    // "is the slow path on?" from the app itself rather than from whichever
    // branch we believe we took, so a stutter hunt can rule it in or out in one
    // line instead of arguing about a flag.
    //
    // Native only: `pipelined_rendering` is `#[cfg(not(target_arch = "wasm32"))]`
    // in bevy_render, because the web has no second thread to hand the render
    // sub-app to. There is nothing to measure there and naming the plugin does
    // not compile.
    #[cfg(not(target_arch = "wasm32"))]
    if is_editor {
        let pipelined = app
            .is_plugin_added::<bevy::render::pipelined_rendering::PipelinedRenderingPlugin>();
        info!(
            "[runtime] pipelined rendering: {} ({})",
            if pipelined { "ON" } else { "OFF" },
            if pipelined {
                "the render sub-app runs on its own thread, which is the fast path"
            } else {
                "the render sub-app is serialized onto the main thread, which costs roughly a third of the frame budget"
            }
        );
    }

    // Profiling build only: record per-render-pass GPU timings. Bevy's render
    // diagnostics recorder is what allocates the Tracy GPU context and emits the
    // GPU-pass zones (`main_opaque_pass_3d`, shadow passes, ssao, atmosphere,
    // bloom, …) — but only when `RenderDiagnosticsPlugin` is present. `trace_tracy`
    // supplies the running Tracy client (via LogPlugin's layer) that the recorder
    // needs, so this is safe here. Guarded so it's a no-op if something already
    // added it. The `debugger` native plugin does when it is installed, which is
    // exactly why this is guarded rather than assumed: it is a plugin now, so an
    // editor may or may not have one.
    #[cfg(feature = "profiling")]
    if !app.is_plugin_added::<bevy::render::diagnostic::RenderDiagnosticsPlugin>() {
        app.add_plugins(bevy::render::diagnostic::RenderDiagnosticsPlugin);
    }

    #[cfg(feature = "xr")]
    if xr_capable {
        app.add_plugins(renzora_xr::XrPlugin { auto_start: false });
    }
    // Same shape and the same reason as the ray-tracing probe below: resolve it
    // here, before dlopen plugins load, and publish it so the editor can point an
    // integrated-GPU user at the Graphics Quality tier instead of leaving them on
    // the default `Medium`. See `renzora_render_api::GpuIsIntegrated`.
    app.insert_resource(renzora_render_api::GpuIsIntegrated {
        yes: gpu_is_integrated(),
    });
    // Record GPU ray-tracing capability so the `renzora_solari` plugin can gate
    // `SolariPlugins` in its `build()`. This runs before the plugin list is
    // installed (`add_engine_plugins`), and the `RenderDevice`'s feature set is
    // frozen by then, so the plugin can't probe the device itself in time. See
    // `renzora_render_api::GpuRaytracing`.
    app.insert_resource(renzora_render_api::GpuRaytracing {
        enabled: raytracing_supported(),
    });
    // Render recovery: by default any `RenderError` quits the app, so a GPU
    // device loss (driver reset, GPU hang or timeout, an XR compositor reset)
    // would end the editor or game with nothing saved. The handler instead
    // saves a recovery copy and relaunches on a device loss, tolerates
    // transient surface faults, and turns anything else into a crash report.
    // See `render_error_policy`. Only the GPU client path installs this; the
    // headless server has no renderer.
    {
        use bevy::render::error_handler::RenderErrorHandler;
        app.insert_resource(RenderErrorHandler(render_error_policy));
    }
    if is_editor {
        // The editor used to maximize here, from back when the first thing it
        // showed was the editor. It now opens on the splash dashboard at
        // [`SPLASH_WINDOW`], and the maximize moved to the moment that stops
        // being true: `renzora_splash`'s `OnEnter(SplashState::Loading)`, i.e. a
        // project is being opened.
        app.add_systems(
            Update,
            sync_editor_title.run_if(resource_changed_or_removed::<renzora_project_api::CurrentProject>),
        );
        #[cfg(not(target_arch = "wasm32"))]
        app.add_systems(Update, apply_editor_window_icon);
    } else {
        // `[window]` applies at Startup and again whenever `CurrentProject`
        // changes, so a game's own settings menu can change it; see
        // `window_config`. `apply_window_icon` needs `WinitWindows`, which is
        // only created after winit's `resumed` event fires (well after
        // `Startup`), so it lives on `Update` and self-disables once it's
        // applied. Editor sessions skip both: the editor owns its chrome, and
        // otherwise the open project's window config would be applied to the
        // editor's own window.
        window_config::register(app);
        embed::register(app);
        script_hold::register(app);
        load_cover::register(app);
        app.add_systems(Update, apply_window_icon);
        // The game's frame-rate limit, here so it covers the shipped game and
        // the Play child and never the editor's own window.
        #[cfg(not(target_arch = "wasm32"))]
        frame_limit::register(app);
    }
}

/// The renderer error policy (Bevy's `RenderErrorHandler`). On the desktop a
/// lost device saves a recovery copy of the open scene and relaunches
/// ([`restart_after_device_lost`]); on the web, which cannot relaunch, it takes
/// Bevy's partial recovery, rebuilt from the same `platform_wgpu_settings()`
/// the app booted with so the device keeps the engine's custom features.
fn render_error_policy(
    error: &bevy::render::error_handler::RenderError,
    main_world: &mut bevy::prelude::World,
    _render_world: &mut bevy::prelude::World,
) -> bevy::render::error_handler::RenderErrorPolicy {
    use bevy::render::error_handler::{ErrorType, RenderErrorPolicy};
    match error.ty {
        // The device went away (driver reset, GPU hang or timeout, XR
        // compositor reset). Bevy's `Recover` only swaps in a new device and
        // reruns render startup: every cache built on the old one (uploaded
        // meshes and textures, Solari's scene, the atmosphere, clustering,
        // virtual geometry) keeps buffers that no longer exist, and every
        // system touching one panicked at once until the editor fell over with
        // nothing saved. A clean process is the only real recovery, so keep
        // the user's work and restart instead.
        #[cfg(not(target_arch = "wasm32"))]
        ErrorType::DeviceLost => restart_after_device_lost(&error.description, main_world),
        // A web page cannot relaunch itself, so it takes Bevy's partial
        // recovery, which at least keeps the page alive.
        #[cfg(target_arch = "wasm32")]
        ErrorType::DeviceLost => {
            let _ = main_world;
            RenderErrorPolicy::Recover(bevy::render::settings::RenderCreation::Automatic(Box::new(
                platform_wgpu_settings(),
            )))
        }
        // Transient surface/swapchain faults are expected during legitimate
        // reconfiguration — entering/leaving play mode, window resize, viewport
        // render-target swaps — where the surface texture is destroyed mid-submit
        // and re-acquired next frame. Tolerate those (`Ignore` drops the bad
        // frame and carries on); crashing on them would kill the editor every
        // time you press Esc out of play mode.
        _ if is_transient_surface_error(&error.description) => RenderErrorPolicy::Ignore,
        // On the web, a validation error is usually a CAPABILITY gap rather than
        // a bug. WebGPU is a strict subset of native wgpu — no writable storage
        // buffers in the vertex stage, no read-write RGBA16Float storage
        // textures, at most 4 bind group layouts per pipeline — so a pipeline
        // that is entirely valid on a desktop GPU can be refused in a browser.
        // Bevy already degrades exactly this way, logging "X not loaded, GPU
        // lacks support" and carrying on.
        //
        // Panicking here made one unsupported plugin fatal to the whole editor:
        // the first browser run died on the (since removed) gaussian splatting
        // renderer's bind group layout, having otherwise booted perfectly. Log loudly and keep the
        // frame moving instead — a web editor missing one renderer feature is
        // enormously more useful than one that will not start.
        #[cfg(target_arch = "wasm32")]
        _ => {
            // Log each DISTINCT message once. A pipeline that fails to create
            // is re-encoded every frame, and each failure drags a cascade of
            // "[Invalid CommandBuffer] is invalid due to a previous error"
            // behind it — thousands of lines a second, which buries the one
            // message that says what actually went wrong and is enough console
            // traffic to hang devtools.
            //
            // Cascade lines are suppressed entirely: they name a consequence,
            // never a cause, and the cause is always reported separately.
            use std::collections::HashSet;
            use std::sync::{Mutex, OnceLock};
            static SEEN: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

            let cascade = error.description.contains("is invalid due to a previous error");
            let first = SEEN
                .get_or_init(|| Mutex::new(HashSet::new()))
                .lock()
                .map(|mut s| s.insert(error.description.clone()))
                .unwrap_or(true);

            if first && !cascade {
                bevy::log::error!(
                    "GPU feature unavailable on this platform ({:?}): {}",
                    error.ty,
                    error.description
                );
            }
            RenderErrorPolicy::Ignore
        }
        // Anything else is treated as a real bug: panic so the engine's crash
        // hook (`renzora_engine::crash`) saves a report + shows the native crash
        // window, rather than silently freezing (the old `StopRendering`) or
        // strobing (`Ignore` on a persistent fault).
        #[cfg(not(target_arch = "wasm32"))]
        _ => panic!(
            "Unrecoverable GPU render error ({:?}): {}",
            error.ty, error.description
        ),
    }
}

/// Set on a process relaunched after a device loss, to the time it happened, so
/// a second loss soon after (a scene that loses the device as it loads) exits
/// with its report rather than relaunching forever.
#[cfg(not(target_arch = "wasm32"))]
const DEVICE_LOST_RELAUNCH_ENV: &str = "RENZORA_DEVICE_LOST_AT";

/// Within this many seconds of a relaunch, a second device loss does not
/// relaunch again.
#[cfg(not(target_arch = "wasm32"))]
const DEVICE_LOST_RELAUNCH_WINDOW_SECS: u64 = 60;

/// After a device loss: save the open scene to a recovery file (editor only,
/// and never over the scene file itself), record a crash report naming the
/// cause and the recovery file, and relaunch. Does not return.
#[cfg(not(target_arch = "wasm32"))]
fn restart_after_device_lost(description: &str, main_world: &mut World) -> ! {
    error!("[runtime] GPU device lost: {description}. Saving a recovery copy and restarting.");
    let recovery = if renzora_engine::crash::is_editor_process() { save_recovery_scene(main_world) } else { None };
    renzora_engine::crash::record_device_lost(description, recovery.as_deref());

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let lost_again_soon = std::env::var(DEVICE_LOST_RELAUNCH_ENV)
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .is_some_and(|before| now.saturating_sub(before) < DEVICE_LOST_RELAUNCH_WINDOW_SECS);
    if lost_again_soon {
        error!("[runtime] the GPU device was lost again right after a restart; exiting instead of restarting again");
        renzora_shell_api::exit_now(1);
    }
    // The relaunched process inherits the environment, so it knows when this
    // one restarted.
    std::env::set_var(DEVICE_LOST_RELAUNCH_ENV, now.to_string());
    renzora_shell_api::restart_process()
}

/// Save the open scene beside the project's other editor state, in
/// `.renzora/recovery/`, under the time it was saved. Returns where, or `None`
/// with no project open or when the save failed (logged).
#[cfg(not(target_arch = "wasm32"))]
fn save_recovery_scene(world: &mut World) -> Option<std::path::PathBuf> {
    let project = world.get_resource::<renzora_project_api::CurrentProject>()?.path.clone();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let path = project.join(".renzora").join("recovery").join(format!("device_lost_{stamp}.bsn"));
    match renzora_engine::scene_io::save_scene(world, &path) {
        Ok(()) => Some(path),
        Err(e) => {
            error!("[runtime] could not save a recovery copy of the scene: {e}");
            None
        }
    }
}

/// Heuristic: is this render-validation error a transient surface/swapchain
/// reconfiguration fault (destroyed surface texture, outdated/lost swapchain)
/// rather than a real pipeline bug? Those self-resolve on the next frame, so we
/// tolerate them instead of crashing.
fn is_transient_surface_error(description: &str) -> bool {
    let d = description.to_lowercase();
    (d.contains("surface") && d.contains("destroyed"))
        || d.contains("surface texture")
        || d.contains("outdated")
        || d.contains("has been destroyed")
}

/// Headless plugin set for the dedicated server (`renzora-runtime --server`).
///
/// Same `DefaultPlugins` as the client so every engine plugin still finds the
/// types and resources it expects, but with three changes for headless:
///
/// - `backends: None` — Bevy detects no wgpu backend and skips renderer
///   initialization entirely (no adapter request, no `RenderDevice`, no
///   `RenderApp` sub-app), so it boots on machines with no GPU.
/// - `primary_window: None` — no surface.
/// - `WinitPlugin` disabled + `ScheduleRunnerPlugin` added — winit's event loop
///   fails to initialize on a headless Linux box (no X/Wayland), even with no
///   window. Dropping it and driving the app with a fixed-rate runner is what
///   makes the server actually deployable on a bare cloud VM.
///
/// This mirrors Godot's `--headless` (full renderer present, no driver active).
/// Plugins that touch the render sub-app must guard for its absence
/// (`get_sub_app_mut(RenderApp)`), exactly as Bevy's own render plugins do.
///
/// `tick_rate` (Hz) sets the runner's loop rate; it matches the network tick so
/// the server loop runs at the simulation cadence.
/// OpenXR/VR client plugin set — the `--vr` boot path (feature `xr`).
///
/// Mirrors [`add_default_rendering`]'s asset/image/log configuration but hands
/// render-plugin ownership to `bevy_mod_openxr` via [`renzora_xr::xr_plugins`]:
/// the OpenXR runtime dictates the graphics device, spawns the per-eye stereo
/// cameras targeting its swapchain, and drives frame pacing. Differences from
/// the flat path, each deliberate:
///
/// - **No `RenderPlugin`/`platform_wgpu_settings`** — device creation goes
///   through OpenXR; requesting our custom wgpu features there would need
///   `OxrInitPlugin` plumbing (future work; POLYGON_MODE_LINE debug wireframes
///   are simply absent in VR until then).
/// - **`PipelinedRenderingPlugin` disabled** — pipelining renders poses located
///   a frame earlier; in-headset that reads as the world lagging your head.
/// - **No render-error recovery** — the flat path's `DeviceLost` recovery
///   recreates a NON-XR renderer, which would silently drop out of the
///   headset; better to exit and let the user relaunch into VR.
/// - **`GpuRaytracing` forced off** — solari + VR frame budgets don't mix, and
///   the probe in `raytracing_supported()` describes a device we didn't create.
/// - Always a game session (`--vr` implies `--no-editor`), so the runtime
///   window-config systems apply as usual to the desktop mirror window.
#[cfg(feature = "xr")]
pub fn add_xr_rendering(app: &mut App) {
    use bevy::window::{PresentMode, Window, WindowPlugin};
    init_io_task_pool_with_large_stack();
    insert_dlss_project_id(app);
    let base = DefaultPlugins
        .build()
        .disable::<bevy::render::pipelined_rendering::PipelinedRenderingPlugin>();
    let plugins = renzora_xr::xr_plugins(base, true)
        .set(ImagePlugin {
            default_sampler: bevy::image::ImageSamplerDescriptor {
                address_mode_u: bevy::image::ImageAddressMode::Repeat,
                address_mode_v: bevy::image::ImageAddressMode::Repeat,
                address_mode_w: bevy::image::ImageAddressMode::Repeat,
                mag_filter: bevy::image::ImageFilterMode::Linear,
                min_filter: bevy::image::ImageFilterMode::Linear,
                mipmap_filter: bevy::image::ImageFilterMode::Linear,
                anisotropy_clamp: 16,
                ..default()
            },
        })
        .set(bevy::asset::AssetPlugin {
            unapproved_path_mode: bevy::asset::UnapprovedPathMode::Allow,
            ..default()
        })
        .set(WindowPlugin {
            primary_window: Some(Window {
                title: "Renzora (VR)".into(),
                // No `name`, deliberately: this path is always a game session
                // (see the list above), and the editor's launcher identity is
                // not a game's to claim. See `launcher_app_id`.
                // The desktop window only hosts the spectator mirror — never
                // block the XR frame loop on the monitor's vsync.
                present_mode: PresentMode::AutoNoVsync,
                decorations: true,
                resizable: true,
                ..default()
            }),
            ..default()
        })
        .set(bevy::log::LogPlugin {
            #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
            custom_layer: renzora_diagnostics_api::runtime_warnings::runtime_warnings_layer,
            fmt_layer: runtime_fmt_layer,
            ..default()
        });
    app.add_plugins(plugins);
    app.add_plugins(renzora_xr::XrPlugin { auto_start: true });
    app.insert_resource(renzora_render_api::GpuRaytracing { enabled: false });
}

pub fn add_headless_rendering(app: &mut App, tick_rate: u16) {
    use bevy::app::ScheduleRunnerPlugin;
    use bevy::log::LogPlugin;
    use bevy::render::{
        settings::{RenderCreation, WgpuSettings},
        RenderPlugin,
    };
    use bevy::window::{ExitCondition, WindowPlugin};
    use core::time::Duration;

    // Same rationale as the client path: a dedicated server loading a large
    // scene fans out many concurrent GLTF loads onto the IO pool, so its
    // workers need the larger stack too. Must precede `DefaultPlugins`.
    init_io_task_pool_with_large_stack();
    insert_dlss_project_id(app);

    let plugins = DefaultPlugins
            .set(RenderPlugin {
                render_creation: RenderCreation::Automatic(Box::new(WgpuSettings {
                    backends: None,
                    ..default()
                })),
                ..default()
            })
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: ExitCondition::DontExit,
                ..default()
            })
            // Silence the noise that's expected with no render world: Bevy's
            // render plugins log loudly when the `RenderApp` is absent. None of
            // it matters on a headless server. Keeps the rest of the default
            // INFO logging.
            .set(LogPlugin {
                filter: "wgpu=error,naga=warn,\
                         bevy_log=error,\
                         bevy_render::extract_resource=off,\
                         bevy_gizmos_render=off,\
                         bevy_render::texture=off,\
                         bevy_gltf=off"
                    .to_string(),
                ..default()
            })
            .disable::<bevy::winit::WinitPlugin>();

    // A DLSS build's `AntiAliasPlugin` carries Bevy's `DlssPlugin`, whose
    // `finish` reads the render sub-app unconditionally. A dedicated server has
    // none, so every DLSS build's `--server` panicked at startup with "No
    // sub-app with label 'RenderApp' exists". The group is swapped for its other
    // four plugins, and the two DLSS component types are registered by hand so a
    // scene whose camera carries `Dlss` still deserializes on the server.
    #[cfg(feature = "dlss")]
    let plugins = plugins.disable::<bevy::anti_alias::AntiAliasPlugin>();
    app.add_plugins(plugins);
    #[cfg(feature = "dlss")]
    {
        use bevy::anti_alias::{contrast_adaptive_sharpening, dlss, fxaa, smaa, taa};
        app.add_plugins((
            fxaa::FxaaPlugin,
            smaa::SmaaPlugin,
            taa::TemporalAntiAliasPlugin,
            contrast_adaptive_sharpening::CasPlugin,
        ))
        .register_type::<dlss::Dlss<dlss::DlssSuperResolutionFeature>>()
        .register_type::<dlss::Dlss<dlss::DlssRayReconstructionFeature>>();
    }

    let wait = Duration::from_secs_f64(1.0 / tick_rate.max(1) as f64);
    app.add_plugins(ScheduleRunnerPlugin::run_loop(wait));
}

/// The plugin set for `renzora --companion`: the process the editor starts
/// beside itself for profiling and background work.
///
/// A window of its own, but one that behaves unlike the game's:
///
/// - It opens **hidden**. The companion starts with every editor, and a second
///   window appearing at each launch would be noise; the editor's top-bar
///   button shows it.
/// - Its close button **hides** it rather than ending the process, so closing
///   the window does not throw away the companion's state or its work. The
///   process ends with the editor, never on its own, hence `DontExit`.
/// - It updates **reactively**: at most 10 times a second while focused and 4
///   while not. It must stay out of the way of the editor and of a game being
///   measured, and nothing it shows needs more.
pub fn add_companion_rendering(app: &mut App) {
    use bevy::render::{settings::RenderCreation, RenderPlugin};
    use bevy::window::{ExitCondition, Window, WindowPlugin};
    use bevy::winit::{UpdateMode, WinitSettings};
    use core::time::Duration;

    init_io_task_pool_with_large_stack();
    insert_dlss_project_id(app);
    // The companion works for the editor, so it renders on the editor's backend.
    #[cfg(all(not(target_os = "android"), not(target_arch = "wasm32")))]
    renderer_backend::select(true);
    app.add_plugins(
        DefaultPlugins
            .set(RenderPlugin {
                render_creation: RenderCreation::Automatic(Box::new(platform_wgpu_settings())),
                ..default()
            })
            .set(WindowPlugin {
                // Wayland has no hidden window: winit ignores `visible: false`
                // there, so the companion's window opened blank beside the
                // editor at every launch. On Wayland it is created when the
                // editor asks to show it instead (`renzora_companion`'s link).
                primary_window: (!companion_window_deferred()).then(|| Window {
                    title: "Renzora Companion".into(),
                    visible: false,
                    #[cfg(not(target_arch = "wasm32"))]
                    resolution: bevy::window::WindowResolution::new(1280, 800),
                    ..default()
                }),
                exit_condition: ExitCondition::DontExit,
                close_when_requested: false,
                ..default()
            })
            // Plain lines: the editor reads them through a pipe into its
            // Console, where ANSI colour codes would be noise.
            .set(bevy::log::LogPlugin {
                fmt_layer: runtime_fmt_layer,
                ..default()
            }),
    );
    app.insert_resource(WinitSettings {
        focused_mode: UpdateMode::reactive(Duration::from_millis(100)),
        unfocused_mode: UpdateMode::reactive_low_power(Duration::from_millis(250)),
    });
}

/// Whether the companion's window must wait to be created until it is shown,
/// because the platform cannot hold a window hidden. True on Wayland, which
/// winit picks whenever `WAYLAND_DISPLAY` is set; X11, Windows and macOS all
/// honour `visible: false`. `renzora_companion` makes the same check, since it
/// is what creates the window later and removes it on close.
pub fn companion_window_deferred() -> bool {
    cfg!(all(unix, not(target_os = "macos"), not(target_os = "android")))
        && std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
}

/// Attach a console window so subsequent stdout/stderr (Bevy log output) is
/// visible. On Windows the runtime is built with `windows_subsystem = "windows"`
/// for release, so without this call there's no console at all. We try
/// `AttachConsole(ATTACH_PARENT_PROCESS)` first so launching from cmd.exe pipes
/// output to that terminal; if there's no parent console we fall back to
/// `AllocConsole`. No-op on platforms where stdout already works.
#[cfg(target_os = "windows")]
pub fn attach_console() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static ATTACHED: AtomicBool = AtomicBool::new(false);
    if ATTACHED.swap(true, Ordering::SeqCst) {
        return;
    }

    const ATTACH_PARENT_PROCESS: u32 = 0xFFFF_FFFF;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn AttachConsole(dw_process_id: u32) -> i32;
        fn AllocConsole() -> i32;
    }

    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
            AllocConsole();
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub fn attach_console() {
    // stdout is always live on Linux/macOS; no console to allocate.
}

/// Apply the icon referenced by `project.config.icon` to the primary window.
///
/// Bevy has no window-icon API on `Window`, so we drop down to winit (see
/// [`set_native_window_icon`]). The icon is read from the VFS (rpak) so it
/// works the same whether the project ships single-binary or split.
///
/// The winit window is created after the winit `resumed` event, which is past
/// `Startup`. The system therefore runs on `Update`, and a `Local<bool>` flag
/// short-circuits once the icon has been applied (or once we've decided there's
/// nothing to apply).
fn apply_window_icon(
    mut applied: Local<bool>,
    project: Option<Res<renzora_project_api::CurrentProject>>,
    primary: Query<Entity, With<bevy::window::PrimaryWindow>>,
    vfs: Option<Res<renzora_engine::vfs::Vfs>>,
    _main_thread: bevy::ecs::system::NonSendMarker,
) {
    if *applied {
        return;
    }
    let Some(project) = project else { return };
    let Some(icon_rel) = project.config.icon.as_deref() else {
        // No icon configured — nothing to do, but mark as applied so we stop
        // re-running this every frame.
        *applied = true;
        return;
    };

    // Try the VFS first (rpak), then fall back to disk for `--project` runs.
    let bytes = vfs
        .as_ref()
        .and_then(|v| v.read(icon_rel))
        .or_else(|| std::fs::read(project.path.join(icon_rel)).ok());
    let Some(bytes) = bytes else {
        warn!("[runtime] Window icon not found: {}", icon_rel);
        *applied = true;
        return;
    };

    let img = match image::load_from_memory(&bytes) {
        Ok(i) => i.into_rgba8(),
        Err(e) => {
            warn!("[runtime] Failed to decode icon {}: {}", icon_rel, e);
            *applied = true;
            return;
        }
    };
    let (w, h) = img.dimensions();
    let icon = match winit::window::Icon::from_rgba(img.into_raw(), w, h) {
        Ok(i) => i,
        Err(e) => {
            warn!("[runtime] Invalid icon dimensions {}x{}: {}", w, h, e);
            *applied = true;
            return;
        }
    };

    let Ok(entity) = primary.single() else {
        // Window entity not yet spawned: try again next frame.
        return;
    };
    // False until the winit window is bound to the entity: try again next frame.
    *applied = set_native_window_icon(entity, icon);
}

/// Hand `icon` to the winit window behind `entity`. False if that window does
/// not exist yet.
///
/// Bevy 0.20 keeps the winit windows in the `WINIT_WINDOWS` thread-local
/// rather than the `NonSend<WinitWindows>` resource it used to be. A system
/// still asking for the resource gets `None` every frame and gives up
/// silently, which is how the editor and every exported game lost their window
/// icon. The thread-local belongs to the main thread, so every caller takes a
/// `NonSendMarker` to be scheduled there.
#[cfg(not(target_arch = "wasm32"))]
fn set_native_window_icon(entity: Entity, icon: winit::window::Icon) -> bool {
    bevy::winit::WINIT_WINDOWS.with_borrow(|windows| match windows.get_window(entity) {
        Some(window) => {
            window.set_window_icon(Some(icon));
            true
        }
        None => false,
    })
}

#[cfg(target_arch = "wasm32")]
fn set_native_window_icon(_entity: Entity, _icon: winit::window::Icon) -> bool {
    true
}

/// The editor's window title: the engine and its version, then the open
/// project's directory once there is one.
///
/// The directory rather than the project's name, because two projects can share
/// a name and the folder is what tells them apart. The project trails rather
/// than leads because the title bar is where the engine identifies itself now
/// that the status bar no longer carries the version. Windows left-aligns title
/// text and offers no way to centre it, so the order is the only placement
/// there is.
fn editor_title(project: Option<&std::path::Path>) -> String {
    let base = format!("Renzora Engine {}", renzora_platform_api::version::display());
    match project {
        Some(dir) if !dir.as_os_str().is_empty() => format!("{base} - {}", dir.display()),
        _ => base,
    }
}

/// Keep the editor's window title naming the open project's directory.
///
/// Runs on `CurrentProject` changing (or going away on a return to the
/// launcher) rather than every frame, and writes only on a real difference, so
/// a save that touches the project without moving it does not re-title the
/// window.
fn sync_editor_title(
    project: Option<Res<renzora_project_api::CurrentProject>>,
    mut windows: Query<&mut bevy::window::Window, With<bevy::window::PrimaryWindow>>,
) {
    let want = editor_title(project.as_deref().map(|p| p.path.as_path()));
    let Ok(mut window) = windows.single_mut() else {
        return;
    };
    if window.title != want {
        window.title = want;
    }
}

/// Put the Renzora mark in the editor's OS title bar and taskbar entry.
///
/// The executable carries no icon resource, so without this Windows shows its
/// generic one. The mark is `resources/icon.png` beside the binary, the same
/// file the editor's own chrome draws. Like [`apply_window_icon`] it waits for
/// the winit window, which exists only after winit's `resumed` event.
///
/// Public for the setup window, a separate `App` that runs before this one.
#[cfg(not(target_arch = "wasm32"))]
pub fn apply_editor_window_icon(
    mut applied: Local<bool>,
    primary: Query<Entity, With<bevy::window::PrimaryWindow>>,
    _main_thread: bevy::ecs::system::NonSendMarker,
) {
    if *applied {
        return;
    }
    let Ok(entity) = primary.single() else { return };
    let ready = bevy::winit::WINIT_WINDOWS
        .with_borrow(|windows| windows.get_window(entity).is_some());
    if !ready {
        return;
    }
    // From here on there is one attempt: a missing or broken file will not fix
    // itself next frame.
    *applied = true;

    let Some(path) = std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join("resources").join("icon.png")))
    else {
        return;
    };
    let img = match std::fs::read(&path).map_err(|e| e.to_string()).and_then(|bytes| {
        image::load_from_memory(&bytes).map_err(|e| e.to_string())
    }) {
        Ok(img) => img.into_rgba8(),
        Err(e) => {
            warn!("[editor] No window icon from {}: {}", path.display(), e);
            return;
        }
    };
    let (w, h) = img.dimensions();
    match winit::window::Icon::from_rgba(img.into_raw(), w, h) {
        Ok(icon) => {
            set_native_window_icon(entity, icon);
        }
        Err(e) => warn!("[editor] Invalid window icon {}x{}: {}", w, h, e),
    }
}

/// Adds every engine plugin to the App.
///
/// Foundation plugins are listed explicitly here in dependency order —
/// each one initializes a resource (or otherwise sets up state) that
/// other plugins read during their own `Plugin::build()`. They have to
/// run first, in this exact order. Then the rest of the workspace
/// plugins are auto-discovered via the `inventory` registry — those
/// don't care about ordering and just self-register through
/// `renzora::add!(MyPlugin)` in their crate.
/// Leave the process on `AppExit` instead of unwinding the World.
///
/// The editor has done this since the teardown stall (`kill_on_app_exit` in
/// `renzora_viewport`); the game runtime never did, and unwinding costs it the
/// same things: `FreeLibrary` on every plugin image, wgpu device destruction,
/// worker-thread joins — none of which does anything the OS does not already do
/// at process exit, and none of which the engine needs, because nothing saves
/// state from a `Drop` (saves are user actions).
///
/// Belt to the `ManuallyDrop` braces in `renzora_native_plugin`'s loader: that
/// fixes the plugin images specifically, this keeps the whole teardown off the
/// table.
/// `Last`, so it runs after every other system in the final frame.
///
/// Leaves through [`renzora_shell_api::exit_now`], which skips libc's atexit chain and the
/// dynamic loader's destructors as well as the World — `std::process::exit` ran
/// both, and they were seconds of their own.
/// `RENZORA_FULL_TEARDOWN=1` restores the unwinding exit for debugging.
///
/// Native only, and not merely because `exit_now` is: on the web there is no
/// process teardown to skip. A tab's lifetime is the tab's, `AppExit` just
/// stops the loop, and there is no atexit chain, no dynamic loader and no
/// plugin images to leave behind — so the whole system is answering a question
/// the web build does not ask.
#[cfg(not(target_arch = "wasm32"))]
fn fast_exit_on_app_exit(mut exits: MessageReader<bevy::app::AppExit>) {
    let Some(exit) = exits.read().last().cloned() else {
        return;
    };
    if std::env::var_os("RENZORA_FULL_TEARDOWN").is_some() {
        return;
    }
    let code = match exit {
        bevy::app::AppExit::Success => 0,
        bevy::app::AppExit::Error(n) => i32::from(n.get()),
    };
    info!("[exit] fast exit (code {code})");
    renzora_shell_api::exit_now(code);
}

pub fn add_engine_plugins(app: &mut App, is_editor: bool) {
    // Runtime editor-vs-game signal for the dual-mode crates (they're compiled
    // without an `editor` cargo feature now, so they branch on this at runtime).
    // Must exist BEFORE the foundation plugins build — RuntimePlugin reads it.
    app.insert_resource(renzora_project_api::EditorSession(is_editor));

    // ── Foundation (explicit, ordered) ─────────────────────────────────
    info!("[runtime] foundation: RuntimePlugin");
    app.add_plugins(renzora_engine::RuntimePlugin);
    info!("[runtime] foundation: InputPlugin");
    app.add_plugins(renzora_input::InputPlugin);
    // The scripting host: hooks, the command vocabulary and the queue that applies
    // them. Which LANGUAGE a game can be scripted in is a separate question — a
    // backend is an installed plugin, chosen in the Plugins tab — so a game that
    // ships no scripts at all strips this whole layer.
    #[cfg(feature = "scripting")]
    {
        info!("[runtime] foundation: ScriptingPlugin");
        app.add_plugins(renzora_scripting::ScriptingPlugin::default());
        // `set_setting` / `get_setting`: scripts read and change game settings
        // through the runtime's store. Registered in every session, not only a
        // game, because the editor needs its guard that strips the per-entity
        // settings mirror the live link can bring across from a Play child.
        settings_actions::register(app);
    }
    #[cfg(feature = "physics")]
    {
        info!("[runtime] foundation: PhysicsPlugin");
        // Physics, with Renzora Physics to simulate it. A physics engine
        // installed as a plugin registers its backend beside it.
        app.add_plugins(renzora_physics::PhysicsPlugin);
    }

    // Font scripting: `action("set_ui_font"/"set_font", {name=...})`.
    // Both are `ui`-only: they resolve into `bevy::text::FontSource` through
    // ember's registry, and a game with no UI has no text to set a font on.
    #[cfg(feature = "ui")]
    {
        app.add_observer(handle_font_script_actions);
        // Shipped game adopts the project's default UI font.
        // A one-shot: once it has settled the font (or found nothing to do) it
        // never has work again, so it stops being scheduled.
        app.init_resource::<GameUiFontApplied>();
        app.add_systems(
            Update,
            apply_game_ui_font.run_if(|done: Res<GameUiFontApplied>| !done.0),
        );
    }

    // `[rendering_2d] image_filter` on sprites already loaded. Here rather than
    // beside the sprite rehydration in `renzora_engine`, and in both sessions:
    // the editor viewport shows the game, so it should follow the setting too.
    #[cfg(feature = "render_2d")]
    sprite_filter::register(app);

    // The hierarchy's eye, in both sessions: the editor always hides what it
    // marks, and a game does when `editor_hidden_in_game` is on.
    editor_hidden::register(app);

    // Inactive cameras keep a frame's worth of textures in the render world
    // unless their render entity is released: see `idle_cameras`.
    idle_cameras::register(app);

    // Viewport stretch: pixel-art game scaling. Only meaningful in
    // runtime builds (the editor renders to its own offscreen image
    // via `ViewportRenderTarget`, separate concern). The plugin is
    // a no-op when `project.viewport.stretch_mode == Disabled`.
    if !is_editor {
        info!("[runtime] foundation: ViewportStretchPlugin");
        app.add_plugins(viewport_stretch::ViewportStretchPlugin);
        info!("[runtime] foundation: RenderScalePlugin");
        app.add_plugins(render_scale::RenderScalePlugin);
        #[cfg(not(target_arch = "wasm32"))]
        app.add_systems(Last, fast_exit_on_app_exit);
    }

    // ── The rest of the engine (see `plugins.rs`) ──────────────────────
    plugins::add_runtime_plugins(app);

    // Node-graph materials on virtual geometry. Registered here, where both
    // crates are linked, so neither has to depend on the other.
    #[cfg(all(feature = "virtual_geometry", feature = "shader_graph"))]
    {
        use renzora_virtual_geometry::VirtualGeometryAppExt;
        app.add_virtual_geometry_material::<renzora_shader::material::GraphMaterial>(
            classify_graph_material,
        );
    }

    // Terrain chunks as virtual geometry, for the same reason.
    #[cfg(all(feature = "virtual_geometry", feature = "terrain"))]
    terrain_vg::install(app);
}

/// A node-graph material can shade virtual geometry when its compiled shader
/// has the visibility buffer branch (graphs that read particle inputs, and
/// shaders saved by an older engine, do not), and its base qualifies the way a
/// plain material would: opaque or cut-out, not transmissive. The base is what
/// the cut-out and prepass passes read, as they do for ordinary meshes.
#[cfg(all(feature = "virtual_geometry", feature = "shader_graph"))]
fn classify_graph_material(
    material: &renzora_shader::material::GraphMaterial,
) -> Option<renzora_virtual_geometry::VgSurface> {
    if !material.extension.virtual_geometry {
        return None;
    }
    renzora_virtual_geometry::classify_standard(&material.base)
}

/// Resolve a font name to a render source for scripting. Prefers the editor's
/// `FontRegistry` (named built-ins + project fonts); otherwise treats a value
/// ending in `.ttf`/`.otf` or containing `/` as a project asset path and
/// anything else as a system family name — so it also works in a shipped game.
#[cfg(feature = "ui")]
fn resolve_script_font(
    name: &str,
    registry: Option<&renzora_ui::font::FontRegistry>,
    asset: &AssetServer,
) -> bevy::text::FontSource {
    use bevy::text::{Font, FontSource};
    if let Some(r) = registry {
        if let Some(src) = r.resolve(name) {
            return src;
        }
    }
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".ttf") || lower.ends_with(".otf") || name.contains('/') {
        FontSource::Handle(asset.load::<Font>(name.to_string()))
    } else {
        FontSource::Family(name.into())
    }
}

/// Apply font script actions. Scripts call them via the always-available
/// generic action helper:
/// - `action("set_ui_font", {name="Inter"})` — swap the global UI font.
/// - `action("set_font", {name="Inter"})` — set the script's own entity's font.
///
/// `name` resolves through [`resolve_script_font`] (registry / asset path /
/// system family). Runs in the editor and shipped games.
#[cfg(feature = "ui")]
fn handle_font_script_actions(
    trigger: On<renzora_scripting_api::ScriptAction>,
    registry: Option<Res<renzora_ui::font::FontRegistry>>,
    asset: Res<AssetServer>,
    mut fonts: Option<ResMut<renzora_ui::font::EmberFonts>>,
    mut text_q: Query<&mut bevy::text::TextFont>,
) {
    let action = trigger.event();
    if !matches!(action.name.as_str(), "set_ui_font" | "set_font") {
        return;
    }
    let name = match action.args.get("name") {
        Some(renzora_scripting_api::ScriptActionValue::String(s)) => s.clone(),
        _ => return,
    };
    let src = resolve_script_font(&name, registry.as_deref(), &asset);

    match action.name.as_str() {
        "set_ui_font" => {
            if let Some(fonts) = fonts.as_mut() {
                if src != fonts.ui {
                    let old = std::mem::replace(&mut fonts.ui, src.clone());
                    for mut tf in &mut text_q {
                        if tf.font == old {
                            tf.font = src.clone();
                        }
                    }
                }
            }
        }
        "set_font" => {
            if let Ok(mut tf) = text_q.get_mut(action.entity) {
                tf.font = src;
            }
        }
        _ => {}
    }
}

/// Apply the project's default UI font (`ProjectConfig.ui_font`) at game
/// startup. Editor sessions use the per-user editor font (EditorSettings) and
/// are skipped; only the shipped game adopts the project default. Runs once,
/// after the project + fonts are ready.
#[cfg(feature = "ui")]
fn apply_game_ui_font(
    mut done: ResMut<GameUiFontApplied>,
    session: Option<Res<renzora_project_api::EditorSession>>,
    project: Option<Res<renzora_project_api::CurrentProject>>,
    registry: Option<Res<renzora_ui::font::FontRegistry>>,
    asset: Res<AssetServer>,
    fonts: Option<ResMut<renzora_ui::font::EmberFonts>>,
    mut text_q: Query<&mut bevy::text::TextFont>,
) {
    // Editor uses EditorSettings.ui_font — only the shipped game adopts the
    // project default.
    if session.map(|s| s.0).unwrap_or(false) {
        done.0 = true;
        return;
    }
    let Some(project) = project else {
        return; // wait for the project to load
    };
    let Some(name) = project.config.ui_font.clone() else {
        done.0 = true; // no project default → keep the embedded font
        return;
    };
    let Some(mut fonts) = fonts else {
        return; // fonts not ready
    };
    let src = resolve_script_font(&name, registry.as_deref(), &asset);
    if src != fonts.ui {
        let old = std::mem::replace(&mut fonts.ui, src.clone());
        for mut tf in &mut text_q {
            if tf.font == old {
                tf.font = src.clone();
            }
        }
    }
    done.0 = true;
}

/// Set once [`apply_game_ui_font`] has nothing left to do, which also takes it
/// off the schedule.
#[cfg(feature = "ui")]
#[derive(Resource, Default)]
struct GameUiFontApplied(bool);

/// Build the full runtime app (rendering + all engine plugins).
pub fn build_runtime_app() -> App {
    let mut app = init_app();
    // mobile/wasm entry point — always a shipped game, never the editor.
    add_default_rendering(&mut app, false);
    add_engine_plugins(&mut app, false);
    app
}

// Editor plugins are NOT installed here. They live in the separate
// `renzora_editor` image (loaded at startup from beside the exe) and are
// installed by its `renzora_editor_install` entry point.
// `renzora_runtime` is purely the runtime foundation.
