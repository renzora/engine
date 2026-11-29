//! Collision shapes for single tiles: a whole cell, a half of one, or a slope,
//! and whether the tile is a one-way platform.
//!
//! A solid tile (one in `TilemapLayer::solid_tiles`) collides as a full cell
//! unless `TilemapLayer::tile_collisions` gives it another shape. Shapes are
//! in the tile's own cell, so a tile painted turned or mirrored gets its shape
//! turned or mirrored with it; [`TileShape::transformed`] maps the result back
//! onto the preset it becomes, which is always another preset.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// The part of its cell a solid tile collides with. Slopes are named for the
/// way the solid side rises: `SlopeUpRight` is solid along the bottom and the
/// right, a floor ramp climbing to the right.
#[derive(Reflect, Default, Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TileShape {
    #[default]
    Full,
    TopHalf,
    BottomHalf,
    LeftHalf,
    RightHalf,
    SlopeUpRight,
    SlopeUpLeft,
    CeilingSlopeRight,
    CeilingSlopeLeft,
}

/// How runs of the same shape may be joined into one collider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Merge {
    /// Blocks of any size: a full cell.
    Rectangles,
    /// Along a row: a top or bottom half.
    Rows,
    /// Down a column: a left or right half.
    Columns,
    /// One collider per tile: a slope.
    Single,
}

impl TileShape {
    pub const ALL: [TileShape; 9] = [
        TileShape::Full,
        TileShape::TopHalf,
        TileShape::BottomHalf,
        TileShape::LeftHalf,
        TileShape::RightHalf,
        TileShape::SlopeUpRight,
        TileShape::SlopeUpLeft,
        TileShape::CeilingSlopeRight,
        TileShape::CeilingSlopeLeft,
    ];

    pub fn label(self) -> &'static str {
        match self {
            TileShape::Full => "Full",
            TileShape::TopHalf => "Top half",
            TileShape::BottomHalf => "Bottom half",
            TileShape::LeftHalf => "Left half",
            TileShape::RightHalf => "Right half",
            TileShape::SlopeUpRight => "Slope up right",
            TileShape::SlopeUpLeft => "Slope up left",
            TileShape::CeilingSlopeRight => "Ceiling slope right",
            TileShape::CeilingSlopeLeft => "Ceiling slope left",
        }
    }

    /// The shape's outline in its cell, 0 to 1 on each axis with y up,
    /// counter-clockwise.
    pub fn outline(self) -> Vec<Vec2> {
        let r = |x0: f32, y0: f32, x1: f32, y1: f32| {
            vec![Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]
        };
        match self {
            TileShape::Full => r(0.0, 0.0, 1.0, 1.0),
            TileShape::TopHalf => r(0.0, 0.5, 1.0, 1.0),
            TileShape::BottomHalf => r(0.0, 0.0, 1.0, 0.5),
            TileShape::LeftHalf => r(0.0, 0.0, 0.5, 1.0),
            TileShape::RightHalf => r(0.5, 0.0, 1.0, 1.0),
            TileShape::SlopeUpRight => vec![Vec2::ZERO, Vec2::X, Vec2::ONE],
            TileShape::SlopeUpLeft => vec![Vec2::ZERO, Vec2::X, Vec2::Y],
            TileShape::CeilingSlopeRight => vec![Vec2::X, Vec2::ONE, Vec2::Y],
            TileShape::CeilingSlopeLeft => vec![Vec2::ZERO, Vec2::ONE, Vec2::Y],
        }
    }

    /// The rectangle a rectangular shape covers in its cell, min and max.
    pub fn rect(self) -> Option<(Vec2, Vec2)> {
        (self.merge() != Merge::Single).then(|| {
            let o = self.outline();
            (o[0], o[2])
        })
    }

    pub fn merge(self) -> Merge {
        match self {
            TileShape::Full => Merge::Rectangles,
            TileShape::TopHalf | TileShape::BottomHalf => Merge::Rows,
            TileShape::LeftHalf | TileShape::RightHalf => Merge::Columns,
            _ => Merge::Single,
        }
    }

    /// The shape a tile shows once mirrored and then turned clockwise by
    /// `quarter_turns`, the order a painted tile applies them in.
    pub fn transformed(self, flip_x: bool, flip_y: bool, quarter_turns: u8) -> TileShape {
        if self == TileShape::Full {
            return self;
        }
        let map = |p: Vec2| {
            let mut q = p - Vec2::splat(0.5);
            if flip_x {
                q.x = -q.x;
            }
            if flip_y {
                q.y = -q.y;
            }
            for _ in 0..quarter_turns % 4 {
                // A clockwise quarter turn with y up.
                q = Vec2::new(q.y, -q.x);
            }
            q + Vec2::splat(0.5)
        };
        let moved: Vec<Vec2> = self.outline().into_iter().map(map).collect();
        let same = |a: &[Vec2], b: &[Vec2]| {
            a.len() == b.len() && a.iter().all(|p| b.iter().any(|q| p.distance(*q) < 1e-4))
        };
        TileShape::ALL.into_iter().find(|s| same(&s.outline(), &moved)).unwrap_or(self)
    }
}

