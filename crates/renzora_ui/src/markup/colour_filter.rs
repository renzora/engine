//! `filter="grayscale(1) brightness(0.6)"`: a colour filter over a box and
//! everything inside it, written as in CSS.
//!
//! What a locked card, a spent ability or an unaffordable item is shown with:
//! the whole thing greyed and dimmed, its pictures, frames, glows and text
//! alike, without writing a second set of colours for it. Functions, in any
//! order, each with a number or a percentage:
//!
//! - `grayscale(x)`: 1 (or 100%) is fully grey, 0 leaves the colours alone.
//! - `saturate(x)`: 0 is grey, 1 leaves the colours alone, above 1 strengthens
//!   them.
//! - `brightness(x)`: multiplies the colours; 0.5 is half as bright.
//!
//! A filter inside a filtered box adds to its parent's, as in CSS. Drawn by the
//! 2D shape renderer and the UI's text (`game_ui::draw2d`); on a world sign
//! drawn in mesh mode the text keeps its own colours.
//!
//! `backdrop_filter` is the frosted-glass sibling: the same functions plus
//! `blur()`, applied to what is behind the box instead (see
//! [`UiBackdropFilter`]).
//!
//! `mix_blend_mode="multiply"` blends a box with what is under it, and
//! `"multiply game"` with the game picture under it (see [`UiBlend`]).

use bevy::ecs::system::EntityCommands;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use renzora_ui_api::shape::{ShapeBlend, ShapeFilter};

/// A box's own `filter`, before its parents' are added to it.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct UiFilter(pub ShapeFilter);

impl UiFilter {
    pub fn parse(value: &str) -> Option<Self> {
        match parse_functions(value, false)? {
            (filter, None) => Some(Self(filter)),
            _ => None,
        }
    }
}

/// `backdrop_filter="blur(16px) saturate(1.4) brightness(0.9)"`: frosted
/// glass. The box's fill is laid over a blurred picture of what is behind the
/// canvas, coloured by the same functions as `filter`, so a translucent
/// `background` (`#FFFFFF14`) tints the glass and a clear one leaves it plain.
///
/// "Behind" is what the canvas's camera drew: the game, not other UI in the
/// same canvas, which is drawn after the picture is taken. That is what a
/// HUD or a pause menu over gameplay wants.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct UiBackdropFilter {
    /// The blur's radius in logical pixels (CSS `blur()`).
    pub blur: f32,
    pub filter: ShapeFilter,
}

impl UiBackdropFilter {
    pub fn parse(value: &str) -> Option<Self> {
        let (filter, blur) = parse_functions(value, true)?;
        Some(Self { blur: blur.unwrap_or(0.0), filter })
    }
}

/// `name(amount) name(amount) ...` as a colour filter, and the `blur()` among
/// them when `blur` allows one. None for anything unknown, or nothing at all.
fn parse_functions(value: &str, blur: bool) -> Option<(ShapeFilter, Option<f32>)> {
    let mut filter = ShapeFilter::default();
    let mut radius = None;
    let mut any = false;
    let mut rest = value.trim();
    while !rest.is_empty() {
        let open = rest.find('(')?;
        let close = rest[open..].find(')')? + open;
        let name = rest[..open].trim();
        let arg = rest[open + 1..close].trim();
        if name == "blur" {
            if !blur {
                return None;
            }
            radius = Some(arg.trim_end_matches("px").trim().parse::<f32>().ok()?.max(0.0));
        } else {
            let amount = match arg.strip_suffix('%') {
                Some(p) => p.trim().parse::<f32>().ok()? / 100.0,
                None => arg.parse::<f32>().ok()?,
            }
            .max(0.0);
            match name {
                "grayscale" | "greyscale" => filter.saturation *= 1.0 - amount.min(1.0),
                "saturate" => filter.saturation *= amount,
                "brightness" => filter.brightness *= amount,
                _ => return None,
            }
        }
        any = true;
        rest = rest[close + 1..].trim_start();
    }
    any.then_some((filter, radius))
}

