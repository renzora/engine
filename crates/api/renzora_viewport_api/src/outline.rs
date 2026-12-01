//! The outer edge of a picture: the outline the 2D view draws round a selected
//! sprite and round the tile a tilemap tool is about to change.
//!
//! It used to be the convex hull of the opaque pixels. A hull bridges every
//! dip in a shape (the gap under a chair's seat, between a plant's leaves, the
//! notch where two walls meet), so the frame said "about here" rather than
//! "this", and it crossed the empty space a click there would not select.
//! This follows the pixels' own edge instead, round the outside only: holes
//! inside the picture are filled, since an outline round them would read as
//! more than one object.
//!
//! Pixel art's stair-stepped diagonals would be a segment per pixel step,
//! hundreds of them for one isometric wall, and drawn that way the line
//! shimmers at most zooms. A run of short steps is drawn instead as the
//! straight line through the steps' outer corners, which touches every step
//! and crosses no pixel, so the outline still sits exactly on the picture's
//! outer edge. Real corners and dips, anything longer than a pixel step, keep
//! their exact shape.

use bevy::prelude::*;

/// Images larger than this many pixels are not traced; their frame stays the
/// rectangle. Tracing reads every pixel once, which is nothing for a sprite but
/// a visible hitch for a 4K background.
pub const MAX_TRACED_PIXELS: u32 = 1024 * 1024;

/// Alpha above which a pixel counts as part of the picture. Not zero, so a
/// faint anti-aliased shadow does not bloat the outline.
pub const OPAQUE: f32 = 0.05;

/// The longest edge, in pixels, still treated as one step of a staircase.
/// Isometric art steps two across and one up, so 2 covers it; a longer edge is
/// a real side of the shape.
const STEP: f32 = 2.0;

/// The smallest upright box on a 2:1 isometric floor that encloses a picture,
/// as the 2D view frames a selected object on an isometric map: a cube drawn
/// round it reads as the object's volume, where a flat rectangle read as a
/// sticker on the screen.
///
/// Any isometric box draws as a hexagon: its lowest point is the front corner
/// of its base, its leftmost and rightmost points are the base's side
/// corners, and its highest point is the top of its back edge. So the fit
/// reads all four from the picture: the front corner sits at the lowest pixel
/// (at the middle of the lowest row), the sides at the left and right extremes,
/// and the height is whatever the picture rises above its base's back corner.
/// Points are in the sprite's local space, y up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IsoCube {
    /// The base's front (lowest) corner.
    pub front: Vec2,
    /// How far the base runs up-right from `front`, along (1, 1/2), in x.
    pub right: f32,
    /// How far the base runs up-left from `front`, along (-1, 1/2), in x.
    pub left: f32,
    /// How tall the box stands.
    pub height: f32,
}

impl IsoCube {
    /// Fit the box round `points`; `None` for an empty set.
    pub fn fit(points: &[Vec2]) -> Option<Self> {
        let first = *points.first()?;
        let (mut lo, mut hi) = (first, first);
        for p in points {
            lo = lo.min(*p);
            hi = hi.max(*p);
        }
        // The front corner: under the middle of the lowest points.
        let lowest: Vec<f32> = points.iter().filter(|p| p.y <= lo.y + 0.5).map(|p| p.x).collect();
        let fx = lowest.iter().sum::<f32>() / lowest.len().max(1) as f32;
        let right = (hi.x - fx).max(0.0);
        let left = (fx - lo.x).max(0.0);
        let back_y = lo.y + 0.5 * (right + left);
        Some(Self { front: Vec2::new(fx, lo.y), right, left, height: (hi.y - back_y).max(0.0) })
    }

    /// The base's corners: front, right, back, left.
    pub fn base(&self) -> [Vec2; 4] {
        let r = self.front + Vec2::new(self.right, self.right * 0.5);
        let l = self.front + Vec2::new(-self.left, self.left * 0.5);
        [self.front, r, r + l - self.front, l]
    }

    /// The top face's corners, in the same order as [`Self::base`].
    pub fn top(&self) -> [Vec2; 4] {
        self.base().map(|p| p + Vec2::new(0.0, self.height))
    }

