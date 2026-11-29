//! Editor-only half of `renzora_camera_2d`.
//!
//! - **The Camera Follow 2D card** ([`inspector`]): what to follow, picked from
//!   the scene's named entities, how it follows, and the limits.
//! - **The limits in the 2D view** ([`limits`]): while a following camera with
//!   limits on is selected, its limits are drawn as a rectangle whose edges
//!   drag, the way you would size a level's bounds by eye.
//!
//! A crate of its own so `renzora_camera_2d` compiles lean, without the editor
//! contract a game build does not carry.

mod inspector;
mod limits;

use bevy::prelude::*;
use renzora_editor_api::AppEditorExt;

#[derive(Default)]
pub struct Camera2dFollowEditorPlugin;

impl Plugin for Camera2dFollowEditorPlugin {
    fn build(&self, app: &mut App) {
        app.register_inspector(inspector::entry());
        limits::register(app);
    }
}