/// Put the `filter` an element's attributes ask for on it.
pub(crate) fn apply(defs: &HashMap<String, String>, ec: &mut EntityCommands) {
    let get = |k: &str| defs.get(k).map(|v| v.trim()).filter(|v| !v.is_empty());
    if let Some(v) = get("filter") {
        match UiFilter::parse(v) {
            Some(f) => {
                ec.insert(f);
            }
            None => warn!(
                "renzora_ui: filter=\"{v}\" is not valid; expected grayscale(..), saturate(..) or brightness(..), like \"grayscale(1) brightness(0.6)\""
            ),
        }
    }
    if let Some(v) = get("backdrop_filter") {
        match UiBackdropFilter::parse(v) {
            Some(f) => {
                ec.insert(f);
            }
            None => warn!(
                "renzora_ui: backdrop_filter=\"{v}\" is not valid; expected blur(..), grayscale(..), saturate(..) or brightness(..), like \"blur(16px) saturate(1.4)\""
            ),
        }
    }
    if let Some(v) = get("mix_blend_mode") {
        match UiBlend::parse(v) {
            Some(b) => {
                ec.insert(b);
            }
            None => warn!(
                "renzora_ui: mix_blend_mode=\"{v}\" is not valid; expected normal, add, multiply, screen, darken, \
                 lighten, overlay or difference, then optionally game, like \"multiply game\""
            ),
        }
    }
}

/// A box's `mix_blend_mode`: how its paint, picture and frame mix with what
/// is under them (see [`ShapeBlend`]).
///
/// Plain (`"multiply"`), the GPU blends the box into what its canvas has drawn
/// before it: other UI. Over the game it can only add light, since the canvas
/// is a picture of its own laid over the game afterwards, so `add`, `screen`
/// and `lighten` brighten the game and `multiply` over a bare patch of the
/// canvas does nothing. With `game` (`"multiply game"`) the box reads the game
/// picture under it instead, as frosted glass does, and every mode, overlay and
/// difference included, mixes with the game; like glass, it then covers UI
/// under it in the same canvas.
///
/// Only the box's own parts: its children and its text are drawn normally.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct UiBlend {
    pub mode: ShapeBlend,
    /// Mixed with the game picture rather than by the GPU.
    pub game: bool,
}

impl UiBlend {
    pub fn parse(value: &str) -> Option<Self> {
        let mut words = value.split_whitespace();
        let mode = ShapeBlend::parse(words.next()?)?;
        let game = match words.next() {
            None => false,
            Some(w) if w.eq_ignore_ascii_case("game") => true,
            Some(_) => return None,
        };
        words.next().is_none().then_some(Self { mode, game })
    }
}

/// Take the filters off, so a scene element whose markup changed is drawn
/// from the new markup alone.
pub(crate) fn forget(ec: &mut EntityCommands) {
    ec.remove::<(UiFilter, UiBackdropFilter, UiBlend)>();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blend_mode_reads_as_in_css_with_game_after_it() {
        assert_eq!(UiBlend::parse("multiply"), Some(UiBlend { mode: ShapeBlend::Multiply, game: false }));
        assert_eq!(UiBlend::parse("Overlay game"), Some(UiBlend { mode: ShapeBlend::Overlay, game: true }));
        assert_eq!(UiBlend::parse("plus-lighter").map(|b| b.mode), Some(ShapeBlend::Add));
        assert_eq!(UiBlend::parse("multiply world"), None);
        assert_eq!(UiBlend::parse("burn"), None);
    }

    #[test]
    fn functions_combine_in_any_order() {
        let f = UiFilter::parse("grayscale(100%) brightness(0.6)").unwrap().0;
        assert_eq!(f.saturation, 0.0);
        assert!((f.brightness - 0.6).abs() < 1e-6);
        let g = UiFilter::parse("brightness(50%)  saturate(1.5)").unwrap().0;
        assert_eq!((g.saturation, g.brightness), (1.5, 0.5));
    }

    #[test]
    fn a_backdrop_takes_a_blur_beside_the_colour_functions() {
        let b = UiBackdropFilter::parse("blur(16px) saturate(140%)").unwrap();
        assert_eq!(b.blur, 16.0);
        assert!((b.filter.saturation - 1.4).abs() < 1e-6);
        assert_eq!(UiBackdropFilter::parse("brightness(0.8)").unwrap().blur, 0.0);
        assert!(UiBackdropFilter::parse("blur(lots)").is_none());
    }

    #[test]
    fn an_unknown_function_or_nothing_at_all_is_refused() {
        assert!(UiFilter::parse("blur(4px)").is_none());
        assert!(UiFilter::parse("   ").is_none());
        assert!(UiFilter::parse("grayscale(").is_none());
    }

    #[test]
    fn a_grey_filter_leaves_no_colour() {
        let f = UiFilter::parse("grayscale(1)").unwrap().0;
        let grey = f.apply(Vec3::new(1.0, 0.2, 0.0));
        assert!((grey.x - grey.y).abs() < 1e-6 && (grey.y - grey.z).abs() < 1e-6);
    }
}