/// A solid tile's shape, when it is not a plain full cell.
#[derive(Reflect, Default, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TileCollision {
    /// Atlas cell index, as in `solid_tiles`.
    pub cell: u32,
    #[serde(default)]
    #[reflect(default)]
    pub shape: TileShape,
    /// Stood on from above and passed through from below and the sides.
    #[serde(default)]
    #[reflect(default)]
    pub one_way: bool,
}

/// The clockwise quarter turns in a tile's rotation, as the brush paints them.
pub fn quarter_turns(rotation: Quat) -> u8 {
    let angle = rotation.to_euler(EulerRot::ZYX).0;
    ((-angle / std::f32::consts::FRAC_PI_2).round() as i32).rem_euclid(4) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirroring_a_slope_gives_the_other_slope() {
        assert_eq!(TileShape::SlopeUpRight.transformed(true, false, 0), TileShape::SlopeUpLeft);
        assert_eq!(TileShape::SlopeUpRight.transformed(false, true, 0), TileShape::CeilingSlopeRight);
        assert_eq!(TileShape::TopHalf.transformed(false, true, 0), TileShape::BottomHalf);
    }

    #[test]
    fn turning_a_half_moves_it_round_the_cell() {
        // A top half turned clockwise once is on the right.
        assert_eq!(TileShape::TopHalf.transformed(false, false, 1), TileShape::RightHalf);
        assert_eq!(TileShape::TopHalf.transformed(false, false, 2), TileShape::BottomHalf);
        assert_eq!(TileShape::TopHalf.transformed(false, false, 4), TileShape::TopHalf);
    }

    #[test]
    fn every_preset_maps_onto_a_preset() {
        for shape in TileShape::ALL {
            for turns in 0..4 {
                for (fx, fy) in [(false, false), (true, false), (false, true), (true, true)] {
                    let t = shape.transformed(fx, fy, turns);
                    assert_eq!(t.outline().len(), shape.outline().len(), "{shape:?} became {t:?}");
                }
            }
        }
    }

    #[test]
    fn the_brush_turn_reads_back_from_the_rotation() {
        for turns in 0..4u8 {
            let rot = Quat::from_rotation_z(-f32::from(turns) * std::f32::consts::FRAC_PI_2);
            assert_eq!(quarter_turns(rot), turns);
        }
    }

    #[test]
    fn halves_merge_along_their_long_side() {
        assert_eq!(TileShape::TopHalf.merge(), Merge::Rows);
        assert_eq!(TileShape::LeftHalf.merge(), Merge::Columns);
        assert_eq!(TileShape::SlopeUpLeft.merge(), Merge::Single);
        assert_eq!(TileShape::TopHalf.rect(), Some((Vec2::new(0.0, 0.5), Vec2::ONE)));
    }
}
