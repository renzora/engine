//! Where a tile image stands on its cell, read from the image itself.
//!
//! Isometric and hex packs draw each floor as a slab whose bottom tip sits
//! somewhere above the image's bottom edge, and each wall as a panel centred
//! in its image. The tilemap stands every image's bottom edge on its cell, so
//! without a correction floors float above the grid and walls straddle two
//! cells. A folder drop reads both corrections from the pixels, so a pack
//! lines up with the grid without anyone finding offsets by eye.

use bevy::prelude::*;

/// Where a tile image stands on its cell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum TileFooting {
    /// The image spans the cell's full width (a diamond or hexagon slab).
    /// `lift` is how many pixels above the image's bottom edge the slab's
    /// bottom tip is: the ground line every image in the pack is drawn to.
    Floor { lift: u32 },
    /// A wall panel, drawn centred in its image along one isometric slope.
    /// `slide` (x right, y up) moves it along that slope until its face runs
    /// the length of the cell's front edge on that side: the front-right edge
    /// for a panel rising to the right, the front-left one otherwise. Its
    /// height above the edge is left as drawn, which puts the panel's foot on
    /// the floors' top face.
    Wall { slide: Vec2 },
}

/// The ground line most of a folder's floors share, in pixels above the
/// image bottom, or `None` when the folder has no floors. The most common
/// answer, so one odd floor in a pack does not move every tile.
pub(crate) fn most_common_floor_lift(footings: &[Option<TileFooting>]) -> Option<u32> {
    let mut counts: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
    for footing in footings {
        if let Some(TileFooting::Floor { lift }) = footing {
            *counts.entry(*lift).or_default() += 1;
        }
    }
    counts.into_iter().max_by_key(|(lift, n)| (*n, std::cmp::Reverse(*lift))).map(|(lift, _)| lift)
}

/// Decode a PNG and read its [`TileFooting`]; `None` for anything that is not
/// a PNG, or a PNG that is neither a floor nor a wall.
pub(crate) fn read_tile_footing(path: &std::path::Path) -> Option<TileFooting> {
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let image = Image::from_buffer(
        &bytes,
        bevy::image::ImageType::Extension("png"),
        bevy::image::CompressedImageFormats::NONE,
        true,
        bevy::image::ImageSampler::Default,
        bevy::asset::RenderAssetUsages::MAIN_WORLD,
    )
    .ok()?;
    tile_footing(image.width(), image.height(), |x, y| {
        image.get_color_at(x, y).is_ok_and(|c| c.alpha() > 0.5)
    })
}

