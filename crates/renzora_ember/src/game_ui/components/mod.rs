//! UI component definitions: widget types, widget data, interaction, animation,
//! theming. The canvas and the UI element itself are data in the contract
//! (`renzora_ui_api`), re-exported here so paths inside the framework read the
//! same; this module adds how a canvas root is laid out.

mod canvas_root;
mod interaction;
pub mod style;
mod theme;
mod widget;
mod widgets;

pub use canvas_root::{canvas_root_node, preview_centre_scale_offset, CanvasPreviewSized};
pub use interaction::*;
pub use renzora_ui_api::{CanvasScaleMode, UiAttr, UiCanvas, UiMarkup};
pub use style::*;
pub use theme::*;
pub use widget::*;
pub use widgets::*;
