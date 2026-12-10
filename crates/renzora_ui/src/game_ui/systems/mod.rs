//! Runtime systems for game UI components.
//!
//! The old widget kit's per-widget systems (slider, checkbox, dropdown, modal,
//! theme, tween and the rest) are gone with the kit; markup's widgets carry
//! their own behaviour.

// `pub` because the markup `fill=` attribute shares its geometry helpers, so
// the two fill paths cannot drift apart.
pub mod image_fill;

pub use image_fill::apply_image_fill;
