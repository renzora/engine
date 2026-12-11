//! How a shape is painted beyond its flat fill: a gradient across the fill, a
//! stroke along the outline, a soft glow round it and drop shadows under it.
//!
//! Each is a small struct on [`crate::Shape2d`] that is off until switched on,
//! so a shape saved before they existed loads looking exactly as it did. All
//! of them are drawn in the shape's one draw, so a shape with every effect on
//! is still one draw, and its effects sit in its own place in the hierarchy's
//! draw order rather than on separate entities that could be reordered or
//! lost.
//!
//! The type paths are pinned to `renzora_shape_2d::style`, where these lived
//! before the contract split, so nothing that named them changes.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// Which way a gradient runs across the fill.
#[derive(Reflect, Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[reflect(Default, Serialize, Deserialize)]
#[type_path = "renzora_shape_2d::style"]
pub enum GradientKind {
    /// A flat colour.
    #[default]
    None,
    /// Along `angle`, from one side of the shape to the other.
    Linear,
    /// From the middle out to the far edge.
    Radial,
    /// Round the middle, starting at `angle`, like the hand of a clock.
    Conic,
}

/// One colour of a gradient and where along it the colour sits.
#[derive(Reflect, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[reflect(Default, Serialize, Deserialize)]
#[type_path = "renzora_shape_2d::style"]
#[serde(default)]
pub struct GradientStop {
    /// sRGB, alpha straight.
    pub color: [f32; 4],
    /// 0 at the start, 1 at the end.
    pub position: f32,
}

impl Default for GradientStop {
    fn default() -> Self {
        Self { color: [1.0; 4], position: 0.0 }
    }
}

impl GradientStop {
    pub fn new(color: [f32; 4], position: f32) -> Self {
        Self { color, position }
    }
}

/// The most stops a gradient draws with; any past it are dropped.
pub const MAX_GRADIENT_STOPS: usize = 8;

#[derive(Reflect, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[reflect(Default, Serialize, Deserialize)]
#[type_path = "renzora_shape_2d::style"]
#[serde(default)]
pub struct ShapeGradient {
    pub kind: GradientKind,
    /// The far colour of a two-colour gradient, which starts at the fill
    /// colour. Ignored when `stops` has any.
    pub end_color: [f32; 4],
    /// Degrees, counter-clockwise from pointing right: 90 runs bottom to top.
    pub angle: f32,
    /// The colours along the gradient, when it has more than two, or when the
    /// two are not at its ends. Empty keeps the two-colour gradient from the
    /// fill colour to `end_color`, which is how every gradient was saved
    /// before stops existed.
    #[reflect(default)]
    pub stops: Vec<GradientStop>,
}

impl Default for ShapeGradient {
    fn default() -> Self {
        Self { kind: GradientKind::None, end_color: [0.05, 0.05, 0.2, 1.0], angle: 90.0, stops: Vec::new() }
    }
}

impl ShapeGradient {
    /// The stops to draw, sorted, at most [`MAX_GRADIENT_STOPS`]; `start` is
    /// the colour a two-colour gradient begins with (the fill's).
    pub fn resolved_stops(&self, start: [f32; 4]) -> Vec<GradientStop> {
        if self.stops.is_empty() {
            return vec![GradientStop::new(start, 0.0), GradientStop::new(self.end_color, 1.0)];
        }
        let mut stops: Vec<GradientStop> = self.stops.iter().take(MAX_GRADIENT_STOPS).copied().collect();
        stops.sort_by(|a, b| a.position.total_cmp(&b.position));
        stops
    }
}

/// Which side of the outline a stroke sits on.
#[derive(Reflect, Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[reflect(Default, Serialize, Deserialize)]
#[type_path = "renzora_shape_2d::style"]
pub enum StrokeAlign {
    Inside,
    #[default]
    Center,
    Outside,
}

#[derive(Reflect, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[reflect(Default, Serialize, Deserialize)]
#[type_path = "renzora_shape_2d::style"]
#[serde(default)]
pub struct ShapeStroke {
    pub enabled: bool,
    pub width: f32,
    /// sRGB, alpha straight. The stroke's start colour when it has a gradient.
    pub color: [f32; 4],
    pub align: StrokeAlign,
    /// A gradient along the stroke, worked out across the shape the way the
    /// fill's is: a gold frame that is light on top and dark below.
    #[reflect(default)]
    pub gradient: ShapeGradient,
    /// How long each dash is, in world units, with `gap` between them; a
    /// `gap` of 0 is a solid line. The pattern is stretched a little so a
    /// whole number of dashes fills each straight edge with one centred on
    /// every sharp corner, as CSS draws them; a rounded or curved outline is
    /// dashed evenly all the way round.
    #[reflect(default)]
    pub dash: f32,
    #[reflect(default)]
    pub gap: f32,
    /// Round ends on each dash, half the stroke's width past it: a `dash` of
    /// 0 is then a row of dots, CSS's `dotted`.
    #[reflect(default)]
    pub round_dashes: bool,
}

impl ShapeStroke {
    /// Whether the stroke is broken into dashes or dots.
    pub fn is_dashed(&self) -> bool {
        self.gap > 0.0 && self.dash >= 0.0
    }
}

impl Default for ShapeStroke {
    fn default() -> Self {
        Self {
            enabled: false,
            width: 3.0,
            color: [0.05, 0.05, 0.08, 1.0],
            align: StrokeAlign::Center,
            gradient: ShapeGradient::default(),
            dash: 0.0,
            gap: 0.0,
            round_dashes: false,
        }
    }
}

