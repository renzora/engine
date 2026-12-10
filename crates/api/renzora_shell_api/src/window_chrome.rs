//! What the borderless editor window's own buttons and edges ask for.
//!
//! Widgets push a [`WindowAction`] onto the [`WindowActionQueue`]; the plugin
//! that carries them out on the primary window is
//! `renzora_editor_framework::window_chrome`, in [`WindowActionSet`]. Only the
//! data is here, so the splash, the shell and the viewport toolbar can ask
//! without linking the plugin.

use bevy::math::CompassOctant;
use bevy::prelude::*;

/// Queue of window actions emitted during UI rendering, drained by the window
/// chrome plugin every frame.
#[derive(Resource, Default)]
pub struct WindowActionQueue {
    actions: Vec<WindowAction>,
    /// Mirror of the window's maximized state (winit doesn't expose a getter).
    pub maximized: bool,
}

impl WindowActionQueue {
    pub fn push(&mut self, action: WindowAction) {
        if !matches!(action, WindowAction::None) {
            self.actions.push(action);
        }
    }

    /// Whether anything is waiting.
    pub fn is_empty(&self) -> bool {
        self.actions.is_empty()
    }

    /// Everything waiting, oldest first, leaving the queue empty.
    pub fn take(&mut self) -> Vec<WindowAction> {
        std::mem::take(&mut self.actions)
    }
}

/// Request emitted by window-chrome widgets.
#[derive(Clone, Copy)]
pub enum WindowAction {
    None,
    Minimize,
    ToggleMaximize,
    Close,
    StartDrag,
    StartResize(CompassOctant),
}

/// The set the queue is applied in.
///
/// Exists so the fast-exit reaper can be ordered **after** it.
/// [`WindowAction::Close`] becomes an `AppExit` in this set, in `Last`; the
/// reaper that turns an `AppExit` into an immediate `process::exit` is also in
/// `Last`. Unordered, the two race, and losing that race means the message is
/// written after its only reader has already run: the frame ends, the runner
/// sees the exit and unwinds the whole `World` instead, which stalls for
/// seconds while wgpu, the editor bundle and every plugin dylib tear down.
///
/// That was a real, shipped symptom twice: `renzora_shell`'s exit flow works
/// around it by writing `AppExit` from `Update` instead of using this queue, and
/// the splash's close button, which does use the queue, paused for seconds
/// before quitting. A workaround per caller is not a fix; the ordering is.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct WindowActionSet;
