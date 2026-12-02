//! 2D grid maths shared by the tilemap, the 2D viewport grid and snapping, and
//! scripts: which cell a point is in, where a cell is, and what a region of
//! cells looks like, for square and isometric (diamond) grids.
//!
//! It lives in the contract because three places need the same answer. The
//! tilemap paints cells, the viewport draws and snaps to a grid, and a game
//! script turns a mouse position into a tile. Each used to carry its own
//! `floor(p / size)`, which is right for a square grid only, so the first
//! isometric pack anyone tried had nowhere to go.
//!
//! An isometric grid here is the square grid turned 45 degrees and squashed to
//! the cell's height. Cell `x` runs right and up the screen, cell `y` left and
//! up, and corner `(a, b)` of the lattice sits at
//! `((a - b) * w / 2, (a + b) * h / 2)`. Keeping that relationship means every
//! algorithm that works in cell space (flood fill, rectangle fill, lines,
//! autotiling neighbours, merging colliders) works unchanged on either shape;
//! only the step between cells and positions differs.
//!
//! Lower on screen is nearer the viewer in both shapes, so a cell with a
//! smaller `x + y` draws in front of one with a larger, which is exactly what
//! sorting by height (`YSort`) already does.
//!
//! A hexagonal grid uses axial cells: `x` steps one hex to the right (pointy
//! top) or up-right (flat top), `y` one row up. Cell centres are still a
//! straight-line function of the cell, so [`TileGrid::corner`] and
//! [`TileGrid::to_cell_space`] keep working as a lattice (moving a block of
//! tiles by a cell offset, for one), but a hexagon is not a parallelogram:
//! hit testing rounds to the nearest hex, a cell has six neighbours, and a
//! block's outline is traced cell by cell ([`TileGrid::region_edges`]).
//!
//! `no_run`: compiled, never run, since a doctest built with the workspace's
//! `prefer-dynamic` cannot find the shared std at run time. The unit test
//! `every_cell_centre_maps_back_to_its_cell` makes the same check.
//!
//! ```no_run
//! use bevy::prelude::*;
//! use renzora_scene_api::grid::TileGrid;
//!
//! let grid = TileGrid::isometric(32.0, 16.0);
//! let cell = grid.cell_at(Vec2::new(5.0, 9.0));
//! assert_eq!(grid.cell_at(grid.cell_center(cell)), cell);
//! ```

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// The shape of a 2D grid's cells.
#[derive(Reflect, Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[reflect(Default, Serialize, Deserialize)]
pub enum GridShape {
    /// Axis-aligned rectangles.
    #[default]
    Square,
    /// Diamonds: the square grid turned 45 degrees and squashed to the cell
    /// height (2:1 for classic pixel-art isometric).
    Isometric,
    /// Hexagons with a point at the top, in horizontal rows, each row shifted
    /// half a hex from the one below.
    HexPointy,
    /// Hexagons with a flat top, in vertical columns, each column shifted half
    /// a hex from the one beside it.
    HexFlat,
}

impl GridShape {
    /// Whether cells are hexagons.
    pub fn is_hex(self) -> bool {
        matches!(self, Self::HexPointy | Self::HexFlat)
    }

    /// A cell's height when only its width is given: square cells, 2:1
    /// diamonds, and regular hexagons.
    pub fn default_height(self, width: f32) -> f32 {
        match self {
            Self::Square => width,
            Self::Isometric => width * 0.5,
            Self::HexPointy => width * 2.0 / 3f32.sqrt(),
            Self::HexFlat => width * 3f32.sqrt() / 2.0,
        }
    }
}

/// Pointy-top hexagon corners around its centre, as fractions of the cell's
/// width and height, going anticlockwise from the top. Edge `k` runs from
/// corner `k` to `k + 1` and is shared with the neighbour at
/// [`POINTY_EDGE_NEIGHBOUR`]`[k]`.
const POINTY_CORNERS: [Vec2; 6] = [
    Vec2::new(0.0, 0.5),
    Vec2::new(-0.5, 0.25),
    Vec2::new(-0.5, -0.25),
    Vec2::new(0.0, -0.5),
    Vec2::new(0.5, -0.25),
    Vec2::new(0.5, 0.25),
];
const POINTY_EDGE_NEIGHBOUR: [IVec2; 6] =
    [IVec2::new(-1, 1), IVec2::new(-1, 0), IVec2::new(0, -1), IVec2::new(1, -1), IVec2::new(1, 0), IVec2::new(0, 1)];

