//! `gradient="..."` and `shadow="..."` — native bevy_ui decoration attributes.
//!
//! Both are parsed at build time from `node.defs` (the parser leaves an
//! attribute it does not know as a property string) and
//! stamped as standard components — no per-frame system.
//!
//! ## `gradient`
//! CSS-ish, space separated (no commas — the markup parser splits on them):
//! - `gradient="linear 180deg #4C8BF5 #9B59B6"` — angle in degrees, then ≥2
//!   color stops spaced evenly.
//! - `gradient="radial #1B2838 #0B0E14"` — radial from the center.
//! - The `linear`/`radial` keyword and the `<n>deg` angle are optional;
//!   default is a linear top→bottom gradient.
//!
//! Renders over [`BackgroundColor`], so a solid `background` makes a safe
//! fallback. Maps to [`BackgroundGradient`].
//!
//! ## `shadow`
//! CSS `box-shadow` order — `<x> <y> <blur> [spread] <color>`:
//! - `shadow="0px 6px 16px #00000088"` — x, y, blur, color (spread 0).
//! - `shadow="0px 6px 16px 2px #00000088"` — x, y, blur, spread, color.
//!
//! Lengths accept `px`/`%`/bare-number (→ px). Maps to [`BoxShadow`].

use bevy::color::Color;
use bevy::prelude::*;
use bevy::ui::{
    BackgroundGradient, BorderGradient, BoxShadow, ColorStop, Gradient, LinearGradient,
    RadialGradient, ShadowStyle, Val,
};

/// Parse a `#RGB` / `#RRGGBB` / `#RRGGBBAA` hex color (the form every demo
/// template uses). Returns `None` on anything else.
pub fn parse_hex_color(s: &str) -> Option<Color> {
    let h = s.trim().strip_prefix('#')?;
    let nib = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let bytes = h.as_bytes();
    let (r, g, b, a) = match bytes.len() {
        3 => {
            let r = nib(bytes[0])?;
            let g = nib(bytes[1])?;
            let b = nib(bytes[2])?;
            (r * 17, g * 17, b * 17, 255)
        }
        6 | 8 => {
            let p = |i: usize| Some(nib(bytes[i])? * 16 + nib(bytes[i + 1])?);
            let a = if bytes.len() == 8 { p(6)? } else { 255 };
            (p(0)?, p(2)?, p(4)?, a)
        }
        _ => return None,
    };
    Some(Color::srgba_u8(r, g, b, a))
}

/// Parse a length token: `12px`, `25%`, or a bare number (→ px).
fn parse_val(s: &str) -> Option<Val> {
    let s = s.trim();
    if let Some(p) = s.strip_suffix('%') {
        return p.trim().parse::<f32>().ok().map(Val::Percent);
    }
    let n = s.strip_suffix("px").unwrap_or(s);
    n.trim().parse::<f32>().ok().map(Val::Px)
}

/// A parsed `gradient="..."` value, before it is turned into anything.
/// Shared by the bevy_ui gradients here and a shaped box's paint (`shape.rs`,
/// drawn by `game_ui::draw2d`).
#[derive(Clone, Debug, PartialEq)]
pub struct GradientParts {
    pub radial: bool,
    /// A sweep around the centre, starting at `angle_deg`. Plain boxes only;
    /// a shape draws it as a linear gradient.
    pub conic: bool,
    /// CSS convention: 0 points up, 90 right, 180 down.
    pub angle_deg: f32,
    pub stops: Vec<Color>,
    /// Where each stop sits, 0 to 1, when one was written (`#FFF 30%`);
    /// unset stops are spread evenly between their neighbours.
    pub positions: Vec<Option<f32>>,
}

/// Parse a gradient value: optional `linear`/`radial`/`conic`, optional
/// `<n>deg`, then two or more colours, each optionally followed by where it
/// sits (`#7C3AED 0% #DB2777 60% #F59E0B`).
pub fn parse_gradient_parts(value: &str) -> Option<GradientParts> {
    let mut radial = false;
    let mut conic = false;
    let mut angle_deg = 180.0_f32; // default: top → bottom
    let mut stops: Vec<Color> = Vec::new();
    let mut positions: Vec<Option<f32>> = Vec::new();

    // One layer only: a shape draws a single gradient, so it takes the first.
    let value = value.split(';').next().unwrap_or(value);
    for tok in value.split_whitespace() {
        match tok.to_ascii_lowercase().as_str() {
            "linear" => (radial, conic) = (false, false),
            "radial" => (radial, conic) = (true, false),
            "conic" => (radial, conic) = (false, true),
            t if t.ends_with("deg") => {
                if let Ok(a) = t.trim_end_matches("deg").parse::<f32>() {
                    angle_deg = a;
                }
            }
            t if t.ends_with('%') => {
                if let (Ok(p), Some(last)) = (t.trim_end_matches('%').parse::<f32>(), positions.last_mut()) {
                    *last = Some((p / 100.0).clamp(0.0, 1.0));
                }
            }
            _ => {
                if let Some(c) = parse_hex_color(tok) {
                    stops.push(c);
                    positions.push(None);
                }
            }
        }
    }

    (stops.len() >= 2).then_some(GradientParts { radial, conic, angle_deg, stops, positions })
}

