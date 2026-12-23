//! The editor shell's extension points: panels, status-bar items and top-bar
//! buttons a plugin can contribute without linking the shell.
//!
//! Every registry here follows the same seam — the shell owns the chrome, the
//! plugin owns the thing behind it, and what crosses between them is data plus
//! an id. No callback goes over the boundary, which is what lets a plugin that
//! links no shell code put a button in the shell.

use bevy::prelude::*;

/// Whether the editor window wears the operating system's own frame: its title
/// bar, its minimize/maximize/close buttons, its edges to resize by.
///
/// Off, the editor is borderless and draws all of that itself (the top bar's
/// window buttons and drag area, the launcher's title bar, eight resize zones
/// round the edge). The custom frame only answers a press once Bevy has run a
/// frame and seen it, so under a heavy scene a grab can land late or not at
/// all, and its edges are thinner than the system's. The OS frame responds
/// even while the editor is busy, at the cost of a title strip of its own.
///
/// Read when the window is created, so changing it takes a restart: switching
/// decorations on afterwards makes Windows take the title bar's height out of
/// the existing size and shrinks the render surface.
pub const EDITOR_OS_FRAME: bool = true;

/// Per-panel metadata for the bevy_ui editor shell, keyed by panel id.
///
/// `renzora_shell` seeds this with each panel's title/icon at startup (its
/// `PANEL_META` table); plugins can add or override entries via
/// [`RenzoraShellExt::register_shell_panel`].
#[derive(Resource, Default)]
pub struct ShellPanelRegistry {
    pub panels: bevy::platform::collections::HashMap<String, ShellPanelInfo>,
}

#[derive(Clone, Default)]
pub struct ShellPanelInfo {
    pub title: String,
    /// Phosphor icon NAME (kebab-case), resolved to a glyph via
    /// `renzora_ui::font::icon_glyph` (empty if none).
    pub icon: String,
    pub category: String,
}

/// A progress bar drawn inside a status-bar segment, after its text.
///
/// Two kinds, because the honest answer is often "we don't know". A download
/// whose server sent no `Content-Length` has no fraction, and inventing one —
/// a curve that creeps toward 90% and waits — is a lie the bar tells for the
/// whole of the wait. [`Busy`](Self::Busy) says "working" and animates, which
/// is the true statement; the segment's *text* carries whatever real number
/// there is (bytes so far, files written).
#[derive(Clone, Copy, PartialEq)]
pub enum ShellStatusBar {
    /// Work in progress with no known total: an animated sweep.
    Busy,
    /// A known fraction, 0..=1.
    Fraction(f32),
}

/// One drawn piece of a bevy_ui status-bar item: an optional phosphor icon
/// (name *or* raw glyph) + text + color, and optionally a progress bar.
#[derive(Clone, PartialEq)]
pub struct ShellStatusSegment {
    pub icon: String,
    pub text: String,
    pub color: [u8; 3],
    pub bar: Option<ShellStatusBar>,
    /// Clicking the segment invokes this shell action, the same message a
    /// top-bar button sends (see [`ShellActionInvoked`]). `None` leaves it
    /// plain text.
    pub action: Option<&'static str>,
    /// How long the segment stays on screen when the status bar is too narrow
    /// for everything: lower is hidden sooner. `0` by default; among segments
    /// on the same side with the same priority, later ones go first, so on
    /// the right the outermost goes first. A live reading someone watches
    /// (frame rate) wants a positive number, a fact that never changes (the
    /// GPU's name) a negative one. Segments in place of "Ready" are never
    /// hidden.
    pub priority: i32,
}

impl ShellStatusSegment {
    pub fn new(icon: impl Into<String>, text: impl Into<String>, color: [u8; 3]) -> Self {
        Self {
            icon: icon.into(),
            text: text.into(),
            color,
            bar: None,
            action: None,
            priority: 0,
        }
    }

    /// Set how long the segment survives a narrow status bar; see the
    /// `priority` field.
    pub fn priority(mut self, priority: i32) -> Self {
        self.priority = priority;
        self
    }

