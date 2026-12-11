//! Text effects: `text_outline` and `text_gradient`.
//!
//! - `text_outline="2px #1A0B2E"`: a stroke round every letter, drawn behind
//!   the text and in front of its `text_shadow`. What keeps a title legible
//!   over a busy picture, and what an engraved or cartoon heading is made of.
//! - `text_gradient="linear 180deg #FFF1C2 #E9B949 55% #8A5A12"`: the letters
//!   filled with a gradient instead of their `font_color`, laid across the
//!   whole block of text (not each letter), so a gold title is light along
//!   its top and dark along its foot. Written like `gradient`: an angle in
//!   CSS degrees (180 runs top to bottom) and two or more colours, each
//!   optionally placed with a percentage. Radial and conic are taken as
//!   linear.
//!
//! Both are drawn from the glyphs bevy already laid out (`game_ui::draw2d::
//! text`), so wrapping, alignment and spacing are untouched. The outline is
//! the glyphs drawn again in a ring round their place, which is exact for the
//! thin strokes headings use and starts to show corners past about 4px. A
//! glyph is one picture in one colour, so a gradient is drawn by cutting each
//! letter into thin rows, each in the gradient's colour at that height. On a
//! world sign drawn in mesh mode each letter takes the colour at its centre.

use bevy::ecs::system::EntityCommands;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;

/// A stroke round every letter. `width` is in logical pixels.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct TextOutline {
    pub width: f32,
    pub color: Color,
}

impl TextOutline {
    /// `"2px #1A0B2E"`: a width and a colour, in either order.
    pub fn parse(value: &str) -> Option<Self> {
        let (width, color) = crate::markup::shape::parse_glow(value)?;
        (width > 0.0).then_some(Self { width, color })
    }

    /// Where the copies of the glyphs go, in logical pixels from their own
    /// place: a ring of them, more as the stroke widens so its edge stays
    /// round rather than showing the copies' corners.
    pub fn offsets(&self) -> Vec<Vec2> {
        let count = if self.width <= 1.5 { 8 } else { 16 };
        (0..count)
            .map(|i| Vec2::from_angle(i as f32 / count as f32 * std::f32::consts::TAU) * self.width)
            .collect()
    }
}

/// Letters filled with a gradient across their block of text.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct TextGradient {
    /// CSS convention: 0 runs bottom to top, 90 left to right, 180 top to
    /// bottom.
    pub angle_deg: f32,
    /// Colours and where each sits, 0 to 1, in order.
    pub stops: Vec<(LinearRgba, f32)>,
}

impl TextGradient {
    pub fn parse(value: &str) -> Option<Self> {
        let parts = crate::markup::decor::parse_gradient_parts(value)?;
        let n = parts.stops.len();
        // Unplaced stops spread evenly between their placed neighbours, as
        // CSS does; kept simple by spreading every unplaced one evenly and
        // then holding the list in order.
        let mut stops: Vec<(LinearRgba, f32)> = parts
            .stops
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let even = i as f32 / (n - 1).max(1) as f32;
                (LinearRgba::from(*c), parts.positions.get(i).copied().flatten().unwrap_or(even))
            })
            .collect();
        for i in 1..stops.len() {
            stops[i].1 = stops[i].1.max(stops[i - 1].1);
        }
        Some(Self { angle_deg: parts.angle_deg, stops })
    }

    /// The colour at `point` in a block of text `size` across, both in the
    /// layout's pixels with y down.
    pub fn color_at(&self, point: Vec2, size: Vec2) -> LinearRgba {
        let size = size.max(Vec2::ONE);
        // CSS degrees: 0 points up, clockwise. In a y-down frame "up" is -y.
        let dir = Vec2::new(self.angle_deg.to_radians().sin(), -self.angle_deg.to_radians().cos());
        // From one side of the block to the other along the angle, so the
        // end colours land on its edges.
        let reach = (size.x * 0.5 * dir.x).abs() + (size.y * 0.5 * dir.y).abs();
        let t = ((point - size * 0.5).dot(dir) / reach.max(1e-3) * 0.5 + 0.5).clamp(0.0, 1.0);
        self.sample(t)
    }

    fn sample(&self, t: f32) -> LinearRgba {
        let Some(first) = self.stops.first() else { return LinearRgba::WHITE };
        if t <= first.1 {
            return first.0;
        }
        for pair in self.stops.windows(2) {
            let ((a, at), (b, bt)) = (pair[0], pair[1]);
            if t <= bt {
                let k = if bt > at { (t - at) / (bt - at) } else { 1.0 };
                return a.mix(&b, k);
            }
        }
        self.stops.last().map_or(LinearRgba::WHITE, |s| s.0)
    }
}

/// Put the text effects an element's attributes ask for on it.
pub(crate) fn apply(defs: &HashMap<String, String>, ec: &mut EntityCommands) {
    let get = |k: &str| defs.get(k).map(|v| v.trim()).filter(|v| !v.is_empty());
    if let Some(v) = get("text_outline") {
        match TextOutline::parse(v) {
            Some(o) => {
                ec.insert(o);
            }
            None => warn!("renzora_ui: text_outline=\"{v}\" is not valid; expected a width and a colour, like \"2px #1A0B2E\""),
        }
    }
    if let Some(v) = get("text_gradient") {
        match TextGradient::parse(v) {
            Some(g) => {
                ec.insert(g);
            }
            None => warn!("renzora_ui: text_gradient=\"{v}\" is not valid; expected two or more colours, like \"linear 180deg #FFF1C2 #8A5A12\""),
        }
    }
}

/// Take the effects off, so a scene element whose markup changed is drawn
/// from the new markup alone.
pub(crate) fn forget(ec: &mut EntityCommands) {
    ec.remove::<(TextOutline, TextGradient)>();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_outline_reads_its_width_and_colour_and_rings_the_glyphs() {
        let o = TextOutline::parse("2px #1A0B2E").unwrap();
        assert_eq!(o.width, 2.0);
        let ring = o.offsets();
        assert_eq!(ring.len(), 16);
        assert!(ring.iter().all(|p| (p.length() - 2.0).abs() < 1e-4));
        assert!(TextOutline::parse("0px #000000").is_none());
    }

    #[test]
    fn a_top_to_bottom_gradient_is_its_first_colour_at_the_top_and_its_last_at_the_foot() {
        let g = TextGradient::parse("linear 180deg #FFFFFF #000000").unwrap();
        let size = Vec2::new(200.0, 40.0);
        let top = g.color_at(Vec2::new(100.0, 0.0), size);
        let foot = g.color_at(Vec2::new(100.0, 40.0), size);
        let middle = g.color_at(Vec2::new(30.0, 20.0), size);
        assert!(top.red > 0.99 && foot.red < 0.01, "top {top:?} foot {foot:?}");
        assert!((middle.red - 0.5).abs() < 0.01, "halfway down is halfway between: {middle:?}");
    }

    #[test]
    fn a_placed_stop_holds_its_place() {
        let g = TextGradient::parse("linear 90deg #FF0000 #00FF00 80% #0000FF").unwrap();
        assert_eq!(g.stops[1].1, 0.8);
        let at = g.color_at(Vec2::new(80.0, 5.0), Vec2::new(100.0, 10.0));
        assert!(at.green > 0.99, "the green stop sits at 80% across: {at:?}");
    }
}
