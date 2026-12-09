//! Text attributes beyond size and colour: `letter_spacing`, `line_height`,
//! `font_weight`, `font_style`, `font_width`, `text_transform` and
//! `text_wrap`.
//!
//! Each maps onto what Bevy's text already does, so there is no system here,
//! only parsing. Tracking and line height are what make display type read as
//! designed (spaced-out caps on a label, a tight two-line title), and without
//! them a title could only be pulled together with a negative margin.
//!
//! `font_weight` and `font_style` choose a face. With `font="Family Name"`
//! (no file extension) they pick the matching file from every loaded font, so
//! `font="Rajdhani" font_weight="700"` finds `Rajdhani-Bold.ttf` in the
//! project's `fonts/` folder. A `font="fonts/x.ttf"` names one file, which has
//! only its own weight.

use bevy::ecs::system::EntityCommands;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::text::{FontStyle, FontWeight, FontWidth, LetterSpacing, LineBreak, LineHeight};

/// The text attributes an element was written with, parsed.
#[derive(Default, Debug, Clone, PartialEq)]
pub struct Typography {
    pub letter_spacing: Option<LetterSpacing>,
    pub line_height: Option<LineHeight>,
    pub weight: Option<FontWeight>,
    pub style: Option<FontStyle>,
    pub width: Option<FontWidth>,
    pub linebreak: Option<LineBreak>,
}

impl Typography {
    /// `font_size` is the element's own, which `em` spacing is a share of.
    pub fn from_defs(defs: &HashMap<String, String>, font_size: Option<f32>) -> Self {
        let get = |k: &str| defs.get(k).map(|v| v.trim()).filter(|v| !v.is_empty());
        let warn_bad = |k: &str, v: &str, expected: &str| {
            warn!("renzora_ember: {k}=\"{v}\" is not valid; expected {expected}");
        };
        let mut t = Typography::default();
        if let Some(v) = get("letter_spacing") {
            t.letter_spacing = parse_letter_spacing(v, font_size.unwrap_or(DEFAULT_FONT_SIZE));
            if t.letter_spacing.is_none() {
                warn_bad("letter_spacing", v, "a size such as 2px or 0.1em");
            }
        }
        if let Some(v) = get("line_height") {
            t.line_height = parse_line_height(v);
            if t.line_height.is_none() {
                warn_bad("line_height", v, "a multiple such as 1.1, or a size such as 24px");
            }
        }
        if let Some(v) = get("font_weight") {
            t.weight = parse_weight(v);
            if t.weight.is_none() {
                warn_bad("font_weight", v, "100 to 900, or thin, light, normal, medium, semibold, bold, black");
            }
        }
        if let Some(v) = get("font_style") {
            t.style = match v.to_ascii_lowercase().as_str() {
                "normal" => Some(FontStyle::Normal),
                "italic" => Some(FontStyle::Italic),
                "oblique" => Some(FontStyle::Oblique(None)),
                _ => {
                    warn_bad("font_style", v, "normal, italic or oblique");
                    None
                }
            };
        }
        if let Some(v) = get("font_width") {
            t.width = parse_width(v);
            if t.width.is_none() {
                warn_bad("font_width", v, "condensed, normal, expanded or a percentage such as 87.5%");
            }
        }
        if let Some(v) = get("text_wrap") {
            t.linebreak = match v.to_ascii_lowercase().as_str() {
                "wrap" | "word" => Some(LineBreak::WordBoundary),
                "nowrap" | "none" => Some(LineBreak::NoWrap),
                "anywhere" | "char" => Some(LineBreak::AnyCharacter),
                _ => {
                    warn_bad("text_wrap", v, "wrap, nowrap or anywhere");
                    None
                }
            };
        }
        t
    }

    /// Insert the components that are separate from `TextFont` and
    /// `TextLayout` (those two are built by the caller, which owns them).
    pub fn insert(&self, ec: &mut EntityCommands) {
        if let Some(s) = self.letter_spacing {
            ec.insert(s);
        }
        if let Some(h) = self.line_height {
            ec.insert(h);
        }
    }
}

/// The size a text without `font_size` gets, which `em` spacing falls back on.
const DEFAULT_FONT_SIZE: f32 = 20.0;

/// `2px`, `0.1em` (a share of this text's size), `0.1rem` (of the root size)
/// or a bare number of pixels. Bevy only knows the root size, so `em` is
/// turned into pixels here.
fn parse_letter_spacing(v: &str, font_size: f32) -> Option<LetterSpacing> {
    if let Some(n) = v.strip_suffix("rem") {
        return n.trim().parse().ok().map(LetterSpacing::Rem);
    }
    if let Some(n) = v.strip_suffix("em") {
        return n.trim().parse::<f32>().ok().map(|e| LetterSpacing::Px(e * font_size));
    }
    v.strip_suffix("px").unwrap_or(v).trim().parse().ok().map(LetterSpacing::Px)
}