    /// Where the four scale handles sit, in the order top-left, top-right,
    /// bottom-left, bottom-right on screen: the top and base corners at the
    /// box's left and right extremes, the outermost corners it has.
    pub fn handle_corners(&self) -> [Vec2; 4] {
        let (b, t) = (self.base(), self.top());
        [t[3], t[1], b[3], b[1]]
    }

    /// The top of the box's back edge, its highest point: the rotate handle
    /// floats above it.
    pub fn crown(&self) -> Vec2 {
        self.top()[2]
    }

    /// The twelve edges, each with whether it is hidden behind the box (the
    /// three that meet at the base's back corner).
    pub fn edges(&self) -> [([Vec2; 2], bool); 12] {
        let (b, t) = (self.base(), self.top());
        [
            ([b[0], b[1]], false),
            ([b[1], b[2]], true),
            ([b[2], b[3]], true),
            ([b[3], b[0]], false),
            ([t[0], t[1]], false),
            ([t[1], t[2]], false),
            ([t[2], t[3]], false),
            ([t[3], t[0]], false),
            ([b[0], t[0]], false),
            ([b[1], t[1]], false),
            ([b[2], t[2]], true),
            ([b[3], t[3]], false),
        ]
    }
}

/// A traced picture: its outline loops and the tight box round them, both in
/// the sprite's own space scaled to -0.5..0.5 with y up (unflipped).
#[derive(Clone, Debug)]
pub struct Traced {
    pub loops: Vec<Vec<Vec2>>,
    pub min: Vec2,
    pub max: Vec2,
}

/// Traced pictures by image and crop, shared by everything that draws or
/// hit-tests a sprite's outline: the 2D selection frame and its handles
/// (`renzora_viewport`) and the picker that grabs them (`renzora_gizmo`), which
/// do not link. One cache means the handles are drawn exactly where they are
/// grabbed, and each image's pixels are read once.
///
/// Behind a mutex so readers need only `Res`: the picker systems sit at
/// Bevy's parameter limit.
#[derive(Resource, Default)]
pub struct SpriteOutlines(std::sync::Mutex<bevy::platform::collections::HashMap<OutlineKey, Option<std::sync::Arc<Traced>>>>);

/// An image and the crop of it a sprite shows, in whole pixels.
type OutlineKey = (AssetId<Image>, Option<[u32; 4]>);

impl SpriteOutlines {
    /// The traced picture `sprite` shows, or `None` when it has to stay a
    /// rectangle (not loaded, too large, nine-sliced or tiled, nothing opaque).
    pub fn traced(&self, sprite: &Sprite, images: &Assets<Image>) -> Option<std::sync::Arc<Traced>> {
        if !matches!(sprite.image_mode, bevy::sprite::SpriteImageMode::Auto) {
            return None;
        }
        let image = images.get(&sprite.image)?;
        let key = (
            sprite.image.id(),
            sprite.rect.map(|r| [r.min.x as u32, r.min.y as u32, r.max.x as u32, r.max.y as u32]),
        );
        let mut map = self.0.lock().ok()?;
        map.entry(key)
            .or_insert_with(|| {
                let loops = image_outline(image, sprite.rect)?;
                let all = loops.iter().flatten();
                let min = all.clone().fold(Vec2::splat(f32::MAX), |m, p| m.min(*p));
                let max = all.fold(Vec2::splat(f32::MIN), |m, p| m.max(*p));
                Some(std::sync::Arc::new(Traced { loops, min, max }))
            })
            .clone()
    }

    /// The isometric box that encloses what `sprite` draws, in its local space
    /// at `size` (flips applied); `None` when the picture cannot be traced.
    pub fn local_cube(&self, sprite: &Sprite, images: &Assets<Image>, size: Vec2) -> Option<IsoCube> {
        let t = self.traced(sprite, images)?;
        let flip = Vec2::new(if sprite.flip_x { -1.0 } else { 1.0 }, if sprite.flip_y { -1.0 } else { 1.0 });
        let points: Vec<Vec2> = t.loops.iter().flatten().map(|p| *p * flip * size).collect();
        IsoCube::fit(&points)
    }

