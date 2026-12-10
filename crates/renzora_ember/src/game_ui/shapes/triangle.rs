//! Triangle shape: an equilateral triangle with an optional stroke.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// An equilateral triangle.
#[derive(Component, Clone, Debug, Reflect, Serialize, Deserialize)]
#[reflect(Component, Serialize, Deserialize)]
pub struct TriangleShape {
    pub color: Color,
    pub stroke_color: Color,
    pub stroke_width: f32,
    /// Rotation in degrees (0 = pointing up).
    pub rotation: f32,
}

impl Default for TriangleShape {
    fn default() -> Self {
        Self {
            color: Color::WHITE,
            stroke_color: Color::NONE,
            stroke_width: 0.0,
            rotation: 0.0,
        }
    }
}