fn to_bevy_gradient(parts: GradientParts) -> Gradient {
    let at = |i: usize| parts.positions.get(i).copied().flatten();
    if parts.conic {
        let stops = parts
            .stops
            .iter()
            .enumerate()
            .map(|(i, c)| match at(i) {
                Some(p) => bevy::ui::AngularColorStop::new(*c, p * std::f32::consts::TAU),
                None => bevy::ui::AngularColorStop::auto(*c),
            })
            .collect();
        return Gradient::Conic(
            bevy::ui::ConicGradient::new(bevy::ui::UiPosition::CENTER, stops)
                .with_start(parts.angle_deg.to_radians()),
        );
    }
    let stops: Vec<ColorStop> = parts
        .stops
        .iter()
        .enumerate()
        .map(|(i, c)| match at(i) {
            Some(p) => ColorStop::percent(*c, p * 100.0),
            None => ColorStop::auto(*c),
        })
        .collect();
    if parts.radial {
        Gradient::Radial(RadialGradient {
            stops,
            ..default()
        })
    } else {
        Gradient::Linear(LinearGradient::new(parts.angle_deg.to_radians(), stops))
    }
}

/// Every gradient in a value; layers are separated by `;` and the first one
/// written is drawn on top, as in CSS.
fn parse_layers(value: &str) -> Option<Vec<Gradient>> {
    let mut layers: Vec<Gradient> = value
        .split(';')
        .filter_map(parse_gradient_parts)
        .map(to_bevy_gradient)
        .collect();
    // Bevy draws the list in order, so the first written goes last.
    layers.reverse();
    (!layers.is_empty()).then_some(layers)
}

/// Build a [`BackgroundGradient`] from a `gradient="..."` value.
pub fn parse_gradient(value: &str) -> Option<BackgroundGradient> {
    parse_layers(value).map(BackgroundGradient)
}

/// Build a [`BorderGradient`] from a `border_gradient="..."` value: the same
/// syntax as `gradient`, painted over the box's `border`.
pub fn parse_border_gradient(value: &str) -> Option<BorderGradient> {
    parse_layers(value).map(BorderGradient)
}

/// A `glow="18px #8B5CF6"` on an ordinary box: a shadow with no offset that
/// spreads light evenly around it.
pub fn glow_shadow(reach: f32, color: Color) -> ShadowStyle {
    ShadowStyle {
        color,
        x_offset: Val::ZERO,
        y_offset: Val::ZERO,
        spread_radius: Val::Px(reach * 0.15),
        blur_radius: Val::Px(reach),
    }
}

/// Build a [`BoxShadow`] from a `shadow="..."` value. Several shadows are
/// separated by commas (`"0px 2px 4px #0008, 0px 12px 32px #0006"`), which is
/// how a soft, realistic shadow is made: a tight dark one and a wide faint one.
pub fn parse_shadow(value: &str) -> Option<BoxShadow> {
    let all: Vec<ShadowStyle> =
        value.split(',').filter(|s| !is_inset(s)).filter_map(parse_one_shadow).flat_map(|s| s.0).collect();
    (!all.is_empty()).then_some(BoxShadow(all))
}

/// The `inset` shadows among a `shadow` value (`"inset 0 2px 10px #000A"`):
/// cast inside the box rather than behind it, as CSS's are. bevy_ui's
/// `BoxShadow` has no inset kind, so they ride on their own component and
/// only the 2D drawing draws them (`game_ui::draw2d::paint`).
#[derive(Component, Clone, Debug, PartialEq)]
pub struct UiInsetShadows(pub Vec<ShadowStyle>);

