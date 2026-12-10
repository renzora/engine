//! Arc / ring shape: an arc segment with configurable angles.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// An arc (partial ring) shape.
#[derive(Component, Clone, Debug, Reflect, Serialize, Deserialize)]
#[reflect(Component, Serialize, Deserialize)]
pub struct ArcShape {
    pub color: Color,
    /// Start angle in degrees (0 = right, counter-clockwise).
    pub start_angle: f32,
    /// End angle in degrees.
    pub end_angle: f32,
    /// Ring thickness as fraction of radius (0.0 to 1.0). 1.0 = full disc.
    pub thickness: f32,
}

impl Default for ArcShape {
    fn default() -> Self {
        Self {
            color: Color::WHITE,
            start_angle: 0.0,
            end_angle: 270.0,
            thickness: 0.2,
        }
    }
}
