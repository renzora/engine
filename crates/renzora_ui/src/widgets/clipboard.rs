//! The system clipboard, in one place.
//!
//! Three widgets need it (the code editor, the text input, and the console's
//! Copy button), and each had grown its own private pair of these two functions.
//! They were identical, which is the usual reason a fourth copy gets written
//! instead of a call.
//!
//! # Platform
//!
//! Desktop only. `arboard` has no wasm, Android or iOS backend, and the browser
//! clipboard is async and gated behind a user gesture, so a synchronous read
//! cannot be made to work there. On those targets both calls compile and do
//! nothing: copy silently fails and paste yields `None`.
//!
//! The same no-op path serves a build without the `editor_tools` feature: a
//! lean export, where the widgets that want a clipboard (code editor, console
//! Copy) are not on screen and `arboard` was pure weight.

pub use backend::{get_text, set_text};

// The condition must match the `arboard` dependency table in Cargo.toml.
#[cfg(all(
    feature = "editor_tools",
    not(any(target_arch = "wasm32", target_os = "android", target_os = "ios"))
))]
mod backend {
    use std::sync::Mutex;

    /// The one clipboard handle, kept for the life of the process.
    ///
    /// On Linux (X11 and Wayland) the copied text is served by the app that
    /// copied it, for as long as it holds an `arboard::Clipboard`. A handle made
    /// per call and dropped straight after took the text with it: Ctrl+C / Ctrl+X
    /// looked like they did nothing unless a clipboard manager happened to grab
    /// the text during the drop. Keeping one open makes the copy stay pasteable,
    /// inside the editor and in other apps. On Windows and macOS it costs nothing.
    ///
    /// `None` until first use, and again after a failed call, so a clipboard
    /// that was unavailable once (no display yet) is retried next time.
    static CLIPBOARD: Mutex<Option<arboard::Clipboard>> = Mutex::new(None);

    fn with<R>(f: impl FnOnce(&mut arboard::Clipboard) -> Result<R, arboard::Error>) -> Option<R> {
        let mut slot = CLIPBOARD.lock().unwrap_or_else(|p| p.into_inner());
        if slot.is_none() {
            *slot = arboard::Clipboard::new().ok();
        }
        match f(slot.as_mut()?) {
            Ok(v) => Some(v),
            // An empty clipboard or non-text content is not a broken handle.
            Err(arboard::Error::ContentNotAvailable) => None,
            Err(_) => {
                *slot = None;
                None
            }
        }
    }

    /// Put `s` on the clipboard. Silently does nothing if the clipboard is
    /// unavailable: there is no useful recovery, and a copy that fails is not
    /// worth interrupting anyone over.
    pub fn set_text(s: &str) {
        let _ = with(|cb| cb.set_text(s.to_string()));
    }

    /// The clipboard's current text, if there is any and it can be read.
    pub fn get_text() -> Option<String> {
        with(|cb| cb.get_text())
    }
}

#[cfg(not(all(
    feature = "editor_tools",
    not(any(target_arch = "wasm32", target_os = "android", target_os = "ios"))
)))]
mod backend {
    /// No clipboard on this target or in this build: does nothing.
    pub fn set_text(_s: &str) {}

    /// No clipboard on this target or in this build: always `None`.
    pub fn get_text() -> Option<String> {
        None
    }
}