    /// The tight box round what `sprite` actually draws, in its local space at
    /// `size` (flips applied), as `(min, max)`. The picture's own bounds when
    /// it cannot be traced.
    pub fn local_bounds(&self, sprite: &Sprite, images: &Assets<Image>, size: Vec2) -> (Vec2, Vec2) {
        let Some(t) = self.traced(sprite, images) else {
            return (-size * 0.5, size * 0.5);
        };
        let flip = Vec2::new(if sprite.flip_x { -1.0 } else { 1.0 }, if sprite.flip_y { -1.0 } else { 1.0 });
        let (a, b) = (t.min * size * flip, t.max * size * flip);
        (a.min(b), a.max(b))
    }
}

/// The outlines of `image`'s opaque pixels inside `rect` (the whole image when
/// `None`), one closed loop per separate piece, scaled to -0.5..0.5 with y up.
/// `None` when the pixels cannot be read on the CPU, the image is too large,
/// or nothing in it is opaque.
pub fn image_outline(image: &Image, rect: Option<Rect>) -> Option<Vec<Vec<Vec2>>> {
    let (w, h) = (image.width(), image.height());
    let (x0, y0, x1, y1) = match rect {
        Some(r) => (
            r.min.x.max(0.0) as u32,
            r.min.y.max(0.0) as u32,
            (r.max.x as u32).min(w),
            (r.max.y as u32).min(h),
        ),
        None => (0, 0, w, h),
    };
    let (rw, rh) = (x1.saturating_sub(x0), y1.saturating_sub(y0));
    if rw == 0 || rh == 0 || rw * rh > MAX_TRACED_PIXELS {
        return None;
    }
    // Read once; a pixel the GPU-only image cannot give back fails the trace.
    let mut mask = vec![false; (rw * rh) as usize];
    for y in 0..rh {
        for x in 0..rw {
            let alpha = image.get_color_at(x0 + x, y0 + y).ok()?.alpha();
            mask[(y * rw + x) as usize] = alpha > OPAQUE;
        }
    }
    let loops = outline_loops(rw, rh, |x, y| mask[(y * rw + x) as usize]);
    if loops.is_empty() {
        return None;
    }
    let size = Vec2::new(rw as f32, rh as f32);
    Some(
        loops
            .into_iter()
            .map(|l| l.into_iter().map(|p| Vec2::new(p.x / size.x - 0.5, 0.5 - p.y / size.y)).collect())
            .collect(),
    )
}

/// The outer outlines of the opaque pixels of a `w` x `h` grid, in pixel-corner
/// coordinates (y down), one clockwise loop per separate piece.
pub fn outline_loops(w: u32, h: u32, opaque: impl Fn(u32, u32) -> bool) -> Vec<Vec<Vec2>> {
    let filled = fill_holes(w, h, opaque);
    let inside = |x: i64, y: i64| {
        x >= 0 && y >= 0 && x < w as i64 && y < h as i64 && filled[(y as u32 * w + x as u32) as usize]
    };

    // Every pixel side with an empty pixel beyond it, as a directed edge that
    // keeps the picture on its right (clockwise on screen, y down).
    let mut edges: bevy::platform::collections::HashMap<(i64, i64), Vec<(i64, i64)>> = Default::default();
    let mut count = 0usize;
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            if !inside(x, y) {
                continue;
            }
            let mut add = |a: (i64, i64), b: (i64, i64)| {
                edges.entry(a).or_default().push(b);
                count += 1;
            };
            if !inside(x, y - 1) {
                add((x, y), (x + 1, y));
            }
            if !inside(x + 1, y) {
                add((x + 1, y), (x + 1, y + 1));
            }
            if !inside(x, y + 1) {
                add((x + 1, y + 1), (x, y + 1));
            }
            if !inside(x - 1, y) {
                add((x, y + 1), (x, y));
            }
        }
    }

    let mut loops = Vec::new();
    while count > 0 {
        let Some((&start, _)) = edges.iter().find(|(_, v)| !v.is_empty()) else { break };
        let mut path = vec![start];
        let mut at = start;
        let mut came = (0i64, 0i64);
        while let Some(outs) = edges.get_mut(&at).filter(|o| !o.is_empty()) {
            // Two ways on only where two pixels touch at a corner; turning
            // right keeps each piece's loop to itself.
            let pick = if outs.len() > 1 && came != (0, 0) {
                outs.iter()
                    .position(|&n| {
                        let d = (n.0 - at.0, n.1 - at.1);
                        came.0 * d.1 - came.1 * d.0 > 0
                    })
                    .unwrap_or(0)
            } else {
                0
            };
            let next = outs.swap_remove(pick);
            count -= 1;
            came = (next.0 - at.0, next.1 - at.1);
            at = next;
            if at == start {
                break;
            }
            path.push(at);
        }
        let points: Vec<Vec2> = path.into_iter().map(|(x, y)| Vec2::new(x as f32, y as f32)).collect();
        let simplified = smooth_steps(merge_collinear(points));
        if simplified.len() >= 3 {
            loops.push(simplified);
        }
    }
    loops
}