    /// Draw a progress bar after the text.
    pub fn bar(mut self, bar: ShellStatusBar) -> Self {
        self.bar = Some(bar);
        self
    }

    /// Make the segment clickable: a click invokes the shell action `id`, which
    /// whoever registered it handles. A status item is often the first place
    /// someone looks for the thing it reports on, so it can open that thing.
    pub fn action(mut self, id: &'static str) -> Self {
        self.action = Some(id);
        self
    }
}

/// Which side of the status bar an item sits on.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ShellStatusAlign {
    Left,
    Right,
    /// In place of the "Ready" label at the far left, while the item has
    /// anything to show: work the editor is busy with, such as scripts or a
    /// plugin compiling, which is exactly when "Ready" would be untrue. An
    /// item here returns no segments when idle, and "Ready" comes back.
    Ready,
}

/// A bevy_ui status-bar item contributed by a plugin (the native counterpart of
/// the egui `StatusBarItem`). `render` runs each frame with `&World` and returns
/// the current segments, so live metrics update without re-registering.
pub struct ShellStatusItem {
    pub id: &'static str,
    pub align: ShellStatusAlign,
    pub order: i32,
    pub render: fn(&bevy::prelude::World) -> Vec<ShellStatusSegment>,
}

/// Registry of bevy_ui status-bar items. Any renzora plugin can push to it; the
/// shell renders them (no egui dependency).
#[derive(Resource, Default)]
pub struct ShellStatusRegistry {
    pub items: Vec<ShellStatusItem>,
}

/// An icon button a plugin contributes to the top bar, to the right of the
/// built-in controls.
///
/// The shell owns the chrome and the plugin owns the thing the button opens, so
/// neither can hold both halves: this is the seam. The shell draws whatever is
/// registered and reports presses through [`ShellActionInvoked`]; the plugin
/// reads its own id there and does whatever it likes. No callback crosses the
/// boundary, which is what lets a plugin that links no shell code put a button
/// in the shell.
pub struct ShellActionItem {
    /// Stable, unique. This is the string a plugin looks for in
    /// [`ShellActionInvoked`].
    pub id: &'static str,
    /// Phosphor icon NAME (kebab-case), resolved by the shell.
    pub icon: &'static str,
    /// The visible label, as a function rather than a string: it is built when
    /// the bar is built, which may be long after registration and after the
    /// user has changed language. `None` for an icon-only button.
    pub label: Option<fn() -> String>,
    /// Tint for the icon and the button's fill, as `rgb`. `None` takes the
    /// shell's muted default — the quiet treatment every other top-bar icon
    /// gets. Give it a colour when the button is somewhere to *go* rather than
    /// a toggle, and pick one no other chip in the bar is using: two tinted
    /// pills of the same hue side by side read as one control in two halves.
    pub color: Option<[u8; 3]>,
    /// The tooltip, as a function rather than a string, for the same reason as
    /// `label`.
    pub tooltip: fn() -> String,
    /// Left-to-right order among the contributed buttons. Ties keep
    /// registration order.
    pub order: i32,
}

/// Registry of plugin-contributed top-bar buttons. Any plugin can push to it.
#[derive(Resource, Default)]
pub struct ShellActionRegistry {
    /// Labelled chips at the right end of the bar, beside the update chip:
    /// places to go, like the Marketplace.
    pub items: Vec<ShellActionItem>,
    /// Icon-only glyphs just right of the Settings gear, in its quiet style:
    /// editor tools that open a window of their own, like the companion. Their
    /// `label` and `color` are ignored.
    pub tools: Vec<ShellActionItem>,
}

