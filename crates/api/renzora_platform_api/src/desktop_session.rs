//! The windowing backend winit actually chose.
//!
//! The editor needs this answer before it moves the pointer with
//! `Window::set_cursor_position`, which winit rejects on Wayland unless the
//! cursor grab is `Locked`. Reading the environment is not a reliable way to
//! ask: `wayland-client` removes `WAYLAND_SOCKET` when it connects to the
//! compositor, so a session launched with only that variable looks like X11 by
//! the time any `Update` system runs. The primary window instead carries a
//! [`RawHandleWrapperHolder`], which `bevy_winit` fills with the display handle
//! it was given. Its [`RawDisplayHandle`] is the backend that is in use, not a
//! guess made from the variables that selected it.
//!
//! The decision lives in the contract crate because both the camera's
//! look-drag and the gizmo's modal transform warp the pointer, and a second
//! copy of the rule is a second chance to disagree about a `WAYLAND_SOCKET`
//! session.

use bevy::window::RawHandleWrapperHolder;
use raw_window_handle::RawDisplayHandle;

/// Whether the window's winit backend is Wayland.
///
/// Pass the primary window's [`RawHandleWrapperHolder`], which is optional in
/// a query before `bevy_winit` has created the window. A missing holder, a
/// holder that has not been filled yet, and a poisoned lock all read as `false`
/// (not Wayland): those are the cases where nothing on Wayland can be assumed,
/// and the caller's non-Wayland path is the one that checks the grab itself.
pub fn is_wayland(holder: Option<&RawHandleWrapperHolder>) -> bool {
    let Some(holder) = holder else {
        return false;
    };
    let Ok(guard) = holder.0.lock() else {
        return false;
    };
    let Some(wrapper) = guard.as_ref() else {
        return false;
    };
    is_wayland_display(wrapper.get_display_handle())
}

/// The variant check, split out so it is testable without a live window.
fn is_wayland_display(display: RawDisplayHandle) -> bool {
    matches!(display, RawDisplayHandle::Wayland(_))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::platform::sync::Mutex;
    use raw_window_handle::{WaylandDisplayHandle, XlibDisplayHandle};
    use std::ffi::c_void;
    use std::ptr::NonNull;
    use std::sync::Arc;

    /// Only the Wayland display handle counts. X11 under XWayland reports
    /// `Xlib` or `Xcb` and accepts the pointer warp, so it must not be
    /// mistaken for Wayland.
    #[test]
    fn only_a_wayland_display_handle_reads_as_wayland() {
        // Never dereferenced: the decision only looks at the variant.
        let display = NonNull::<c_void>::dangling();
        assert!(is_wayland_display(RawDisplayHandle::Wayland(
            WaylandDisplayHandle::new(display)
        )));
        assert!(!is_wayland_display(RawDisplayHandle::Xlib(
            XlibDisplayHandle::new(None, 0)
        )));
    }

    /// No primary window, or a holder `bevy_winit` has not filled yet, keeps
    /// the caller on its non-Wayland path.
    #[test]
    fn a_missing_holder_reads_as_not_wayland() {
        assert!(!is_wayland(None));
    }

    /// A holder that exists but whose `RawHandleWrapper` is still `None` also
    /// reads as not Wayland.
    #[test]
    fn an_unfilled_holder_reads_as_not_wayland() {
        let holder = RawHandleWrapperHolder(Arc::new(Mutex::new(None)));
        assert!(!is_wayland(Some(&holder)));
    }
}