/// The opaque mask with every enclosed transparent area filled: whatever empty
/// pixels the outside cannot reach without crossing the picture.
fn fill_holes(w: u32, h: u32, opaque: impl Fn(u32, u32) -> bool) -> Vec<bool> {
    let mut outside = vec![false; (w * h) as usize];
    let mut stack: Vec<(u32, u32)> = Vec::new();
    for x in 0..w {
        stack.push((x, 0));
        stack.push((x, h - 1));
    }
    for y in 0..h {
        stack.push((0, y));
        stack.push((w - 1, y));
    }
    while let Some((x, y)) = stack.pop() {
        let i = (y * w + x) as usize;
        if outside[i] || opaque(x, y) {
            continue;
        }
        outside[i] = true;
        if x > 0 {
            stack.push((x - 1, y));
        }
        if x + 1 < w {
            stack.push((x + 1, y));
        }
        if y > 0 {
            stack.push((x, y - 1));
        }
        if y + 1 < h {
            stack.push((x, y + 1));
        }
    }
    outside.into_iter().map(|o| !o).collect()
}

/// Drop the points that sit on a straight line between their neighbours.
fn merge_collinear(points: Vec<Vec2>) -> Vec<Vec2> {
    let n = points.len();
    if n < 3 {
        return points;
    }
    (0..n)
        .filter(|&i| {
            let (a, b, c) = (points[(i + n - 1) % n], points[i], points[(i + 1) % n]);
            (b - a).perp_dot(c - b).abs() > 1e-4
        })
        .map(|i| points[i])
        .collect()
}

/// Turn each stair-step run into one line through the steps' outer corners:
/// an inner corner between two short edges is dropped, so the outline touches
/// the outermost pixels and never crosses one. Then points left in a straight
/// line (a run of identical steps) merge.
fn smooth_steps(points: Vec<Vec2>) -> Vec<Vec2> {
    let n = points.len();
    if n < 5 {
        return points;
    }
    let kept: Vec<Vec2> = (0..n)
        .filter(|&i| {
            let (a, b, c) = (points[(i + n - 1) % n], points[i], points[(i + 1) % n]);
            // Clockwise with y down: an inner (concave) corner turns left.
            let concave = (b - a).perp_dot(c - b) < 0.0;
            let short = (b - a).length() <= STEP && (c - b).length() <= STEP;
            !(concave && short)
        })
        .map(|i| points[i])
        .collect();
    merge_nearly_collinear(kept)
}

