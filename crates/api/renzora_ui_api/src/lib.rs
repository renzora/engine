//! The UI contract: what a UI is, as data, for every crate that needs to talk
//! about one without linking the UI framework that builds and draws it.
//!
//! - [`canvas`]: [`UiCanvas`], the surface a UI is laid out on, and how its
//!   reference resolution maps onto the window ([`CanvasScaleMode`]).
//! - [`element`]: [`UiMarkup`], one UI element as the markup that describes
//!   it. This is what a scene saves for a UI node; everything else is built
//!   from it. (Not called `markup`: the framework's markup module sits beside
//!   this one under `renzora::ui`.)
//! - [`shape`]: [`Shape2d`](shape::Shape2d), a filled 2D outline with its paint.
//!   A level piece and a UI element are both drawn as one, which is why shapes
//!   are part of this contract rather than a contract of their own.
//!
//! **Why a contract.** The hierarchy, the inspector, the scene saver, the
//! exporter and scripting all need to recognise a canvas or a UI element. When
//! these types lived inside the UI framework, each of those crates linked the
//! whole framework to name one component, and every change to it rebuilt them
//! all. Plugins and scripts see this crate as `renzora::ui`, beside the
//! framework itself.
//!
//! Nothing here needs bevy_ui, on purpose: a 2D game whose levels are made of
//! shapes and which has no UI must not link a UI layout stack for them.

pub mod canvas;
pub mod element;
pub mod shape;

pub use canvas::{CanvasScaleMode, UiCanvas};
pub use element::{UiAttr, UiMarkup};

use bevy::prelude::*;

/// Register every reflected type in the contract, so a scene can name them
/// whichever crate's plugin runs first.
pub fn register_types(app: &mut App) {
    app.register_type::<UiCanvas>().register_type::<UiMarkup>().register_type::<UiAttr>();
    shape::register_types(app);
}
