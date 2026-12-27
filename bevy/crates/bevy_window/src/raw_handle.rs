#![expect(
    unsafe_code,
    reason = "This module acts as a wrapper around the `raw_window_handle` crate, which exposes many unsafe interfaces; thus, we have to use unsafe code here."
)]

use alloc::sync::Arc;
use bevy_ecs::prelude::{Component, Resource};
use bevy_platform::sync::Mutex;
use core::{any::Any, fmt, marker::PhantomData, ops::Deref};
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle,
    RawWindowHandle, WindowHandle,
};

/// A wrapper over a window.
///
/// This allows us to extend the lifetime of the window, so it doesn't get eagerly dropped while a
/// pipelined renderer still has frames in flight that need to draw to it.
///
/// This is achieved by storing a shared reference to the window in the [`RawHandleWrapper`],
/// which gets picked up by the renderer during extraction.
#[derive(Debug)]
pub struct WindowWrapper<W> {
    reference: Arc<dyn Any + Send + Sync>,
    ty: PhantomData<W>,
}

impl<W: Send + Sync + 'static> WindowWrapper<W> {
    /// Creates a `WindowWrapper` from a window.
    pub fn new(window: W) -> WindowWrapper<W> {
        WindowWrapper {
            reference: Arc::new(window),
            ty: PhantomData,
        }
    }
}

impl<W: 'static> Deref for WindowWrapper<W> {
    type Target = W;

    fn deref(&self) -> &Self::Target {
        self.reference.downcast_ref::<W>().unwrap()
    }
}

/// A wrapper over [`RawWindowHandle`] and [`RawDisplayHandle`] that allows us to safely pass it across threads.
///
/// Depending on the platform, the underlying pointer-containing handle cannot be used on all threads,
/// and so we cannot simply make it (or any type that has a safe operation to get a [`RawWindowHandle`] or [`RawDisplayHandle`])
/// thread-safe.
#[derive(Debug, Clone, Component)]
pub struct RawHandleWrapper {
    /// A shared reference to the window.
    /// This allows us to extend the lifetime of the window,
    /// so it doesn’t get eagerly dropped while a pipelined
    /// renderer still has frames in flight that need to draw to it.
    _window: Arc<dyn Any + Send + Sync>,
    /// Raw handle to a window.
    window_handle: RawWindowHandle,
    /// Raw handle to the display server.
    display_handle: RawDisplayHandle,
}