/// Merge points that lie on, or within half a pixel inside, the line between
/// their neighbours, so a staircase whose steps alternate (2, 1, 2, 1 across)
/// still draws as one line. Only points the line passes outside of go: an
/// outward corner merged away would let the line cut into the picture.
fn merge_nearly_collinear(mut points: Vec<Vec2>) -> Vec<Vec2> {
    loop {
        let n = points.len();
        if n <= 3 {
            return points;
        }
        let drop = (0..n).find(|&i| {
            let (a, b, c) = (points[(i + n - 1) % n], points[i], points[(i + 1) % n]);
            let ac = c - a;
            let len = ac.length();
            // Clockwise with y down: an outward corner turns right.
            let outward = (b - a).perp_dot(c - b) > 1e-4;
            len > 0.0
                && !outward
                && ((b - a).perp_dot(ac) / len).abs() < 0.5
                && (b - a).dot(ac) > 0.0
                && (c - b).dot(ac) > 0.0
        });
        match drop {
            Some(i) => {
                points.remove(i);
            }
            None => return points,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds(l: &[Vec2]) -> (Vec2, Vec2) {
        let lo = l.iter().fold(Vec2::splat(f32::MAX), |m, p| m.min(*p));
        let hi = l.iter().fold(Vec2::splat(f32::MIN), |m, p| m.max(*p));
        (lo, hi)
    }

    /// A box drawn isometrically is found again from its silhouette.
    #[test]
    fn an_isometric_box_is_fitted_from_its_silhouette() {
        let cube = IsoCube { front: Vec2::new(4.0, -30.0), right: 20.0, left: 12.0, height: 25.0 };
        let mut points: Vec<Vec2> = cube.base().to_vec();
        points.extend(cube.top());
        let fitted = IsoCube::fit(&points).unwrap();
        assert!((fitted.front - cube.front).length() < 1e-4);
        assert!((fitted.right - cube.right).abs() < 1e-4);
        assert!((fitted.left - cube.left).abs() < 1e-4);
        assert!((fitted.height - cube.height).abs() < 1e-4);
    }

    #[test]
    fn a_square_is_its_four_corners() {
        let loops = outline_loops(6, 6, |x, y| (1..5).contains(&x) && (2..5).contains(&y));
        assert_eq!(loops.len(), 1);
        assert_eq!(loops[0].len(), 4);
        assert_eq!(bounds(&loops[0]), (Vec2::new(1.0, 2.0), Vec2::new(5.0, 5.0)));
    }

    /// An L shape keeps its inside corner: a hull would cut across it.
    #[test]
    fn a_dip_is_followed_not_bridged() {
        let l = |x: u32, y: u32| (x < 8 && y >= 6) || (x < 3 && y < 10);
        let loops = outline_loops(10, 10, l);
        assert_eq!(loops.len(), 1);
        assert_eq!(loops[0].len(), 6, "an L has six corners: {:?}", loops[0]);
        assert!(loops[0].contains(&Vec2::new(3.0, 6.0)), "the inside corner is on the outline");
    }

    #[test]
    fn a_hole_is_filled() {
        let ring = |x: u32, y: u32| (1..9).contains(&x) && (1..9).contains(&y) && !((4..6).contains(&x) && (4..6).contains(&y));
        let loops = outline_loops(10, 10, ring);
        assert_eq!(loops.len(), 1);
        assert_eq!(loops[0].len(), 4);
    }

    #[test]
    fn separate_pieces_get_a_loop_each() {
        let two = |x: u32, y: u32| (y < 3) && (x < 3 || (6..9).contains(&x));
        assert_eq!(outline_loops(10, 4, two).len(), 2);
    }

    /// An isometric diamond's stair-stepped sides come out as four straight
    /// lines through the steps' outer corners.
    #[test]
    fn an_isometric_diamond_is_four_lines() {
        let diamond = |x: u32, y: u32| {
            let (dx, dy) = ((x as f32 + 0.5 - 16.0).abs() / 16.0, (y as f32 + 0.5 - 8.0).abs() / 8.0);
            dx + dy <= 1.0
        };
        let loops = outline_loops(32, 16, diamond);
        assert_eq!(loops.len(), 1);
        assert!(loops[0].len() <= 12, "a handful of lines, not a point per step: {}", loops[0].len());
        // No opaque pixel centre lies outside the outline (crossing count).
        let l = &loops[0];
        let n = l.len();
        let inside = |p: Vec2| {
            let mut c = false;
            for i in 0..n {
                let (a, b) = (l[i], l[(i + 1) % n]);
                if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
                    c = !c;
                }
            }
            c
        };
        for y in 0..16 {
            for x in 0..32 {
                if diamond(x, y) {
                    assert!(inside(Vec2::new(x as f32 + 0.5, y as f32 + 0.5)), "pixel ({x}, {y}) is outside the outline");
                }
            }
        }
    }
}
