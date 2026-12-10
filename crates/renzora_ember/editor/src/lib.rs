//! The editor half of ember's markup and game UI: the HTML-template editor
//! integration (hierarchy icons, template-path inspector) plus the bevy_ui
//! style-component inspectors (Node/Background/Border/TextFont/TextColor/
//! ImageNode) with markup writeback.
//!
//! Ember itself compiles lean, so a shipped game carries none of this. This
//! crate holds the editor registrations, which read/write ember's markup types
//! (`HtmlTemplatePath`, `MarkupSource`, `MarkupImage`) and call
//! `renzora_ember::markup::writeback::write_attr_to_markup`. Declared at Editor
//! scope in its manifest and linked only by the editor bundle.
//!
//! No `renzora_ember` dep: the HUI editor surface is pure editor-contract
//! (`InspectorEntry`/`EntityPreset`/`ComponentIconEntry`) — there is no native
//! ember panel to relocate.

use bevy::prelude::*;

mod editor;
mod inspector;
mod style_inspector;
// The WYSIWYG game-UI canvas editor (folded in from the former
// `renzora_game_ui_editor` crate — its cycle-avoidance reason vanished once
// game_ui merged into ember). `GameUiEditorPlugin` self-registers via `add!`.
pub mod game_ui;

pub use editor::HuiEditorPlugin;
pub use inspector::HuiInspectorPlugin;

/// Editor-scope companion to `renzora_ember::markup::MarkupPlugin`. Reproduces the
/// registrations the runtime plugin did under `#[cfg(feature = "editor")]`:
/// the HTML-template editor integration and the bevy_ui component inspectors
/// with markup writeback.
#[derive(Default)]
pub struct HuiEditorBundlePlugin;

impl Plugin for HuiEditorBundlePlugin {
    fn build(&self, app: &mut App) {
        info!("[editor] HuiEditorBundlePlugin");
        app.add_plugins((HuiEditorPlugin, HuiInspectorPlugin));
    }
}
