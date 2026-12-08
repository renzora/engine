//! How a shape is painted beyond its flat fill: a gradient across the fill, a
//! stroke along the outline, a soft glow round it and a drop shadow under it.
//!
//! Each is a small struct on [`crate::Shape2d`] that is off until switched on,
//! so a shape saved before they existed loads looking exactly as it did. All
//! of them are drawn in the shape's one mesh (see `mesh.rs`), so a shape with
//! every effect on is still one draw, and its effects sit in its own place in
//! the hierarchy's draw order rather than on separate entities that could be
//! reordered or lost.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// Which way a gradient runs across the fill.
#[derive(Reflect, Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[reflect(Default, Serialize, Deserialize)]
pub enum GradientKind {
    /// A flat fill of the shape's colour.
    #[default]
    None,
    /// From the shape's colour on one side to the end colour on the other,
    /// along [`ShapeGradient::angle`].
    Linear,
    /// From the shape's colour in the middle to the end colour at the edge.
    Radial,
}

/// A gradient across the fill, from the shape's own colour to `end_color`.
///
/// It spans the shape's bounds, so it fits the shape at any size without
/// being set up again.
#[derive(Reflect, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[reflect(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ShapeGradient {
    pub kind: GradientKind,
    /// The colour the gradient ends on, sRGB, alpha straight.
    pub end_color: [f32; 4],
    /// For a linear gradient, the direction it runs in degrees: 0 from left to
    /// right, 90 from bottom to top.
    pub angle: f32,
}

impl Default for ShapeGradient {
    fn default() -> Self {
        Self { kind: GradientKind::None, end_color: [0.05, 0.05, 0.2, 1.0], angle: 90.0 }
    }
}

/// Where a stroke sits on the outline.
#[derive(Reflect, Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[reflect(Default, Serialize, Deserialize)]
pub enum StrokeAlign {
    /// All inside the outline, so the shape keeps its size.
    Inside,
    /// Half in, half out: what a drawing program does by default.
    #[default]
    Center,
    /// All outside, so none of the fill is covered.
    Outside,
}

/// A line along the outline.
#[derive(Reflect, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[reflect(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ShapeStroke {
    pub enabled: bool,
    /// In world units.
    pub width: f32,
    /// sRGB, alpha straight.
    pub color: [f32; 4],
    pub align: StrokeAlign,
}

impl Default for ShapeStroke {
    fn default() -> Self {
        Self { enabled: false, width: 3.0, color: [0.05, 0.05, 0.08, 1.0], align: StrokeAlign::Center }
    }
}

/// A soft light round the outline, fading out over `size`.
#[derive(Reflect, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[reflect(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ShapeGlow {
    pub enabled: bool,
    /// How far out it reaches, in world units.
    pub size: f32,
    /// sRGB; the alpha is how strong it is at the outline.
    pub color: [f32; 4],
}

impl Default for ShapeGlow {
    fn default() -> Self {
        Self { enabled: false, size: 16.0, color: [1.0, 0.85, 0.4, 0.8] }
    }
}

/// A copy of the shape under it, offset and softened.
#[derive(Reflect, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[reflect(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ShapeShadow {
    pub enabled: bool,
    /// How far the shadow falls from the shape, in world units (y up).
    pub offset: Vec2,
    /// How far its edge fades out, in world units; 0 for a hard edge.
    pub blur: f32,
    /// sRGB; the alpha is how dark it is.
    pub color: [f32; 4],
}

impl Default for ShapeShadow {
    fn default() -> Self {
        Self { enabled: false, offset: Vec2::new(6.0, -6.0), blur: 6.0, color: [0.0, 0.0, 0.0, 0.45] }
    }
}
