//! UI component definitions — canvas markers, widget types, widget data, interaction, animation, theming.

mod canvas;
mod interaction;
mod markup;
pub mod style;
mod theme;
mod widget;
mod widgets;

pub use canvas::{
    canvas_root_node, preview_centre_scale_offset, CanvasPreviewSized, CanvasScaleMode, UiCanvas,
};
pub use interaction::*;
pub use markup::{UiAttr, UiMarkup};
pub use style::*;
pub use theme::*;
pub use widget::*;
pub use widgets::*;
