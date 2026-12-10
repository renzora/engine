//! Circle shape, with an optional stroke.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// A circle filling its node.
#[derive(Component, Clone, Debug, Reflect, Serialize, Deserialize)]
#[reflect(Component, Serialize, Deserialize)]
pub struct CircleShape {
    pub color: Color,
    pub stroke_color: Color,
    /// Stroke width in pixels. 0.0 = no stroke.
    pub stroke_width: f32,
}

impl Default for CircleShape {
    fn default() -> Self {
        Self {
            color: Color::WHITE,
            stroke_color: Color::NONE,
            stroke_width: 0.0,
        }
    }
}
