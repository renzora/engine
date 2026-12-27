//! Load the editor, if it is there.
//!
//! One binary, two roles. `renzora_editor.<dll|so|dylib>` beside the executable
//! makes it the editor; without the file the same executable is the game. So
//! "ship without the editor" is deleting one file rather than building and
//! shipping a different binary, and a game and an editor are never two things
//! that can drift apart.
//!
//! # Why this is sound
//!
//! The image links the real Bevy and takes `&mut App` across a `dlopen`
//! boundary, which is only safe while both sides agree on what `App` is.
//! `bevy_dylib` is what makes that true, exactly as it does for a native plugin;
//! `renzora_dylib` does the same for the contract crate's and the UI toolkit's
//! process-global statics (the toolkit rides in that image under `ui`).
//!
//! Crates the executable and the image both depend on are linked into each, and
//! that is fine: a `TypeId` comes from a crate's stable id rather than from
//! which artifact swallowed it, so both sides agree about what a component is
//! even with two copies of the code. The executable IS the runtime — it carries
//! the engine as it always did, and this image adds the editor on top.
//!
//! There is no version handshake, and it would not help: by the time anything
//! could be inspected the damage is done. What makes it safe in practice is that
//! the executable and the image come out of the same `cargo build --workspace`
//! and are staged together — cargo rebuilds both when a shared crate changes.
//!
//! # Why the image is never unloaded
//!
//! Same rule the plugin loader follows, for the same reason. `Library::new` runs
//! the image's static initializers and the editor registers systems, resources
//! and function pointers into the `App`; unmapping it would leave every one of
//! those dangling, and `FreeLibrary` on a warmed Rust dylib inside the loader
//! lock is the deadlock the plugin loader hit twice. The image is held for the
//! life of the process.

#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;

// The items below serve only the desktop loader: the web has no image to
// open (its editor is a second `.wasm` bundle), so they are gated with it.

/// The symbol the editor image exports: see `renzora_editor::renzora_editor_install`.
#[cfg(not(target_arch = "wasm32"))]
const INSTALL_SYMBOL: &[u8] = b"renzora_editor_install\0";

/// The companion's entry point in the same image: see
/// `renzora_editor::renzora_companion_install`. A second symbol rather than a
/// flag to the first, because installing the editor and installing the
/// companion share nothing: the companion is a small app of its own and must
/// not pick up a single editor plugin on the way.
#[cfg(not(target_arch = "wasm32"))]
const COMPANION_SYMBOL: &[u8] = b"renzora_companion_install\0";

/// Its signature. A plain Rust `fn` taking `&mut App`, sound only because both
/// sides link one shared Bevy.
#[cfg(not(target_arch = "wasm32"))]
type InstallFn = fn(&mut bevy::app::App);

/// The HTTP client on its own, for work that happens before there is an `App`
/// to install the editor into. See `renzora_editor::renzora_net_client` and
/// [`with_network`].
#[cfg(all(not(target_arch = "wasm32"), feature = "script_http"))]
const NET_CLIENT_SYMBOL: &[u8] = b"renzora_net_client\0";

/// Its signature.
#[cfg(all(not(target_arch = "wasm32"), feature = "script_http"))]
type NetClientFn = fn() -> Box<dyn renzora_net::Backend>;

/// `renzora_editor.dll` / `librenzora_editor.so` / `librenzora_editor.dylib`.
#[cfg(not(target_arch = "wasm32"))]
fn image_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "renzora_editor.dll"
    } else if cfg!(target_os = "macos") {
        "librenzora_editor.dylib"
    } else {
        "librenzora_editor.so"
    }
}

/// Where the running executable lives.
#[cfg(not(target_arch = "wasm32"))]
fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(|p| p.to_path_buf())
}

/// Is an editor image present beside the executable?
///
/// Answered from a single `is_file` so it can be asked before `App` assembly —
/// `add_engine_plugins` needs to know whether this process is the editor, and
/// that decision changes what is added, so it cannot wait for the image to load.
pub fn present() -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        false
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        exe_dir().map(|d| d.join(image_name()).is_file()).unwrap_or(false)
    }
}