/// A shell action was invoked.
///
/// The top bar's button writes this, but it is deliberately not *only* the top
/// bar's: anything that should open the same thing writes the same id, which is
/// how the asset browser's Import button reaches the Marketplace without either
/// crate knowing about the other. The plugin that registered the id reads the
/// message and does the work.
#[derive(bevy::prelude::Message, Clone, Copy)]
pub struct ShellActionInvoked(pub &'static str);

impl ShellActionInvoked {
    /// Invoke a shell action from an exclusive system.
    ///
    /// A no-op when nothing has registered the id — the message type is only
    /// added by `register_shell_action`, so an editor built without the plugin
    /// that owns this action simply has nowhere to send it, which is the right
    /// outcome and not an error.
    pub fn invoke(world: &mut bevy::prelude::World, id: &'static str) {
        if let Some(mut messages) = world.get_resource_mut::<bevy::ecs::message::Messages<Self>>() {
            messages.write(Self(id));
        }
    }
}

/// The Marketplace overlay's action id.
///
/// Here rather than in the plugin that owns it because the asset browser's
/// Import menu opens the same thing, and neither crate should depend on the
/// other to agree on a string.
pub const ACTION_MARKETPLACE: &str = "marketplace.open";

/// Leave the process **now**, running no exit handler on the way out.
///
/// `std::process::exit` is not "exit now". It runs libc's `atexit` chain and
/// then `_dl_fini`, which walks every loaded shared object calling its
/// destructors: the GPU driver's, every plugin image's, every vendored C
/// library's. Measured on one machine, with a project open, closing the editor
/// from an AppImage build:
///
/// | how it left | time from the decision to the process being gone |
/// |---|---|
/// | `std::process::exit` | **7.59 s** |
/// | `SIGKILL` (kernel teardown alone) | **0.40 s** |
///
/// Seven of those seconds are userspace teardown, and for all seven the window
/// is still on screen. After **Restart Editor** it is worse than slow: the
/// successor is already spawned, so the old editor sits beside the new one for
/// the whole stall, which is exactly what it looks like when nothing has
/// happened.
///
/// `_exit` is the SIGKILL row without the signal: the kernel reclaims the
/// address space, the file handles, the sockets and the GPU contexts, which it
/// does whichever way a process dies. Nothing here needs the handlers it skips
/// — no `Drop` in the engine saves state (saves are user actions), and the
/// plugin loader deliberately never drops a loaded image anyway.
///
/// stdout and stderr are flushed first, because `_exit` skips that too and the
/// last log line is usually the one saying why the editor is leaving.
///
/// Set `RENZORA_FULL_TEARDOWN=1` to get the unwinding exit back when debugging
/// teardown itself; it is the same switch the fast-exit systems read.
#[cfg(not(target_arch = "wasm32"))]
pub fn exit_now(code: i32) -> ! {
    use std::io::Write;
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();

    if std::env::var_os("RENZORA_FULL_TEARDOWN").is_some() {
        std::process::exit(code);
    }

    #[cfg(unix)]
    unsafe {
        _exit(code)
    }

    #[cfg(windows)]
    unsafe {
        TerminateProcess(GetCurrentProcess(), code as u32);
        // Not reached: `TerminateProcess` on one's own process does not return.
        // The fallback is here because the compiler cannot know that, and a
        // slow exit beats a caller that carries on believing it exited.
        std::process::exit(code)
    }

    #[cfg(not(any(unix, windows)))]
    std::process::exit(code)
}

// Declared here rather than taken from `libc` because this is the contract
// crate and it has no dependencies beyond Bevy and serde.
#[cfg(all(unix, not(target_arch = "wasm32")))]
extern "C" {
    /// POSIX `_exit(2)`: terminate immediately, running neither the `atexit`
    /// chain nor any shared object's destructors.
    fn _exit(code: i32) -> !;
}

#[cfg(all(windows, not(target_arch = "wasm32")))]
extern "system" {
    fn GetCurrentProcess() -> *mut core::ffi::c_void;
    fn TerminateProcess(process: *mut core::ffi::c_void, exit_code: u32) -> i32;
}

/// The project a relaunch reopens; see [`set_restart_project`].
#[cfg(not(target_arch = "wasm32"))]
static RESTART_PROJECT: std::sync::Mutex<Option<Option<std::path::PathBuf>>> = std::sync::Mutex::new(None);

/// Say which project [`restart_process`] should come back to: the one that is
/// open now, or `None` for the start screen.
///
/// The arguments this process was started with cannot answer that. A project
/// opened from the start screen is not among them, so a restart to load a plugin
/// used to drop the user back at the project list; and one named there may since
/// have been closed.
#[cfg(not(target_arch = "wasm32"))]
pub fn set_restart_project(project: Option<&std::path::Path>) {
    if let Ok(mut slot) = RESTART_PROJECT.lock() {
        *slot = Some(project.map(std::path::Path::to_path_buf));
    }
}

/// The arguments a relaunch passes on: this process's own, with `--project`
/// replaced when something has said which project that should be.
#[cfg(not(target_arch = "wasm32"))]
fn restart_args(
    current: impl Iterator<Item = String>,
    project: Option<Option<std::path::PathBuf>>,
) -> Vec<std::ffi::OsString> {
    // Not the `renzora://` link the editor was opened with: it has been shown,
    // and a restart (after installing that very plugin, usually) opening it
    // again would be a page nobody asked for. The same test as
    // `renzora_platform_api::app_link::is_link`, which this layer does not
    // depend on.
    let mut args = current.filter(|a| !a.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("renzora:")));
    let mut out: Vec<std::ffi::OsString> = Vec::new();
    while let Some(arg) = args.next() {
        if arg == "--project" && project.is_some() {
            args.next();
            continue;
        }
        out.push(arg.into());
    }
    if let Some(Some(project)) = project {
        out.push("--project".into());
        out.push(project.into());
    }
    out
}

