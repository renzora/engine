//! Editor-only half of `renzora_camera_2d`.
//!
//! - **The Camera Follow 2D card** ([`inspector`]): what to follow, picked from
//!   the scene's named entities, how it follows, and the limits.
//! - **The limits in the 2D view** ([`limits`]): while a following camera with
//!   limits on is selected, its limits are drawn as a rectangle whose edges
//!   drag, the way you would size a level's bounds by eye.
//! - **The Parallax 2D card** ([`parallax`]): scroll scale, auto-scroll and
//!   repeat for a background layer.
//!
//! A crate of its own so `renzora_camera_2d` compiles lean, without the editor
//! contract a game build does not carry.

mod inspector;
mod limits;
mod parallax;

use bevy::prelude::*;
use renzora_editor_api::AppEditorExt;

#[derive(Default)]
pub struct Camera2dFollowEditorPlugin;

impl Plugin for Camera2dFollowEditorPlugin {
    fn build(&self, app: &mut App) {
        // Not the follow card: its Target row lists the scene's entities.
        app.register_inspector(inspector::entry());
        app.register_inspector(parallax::entry())
            .inspector_reads::<renzora_camera_2d::Parallax2d>("parallax_2d");
        limits::register(app);
    }
}
