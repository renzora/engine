//! Terrains: the data and the matching rule behind autotiling.
//!
//! A [`TileTerrain`] is a named set of atlas cells ("grass") where each cell
//! records which of its eight neighbours it expects to be the same terrain.
//! Painting a terrain cell asks its neighbours what they are, builds the same
//! kind of mask, and shows the tile whose mask matches. Painting or erasing a
//! cell also re-picks its eight neighbours, which is what turns a blob of
//! painted cells into one with proper edges and corners.
//!
//! Which cells are "this terrain" is read off the tiles themselves (a tile
//! belongs to a terrain when its atlas frame is one of the terrain's cells), so
//! a painted tile carries no extra data and a hand-painted grass tile joins in
//! exactly like an autotiled one.
//!
//! Everything here is pure: the editor's painter calls it, and nothing at
//! runtime needs to, since the chosen frames are saved on the tiles.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// Neighbour bits, clockwise from north. North is world +Y, which is the top
/// of a tile in the palette.
pub const N: u8 = 1 << 0;
pub const NE: u8 = 1 << 1;
pub const E: u8 = 1 << 2;
pub const SE: u8 = 1 << 3;
pub const S: u8 = 1 << 4;
pub const SW: u8 = 1 << 5;
pub const W: u8 = 1 << 6;
pub const NW: u8 = 1 << 7;

pub const SIDES: u8 = N | E | S | W;
pub const CORNERS: u8 = NE | SE | SW | NW;

/// Each bit with its cell offset in world space (y up).
pub const DIRECTIONS: [(u8, IVec2); 8] = [
    (N, IVec2::new(0, 1)),
    (NE, IVec2::new(1, 1)),
    (E, IVec2::new(1, 0)),
    (SE, IVec2::new(1, -1)),
    (S, IVec2::new(0, -1)),
    (SW, IVec2::new(-1, -1)),
    (W, IVec2::new(-1, 0)),
    (NW, IVec2::new(-1, 1)),
];

/// A corner bit and the two sides it sits between.
const CORNER_SIDES: [(u8, u8); 4] = [(NE, N | E), (SE, S | E), (SW, S | W), (NW, N | W)];

/// Which neighbours a terrain's tiles care about.
#[derive(Reflect, Default, Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TerrainMode {
    /// All eight: sides and corners, the 47-tile "blob" layout and its smaller
    /// subsets (a 3x3 block plus inner corners is the usual one).
    #[default]
    CornersAndSides,
    /// The four sides only, the 16-tile layout. Corner bits are ignored.
    Sides,
}

impl TerrainMode {
    /// The bits of `mask` that can change which tile is shown.
    ///
    /// In corners-and-sides mode a corner only counts when both sides next to
    /// it are set: a diagonal neighbour on its own touches the tile at a single
    /// point, and every blob tileset draws that case the same as an empty
    /// corner. Without this, a cell with a lone diagonal neighbour asks for a
    /// tile no tileset has and falls back to a worse match.
    pub fn normalize(self, mask: u8) -> u8 {
        match self {
            TerrainMode::Sides => mask & SIDES,
            TerrainMode::CornersAndSides => {
                let mut out = mask & SIDES;
                for (corner, sides) in CORNER_SIDES {
                    if mask & corner != 0 && mask & sides == sides {
                        out |= corner;
                    }
                }
                out
            }
        }
    }
}

/// One atlas cell of a terrain and the neighbours it is drawn for.
#[derive(Reflect, Default, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerrainTile {
    /// Atlas cell index, row-major (`row * columns + col`), the same index
    /// `SpriteSheet::frame` holds.
    pub cell: u32,
    /// Neighbour bits ([`N`], [`NE`], ...) that are this terrain.
    pub mask: u8,
}

/// A named terrain: the tiles that draw it and how they are matched.
#[derive(Reflect, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TileTerrain {
    pub name: String,
    #[serde(default)]
    #[reflect(default)]
    pub mode: TerrainMode,
    #[serde(default)]
    #[reflect(default)]
    pub tiles: Vec<TerrainTile>,
}

impl Default for TileTerrain {
    fn default() -> Self {
        Self { name: "Terrain".to_string(), mode: TerrainMode::default(), tiles: Vec::new() }
    }
}

impl TileTerrain {
    pub fn contains(&self, cell: u32) -> bool {
        self.tiles.iter().any(|t| t.cell == cell)
    }

    pub fn mask_of(&self, cell: u32) -> Option<u8> {
        self.tiles.iter().find(|t| t.cell == cell).map(|t| t.mask)
    }

    /// Add `cell` with `mask`, or change its mask if it is already in.
    pub fn set_mask(&mut self, cell: u32, mask: u8) {
        match self.tiles.iter_mut().find(|t| t.cell == cell) {
            Some(t) => t.mask = mask,
            None => self.tiles.push(TerrainTile { cell, mask }),
        }
    }

    pub fn remove(&mut self, cell: u32) {
        self.tiles.retain(|t| t.cell != cell);
    }

    /// The tile to show at a cell whose neighbours form `wanted`.
    ///
    /// An exact match wins. Otherwise the closest tile does, where a wrong side
    /// costs more than a wrong corner: a missing side shows as a hard edge
    /// through the middle of the terrain, a missing corner as a small notch.
    /// So a set with only a 3x3 block still paints sensibly, with inner
    /// corners drawn as plain fill until their tiles are added.
    ///
    /// When several tiles fit equally well they are variants (two grass
    /// centres), and `salt` picks among them. The painter salts with the cell
    /// position, so a repaint keeps the same variant at the same place rather
    /// than reshuffling the field on every stroke.
    pub fn choose(&self, wanted: u8, salt: u64) -> Option<u32> {
        let wanted = self.mode.normalize(wanted);
        let cost = |t: &TerrainTile| {
            let diff = self.mode.normalize(t.mask) ^ wanted;
            (diff & SIDES).count_ones() * 3 + (diff & CORNERS).count_ones()
        };
        let best = self.tiles.iter().map(cost).min()?;
        let ties: Vec<u32> = self.tiles.iter().filter(|t| cost(t) == best).map(|t| t.cell).collect();
        ties.get((salt % ties.len() as u64) as usize).copied()
    }
}