/// Flat-top hexagon corners, anticlockwise from the right-hand point.
const FLAT_CORNERS: [Vec2; 6] = [
    Vec2::new(0.5, 0.0),
    Vec2::new(0.25, 0.5),
    Vec2::new(-0.25, 0.5),
    Vec2::new(-0.5, 0.0),
    Vec2::new(-0.25, -0.5),
    Vec2::new(0.25, -0.5),
];
const FLAT_EDGE_NEIGHBOUR: [IVec2; 6] =
    [IVec2::new(1, 0), IVec2::new(0, 1), IVec2::new(-1, 1), IVec2::new(-1, 0), IVec2::new(0, -1), IVec2::new(1, -1)];

/// The four cells sharing an edge with a square or diamond cell.
const SQUARE_NEIGHBOURS: [IVec2; 4] = [IVec2::X, IVec2::NEG_X, IVec2::Y, IVec2::NEG_Y];

/// A 2D grid: its shape and the size of one cell.
///
/// For a square grid `cell` is the cell's width and height, and cell `c`
/// covers `c * cell .. (c + 1) * cell`, the tilemap's long-standing layout.
/// For an isometric grid `cell.x` is the diamond's width and `cell.y` its
/// height, and for a hexagonal one the width and height of one hexagon, point
/// to point or flat to flat. All positions are local to whatever the grid
/// belongs to (a tilemap entity, or the world for the viewport grid).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileGrid {
    pub shape: GridShape,
    pub cell: Vec2,
}

impl TileGrid {
    /// A square grid of `size` by `size` cells.
    pub fn square(size: f32) -> Self {
        Self { shape: GridShape::Square, cell: Vec2::splat(size) }
    }

    /// An isometric grid of diamonds `width` wide and `height` tall.
    pub fn isometric(width: f32, height: f32) -> Self {
        Self { shape: GridShape::Isometric, cell: Vec2::new(width, height) }
    }

    /// A grid of `shape` with cells `width` wide and `height` tall, or the
    /// shape's usual height ([`GridShape::default_height`]) when `height` is 0.
    pub fn new(shape: GridShape, width: f32, height: f32) -> Self {
        let height = if height > 0.0 { height } else { shape.default_height(width) };
        Self { shape, cell: Vec2::new(width, height) }
    }

    /// Whether the grid can place anything: a zero or negative cell size would
    /// divide by zero in [`Self::cell_at`].
    pub fn is_valid(&self) -> bool {
        self.cell.x > 0.0 && self.cell.y > 0.0 && self.cell.is_finite()
    }

    /// Where one step along each cell axis moves a hex grid's cell centres.
    fn hex_axes(&self) -> (Vec2, Vec2) {
        let (w, h) = (self.cell.x, self.cell.y);
        match self.shape {
            GridShape::HexFlat => (Vec2::new(0.75 * w, 0.5 * h), Vec2::new(0.0, h)),
            _ => (Vec2::new(w, 0.0), Vec2::new(0.5 * w, 0.75 * h)),
        }
    }

    /// Where lattice point zero sits on a hex grid: placed so cell (0, 0)
    /// stands on the origin, as a diamond grid's does.
    fn hex_origin(&self) -> Vec2 {
        let (q, r) = self.hex_axes();
        Vec2::new(0.0, self.cell.y * 0.5) - (q + r) * 0.5
    }

    /// The position of a lattice point, in cell units. Whole numbers are cell
    /// corners; `c + 0.5` is the centre of cell `c`. On a hex grid the whole
    /// numbers are not hexagon corners, but the map is still straight, so a
    /// difference of two lattice points is how far a cell offset moves things.
    pub fn corner(&self, c: Vec2) -> Vec2 {
        match self.shape {
            GridShape::Square => c * self.cell,
            GridShape::Isometric => {
                Vec2::new((c.x - c.y) * self.cell.x * 0.5, (c.x + c.y) * self.cell.y * 0.5)
            }
            GridShape::HexPointy | GridShape::HexFlat => {
                let (q, r) = self.hex_axes();
                self.hex_origin() + q * c.x + r * c.y
            }
        }
    }