impl RawHandleWrapper {
    /// Creates a `RawHandleWrapper` from a `WindowWrapper`.
    pub fn new<W: HasWindowHandle + HasDisplayHandle + 'static>(
        window: &WindowWrapper<W>,
    ) -> Result<RawHandleWrapper, HandleError> {
        Ok(RawHandleWrapper {
            _window: window.reference.clone(),
            window_handle: window.window_handle()?.as_raw(),
            display_handle: window.display_handle()?.as_raw(),
        })
    }

    /// Returns a [`HasWindowHandle`] + [`HasDisplayHandle`] impl, which exposes [`WindowHandle`] and [`DisplayHandle`].
    ///
    /// # Safety
    ///
    /// Some platforms have constraints on where/how this handle can be used. For example, some platforms don't support doing window
    /// operations off of the main thread. The caller must ensure the [`RawHandleWrapper`] is only used in valid contexts.
    pub unsafe fn get_handle(&self) -> ThreadLockedRawWindowHandleWrapper {
        ThreadLockedRawWindowHandleWrapper(self.clone())
    }

    /// Gets the stored window handle.
    pub fn get_window_handle(&self) -> RawWindowHandle {
        self.window_handle
    }

    /// Sets the window handle.
    ///
    /// # Safety
    ///
    /// The passed in [`RawWindowHandle`] must be a valid window handle.
    // NOTE: The use of an explicit setter instead of a getter for a mutable reference is to limit the amount of time unsoundness can happen.
    //       If we handed out a mutable reference the user would have to maintain safety invariants throughout its lifetime. For consistency
    //       we also prefer to handout copies of the handles instead of immutable references.
    pub unsafe fn set_window_handle(&mut self, window_handle: RawWindowHandle) -> &mut Self {
        self.window_handle = window_handle;

        self
    }

    /// Gets the stored display handle
    pub fn get_display_handle(&self) -> RawDisplayHandle {
        self.display_handle
    }

    /// Sets the display handle.
    ///
    /// # Safety
    ///
    /// The passed in [`RawDisplayHandle`] must be a valid display handle.
    pub unsafe fn set_display_handle(&mut self, display_handle: RawDisplayHandle) -> &mut Self {
        self.display_handle = display_handle;

        self
    }

    /// Whether the OS reports the window — or the top-level window it is
    /// embedded in — as minimized.
    ///
    /// Unlike the window size, this also catches an embedded child window
    /// (Renzora's editor Play panel) whose top-level parent is minimized: a
    /// child window keeps its size when its parent is iconic, but its surface
    /// still stalls like a minimized window's.
    #[cfg(target_os = "windows")]
    pub fn is_os_minimized(&self) -> bool {
        let RawWindowHandle::Win32(win) = self.window_handle else {
            return false;
        };
        unsafe extern "system" {
            fn GetAncestor(hwnd: *mut core::ffi::c_void, flags: u32) -> *mut core::ffi::c_void;
            fn IsIconic(hwnd: *mut core::ffi::c_void) -> i32;
        }
        const GA_ROOT: u32 = 2;
        // SAFETY: read-only queries on a live window handle owned by this process.
        unsafe {
            let hwnd = win.hwnd.get() as *mut core::ffi::c_void;
            let root = GetAncestor(hwnd, GA_ROOT);
            let target = if root.is_null() { hwnd } else { root };
            IsIconic(target) != 0
        }
    }

    /// Whether the OS reports the window as minimized (always `false`
    /// outside Windows).
    #[cfg(not(target_os = "windows"))]
    pub fn is_os_minimized(&self) -> bool {
        false
    }

    /// Whether the window's client area is completely covered by other
    /// visible windows, or hidden by DWM (cloaked).
    ///
    /// A fully occluded swapchain stops handing out images: Vulkan-DXGI's
    /// `acquire` then blocks for a full second and returns `Timeout` every
    /// frame, visibly dropping frames. Skipping presentation while covered
    /// avoids that stall. The window's own visibility is not checked: an
    /// embedded game starts hidden and must keep presenting until its host
    /// shows it.
    #[cfg(target_os = "windows")]
    pub fn is_os_occluded(&self) -> bool {
        let RawWindowHandle::Win32(win) = self.window_handle else {
            return false;
        };

        #[repr(C)]
        #[derive(Clone, Copy)]
        struct Rect {
            left: i32,
            top: i32,
            right: i32,
            bottom: i32,
        }
        #[repr(C)]
        struct Point {
            x: i32,
            y: i32,
        }

        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetAncestor(hwnd: *mut core::ffi::c_void, flags: u32) -> *mut core::ffi::c_void;
            fn IsIconic(hwnd: *mut core::ffi::c_void) -> i32;
            fn IsWindowVisible(hwnd: *mut core::ffi::c_void) -> i32;
            fn GetClientRect(hwnd: *mut core::ffi::c_void, rect: *mut Rect) -> i32;
            fn GetWindowRect(hwnd: *mut core::ffi::c_void, rect: *mut Rect) -> i32;
            fn ClientToScreen(hwnd: *mut core::ffi::c_void, point: *mut Point) -> i32;
            fn GetTopWindow(hwnd: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
            fn GetWindow(hwnd: *mut core::ffi::c_void, cmd: u32) -> *mut core::ffi::c_void;
        }
        #[link(name = "dwmapi")]
        unsafe extern "system" {
            fn DwmGetWindowAttribute(
                hwnd: *mut core::ffi::c_void,
                attribute: u32,
                value: *mut core::ffi::c_void,
                value_size: u32,
            ) -> i32;
        }
        const GA_ROOT: u32 = 2;
        const GW_HWNDNEXT: u32 = 2;
        const DWMWA_CLOAKED: u32 = 14;

        fn is_cloaked(hwnd: *mut core::ffi::c_void) -> bool {
            let mut cloaked: u32 = 0;
            // SAFETY: `cloaked` is a valid u32 for the documented attribute.
            unsafe {
                DwmGetWindowAttribute(
                    hwnd,
                    DWMWA_CLOAKED,
                    &mut cloaked as *mut u32 as *mut core::ffi::c_void,
                    core::mem::size_of::<u32>() as u32,
                ) == 0
                    && cloaked != 0
            }
        }

        /// Removes `cut` from every rectangle in `rects`, splitting them as
        /// needed. A rectangle disappears when fully covered.
        fn subtract_rect(rects: &mut alloc::vec::Vec<Rect>, cut: Rect) {
            let mut out = alloc::vec::Vec::with_capacity(rects.len() + 2);
            for r in rects.drain(..) {
                if cut.right <= r.left
                    || cut.left >= r.right
                    || cut.bottom <= r.top
                    || cut.top >= r.bottom
                {
                    out.push(r);
                    continue;
                }
                if cut.top > r.top {
                    out.push(Rect { bottom: cut.top, ..r });
                }
                if cut.bottom < r.bottom {
                    out.push(Rect { top: cut.bottom, ..r });
                }
                let mid_top = r.top.max(cut.top);
                let mid_bottom = r.bottom.min(cut.bottom);
                if mid_bottom > mid_top {
                    if cut.left > r.left {
                        out.push(Rect {
                            right: cut.left,
                            top: mid_top,
                            bottom: mid_bottom,
                            ..r
                        });
                    }
                    if cut.right < r.right {
                        out.push(Rect {
                            left: cut.right,
                            top: mid_top,
                            bottom: mid_bottom,
                            ..r
                        });
                    }
                }
            }
            *rects = out;
        }

        // SAFETY: read-only window queries on this process's live window.
        unsafe {
            let hwnd = win.hwnd.get() as *mut core::ffi::c_void;
            let root = GetAncestor(hwnd, GA_ROOT);
            let root = if root.is_null() { hwnd } else { root };
            if IsIconic(root) != 0 || is_cloaked(root) {
                return true;
            }

            let mut client = Rect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if GetClientRect(hwnd, &mut client) == 0 {
                return false;
            }
            if client.right <= client.left || client.bottom <= client.top {
                return true;
            }
            let mut top_left = Point {
                x: client.left,
                y: client.top,
            };
            let mut bottom_right = Point {
                x: client.right,
                y: client.bottom,
            };
            ClientToScreen(hwnd, &mut top_left);
            ClientToScreen(hwnd, &mut bottom_right);
            let target = Rect {
                left: top_left.x,
                top: top_left.y,
                right: bottom_right.x,
                bottom: bottom_right.y,
            };

            // Subtract every visible window above ours in Z-order until our
            // top-level window is reached. If nothing of the client area
            // remains, the whole swapchain is occluded.
            let mut remaining = alloc::vec![target];
            let mut above = GetTopWindow(core::ptr::null_mut());
            while !above.is_null() {
                if above == root {
                    break;
                }
                if IsWindowVisible(above) != 0 && !is_cloaked(above) {
                    let mut r = Rect {
                        left: 0,
                        top: 0,
                        right: 0,
                        bottom: 0,
                    };
                    if GetWindowRect(above, &mut r) != 0
                        && r.right > r.left
                        && r.bottom > r.top
                    {
                        subtract_rect(&mut remaining, r);
                        if remaining.is_empty() {
                            return true;
                        }
                    }
                }
                above = GetWindow(above, GW_HWNDNEXT);
            }
            false
        }
    }

    /// Whether the window is occluded (always `false` outside Windows).
    #[cfg(not(target_os = "windows"))]
    pub fn is_os_occluded(&self) -> bool {
        false
    }
}