/// The footing of a `w` by `h` image whose pixel (x, y) (y down) is opaque
/// when `opaque` says so.
///
/// Both kinds are told apart by the image's bottom contour, the lowest opaque
/// pixel of each column. A floor is opaque at both side edges and the middle
/// column. A wall's contour is a straight line at the isometric slope (about
/// one pixel down per two across) over its middle half; the face is the run
/// of columns on that line, which leaves out the end cap that shows the
/// wall's thickness, so the face and not the cap is what lines up with the
/// cell edge.
pub(crate) fn tile_footing(w: u32, h: u32, opaque: impl Fn(u32, u32) -> bool) -> Option<TileFooting> {
    if w < 8 || h == 0 {
        return None;
    }
    let lowest: Vec<Option<u32>> = (0..w).map(|x| (0..h).rev().find(|&y| opaque(x, y))).collect();
    if lowest[0].is_some() && lowest[(w - 1) as usize].is_some() {
        return lowest[(w / 2) as usize].map(|y| TileFooting::Floor { lift: h - 1 - y });
    }

    let x0 = lowest.iter().position(Option::is_some)? as u32;
    let x1 = lowest.iter().rposition(Option::is_some)? as u32;
    let span = x1 - x0 + 1;
    if span < 8 {
        return None;
    }
    // Least squares over the middle half, clear of both end caps.
    let samples: Vec<(f32, f32)> = (x0 + span / 4..=x1 - span / 4)
        .filter_map(|x| lowest[x as usize].map(|y| (x as f32, y as f32)))
        .collect();
    let n = samples.len() as f32;
    if n < 4.0 {
        return None;
    }
    let mean_x = samples.iter().map(|s| s.0).sum::<f32>() / n;
    let mean_y = samples.iter().map(|s| s.1).sum::<f32>() / n;
    let sxx: f32 = samples.iter().map(|s| (s.0 - mean_x).powi(2)).sum();
    let sxy: f32 = samples.iter().map(|s| (s.0 - mean_x) * (s.1 - mean_y)).sum();
    let slope = sxy / sxx;
    if !(0.35..=0.65).contains(&slope.abs()) {
        return None;
    }
    let on_line = |x: u32| {
        lowest[x as usize].is_some_and(|y| (y as f32 - (mean_y + slope * (x as f32 - mean_x))).abs() <= 1.5)
    };
    let middle = (x0 + x1) / 2;
    if !on_line(middle) {
        return None;
    }
    let mut face0 = middle;
    while face0 > x0 && on_line(face0 - 1) {
        face0 -= 1;
    }
    let mut face1 = middle;
    while face1 < x1 && on_line(face1 + 1) {
        face1 += 1;
    }
    let face_centre = (face0 + face1 + 1) as f32 / 2.0;
    // Rising to the right (y falling as x grows) runs along the front-right
    // edge, whose middle is a quarter of the width right of centre.
    let rises_right = slope < 0.0;
    let quarter = w as f32 / 4.0;
    let target = w as f32 / 2.0 + if rises_right { quarter } else { -quarter };
    // An even number of pixels across keeps the rise along the slope (half
    // of it) whole: a half-pixel rise blurs pixel art.
    let dx = ((target - face_centre) / 2.0).trunc() * 2.0;
    let dy = if rises_right { dx / 2.0 } else { -dx / 2.0 };
    Some(TileFooting::Wall { slide: Vec2::new(dx, dy) })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 128 px floor slab like TinyHouse draws: a diamond whose bottom tip is
    /// at row 107, over a slab, inside a 128 by 128 image.
    fn floor(x: u32, y: u32) -> bool {
        // Columns 63 and 64 are both the tip.
        let dx = ((x as f32 + 0.5 - 64.0).abs() - 0.5).max(0.0);
        // Top face tip at 36, sides at 67, bottom tip at 98; the slab drops
        // the lower outline by 9 more rows.
        let top = 36.0 + dx * 0.484;
        let bottom = 107.0 - dx * 0.484;
        (y as f32) >= top && (y as f32) <= bottom
    }

    /// A left wall panel as TinyHouse draws it: a face rising to the right
    /// over columns 32..96 with its foot on the line y = 99 - (x - 64) / 2,
    /// and an 8 px end cap at columns 24..32 that drops below that line.
    fn left_wall(x: u32, y: u32) -> bool {
        if !(24..96).contains(&x) {
            return false;
        }
        let foot = 99.0 - (x as f32 - 64.0) / 2.0;
        let foot = if x < 32 { foot - 6.0 } else { foot };
        (y as f32) <= foot && (y as f32) >= foot - 90.0
    }

    #[test]
    fn a_floor_reports_its_slab_tip_above_the_image_bottom() {
        assert_eq!(tile_footing(128, 128, floor), Some(TileFooting::Floor { lift: 20 }));
    }

    #[test]
    fn a_left_wall_slides_its_face_onto_the_front_right_edge() {
        // The face spans 32..96, centred on 64; the edge's middle is at 96.
        assert_eq!(tile_footing(128, 128, left_wall), Some(TileFooting::Wall { slide: Vec2::new(32.0, 16.0) }));
    }

    #[test]
    fn a_right_wall_slides_the_other_way() {
        let right_wall = |x: u32, y: u32| left_wall(127 - x, y);
        assert_eq!(tile_footing(128, 128, right_wall), Some(TileFooting::Wall { slide: Vec2::new(-32.0, 16.0) }));
    }

    #[test]
    fn a_prop_is_neither() {
        // A block with a flat bottom: not full width, not on a slope.
        let block = |x: u32, y: u32| (40..90).contains(&x) && (60..100).contains(&y);
        assert_eq!(tile_footing(128, 128, block), None);
    }

    #[test]
    fn the_common_lift_wins_over_an_odd_floor() {
        let footings = [
            Some(TileFooting::Floor { lift: 20 }),
            Some(TileFooting::Floor { lift: 20 }),
            Some(TileFooting::Floor { lift: 3 }),
            Some(TileFooting::Wall { slide: Vec2::ZERO }),
            None,
        ];
        assert_eq!(most_common_floor_lift(&footings), Some(20));
    }
}
