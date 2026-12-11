//! The one mesh a shape draws with.
//!
//! **Almost always a single quad.** It covers the shape and everything it
//! draws round it (glow, outside stroke, shadows) plus a little margin for the
//! smoothed edge, and the shader shades every pixel of it from that pixel's
//! signed distance to the outline (see `shape2d.wesl`). One distance gives the
//! fill a smooth edge at any zoom, places the stroke, and fades the glow and
//! the shadows, so they all agree on where the edge is, and the edge is the
//! exact outline the picker and the point handles use.
//!
//! **A layered mesh for outlines too long for the shader** (more than
//! `MAX_OUTLINE_POINTS`, a large hand-drawn hill). Drawn in this order, and a
//! blended draw keeps triangle order within a mesh, so each sits over the one
//! before:
//!
//! 1. the shadows, each a rectangle over the moved shape and its blur;
//! 2. the glow, a rectangle over the shape and its size;
//! 3. the fill, triangulated, its edge as sharp as the triangles;
//! 4. the stroke, a ring of its width along the outline.
//!
//! Every vertex says what it is through its vertex colour, which the shader
//! reads as data rather than colour: `x, y` its position in the shape's own
//! frame, `z` the layer, `w` which shadow. Bevy's 2D mesh pipeline has no
//! second UV set to carry this in; it does pass a vertex colour through
//! untouched.

use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;

use crate::material::MAX_OUTLINE_POINTS;
use crate::outline::triangulate;
use crate::style::StrokeAlign;
use crate::Shape2d;

/// The layer numbers the shader switches on (`shape2d.wesl`).
pub(crate) const FILL: f32 = 0.0;
pub(crate) const STROKE: f32 = 1.0;
pub(crate) const GLOW: f32 = 2.0;
pub(crate) const SHADOW: f32 = 3.0;
/// The whole shape, worked out per pixel from the outline.
pub(crate) const WHOLE: f32 = 4.0;

/// How far past everything it draws the quad reaches, in world units: room
/// for the outer half of the smoothed edge.
const EDGE_MARGIN: f32 = 2.0;

/// The sharpest a mitred stroke corner may get before it is cut short: four
/// times the stroke's width, past which a spike would shoot far off a thin
/// corner.
const MITER_LIMIT: f32 = 4.0;

#[derive(Default)]
struct Builder {
    positions: Vec<[f32; 3]>,
    data: Vec<[f32; 4]>,
    indices: Vec<u32>,
}

impl Builder {
    fn vertex(&mut self, at: Vec2, layer: f32, extra: f32) -> u32 {
        self.positions.push([at.x, at.y, 0.0]);
        self.data.push([at.x, at.y, layer, extra]);
        (self.positions.len() - 1) as u32
    }

    /// The outline filled, as one layer.
    fn fill(&mut self, outline: &[Vec2], layer: f32) {
        let base = self.positions.len() as u32;
        for p in outline {
            self.vertex(*p, layer, 0.0);
        }
        self.indices.extend(triangulate(outline).into_iter().map(|i| base + i));
    }

    /// A rectangle from `lo` to `hi`, as one layer.
    fn rect(&mut self, lo: Vec2, hi: Vec2, layer: f32, extra: f32) {
        let base = self.positions.len() as u32;
        for p in [lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)] {
            self.vertex(p, layer, extra);
        }
        self.indices.extend([0, 1, 2, 0, 2, 3].map(|i| base + i));
    }

    /// A band along the closed `outline` from `inner` to `outer` world units
    /// out from it (negative is inwards), its corners mitred as a drawing
    /// program strokes them.
    fn ring(&mut self, outline: &[Vec2], inner: f32, outer: f32, layer: f32) {
        let samples = ring_samples(outline);
        if samples.len() < 2 {
            return;
        }
        let base = self.positions.len() as u32;
        for (at, dir) in &samples {
            self.vertex(*at + *dir * inner, layer, 0.0);
            self.vertex(*at + *dir * outer, layer, 0.0);
        }
        let n = samples.len() as u32;
        for k in 0..n {
            let j = (k + 1) % n;
            let (a_in, a_out, b_in, b_out) = (base + 2 * k, base + 2 * k + 1, base + 2 * j, base + 2 * j + 1);
            self.indices.extend([a_in, a_out, b_out, a_in, b_out, b_in]);
        }
    }

    fn into_mesh(self, shape: &Shape2d) -> Mesh {
        let tile = shape.texture_size.abs().max(Vec2::splat(0.001));
        // Image rows run down and world Y runs up, so V is negated: the texture
        // shows the right way up.
        let uvs: Vec<[f32; 2]> = self
            .positions
            .iter()
            .map(|p| {
                let at = Vec2::new(p[0], p[1]) + shape.texture_offset;
                [at.x / tile.x, -at.y / tile.y]
            })
            .collect();
        let normals = vec![[0.0, 0.0, 1.0]; self.positions.len()];
        Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.positions)
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
            .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, self.data)
            .with_inserted_indices(Indices::U32(self.indices))
    }
}

