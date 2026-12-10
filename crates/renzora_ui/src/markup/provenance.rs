//! Which template built an entity.
//!
//! When the loader spawns an entity from a live template, it stamps a
//! [`MarkupSource`] pointing back to the `.html` asset. The editor reads it to
//! know the node is edited in that file (see `markup::edit`), and the code
//! editor to open the file for it.

use bevy::prelude::*;
use crate::markup::parse::HtmlTemplate;

/// On every entity the loader builds from a template file: the template it
/// came from.
///
/// Custom component tags (`<menu_button .../>`) flatten into the host entity;
/// the host is stamped with the *outer* template, since it is the one the user
/// sees and clicks. Children spawned by the inner component template carry the
/// inner template's handle.
#[derive(Component, Debug, Clone)]
pub struct MarkupSource {
    pub template_handle: Handle<HtmlTemplate>,
}

/// Marker for entities the loader spawned from an `<image>` markup node,
/// regardless of whether they currently carry an `ImageNode` (which is only
/// inserted once `src` resolves to a non-empty path). The editor inspector
/// keys its "UI Image" card off this marker so the drag-drop `Source` slot
/// appears even on a freshly-spawned `<cursor>` that has no texture yet.
#[derive(Component, Default, Debug, Clone)]
pub struct MarkupImage;