/// Relaunch this executable with the same arguments and exit, coming back to the
/// project set with [`set_restart_project`].
///
/// Here in the contract crate because more than one thing needs it and none of
/// them should own it: first-run setup restarts after building plugins, and
/// installing a plugin from the marketplace has to restart to load it — plugins
/// are opened once, during `App` assembly, so a new one on disk is not a new one
/// in the process.
///
/// The replacement is spawned **detached** rather than waited on. This process
/// is finished, and holding it open to parent the new one would leave a
/// redundant entry in the task list for the whole of the next session. It also
/// matters on Windows, where a plugin file cannot be replaced while a process
/// holds it open: the successor starts as this one is leaving.
///
/// Leaving is [`exit_now`], and it has to be: the successor is spawned first, so
/// any stall on the way out is a stall with two editors on screen.
///
/// **`$APPIMAGE` wins over `current_exe`.** Inside an AppImage the executable is
/// a path in a FUSE mount that belongs to *this* process; relaunching it hands
/// the successor a filesystem that is being pulled out from under it, and leaks
/// the mount when it is not. The variable holds the `.AppImage` itself, which
/// starts a clean instance with a mount of its own.
#[cfg(not(target_arch = "wasm32"))]
pub fn restart_process() -> ! {
    let exe = std::env::var_os("APPIMAGE")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::current_exe().ok());
    if let Some(exe) = exe {
        let project = RESTART_PROJECT.lock().ok().and_then(|slot| slot.clone());
        let args = restart_args(std::env::args().skip(1), project);
        let _ = std::process::Command::new(exe).args(args).spawn();
    }
    exit_now(0)
}

/// Overrides the status bar's left-hand **"Ready"** label. The host owns the
/// status bar, so a plugin can't replace that label by registering a status item
/// (those only *append*). Instead it writes here: `label = Some(text)` swaps the
/// "Ready" text for `text` (in `color`, falling back to the muted default when
/// `None`); `label = None` restores "Ready". This is how the auto-save plugin
/// shows its "Auto save in Ns" countdown in place of "Ready".
#[derive(Resource, Default)]
pub struct ShellReadyStatus {
    pub label: Option<String>,
    pub color: Option<[u8; 3]>,
}

/// The bevy-native editor-extension API. A renzora plugin (full ECS access) uses
/// this to add panels + status-bar items to the bevy_ui shell directly — no
/// egui, no bridge — mirroring how `#[derive]` component macros let plugins add
/// their own data.
pub trait RenzoraShellExt {
    /// Register a panel's metadata (title/icon/category) for the dock + Add-Panel
    /// picker. The panel's *content* is registered separately via
    /// `renzora_ui`'s `register_panel_content`.
    fn register_shell_panel(
        &mut self,
        id: impl Into<String>,
        title: impl Into<String>,
        icon: impl Into<String>,
        category: impl Into<String>,
    ) -> &mut Self;

