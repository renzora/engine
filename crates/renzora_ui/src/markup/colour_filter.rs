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

use bevy::ecs::system::EntityCommands;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use renzora_ui_api::shape::ShapeFilter;

/// A box's own `filter`, before its parents' are added to it.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct UiFilter(pub ShapeFilter);

impl UiFilter {
    pub fn parse(value: &str) -> Option<Self> {
        let mut filter = ShapeFilter::default();
        let mut any = false;
        let mut rest = value.trim();
        while !rest.is_empty() {
            let open = rest.find('(')?;
            let close = rest[open..].find(')')? + open;
            let name = rest[..open].trim();
            let arg = rest[open + 1..close].trim();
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
            any = true;
            rest = rest[close + 1..].trim_start();
        }
        any.then_some(Self(filter))
    }
}

/// Put the `filter` an element's attributes ask for on it.
pub(crate) fn apply(defs: &HashMap<String, String>, ec: &mut EntityCommands) {
    let Some(v) = defs.get("filter").map(|v| v.trim()).filter(|v| !v.is_empty()) else { return };
    match UiFilter::parse(v) {
        Some(f) => {
            ec.insert(f);
        }
        None => warn!(
            "renzora_ui: filter=\"{v}\" is not valid; expected grayscale(..), saturate(..) or brightness(..), like \"grayscale(1) brightness(0.6)\""
        ),
    }
}

/// Take the filter off, so a scene element whose markup changed is drawn from
/// the new markup alone.
pub(crate) fn forget(ec: &mut EntityCommands) {
    ec.remove::<UiFilter>();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn functions_combine_in_any_order() {
        let f = UiFilter::parse("grayscale(100%) brightness(0.6)").unwrap().0;
        assert_eq!(f.saturation, 0.0);
        assert!((f.brightness - 0.6).abs() < 1e-6);
        let g = UiFilter::parse("brightness(50%)  saturate(1.5)").unwrap().0;
        assert_eq!((g.saturation, g.brightness), (1.5, 0.5));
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
