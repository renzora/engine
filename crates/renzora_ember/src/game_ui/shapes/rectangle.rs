//! Rectangle shape: rounded corners and an optional stroke.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// A rectangle with optional rounded corners and stroke.
#[derive(Component, Clone, Debug, Reflect, Serialize, Deserialize)]
#[reflect(Component, Serialize, Deserialize)]
pub struct RectangleShape {
    pub color: Color,
    pub stroke_color: Color,
    /// Stroke width in pixels. 0.0 = no stroke.
    pub stroke_width: f32,
    /// Corner radii in pixels, clockwise from top-left: [TL, TR, BR, BL].
    pub corner_radius: [f32; 4],
}

impl Default for RectangleShape {
    fn default() -> Self {
        Self {
            color: Color::WHITE,
            stroke_color: Color::NONE,
            stroke_width: 0.0,
            corner_radius: [0.0; 4],
        }
    }
}
