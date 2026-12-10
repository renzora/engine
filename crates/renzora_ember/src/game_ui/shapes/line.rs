//! Line shape: a line segment across the node.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// A line segment through the node's centre.
#[derive(Component, Clone, Debug, Reflect, Serialize, Deserialize)]
#[reflect(Component, Serialize, Deserialize)]
pub struct LineShape {
    pub color: Color,
    /// Thickness in pixels.
    pub thickness: f32,
    /// Angle in degrees (0 = horizontal, 90 = vertical).
    pub angle: f32,
}

impl Default for LineShape {
    fn default() -> Self {
        Self {
            color: Color::WHITE,
            thickness: 2.0,
            angle: 0.0,
        }
    }
}