    /// The inverse of [`Self::corner`]: a position in fractional cell units.
    pub fn to_cell_space(&self, p: Vec2) -> Vec2 {
        if !self.is_valid() {
            return Vec2::ZERO;
        }
        match self.shape {
            GridShape::Square => p / self.cell,
            GridShape::Isometric => {
                let u = p.x / (self.cell.x * 0.5);
                let v = p.y / (self.cell.y * 0.5);
                Vec2::new((v + u) * 0.5, (v - u) * 0.5)
            }
            GridShape::HexPointy | GridShape::HexFlat => {
                let (q, r) = self.hex_axes();
                let d = p - self.hex_origin();
                let det = q.perp_dot(r);
                Vec2::new(d.perp_dot(r) / det, q.perp_dot(d) / det)
            }
        }
    }

    /// The centre of a cell.
    pub fn cell_center(&self, cell: IVec2) -> Vec2 {
        self.corner(cell.as_vec2() + Vec2::splat(0.5))
    }

    /// The cell a position falls in. For an isometric grid this is the diamond
    /// the point is inside, not the bounding box around it, and for a hex grid
    /// the hexagon.
    pub fn cell_at(&self, p: Vec2) -> IVec2 {
        let c = self.to_cell_space(p);
        if !self.shape.is_hex() {
            return c.floor().as_ivec2();
        }
        // Round in cube coordinates (x + y + z = 0): the hexagon a point is in
        // is the nearest cube point, which plain rounding of the two axial
        // numbers gets wrong near three of the six edges.
        let (x, z) = (c.x - 0.5, c.y - 0.5);
        let y = -x - z;
        let (mut rx, ry, mut rz) = (x.round(), y.round(), z.round());
        let (dx, dy, dz) = ((rx - x).abs(), (ry - y).abs(), (rz - z).abs());
        if dx > dy && dx > dz {
            rx = -ry - rz;
        } else if dz >= dy {
            rz = -rx - ry;
        }
        IVec2::new(rx as i32, rz as i32)
    }

    /// The lowest point of a cell on screen, where a sprite standing on it
    /// rests: the bottom vertex of a diamond or pointy hexagon, the middle of a
    /// square's or flat hexagon's bottom edge.
    pub fn cell_bottom(&self, cell: IVec2) -> Vec2 {
        match self.shape {
            GridShape::Square => {
                let c = self.cell_center(cell);
                Vec2::new(c.x, cell.y as f32 * self.cell.y)
            }
            GridShape::Isometric => self.corner(cell.as_vec2()),
            GridShape::HexPointy | GridShape::HexFlat => self.cell_center(cell) - Vec2::new(0.0, self.cell.y * 0.5),
        }
    }

    /// The corners of one cell, going round it anticlockwise: four for a
    /// square or diamond, six for a hexagon.
    pub fn cell_polygon(&self, cell: IVec2) -> Vec<Vec2> {
        match self.shape {
            GridShape::Square | GridShape::Isometric => self.cell_outline(cell, cell).to_vec(),
            GridShape::HexPointy | GridShape::HexFlat => {
                let c = self.cell_center(cell);
                self.hex_corners().iter().map(|k| c + *k * self.cell).collect()
            }
        }
    }