/// The neighbour mask of `cell`: a bit for each neighbour `is_member` says is
/// the same terrain.
pub fn neighbour_mask(cell: IVec2, is_member: impl Fn(IVec2) -> bool) -> u8 {
    DIRECTIONS
        .iter()
        .filter(|(_, offset)| is_member(cell + *offset))
        .fold(0, |mask, (bit, _)| mask | bit)
}

/// The mask of the tile at `(dx, dy)` inside a `w x h` block of a tileset, `dy`
/// growing down as in the palette: a neighbour is set when it is also inside
/// the block. This is how a terrain is drawn in most tilesets (a 3x3 block is
/// the four outer corners, the four edges and the fill), so assigning a whole
/// block at once gets those right in one click.
pub fn block_mask(dx: u32, dy: u32, w: u32, h: u32) -> u8 {
    let (dx, dy, w, h) = (dx as i32, dy as i32, w as i32, h as i32);
    DIRECTIONS
        .iter()
        .filter(|(_, o)| {
            // World y is up and palette y is down.
            let (x, y) = (dx + o.x, dy - o.y);
            x >= 0 && x < w && y >= 0 && y < h
        })
        .fold(0, |mask, (bit, _)| mask | bit)
}

/// A stable per-cell salt for [`TileTerrain::choose`].
pub fn cell_salt(cell: IVec2) -> u64 {
    let mut x = ((cell.x as u32 as u64) << 32) | cell.y as u32 as u64;
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn three_by_three() -> TileTerrain {
        // A 3x3 block at the top-left of an atlas 10 columns wide.
        let mut t = TileTerrain::default();
        for dy in 0..3 {
            for dx in 0..3 {
                t.set_mask(dy * 10 + dx, block_mask(dx, dy, 3, 3));
            }
        }
        t
    }

    #[test]
    fn a_three_by_three_block_gets_the_standard_masks() {
        assert_eq!(block_mask(1, 1, 3, 3), 0xFF, "the middle is surrounded");
        assert_eq!(block_mask(0, 0, 3, 3), E | S | SE, "top-left corner");
        assert_eq!(block_mask(1, 0, 3, 3), E | W | S | SE | SW, "top edge");
        assert_eq!(block_mask(2, 2, 3, 3), N | W | NW, "bottom-right corner");
        assert_eq!(block_mask(0, 1, 3, 3), N | S | E | NE | SE, "left edge");
    }

    #[test]
    fn a_lone_diagonal_does_not_count() {
        let m = TerrainMode::CornersAndSides;
        assert_eq!(m.normalize(NE), 0);
        assert_eq!(m.normalize(N | NE), N);
        assert_eq!(m.normalize(N | E | NE), N | E | NE);
    }

    #[test]
    fn sides_mode_ignores_corners() {
        assert_eq!(TerrainMode::Sides.normalize(0xFF), SIDES);
    }

    #[test]
    fn the_mask_reads_neighbours_in_world_space() {
        let members: HashSet<IVec2> = [IVec2::new(0, 1), IVec2::new(1, 0)].into();
        let mask = neighbour_mask(IVec2::ZERO, |c| members.contains(&c));
        assert_eq!(mask, N | E);
    }

    #[test]
    fn an_exact_match_is_chosen() {
        let t = three_by_three();
        // Top-left corner of a filled area: neighbours east, south, south-east.
        assert_eq!(t.choose(E | S | SE, 0), Some(0));
        assert_eq!(t.choose(0xFF, 0), Some(11));
    }

    #[test]
    fn a_missing_inner_corner_falls_back_to_the_fill() {
        // Everything but the north-east: a 3x3 set has no inner corner tile,
        // and drawing the fill is closer than any edge.
        let t = three_by_three();
        assert_eq!(t.choose(0xFF & !NE, 0), Some(11));
    }

    #[test]
    fn a_wrong_side_costs_more_than_a_wrong_corner() {
        let mut t = TileTerrain::default();
        t.set_mask(1, N | E | S | W); // right sides, no corners
        t.set_mask(2, 0xFF & !W); // one side wrong
        assert_eq!(t.choose(0xFF, 0), Some(1));
    }

    #[test]
    fn variants_are_picked_by_salt_and_stay_put() {
        let mut t = TileTerrain::default();
        t.set_mask(4, 0xFF);
        t.set_mask(5, 0xFF);
        let a = t.choose(0xFF, cell_salt(IVec2::new(3, 7)));
        assert_eq!(a, t.choose(0xFF, cell_salt(IVec2::new(3, 7))));
        let seen: HashSet<Option<u32>> = (0..32).map(|x| t.choose(0xFF, cell_salt(IVec2::new(x, 0)))).collect();
        assert_eq!(seen.len(), 2, "both variants show up across a row");
    }

    #[test]
    fn an_empty_terrain_chooses_nothing() {
        assert_eq!(TileTerrain::default().choose(0xFF, 0), None);
    }

    #[test]
    fn set_mask_replaces_rather_than_duplicates() {
        let mut t = TileTerrain::default();
        t.set_mask(3, N);
        t.set_mask(3, S);
        assert_eq!(t.tiles.len(), 1);
        assert_eq!(t.mask_of(3), Some(S));
        t.remove(3);
        assert!(!t.contains(3));
    }
}