/// The points a ring is built along, each with the direction (scaled for a
/// mitre) that one world unit of offset moves it.
fn ring_samples(outline: &[Vec2]) -> Vec<(Vec2, Vec2)> {
    // Doubled points have no direction; a rounded corner that ran out of edge
    // leaves them where two arcs meet.
    let mut points: Vec<Vec2> = Vec::with_capacity(outline.len());
    for p in outline {
        if points.last().is_none_or(|q: &Vec2| q.distance_squared(*p) > 1e-8) {
            points.push(*p);
        }
    }
    while points.len() > 1 && points[0].distance_squared(points[points.len() - 1]) <= 1e-8 {
        points.pop();
    }
    let n = points.len();
    if n < 3 {
        return Vec::new();
    }
    // Outward normal of the edge leaving point `i`, for a counter-clockwise
    // outline: the edge direction turned a quarter clockwise.
    let normal = |i: usize| {
        let e = (points[(i + 1) % n] - points[i]).normalize_or_zero();
        Vec2::new(e.y, -e.x)
    };
    points
        .iter()
        .enumerate()
        .map(|(i, at)| {
            let (n0, n1) = (normal((i + n - 1) % n), normal(i));
            let sum = n0 + n1;
            let m = if sum.length_squared() > 1e-8 { sum.normalize() } else { n0 };
            (*at, m * (1.0 / m.dot(n0).max(1.0 / MITER_LIMIT)))
        })
        .collect()
}

/// Whether `outline` is drawn as the one per-pixel quad.
pub(crate) fn drawn_whole(outline: &[Vec2]) -> bool {
    (3..=MAX_OUTLINE_POINTS).contains(&outline.len())
}

/// The mesh for `shape`, whose fill is `outline` (counter-clockwise).
pub(crate) fn shape_mesh(shape: &Shape2d, outline: &[Vec2]) -> Mesh {
    let mut b = Builder::default();
    let (lo, hi) = bounds(outline);
    if drawn_whole(outline) {
        let pad = shape.reach() + Vec2::splat(EDGE_MARGIN);
        b.rect(lo - pad, hi + pad, WHOLE, 0.0);
        return b.into_mesh(shape);
    }
    // Drawn last first, so the first shadow ends up on top, as CSS stacks them.
    let shadows: Vec<_> = shape.shadows().collect();
    for (i, shadow) in shadows.iter().enumerate().rev() {
        // An inset shadow is shaded inside the fill per pixel, which only the
        // whole-shape quad does; an outline this long goes without it.
        if shadow.inset {
            continue;
        }
        let reach = Vec2::splat(shadow.blur.max(0.0) + 1.0);
        b.rect(lo + shadow.offset - reach, hi + shadow.offset + reach, SHADOW, i as f32);
    }
    if shape.glow.enabled && shape.glow.size > 0.0 {
        let reach = Vec2::splat(shape.glow.size + 1.0);
        b.rect(lo - reach, hi + reach, GLOW, 0.0);
    }
    b.fill(outline, FILL);
    let stroke = &shape.stroke;
    if stroke.enabled && stroke.width > 0.0 {
        let w = stroke.width;
        let (inner, outer) = match stroke.align {
            StrokeAlign::Inside => (-w, 0.0),
            StrokeAlign::Center => (-w * 0.5, w * 0.5),
            StrokeAlign::Outside => (0.0, w),
        };
        b.ring(outline, inner, outer, STROKE);
    }
    b.into_mesh(shape)
}