    /// Register a status-bar item.
    fn register_shell_status_item(&mut self, item: ShellStatusItem) -> &mut Self;

    /// Register a top-bar icon button. Pressing it writes a
    /// [`ShellActionInvoked`] carrying the id.
    fn register_shell_action(&mut self, item: ShellActionItem) -> &mut Self;

    /// Register an icon-only tool button beside the Settings gear. Pressing it
    /// writes a [`ShellActionInvoked`] carrying the id, as an action does.
    fn register_shell_tool(&mut self, item: ShellActionItem) -> &mut Self;
}

impl RenzoraShellExt for bevy::app::App {
    fn register_shell_panel(
        &mut self,
        id: impl Into<String>,
        title: impl Into<String>,
        icon: impl Into<String>,
        category: impl Into<String>,
    ) -> &mut Self {
        self.init_resource::<ShellPanelRegistry>();
        self.world_mut()
            .resource_mut::<ShellPanelRegistry>()
            .panels
            .insert(
                id.into(),
                ShellPanelInfo {
                    title: title.into(),
                    icon: icon.into(),
                    category: category.into(),
                },
            );
        self
    }

    fn register_shell_status_item(&mut self, item: ShellStatusItem) -> &mut Self {
        self.init_resource::<ShellStatusRegistry>();
        self.world_mut()
            .resource_mut::<ShellStatusRegistry>()
            .items
            .push(item);
        self
    }

    fn register_shell_action(&mut self, item: ShellActionItem) -> &mut Self {
        self.init_resource::<ShellActionRegistry>();
        self.add_message::<ShellActionInvoked>();
        self.world_mut()
            .resource_mut::<ShellActionRegistry>()
            .items
            .push(item);
        self
    }

    fn register_shell_tool(&mut self, item: ShellActionItem) -> &mut Self {
        self.init_resource::<ShellActionRegistry>();
        self.add_message::<ShellActionInvoked>();
        self.world_mut()
            .resource_mut::<ShellActionRegistry>()
            .tools
            .push(item);
        self
    }
}

/// Panel ids that have a **bevy-native** (ember) content renderer — i.e. their
/// own crate builds the panel into the dock leaf and keeps it in sync, instead
/// of the shell's placeholder/`content_dispatch`. The shell skips these ids so
/// the two never fight over the same `content` entity.
#[derive(Resource, Default)]
pub struct NativePanelIds(pub bevy::platform::collections::HashSet<String>);

/// Lets a panel crate declare it owns the bevy_ui rendering for an id.
pub trait NativePanelExt {
    /// Mark `id` as having a native ember content renderer (order-independent).
    fn register_native_panel(&mut self, id: &str) -> &mut Self;
}

impl NativePanelExt for App {
    fn register_native_panel(&mut self, id: &str) -> &mut Self {
        self.init_resource::<NativePanelIds>();
        if let Some(mut ids) = self.world_mut().get_resource_mut::<NativePanelIds>() {
            ids.0.insert(id.to_string());
        }
        self
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod restart_tests {
    use super::restart_args;

    fn args(current: &[&str], project: Option<Option<&str>>) -> Vec<String> {
        restart_args(current.iter().map(|a| a.to_string()), project.map(|p| p.map(Into::into)))
            .into_iter()
            .map(|a| a.into_string().unwrap())
            .collect()
    }

    #[test]
    fn a_restart_comes_back_to_the_open_project() {
        assert_eq!(args(&["--xr", "--project", "a"], Some(Some("b"))), ["--xr", "--project", "b"]);
        assert_eq!(args(&["--xr"], Some(Some("b"))), ["--xr", "--project", "b"]);
        assert_eq!(args(&["--project", "a", "--xr"], Some(None)), ["--xr"], "back to the start screen");
        assert_eq!(args(&["--project", "a"], None), ["--project", "a"], "nothing said which");
    }

    #[test]
    fn the_link_it_was_opened_with_is_not_followed_again() {
        assert_eq!(args(&["Renzora://plugin/1", "--xr"], None), ["--xr"]);
    }
}