// SAFETY: [`RawHandleWrapper`] is just a normal "raw pointer", which doesn't impl Send/Sync. However the pointer is only
// exposed via an unsafe method that forces the user to make a call for a given platform. (ex: some platforms don't
// support doing window operations off of the main thread).
// A recommendation for this pattern (and more context) is available here:
// https://github.com/rust-windowing/raw-window-handle/issues/59
unsafe impl Send for RawHandleWrapper {}
// SAFETY: This is safe for the same reasons as the Send impl above.
unsafe impl Sync for RawHandleWrapper {}

/// A [`RawHandleWrapper`] that cannot be sent across threads.
///
/// This safely exposes [`RawWindowHandle`] and [`RawDisplayHandle`], but care must be taken to ensure that the construction itself is correct.
///
/// This can only be constructed via the [`RawHandleWrapper::get_handle()`] method;
/// be sure to read the safety docs there about platform-specific limitations.
/// In many cases, this should only be constructed on the main thread.
pub struct ThreadLockedRawWindowHandleWrapper(RawHandleWrapper);

impl HasWindowHandle for ThreadLockedRawWindowHandleWrapper {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        // SAFETY: the caller has validated that this is a valid context to get [`RawHandleWrapper`]
        // as otherwise an instance of this type could not have been constructed
        // NOTE: we cannot simply impl HasRawWindowHandle for RawHandleWrapper,
        // as the `raw_window_handle` method is safe. We cannot guarantee that all calls
        // of this method are correct (as it may be off the main thread on an incompatible platform),
        // and so exposing a safe method to get a [`RawWindowHandle`] directly would be UB.
        Ok(unsafe { WindowHandle::borrow_raw(self.0.window_handle) })
    }
}

impl HasDisplayHandle for ThreadLockedRawWindowHandleWrapper {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        // SAFETY: the caller has validated that this is a valid context to get [`RawDisplayHandle`]
        // as otherwise an instance of this type could not have been constructed
        // NOTE: we cannot simply impl HasRawDisplayHandle for RawHandleWrapper,
        // as the `raw_display_handle` method is safe. We cannot guarantee that all calls
        // of this method are correct (as it may be off the main thread on an incompatible platform),
        // and so exposing a safe method to get a [`RawDisplayHandle`] directly would be UB.
        Ok(unsafe { DisplayHandle::borrow_raw(self.0.display_handle) })
    }
}

/// Holder of the [`RawHandleWrapper`] with wrappers, to allow use in asynchronous context
#[derive(Debug, Clone, Component)]
pub struct RawHandleWrapperHolder(pub Arc<Mutex<Option<RawHandleWrapper>>>);

/// A resource that provides a backend-independent display handle.
///
/// Allows rendering systems to access the display handle without depending
/// on a specific windowing backend, such as `winit`.
#[derive(Resource, Clone)]
pub struct DisplayHandleResource(Arc<dyn HasDisplayHandle + Send + Sync>);

impl DisplayHandleResource {
    /// Creates a resource that owns the provided display handle.
    pub fn new(handle: impl HasDisplayHandle + Send + Sync + 'static) -> Self {
        Self(Arc::new(handle))
    }
}

impl HasDisplayHandle for DisplayHandleResource {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        self.0.display_handle()
    }
}

impl fmt::Debug for DisplayHandleResource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DisplayHandleResource")
            .finish_non_exhaustive()
    }
}