fn bounds(outline: &[Vec2]) -> (Vec2, Vec2) {
    outline.iter().fold((Vec2::MAX, Vec2::MIN), |(lo, hi), p| (lo.min(*p), hi.max(*p)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::mesh::VertexAttributeValues;

    fn data(mesh: &Mesh) -> Vec<[f32; 4]> {
        match mesh.attribute(Mesh::ATTRIBUTE_COLOR) {
            Some(VertexAttributeValues::Float32x4(v)) => v.clone(),
            _ => panic!("no layer data"),
        }
    }

    fn square() -> Shape2d {
        Shape2d { size: Vec2::splat(10.0), ..default() }
    }

    /// A hill outline too long for the shader, so the layered mesh is used.
    fn long_hill() -> Shape2d {
        let mut points: Vec<Vec2> = (0..=400).map(|i| Vec2::new(i as f32, 20.0 + (i as f32 * 0.1).sin() * 5.0)).collect();
        points.push(Vec2::new(400.0, 0.0));
        points.push(Vec2::new(0.0, 0.0));
        Shape2d::polygon(points)
    }

    #[test]
    fn a_shape_is_one_quad_padded_for_its_edge_and_effects() {
        let mut s = square();
        let mesh = shape_mesh(&s, &s.outline());
        assert_eq!(mesh.count_vertices(), 4);
        let d = data(&mesh);
        assert!(d.iter().all(|v| v[2] == WHOLE));
        assert!(d.iter().all(|v| v[0].abs() == 5.0 + EDGE_MARGIN));

        s.glow.enabled = true;
        s.glow.size = 8.0;
        let d = data(&shape_mesh(&s, &s.outline()));
        assert!(d.iter().all(|v| v[0].abs() == 5.0 + 8.0 + EDGE_MARGIN));
    }

    #[test]
    fn a_long_outline_keeps_the_layered_mesh() {
        let s = long_hill();
        let outline = s.outline();
        assert!(!drawn_whole(&outline));
        let mesh = shape_mesh(&s, &outline);
        assert!(data(&mesh).iter().all(|d| d[2] == FILL));
    }

    #[test]
    fn layered_shadows_are_drawn_first_the_first_on_top_and_the_stroke_last() {
        let mut s = long_hill();
        s.shadow.enabled = true;
        s.more_shadows = vec![crate::ShapeShadow { enabled: true, ..default() }];
        s.stroke.enabled = true;
        let mesh = shape_mesh(&s, &s.outline());
        let d = data(&mesh);
        let Some(Indices::U32(indices)) = mesh.indices() else { panic!() };
        let layers: Vec<(f32, f32)> = indices.chunks(3).map(|t| (d[t[0] as usize][2], d[t[0] as usize][3])).collect();
        assert_eq!(layers.first(), Some(&(SHADOW, 1.0)), "the second shadow is drawn under the first");
        assert_eq!(layers.last().map(|l| l.0), Some(STROKE));
    }

    #[test]
    fn a_centred_stroke_ring_straddles_the_outline_with_square_corners() {
        let mut b = Builder::default();
        let s = square();
        b.ring(&s.outline(), -1.0, 1.0, STROKE);
        let ring: Vec<Vec2> = b.data.iter().map(|d| Vec2::new(d[0], d[1])).collect();
        // Mitred: the outer corner is the corner of a 12 x 12 square.
        assert!(ring.iter().any(|p| (p.x - 6.0).abs() < 1e-4 && (p.y - 6.0).abs() < 1e-4));
        assert!(ring.iter().any(|p| (p.x - 4.0).abs() < 1e-4 && (p.y - 4.0).abs() < 1e-4));
    }
}