    fn hex_corners(&self) -> &'static [Vec2; 6] {
        if self.shape == GridShape::HexFlat { &FLAT_CORNERS } else { &POINTY_CORNERS }
    }

    /// The cells sharing an edge with `cell`: four, or six on a hex grid. A
    /// flood fill stepping through these reaches every cell a person would
    /// call connected.
    pub fn neighbours(&self, cell: IVec2) -> Vec<IVec2> {
        let dirs: &[IVec2] = match self.shape {
            GridShape::Square | GridShape::Isometric => &SQUARE_NEIGHBOURS,
            GridShape::HexPointy => &POINTY_EDGE_NEIGHBOUR,
            GridShape::HexFlat => &FLAT_EDGE_NEIGHBOUR,
        };
        dirs.iter().map(|d| cell + *d).collect()
    }

    /// The outline of the block of cells from `min` to `max` (both included),
    /// as line segments. Four sides for a square or diamond grid; on a hex
    /// grid the stepped edge of the block, traced cell by cell, since a block
    /// of hexagons has no straight sides.
    pub fn region_edges(&self, min: IVec2, max: IVec2) -> Vec<[Vec2; 2]> {
        if !self.shape.is_hex() {
            let p = self.cell_outline(min, max);
            return (0..4).map(|i| [p[i], p[(i + 1) % 4]]).collect();
        }
        let (lo, hi) = (min.min(max), min.max(max));
        let inside = |c: IVec2| c.cmpge(lo).all() && c.cmple(hi).all();
        let across = if self.shape == GridShape::HexFlat { &FLAT_EDGE_NEIGHBOUR } else { &POINTY_EDGE_NEIGHBOUR };
        let mut edges = Vec::new();
        for y in lo.y..=hi.y {
            for x in lo.x..=hi.x {
                let cell = IVec2::new(x, y);
                // Only cells on the block's rim can have an outside edge.
                if x != lo.x && x != hi.x && y != lo.y && y != hi.y {
                    continue;
                }
                let p = self.cell_polygon(cell);
                for (k, d) in across.iter().enumerate() {
                    if !inside(cell + *d) {
                        edges.push([p[k], p[(k + 1) % 6]]);
                    }
                }
            }
        }
        edges
    }

    /// The edges to draw for a grid covering every cell in `min..=max`, each
    /// shared edge once, so a grid of faint lines does not draw darker where
    /// two cells meet. Each cell owns the three edges on one side of it; the
    /// other three belong to its neighbours.
    pub fn grid_edges(&self, min: IVec2, max: IVec2) -> Vec<[Vec2; 2]> {
        let mut edges = Vec::new();
        for y in min.y..=max.y {
            for x in min.x..=max.x {
                let p = self.cell_polygon(IVec2::new(x, y));
                let n = p.len();
                for k in 0..n / 2 {
                    edges.push([p[k], p[(k + 1) % n]]);
                }
            }
        }
        edges
    }

    /// The outline of the block of cells from `min` to `max` (both included),
    /// as four points going round it. A rectangle for a square grid, a
    /// diamond-shaped parallelogram for an isometric one.
    pub fn cell_outline(&self, min: IVec2, max: IVec2) -> [Vec2; 4] {
        let (lo, hi) = (min.min(max).as_vec2(), (min.max(max) + IVec2::ONE).as_vec2());
        [
            self.corner(lo),
            self.corner(Vec2::new(hi.x, lo.y)),
            self.corner(hi),
            self.corner(Vec2::new(lo.x, hi.y)),
        ]
    }

    /// The nearest lattice point to `p`: the nearest cell corner, or with
    /// `half_steps` the nearest point on the half-cell lattice (corners, cell
    /// centres and edge midpoints), which is what a prop dragged across a
    /// diamond grid wants to land on.
    ///
    /// A hex grid snaps to the centre of the hexagon under `p`, or with
    /// `half_steps` to whichever is nearest of that centre and its six corners:
    /// halfway between two hex centres is the middle of an edge, which nothing
    /// is drawn to stand on.
    pub fn snap(&self, p: Vec2, half_steps: bool) -> Vec2 {
        if !self.is_valid() {
            return p;
        }
        if self.shape.is_hex() {
            let cell = self.cell_at(p);
            let centre = self.cell_center(cell);
            if !half_steps {
                return centre;
            }
            return self
                .cell_polygon(cell)
                .into_iter()
                .chain(std::iter::once(centre))
                .min_by(|a, b| a.distance_squared(p).total_cmp(&b.distance_squared(p)))
                .unwrap_or(centre);
        }
        let step = if half_steps { 0.5 } else { 1.0 };
        let c = self.to_cell_space(p);
        self.corner((c / step).round() * step)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec2, b: Vec2) -> bool {
        a.distance(b) < 1e-3
    }

    /// The square grid must keep the tilemap's original layout exactly, or
    /// every tile in every saved scene shifts when it is repainted.
    #[test]
    fn a_square_grid_keeps_the_original_tile_layout() {
        let g = TileGrid::square(16.0);
        for cell in [IVec2::new(0, 0), IVec2::new(3, -2), IVec2::new(-7, 5)] {
            let old = Vec2::new(cell.x as f32 * 16.0 + 8.0, cell.y as f32 * 16.0 + 8.0);
            assert_eq!(g.cell_center(cell), old);
        }
        assert_eq!(g.cell_at(Vec2::new(17.0, -0.5)), IVec2::new(1, -1));
    }

    #[test]
    fn every_cell_centre_maps_back_to_its_cell() {
        for g in [TileGrid::square(16.0), TileGrid::isometric(32.0, 16.0), TileGrid::isometric(64.0, 40.0)] {
            for x in -6..6 {
                for y in -6..6 {
                    let c = IVec2::new(x, y);
                    assert_eq!(g.cell_at(g.cell_center(c)), c, "{g:?} cell {c}");
                }
            }
        }
    }

    /// The hit test is the diamond, not its bounding box: a point just inside
    /// each corner of the box but outside the diamond belongs to a neighbour.
    #[test]
    fn isometric_hit_testing_follows_the_diamond_edges() {
        let g = TileGrid::isometric(32.0, 16.0);
        let c = g.cell_center(IVec2::ZERO);
        assert_eq!(c, Vec2::new(0.0, 8.0));
        // Just inside each of the four vertices.
        for p in [Vec2::new(0.0, 0.5), Vec2::new(15.0, 8.0), Vec2::new(0.0, 15.5), Vec2::new(-15.0, 8.0)] {
            assert_eq!(g.cell_at(p), IVec2::ZERO, "{p}");
        }
        // The corners of the bounding box lie in the four neighbours.
        assert_eq!(g.cell_at(Vec2::new(15.0, 1.0)), IVec2::new(0, -1));
        assert_eq!(g.cell_at(Vec2::new(15.0, 15.0)), IVec2::new(1, 0));
        assert_eq!(g.cell_at(Vec2::new(-15.0, 15.0)), IVec2::new(0, 1));
        assert_eq!(g.cell_at(Vec2::new(-15.0, 1.0)), IVec2::new(-1, 0));
    }

    #[test]
    fn isometric_axes_run_up_the_screen() {
        let g = TileGrid::isometric(32.0, 16.0);
        let o = g.cell_center(IVec2::ZERO);
        assert!(close(g.cell_center(IVec2::X) - o, Vec2::new(16.0, 8.0)));
        assert!(close(g.cell_center(IVec2::Y) - o, Vec2::new(-16.0, 8.0)));
    }

    #[test]
    fn a_cells_bottom_is_its_lowest_point() {
        let iso = TileGrid::isometric(32.0, 16.0);
        let cell = IVec2::new(2, 3);
        let bottom = iso.cell_bottom(cell);
        for p in iso.cell_outline(cell, cell) {
            assert!(p.y >= bottom.y - 1e-4);
        }
        assert_eq!(TileGrid::square(16.0).cell_bottom(IVec2::new(1, 1)), Vec2::new(24.0, 16.0));
    }

    #[test]
    fn an_outline_covers_the_whole_block_whichever_way_round_it_is_given() {
        let g = TileGrid::square(10.0);
        let a = g.cell_outline(IVec2::new(2, 1), IVec2::new(0, 0));
        assert_eq!(a, [Vec2::new(0.0, 0.0), Vec2::new(30.0, 0.0), Vec2::new(30.0, 20.0), Vec2::new(0.0, 20.0)]);
        let iso = TileGrid::isometric(32.0, 16.0);
        let o = iso.cell_outline(IVec2::ZERO, IVec2::ZERO);
        assert_eq!(o, [Vec2::new(0.0, 0.0), Vec2::new(16.0, 8.0), Vec2::new(0.0, 16.0), Vec2::new(-16.0, 8.0)]);
    }

    #[test]
    fn half_step_snapping_reaches_cell_centres() {
        let g = TileGrid::isometric(32.0, 16.0);
        let centre = g.cell_center(IVec2::new(4, -1));
        assert!(close(g.snap(centre + Vec2::new(1.5, -1.0), true), centre));
        // Whole steps land on a corner instead.
        let snapped = g.snap(centre, false);
        assert!(g.to_cell_space(snapped).fract_gl().length() < 1e-4);
    }

    fn hex_grids() -> [TileGrid; 4] {
        [
            TileGrid::new(GridShape::HexPointy, 32.0, 0.0),
            TileGrid::new(GridShape::HexFlat, 32.0, 0.0),
            // Pixel-art hexes are rarely regular.
            TileGrid::new(GridShape::HexPointy, 32.0, 32.0),
            TileGrid::new(GridShape::HexFlat, 32.0, 28.0),
        ]
    }

    #[test]
    fn every_hex_centre_and_its_inside_map_back_to_its_cell() {
        for g in hex_grids() {
            for x in -5..5 {
                for y in -5..5 {
                    let c = IVec2::new(x, y);
                    let centre = g.cell_center(c);
                    assert_eq!(g.cell_at(centre), c, "{g:?} cell {c}");
                    // Just inside every corner: the hexagon, not its box.
                    for k in g.cell_polygon(c) {
                        assert_eq!(g.cell_at(centre + (k - centre) * 0.95), c, "{g:?} cell {c} corner {k}");
                    }
                }
            }
        }
    }

    /// Just outside each edge is the neighbour the edge is shared with, which
    /// is what makes region outlines and flood fills agree with what is drawn.
    #[test]
    fn each_hex_edge_faces_its_listed_neighbour() {
        for g in hex_grids() {
            let c = IVec2::new(2, -1);
            let centre = g.cell_center(c);
            let p = g.cell_polygon(c);
            let across = if g.shape == GridShape::HexFlat { FLAT_EDGE_NEIGHBOUR } else { POINTY_EDGE_NEIGHBOUR };
            for k in 0..6 {
                let mid = (p[k] + p[(k + 1) % 6]) * 0.5;
                let outside = mid + (mid - centre) * 0.1;
                assert_eq!(g.cell_at(outside), c + across[k], "{g:?} edge {k}");
            }
            assert_eq!(g.neighbours(c).len(), 6);
        }
    }

    #[test]
    fn a_hex_cell_stands_on_the_origin_and_tiles_without_gaps() {
        for g in hex_grids() {
            assert!(close(g.cell_bottom(IVec2::ZERO), Vec2::ZERO), "{g:?}");
            // Neighbouring hexagons share two corners exactly.
            let a = g.cell_polygon(IVec2::ZERO);
            for n in g.neighbours(IVec2::ZERO) {
                let b = g.cell_polygon(n);
                let shared = a.iter().filter(|p| b.iter().any(|q| close(**p, *q))).count();
                assert_eq!(shared, 2, "{g:?} neighbour {n}");
            }
        }
    }

    #[test]
    fn a_single_hex_outline_is_its_six_sides() {
        let g = TileGrid::new(GridShape::HexPointy, 32.0, 0.0);
        assert_eq!(g.region_edges(IVec2::ONE, IVec2::ONE).len(), 6);
        // Two side by side share one edge, which is not on the outline.
        assert_eq!(g.region_edges(IVec2::ZERO, IVec2::new(1, 0)).len(), 10);
        // A square block's outline is still its four sides.
        assert_eq!(TileGrid::square(16.0).region_edges(IVec2::ZERO, IVec2::new(3, 2)).len(), 4);
    }

    #[test]
    fn hex_snapping_lands_on_a_centre_or_a_corner() {
        let g = TileGrid::new(GridShape::HexFlat, 32.0, 0.0);
        let c = g.cell_center(IVec2::new(1, 2));
        assert!(close(g.snap(c + Vec2::new(3.0, -2.0), false), c));
        let corner = g.cell_polygon(IVec2::new(1, 2))[1];
        assert!(close(g.snap(corner + Vec2::new(-0.5, -0.5), true), corner));
    }

    /// A grid with no size must not divide by zero and hand NaN positions to
    /// whatever asked.
    #[test]
    fn a_degenerate_grid_does_not_produce_nan() {
        let g = TileGrid::isometric(0.0, 16.0);
        assert!(!g.is_valid());
        assert_eq!(g.cell_at(Vec2::new(3.0, 4.0)), IVec2::ZERO);
        assert_eq!(g.snap(Vec2::new(3.0, 4.0), true), Vec2::new(3.0, 4.0));
    }
}