pub fn parse_inset_shadows(value: &str) -> Option<UiInsetShadows> {
    let all: Vec<ShadowStyle> = value
        .split(',')
        .filter(|s| is_inset(s))
        .filter_map(|s| parse_one_shadow(&s.replace("inset", " ")))
        .flat_map(|s| s.0)
        .collect();
    (!all.is_empty()).then_some(UiInsetShadows(all))
}

/// A box's `border_style`, `dashed` or `dotted`, with an optional
/// `border_dash="12px 6px"` (dash, then gap, in logical pixels). Without one
/// the pattern follows the border's width, as CSS's does. bevy_ui draws only
/// solid borders, so only the 2D drawing reads this.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct UiBorderStyle {
    pub dotted: bool,
    /// Dash and gap, when given.
    pub pattern: Option<Vec2>,
}

impl UiBorderStyle {
    pub fn parse(style: &str, dash: Option<&str>) -> Option<Self> {
        let dotted = match style.trim().to_ascii_lowercase().as_str() {
            "dashed" => false,
            "dotted" => true,
            _ => return None,
        };
        let pattern = dash.and_then(|d| {
            let v: Vec<f32> = d
                .split_whitespace()
                .filter_map(|t| match parse_val(t) {
                    Some(Val::Px(p)) => Some(p),
                    _ => None,
                })
                .collect();
            match v.as_slice() {
                [dash, gap] => Some(Vec2::new(*dash, *gap)),
                [both] => Some(Vec2::splat(*both)),
                _ => None,
            }
        });
        Some(Self { dotted, pattern })
    }

    /// Dash, gap and round ends for a stroke `width` wide, in the same units.
    /// `scale` turns a given pattern's logical pixels into them.
    pub fn stroke_pattern(&self, width: f32, scale: f32) -> (f32, f32, bool) {
        let w = width.max(1.0);
        match (self.dotted, self.pattern) {
            // A dot as wide as the border, then a dot's worth of space.
            (true, None) => (0.0, w * 2.0, true),
            (true, Some(p)) => (0.0, (p.x + p.y) * scale, true),
            (false, None) => (w * 3.0, w * 2.0, false),
            (false, Some(p)) => (p.x * scale, p.y * scale, false),
        }
    }
}

fn is_inset(one: &str) -> bool {
    one.split_whitespace().any(|t| t.eq_ignore_ascii_case("inset"))
}

fn parse_one_shadow(value: &str) -> Option<BoxShadow> {
    let mut color = Color::srgba(0.0, 0.0, 0.0, 0.5);
    let mut vals: Vec<Val> = Vec::new();

    for tok in value.split_whitespace() {
        if let Some(c) = parse_hex_color(tok) {
            color = c;
        } else if let Some(v) = parse_val(tok) {
            vals.push(v);
        }
    }

    let (x, y, blur, spread) = match vals.as_slice() {
        [x, y, blur, spread] => (*x, *y, *blur, *spread),
        [x, y, blur] => (*x, *y, *blur, Val::ZERO),
        [x, y] => (*x, *y, Val::ZERO, Val::ZERO),
        _ => return None,
    };

    Some(BoxShadow::new(color, x, y, spread, blur))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_border_style_follows_the_width_unless_given_a_pattern() {
        assert!(UiBorderStyle::parse("solid", None).is_none());
        let dashed = UiBorderStyle::parse("dashed", None).unwrap();
        assert_eq!(dashed.stroke_pattern(2.0, 1.0), (6.0, 4.0, false));
        let dotted = UiBorderStyle::parse("Dotted", None).unwrap();
        assert_eq!(dotted.stroke_pattern(3.0, 1.0), (0.0, 6.0, true));
        let given = UiBorderStyle::parse("dashed", Some("12px 6px")).unwrap();
        assert_eq!(given.stroke_pattern(2.0, 2.0), (24.0, 12.0, false));
    }

    #[test]
    fn inset_shadows_are_parted_from_the_ones_behind() {
        let value = "inset 0px 2px 10px #000000AA, 0px 6px 16px #00000088";
        let behind = parse_shadow(value).unwrap();
        assert_eq!(behind.0.len(), 1);
        assert_eq!(behind.0[0].y_offset, Val::Px(6.0));
        let inside = parse_inset_shadows(value).unwrap();
        assert_eq!(inside.0.len(), 1);
        assert_eq!((inside.0[0].y_offset, inside.0[0].blur_radius), (Val::Px(2.0), Val::Px(10.0)));
        assert!(parse_inset_shadows("0px 6px 16px #000").is_none());
        assert!(parse_shadow("inset 0px 2px 4px #000").is_none());
    }
}
