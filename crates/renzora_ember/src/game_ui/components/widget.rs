//! The marker every game UI node carries, and a canvas's template path.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// Marker for a game UI element (a node under a `UiCanvas`).
///
/// Markup puts it on every node it builds. It is what the canvas editor
/// hit-tests to select one element, what the hierarchy filters on, and what
/// gates the canvas systems that have nothing to do in a scene without UI.
/// It once also named which of the old widget kit's 29 kinds a node was; the
/// markup tag says that now (`UiMarkup.tag`), so only the lock is left.
#[derive(Component, Clone, Debug, Default, Reflect, Serialize, Deserialize)]
#[reflect(Component, Serialize, Deserialize, Default)]
pub struct UiWidget {
    /// Locked widgets cannot be moved/resized in the canvas editor.
    pub locked: bool,
}

/// Path (project-relative, e.g. `"ui/health_bar.html"`) of a markup template
/// an entity should display. Defined here, in the runtime, so the UI canvas
/// editor and the viewport's drop handler can spawn it directly.
#[derive(Component, Clone, Debug, Default, Reflect, Serialize, Deserialize)]
#[reflect(Component, Serialize, Deserialize)]
pub struct HtmlTemplatePath(pub String);
