//! Live link: the editor's control channel to the game Play is running.
//!
//! Play runs the game as its own process, as an export runs. The link carries
//! only what tools need to drive it, and nothing flows unless a tool asks:
//!
//! - **Input to the game.** Keys, mouse, text, IME and gamepad input, so an
//!   agent can play the game it is helping to build. See
//!   [`renzora_project_api::GameLink`].
//! - **Screenshots from the game.** A capture of its window, on request.
//!
//! It used to mirror the two worlds as well: every entity the game moved or
//! spawned was copied into the editor's world each frame, and edits made there
//! were sent back. That cost the game a scan of everything that changed many
//! times a second, which in a busy game was a hitch every few frames, so Play
//! felt clunky where an export of the same game ran smoothly; and the copies
//! in the editor were a second world that its own systems kept touching, which
//! sent stale values back into the game. A running game is now only the game.
//!
//! The editor listens on a loopback port, and Play passes the port and a
//! one-off token to the game on its command line. A game launched any other way
//! opens no connection.
//!
//! Not on the web, which has neither processes nor sockets.

use serde::{Deserialize, Serialize};

pub use renzora_project_api::GameInput;

#[cfg(not(target_arch = "wasm32"))]
mod b64;
#[cfg(not(target_arch = "wasm32"))]
mod client;
#[cfg(test)]
mod tests;

#[cfg(not(target_arch = "wasm32"))]
pub use b64::{decode as decode_base64, encode as encode_base64};

/// One line on the wire, newline-delimited JSON: trivially line-framed and
/// readable when debugging with a socket tool.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum LinkMessage {
    /// The game's first line: the token it was launched with.
    Hello { token: String },
    /// Editor to game: press or release something.
    Input(GameInput),
    /// Editor to game: capture the window.
    ScreenshotRequest { req: u64 },
    /// Game to editor: the capture, as base64 PNG, or why there is none.
    Screenshot { req: u64, png: Result<String, String> },
}

#[derive(Default)]
pub struct LiveLinkPlugin;

impl bevy::app::Plugin for LiveLinkPlugin {
    fn build(&self, _app: &mut bevy::app::App) {
        #[cfg(not(target_arch = "wasm32"))]
        client::install(_app);
    }
}