/// A bare number is a multiple of the font size, as in CSS; `px` is exact.
fn parse_line_height(v: &str) -> Option<LineHeight> {
    if let Some(n) = v.strip_suffix("px") {
        return n.trim().parse().ok().map(LineHeight::Px);
    }
    if let Some(n) = v.strip_suffix('%') {
        return n.trim().parse::<f32>().ok().map(|p| LineHeight::RelativeToFont(p / 100.0));
    }
    v.parse().ok().map(LineHeight::RelativeToFont)
}

fn parse_weight(v: &str) -> Option<FontWeight> {
    let named = match v.to_ascii_lowercase().replace(['-', '_', ' '], "").as_str() {
        "thin" => Some(100),
        "extralight" | "ultralight" => Some(200),
        "light" => Some(300),
        "normal" | "regular" => Some(400),
        "medium" => Some(500),
        "semibold" | "demibold" => Some(600),
        "bold" => Some(700),
        "extrabold" | "ultrabold" => Some(800),
        "black" | "heavy" => Some(900),
        _ => None,
    };
    named
        .or_else(|| v.parse::<u16>().ok().filter(|w| (1..=1000).contains(w)))
        .map(FontWeight)
}

fn parse_width(v: &str) -> Option<FontWidth> {
    let named = match v.to_ascii_lowercase().replace(['-', '_', ' '], "").as_str() {
        "ultracondensed" => Some(0.5),
        "extracondensed" => Some(0.625),
        "condensed" => Some(0.75),
        "semicondensed" => Some(0.875),
        "normal" => Some(1.0),
        "semiexpanded" => Some(1.125),
        "expanded" => Some(1.25),
        "extraexpanded" => Some(1.5),
        "ultraexpanded" => Some(2.0),
        _ => None,
    };
    named
        .or_else(|| v.strip_suffix('%').and_then(|p| p.trim().parse::<f32>().ok()).map(|p| p / 100.0))
        .map(FontWidth)
}

/// `text_transform="uppercase"` and friends. Applied to the words as written,
/// so a designer can type labels in normal case and style them as caps. A
/// `{{ }}` binding inside the text is left alone, since changing its case
/// would break the name it reads.
pub fn transform_text(text: &str, mode: &str) -> String {
    let apply = |s: &str| -> String {
        match mode.trim().to_ascii_lowercase().as_str() {
            "uppercase" | "upper" => s.to_uppercase(),
            "lowercase" | "lower" => s.to_lowercase(),
            "capitalize" | "title" => {
                let mut out = String::with_capacity(s.len());
                let mut at_start = true;
                for c in s.chars() {
                    if at_start && c.is_alphabetic() {
                        out.extend(c.to_uppercase());
                        at_start = false;
                    } else {
                        if c.is_whitespace() {
                            at_start = true;
                        }
                        out.push(c);
                    }
                }
                out
            }
            _ => s.to_string(),
        }
    };
    // Transform only the text outside `{{ ... }}`.
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find("{{") {
        out.push_str(&apply(&rest[..open]));
        match rest[open..].find("}}") {
            Some(close) => {
                out.push_str(&rest[open..open + close + 2]);
                rest = &rest[open + close + 2..];
            }
            None => {
                out.push_str(&rest[open..]);
                rest = "";
            }
        }
    }
    out.push_str(&apply(rest));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defs(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn attributes_parse_to_bevy_text_settings() {
        let t = Typography::from_defs(&defs(&[
            ("letter_spacing", "2px"),
            ("line_height", "0.9"),
            ("font_weight", "bold"),
            ("font_style", "italic"),
            ("font_width", "condensed"),
            ("text_wrap", "nowrap"),
        ]), Some(30.0));
        assert_eq!(t.letter_spacing, Some(LetterSpacing::Px(2.0)));
        assert_eq!(t.line_height, Some(LineHeight::RelativeToFont(0.9)));
        assert_eq!(t.weight, Some(FontWeight(700)));
        assert_eq!(t.style, Some(FontStyle::Italic));
        assert_eq!(t.width, Some(FontWidth(0.75)));
        assert_eq!(t.linebreak, Some(LineBreak::NoWrap));
        assert_eq!(parse_letter_spacing("0.1em", 30.0), Some(LetterSpacing::Px(3.0)));
        assert_eq!(parse_letter_spacing("0.2rem", 30.0), Some(LetterSpacing::Rem(0.2)));
        assert_eq!(parse_line_height("24px"), Some(LineHeight::Px(24.0)));
        assert_eq!(parse_weight("650"), Some(FontWeight(650)));
        assert_eq!(parse_weight("heavyish"), None);
    }

    #[test]
    fn case_changes_leave_bindings_alone() {
        assert_eq!(transform_text("score {{ Player.name }} now", "uppercase"), "SCORE {{ Player.name }} NOW");
        assert_eq!(transform_text("double xp rush", "capitalize"), "Double Xp Rush");
    }
}
