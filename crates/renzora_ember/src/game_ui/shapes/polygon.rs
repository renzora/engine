//! Regular polygon shape: N sides.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// A regular polygon with N sides.
#[derive(Component, Clone, Debug, Reflect, Serialize, Deserialize)]
#[reflect(Component, Serialize, Deserialize)]
pub struct PolygonShape {
    pub color: Color,
    pub stroke_color: Color,
    pub stroke_width: f32,
    /// Number of sides (3 to 12).
    pub sides: u32,
    /// Rotation in degrees.
    pub rotation: f32,
}

impl Default for PolygonShape {
    fn default() -> Self {
        Self {
            color: Color::WHITE,
            stroke_color: Color::NONE,
            stroke_width: 0.0,
            sides: 6,
            rotation: 0.0,
        }
    }
}
