//! My Plugin.

use bevy::prelude::*;

#[derive(Default)]
pub struct MyPlugin;

impl Plugin for MyPlugin {
    fn build(&self, _app: &mut App) {
        info!("[my_plugin] loaded");
        // Add systems, components and resources here, as in any Bevy plugin.
    }
}

// `Runtime` plugins run in the editor and in the exported game. Use `Editor` for
// a tool that should never reach the player.
renzora::plugin!(MyPlugin, Runtime);
