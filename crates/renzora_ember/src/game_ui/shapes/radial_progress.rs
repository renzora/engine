//! Radial progress: a circular progress indicator (cooldowns, loading rings).

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// A circular progress indicator that fills clockwise from the top.
#[derive(Component, Clone, Debug, Reflect, Serialize, Deserialize)]
#[reflect(Component, Serialize, Deserialize)]
pub struct RadialProgressShape {
    /// Progress value (0.0 = empty, 1.0 = full).
    pub value: f32,
    /// Fill color for the completed portion.
    pub color: Color,
    /// Background color for the uncompleted portion.
    pub bg_color: Color,
    /// Ring thickness as fraction of radius (0.0 to 1.0). 1.0 = full disc.
    pub thickness: f32,
}

impl Default for RadialProgressShape {
    fn default() -> Self {
        Self {
            value: 0.5,
            color: Color::srgba(0.3, 0.7, 1.0, 1.0),
            bg_color: Color::srgba(0.2, 0.2, 0.2, 0.5),
            thickness: 0.2,
        }
    }
}