#[derive(Reflect, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[reflect(Default, Serialize, Deserialize)]
#[type_path = "renzora_shape_2d::style"]
#[serde(default)]
pub struct ShapeGlow {
    pub enabled: bool,
    /// How far out it reaches, in world units.
    pub size: f32,
    /// sRGB, alpha straight.
    pub color: [f32; 4],
}

impl Default for ShapeGlow {
    fn default() -> Self {
        Self { enabled: false, size: 16.0, color: [1.0, 0.85, 0.4, 0.8] }
    }
}

#[derive(Reflect, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[reflect(Default, Serialize, Deserialize)]
#[type_path = "renzora_shape_2d::style"]
#[serde(default)]
pub struct ShapeShadow {
    pub enabled: bool,
    /// How far the shadow is moved, in world units; negative y is down.
    pub offset: Vec2,
    /// How far its edge fades, in world units. 0 is a hard edge.
    pub blur: f32,
    /// sRGB, alpha straight.
    pub color: [f32; 4],
    /// Cast inside the shape instead of behind it (CSS `inset`): what makes
    /// a well, a pressed button or a recessed slot. It darkens the fill where
    /// the shape moved by `offset` no longer covers it, fading inward over
    /// `blur`, and stays inside the outline.
    #[reflect(default)]
    pub inset: bool,
}

impl Default for ShapeShadow {
    fn default() -> Self {
        Self { enabled: false, offset: Vec2::new(6.0, -6.0), blur: 6.0, color: [0.0, 0.0, 0.0, 0.45], inset: false }
    }
}

/// How a shape mixes with what is under it, CSS's `mix-blend-mode`.
///
/// With nothing to read behind it, a shape is blended by the GPU into what has
/// been drawn already: the 2D scene, or the UI drawn before it in its canvas.
/// That does all but [`ShapeBlend::Overlay`] and [`ShapeBlend::Difference`],
/// which need the colour behind as a value and are drawn normally then. With a
/// [`crate::shape::ShapeBackdrop`] the shader mixes the shape with that picture
/// instead, and every mode works. A shape in 3D is always drawn normally.
#[derive(Reflect, Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[reflect(Default, Serialize, Deserialize)]
#[type_path = "renzora_shape_2d::style"]
pub enum ShapeBlend {
    #[default]
    Normal,
    /// Light added: glows, sparks, light shafts.
    Add,
    /// Darkens by the shape's colour: shading, stains, a vignette.
    Multiply,
    /// Lightens by the shape's colour, never past white.
    Screen,
    /// The darker of the two, colour by colour.
    Darken,
    /// The lighter of the two, colour by colour.
    Lighten,
    /// Multiply in the darks and screen in the lights: contrast, texture.
    Overlay,
    /// How far apart the two are: an inverting effect.
    Difference,
}

impl ShapeBlend {
    /// Every mode, in the order the shader numbers them.
    pub const ALL: [Self; 8] = [
        Self::Normal,
        Self::Add,
        Self::Multiply,
        Self::Screen,
        Self::Darken,
        Self::Lighten,
        Self::Overlay,
        Self::Difference,
    ];

    /// Its number in the shader.
    pub fn index(self) -> u32 {
        Self::ALL.iter().position(|m| *m == self).unwrap_or(0) as u32
    }

    /// Whether the GPU's blending can draw it without reading the colour
    /// behind.
    pub fn by_hardware(self) -> bool {
        !matches!(self, Self::Overlay | Self::Difference)
    }

    /// CSS's name for it (`"multiply"`, `"plus-lighter"` for add), or this
    /// engine's (`"add"`).
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name.trim().to_ascii_lowercase().as_str() {
            "normal" => Self::Normal,
            "add" | "plus-lighter" | "plus_lighter" | "additive" => Self::Add,
            "multiply" => Self::Multiply,
            "screen" => Self::Screen,
            "darken" => Self::Darken,
            "lighten" => Self::Lighten,
            "overlay" => Self::Overlay,
            "difference" => Self::Difference,
            _ => return None,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Add => "Add",
            Self::Multiply => "Multiply",
            Self::Screen => "Screen",
            Self::Darken => "Darken",
            Self::Lighten => "Lighten",
            Self::Overlay => "Overlay",
            Self::Difference => "Difference",
        }
    }
}

/// The most shadows a shape draws: its own plus this many less one from
/// [`crate::Shape2d::more_shadows`].
pub const MAX_SHADOWS: usize = 4;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gradient_without_stops_runs_from_the_fill_colour_to_its_end_colour() {
        let g = ShapeGradient { kind: GradientKind::Linear, end_color: [0.0, 0.0, 1.0, 1.0], ..default() };
        let stops = g.resolved_stops([1.0, 0.0, 0.0, 1.0]);
        assert_eq!(stops, vec![GradientStop::new([1.0, 0.0, 0.0, 1.0], 0.0), GradientStop::new([0.0, 0.0, 1.0, 1.0], 1.0)]);
    }

    #[test]
    fn stops_are_sorted_and_capped() {
        let stops: Vec<GradientStop> = (0..12).rev().map(|i| GradientStop::new([1.0; 4], i as f32 / 11.0)).collect();
        let g = ShapeGradient { kind: GradientKind::Linear, stops, ..default() };
        let r = g.resolved_stops([0.0; 4]);
        assert_eq!(r.len(), MAX_GRADIENT_STOPS);
        assert!(r.windows(2).all(|w| w[0].position <= w[1].position));
    }
}
