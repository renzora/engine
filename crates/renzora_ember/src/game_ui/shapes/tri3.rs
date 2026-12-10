//! Arbitrary 3-point triangle, from three node-local vertices.
//!
//! Unlike [`TriangleShape`](super::TriangleShape) (a fixed equilateral that fills
//! the node), this takes explicit points: used by the script draw canvas for
//! `g.triangle` and, fanned, `g.poly`. Not authored or saved; the canvas inserts
//! it fresh each frame.

use bevy::prelude::*;

/// A filled triangle with three explicit vertices, in node-local pixels.
#[derive(Component, Clone, Debug)]
pub struct Tri3Shape {
    pub color: Color,
    pub a: Vec2,
    pub b: Vec2,
    pub c: Vec2,
}

impl Default for Tri3Shape {
    fn default() -> Self {
        Self {
            color: Color::WHITE,
            a: Vec2::ZERO,
            b: Vec2::new(1.0, 0.0),
            c: Vec2::new(0.0, 1.0),
        }
    }
}
