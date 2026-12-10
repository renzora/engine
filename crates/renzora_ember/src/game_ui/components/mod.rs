//! Game UI components: the marker every element carries, the button marker,
//! the texture fill and a canvas's template path. The canvas and the UI element
//! itself are data in the contract (`renzora_ui_api`), re-exported here so
//! paths inside the framework read the same; this module adds how a canvas
//! root is laid out.

mod button;
mod canvas_root;
mod fill;
mod widget;

pub use button::UiButton;
pub use canvas_root::{canvas_root_node, preview_centre_scale_offset, CanvasPreviewSized};
pub use fill::{ProgressDirection, UiImageFill};
pub use renzora_ui_api::{CanvasScaleMode, UiAttr, UiCanvas, UiMarkup};
pub use widget::{HtmlTemplatePath, UiWidget};