/// Load the editor image and install it into `app`.
///
/// A no-op when there is no image, which is the shipped-game case and not an
/// error. Call AFTER `add_engine_plugins`, so the editor layers on top of the
/// runtime foundation — the ordering the old static call site guaranteed.
#[cfg(not(target_arch = "wasm32"))]
pub fn install(app: &mut bevy::app::App) {
    install_entry(app, INSTALL_SYMBOL, "editor");
}

/// Load the editor image and install only the companion from it: the
/// `--companion` process the editor starts beside itself.
///
/// Returns whether it was installed. The companion's code lives in the editor
/// image so a shipped game never carries it, which means a missing image has no
/// companion to run either.
#[cfg(not(target_arch = "wasm32"))]
pub fn install_companion(app: &mut bevy::app::App) -> bool {
    install_entry(app, COMPANION_SYMBOL, "companion")
}

/// Load the image and call the entry point named `symbol`.
#[cfg(not(target_arch = "wasm32"))]
fn install_entry(app: &mut bevy::app::App, symbol: &[u8], what: &str) -> bool {
    // SAFETY: both symbols passed here are `InstallFn`s; see their constants.
    let Some(install) = (unsafe { load_entry::<InstallFn>(symbol, what) }) else { return false };
    install(app);
    true
}

/// Run `work` with network access, before there is an `App`.
///
/// The setup pass downloads prebuilt plugins before the engine is assembled,
/// and the HTTP client is in the editor image, so it is borrowed from there.
/// `work` is told whether there is a network: a shipped game has no editor
/// image and so no client, and must make no request, since nothing would ever
/// answer one.
#[cfg(not(target_arch = "wasm32"))]
pub fn with_network<T>(work: impl FnOnce(bool) -> T) -> T {
    #[cfg(feature = "script_http")]
    {
        // SAFETY: the symbol is a `NetClientFn`; see `renzora_editor`.
        if let Some(client) = unsafe { load_entry::<NetClientFn>(NET_CLIENT_SYMBOL, "network client") } {
            return renzora_net::with_backend(client(), work);
        }
    }
    work(false)
}

/// Load the image and find the entry point named `symbol`. `None` when there is
/// no image, or none with that entry point.
///
/// # Safety
///
/// `F` must be the type of the function the image exports as `symbol`.
#[cfg(not(target_arch = "wasm32"))]
unsafe fn load_entry<F: Copy>(symbol: &[u8], what: &str) -> Option<F> {
    use bevy::prelude::*;

    let path = exe_dir()?.join(image_name());
    if !path.is_file() {
        return None;
    }

    // SAFETY: loading native code, which runs the image's static initializers.
    // Inherent to the mechanism; the protection is that this is the engine's own
    // editor, staged beside the executable by the same build.
    let lib = match unsafe { libloading::Library::new(&path) } {
        Ok(lib) => lib,
        Err(e) => {
            error!("[{what}] {} could not be loaded: {e}", path.display());
            return None;
        }
    };

    let entry = match unsafe { lib.get::<F>(symbol) } {
        Ok(f) => *f,
        Err(_) => {
            // A file by the right name that is not the editor, or one built
            // before this entry point existed. Leaked rather than dropped for
            // the reason in the module docs: the image's initializers have
            // already run.
            std::mem::forget(lib);
            error!(
                "[{what}] {} has no {what} entry point; it is not an editor image, or is older than this executable",
                path.display()
            );
            return None;
        }
    };

    // Held for the life of the process. The entry point, and everything it
    // registers, points into this image.
    std::mem::forget(lib);
    info!("[{what}] loaded {}", path.display());
    Some(entry)
}

/// wasm has no dynamic linking, so the editor is compiled into its own bundle
/// and installed by a direct call instead. See `renzora_editor_app`.
#[cfg(target_arch = "wasm32")]
pub fn install(_app: &mut bevy::app::App) {}

/// No companion on the web: there is no second process to start.
#[cfg(target_arch = "wasm32")]
pub fn install_companion(_app: &mut bevy::app::App) -> bool {
    false
}
