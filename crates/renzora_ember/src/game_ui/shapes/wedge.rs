//! Wedge / pie slice shape: a sector of a circle.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// A pie-slice / wedge sector.
#[derive(Component, Clone, Debug, Reflect, Serialize, Deserialize)]
#[reflect(Component, Serialize, Deserialize)]
pub struct WedgeShape {
    pub color: Color,
    /// Start angle in degrees (0 = top, clockwise).
    pub start_angle: f32,
    /// End angle in degrees.
    pub end_angle: f32,
    /// Inner radius as fraction (0.0 = full pie, 0.5 = donut slice).
    pub inner_radius: f32,
}

impl Default for WedgeShape {
    fn default() -> Self {
        Self {
            color: Color::WHITE,
            start_angle: 0.0,
            end_angle: 90.0,
            inner_radius: 0.0,
        }
    }
}
