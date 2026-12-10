//! Attribute helpers for building a node: `{prop}` substitution, design
//! tokens, values compiled through the parser, and the parsed style that maps
//! onto a `Node` and its colour and text slots.

use bevy::platform::collections::HashMap;
use bevy::prelude::*;

use crate::markup::parse::{AssetServerAdaptor, AttrTokens, Attribute, StyleAttr, TemplateProperties, XNode};

/// Parse a `text_align="..."` value.
pub(super) fn parse_text_align(v: &str) -> Option<bevy::text::Justify> {
    use bevy::text::Justify;
    match v.trim().to_ascii_lowercase().as_str() {
        "left" | "start" => Some(Justify::Left),
        "center" | "centre" | "middle" => Some(Justify::Center),
        "right" | "end" => Some(Justify::Right),
        "justify" | "justified" => Some(Justify::Justified),
        _ => None,
    }
}

/// Parse a `fill_dir="..."` value into the edge a fill grows from.
///
/// Both the underscored and hyphenated spellings are accepted because markup
/// attributes elsewhere use hyphens and component fields use underscores, and
/// guessing wrong here fails silently as a bar that drains the wrong way.
pub(super) fn parse_progress_direction(v: &str) -> Option<crate::game_ui::components::ProgressDirection> {
    use crate::game_ui::components::ProgressDirection as D;
    match v.trim().to_ascii_lowercase().replace('-', "_").as_str() {
        "left_to_right" | "ltr" | "right" => Some(D::LeftToRight),
        "right_to_left" | "rtl" | "left" => Some(D::RightToLeft),
        "bottom_to_top" | "btt" | "up" => Some(D::BottomToTop),
        "top_to_bottom" | "ttb" | "down" => Some(D::TopToBottom),
        _ => None,
    }
}

/// Resolve one `AttrTokens` (a `key="{prop}"` style attribute) using the
/// current property scope. Wraps `AttrTokens::compile`.
pub(super) fn compile_attr(
    tokens: &AttrTokens,
    props: &TemplateProperties,
    adapter: &mut AssetServerAdaptor,
) -> Option<Attribute> {
    tokens.compile(props, adapter)
}

/// Parse one attribute written as `prefix:key="value"`, as the template parser
/// would have. Goes through `AttrTokens::compile`, the parser's own entry for
/// a value known only at build time, with the value as its one property.
pub(super) fn parse_attribute(
    prefix: Option<&str>,
    key: &str,
    value: &str,
    adapter: &mut AssetServerAdaptor,
) -> Option<Attribute> {
    const SLOT: &str = "__value";
    let mut props = TemplateProperties::default();
    props.insert(SLOT.to_string(), value.to_string());
    AttrTokens {
        prefix: prefix.map(str::to_string),
        ident: key.to_string(),
        key: SLOT.to_string(),
    }
    .compile(&props, adapter)
}

/// The attributes design tokens give an element, as `(key, value)` with the
/// tokens resolved: first those of the attribute sets its `class` and
/// `text_style` name, leaving out any the element writes itself (its own
/// always win), then each of its own attributes that names a `$token`.
pub(super) fn token_attributes(node: &XNode, defs: &HashMap<String, String>) -> Vec<(String, String)> {
    let class = defs.get("class").map(String::as_str);
    let text_style = defs.get("text_style").map(String::as_str);
    let has_tokens = defs.iter().any(|(k, v)| v.contains('$') && k != "text_style");
    if class.is_none() && text_style.is_none() && !has_tokens {
        return Vec::new();
    }
    let tokens = crate::markup::tokens::current();
    let mut out = Vec::new();
    if class.is_some() || text_style.is_some() {
        let written: bevy::platform::collections::HashSet<String> = node
            .attr_spans
            .iter()
            .map(|a| match &a.prefix {
                Some(p) => format!("{p}:{}", a.key_ident),
                None => a.key_ident.clone(),
            })
            .collect();
        for (k, v) in tokens.sets_for(class, text_style) {
            if !written.contains(&k) {
                out.push((k, v));
            }
        }
    }
    for (k, v) in defs {
        if v.contains('$') && k != "class" && k != "text_style" {
            out.push((k.clone(), tokens.resolve(v)));
        }
    }
    out
}

/// Replace build-time `{key}` occurrences in `s` with `props[key]`.
///
/// **Runtime bindings `{{ ... }}` are passed through verbatim.** They are a
/// different mechanism (resolved every frame against live ECS components by
/// `binding::update_text_bindings`), so the build-time pass must not touch
/// them. A `{{` always wins over a single `{`.
pub(crate) fn substitute_text(s: &str, props: &TemplateProperties) -> String {
    if !s.contains('{') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '{' {
            out.push(c);
            continue;
        }
        // Runtime binding `{{ ... }}`: copy through (both braces, the body and
        // the closing `}}`) untouched and leave it for the binding system.
        if chars.peek() == Some(&'{') {
            out.push('{');
            out.push(chars.next().unwrap()); // second '{'
            while let Some(pc) = chars.next() {
                out.push(pc);
                if pc == '}' && chars.peek() == Some(&'}') {
                    out.push(chars.next().unwrap()); // closing second '}'
                    break;
                }
            }
            continue;
        }
        let mut key = String::new();
        let mut closed = false;
        for pc in chars.by_ref() {
            if pc == '}' {
                closed = true;
                break;
            }
            key.push(pc);
        }
        if !closed {
            // Unterminated `{...`: emit literally.
            out.push('{');
            out.push_str(&key);
            continue;
        }
        let key = key.trim();
        if let Some(v) = props.get(key) {
            out.push_str(v);
        }
        // If unknown, drop silently.
    }
    out
}

/// True if `s` contains a runtime binding token `{{ ... }}`.
pub(super) fn has_binding(s: &str) -> bool {
    s.contains("{{")
}

/// Stamp the style attributes that are components of their own: `zindex`,
/// `global_zindex`, `outline` and `text_shadow`. The parser read all four and
/// `apply_style` dropped them, so a template could set them and see nothing.
pub(super) fn apply_component_style(style: &StyleAttr, ec: &mut EntityCommands) {
    match style {
        StyleAttr::Zindex(z) => {
            ec.insert(*z);
        }
        StyleAttr::GlobalZIndex(z) => {
            ec.insert(*z);
        }
        StyleAttr::Outline(o) => {
            ec.insert(*o);
        }
        StyleAttr::TextShadow(s) => {
            ec.insert(*s);
        }
        _ => {}
    }
}

/// Update a partial `Node` (and the color/text "side" slots) from one parsed
/// style attribute.
pub(super) fn apply_style(
    style: &StyleAttr,
    n: &mut Node,
    bg: &mut Option<Color>,
    border: &mut Option<Color>,
    border_radius_rect: &mut Option<UiRect>,
    font_size: &mut Option<f32>,
    font_color: &mut Option<Color>,
) {
    use StyleAttr as S;
    match style {
        S::Display(d) => n.display = *d,
        S::Position(p) => n.position_type = *p,
        S::Left(v) => n.left = *v,
        S::Right(v) => n.right = *v,
        S::Top(v) => n.top = *v,
        S::Bottom(v) => n.bottom = *v,
        S::Width(v) => n.width = *v,
        S::Height(v) => n.height = *v,
        S::MinWidth(v) => n.min_width = *v,
        S::MinHeight(v) => n.min_height = *v,
        S::MaxWidth(v) => n.max_width = *v,
        S::MaxHeight(v) => n.max_height = *v,
        S::AspectRatio(f) => n.aspect_ratio = Some(*f),
        S::AlignItems(a) => n.align_items = *a,
        S::JustifyItems(a) => n.justify_items = *a,
        S::AlignSelf(a) => n.align_self = *a,
        S::JustifySelf(a) => n.justify_self = *a,
        S::AlignContent(a) => n.align_content = *a,
        S::JustifyContent(a) => n.justify_content = *a,
        S::Margin(r) => n.margin = *r,
        S::Padding(r) => n.padding = *r,
        S::FlexDirection(d) => n.flex_direction = *d,
        S::FlexWrap(w) => n.flex_wrap = *w,
        S::FlexGrow(f) => n.flex_grow = *f,
        S::FlexShrink(f) => n.flex_shrink = *f,
        S::FlexBasis(v) => n.flex_basis = *v,
        S::RowGap(v) => n.row_gap = *v,
        S::ColumnGap(v) => n.column_gap = *v,
        S::Border(r) => n.border = *r,
        S::BorderColor(c) => *border = Some(*c),
        S::BorderRadius(r) => *border_radius_rect = Some(*r),
        S::Background(c) => *bg = Some(*c),
        // Clamp to a finite, sane range. A malformed markup value (e.g. a
        // huge number that overflows to inf) would otherwise produce
        // infinite/NaN text dimensions and crash bevy_ui's layout
        // (`BorderRadius::resolve` panics clamping against NaN).
        S::FontSize(f) => {
            let v = if f.is_finite() { f.clamp(1.0, 512.0) } else { 16.0 };
            *font_size = Some(v);
        }
        S::FontColor(c) => *font_color = Some(*c),
        S::GridAutoFlow(g) => n.grid_auto_flow = *g,
        S::GridTemplateRows(v) => n.grid_template_rows = v.clone(),
        S::GridTemplateColumns(v) => n.grid_template_columns = v.clone(),
        S::GridAutoRows(v) => n.grid_auto_rows = v.clone(),
        S::GridAutoColumns(v) => n.grid_auto_columns = v.clone(),
        S::GridRow(g) => n.grid_row = *g,
        S::GridColumn(g) => n.grid_column = *g,
        S::Overflow(o) => n.overflow = *o,
        S::OverflowClipMargin(m) => n.overflow_clip_margin = *m,
        // Components rather than `Node` fields (z-index, outline, text
        // shadow) are stamped by `apply_component_style`. Hover/pressed are
        // collected into `Interactive`, fonts are read from `defs`, and the
        // animation knobs belong to sprite atlases.
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_align_values() {
        use bevy::text::Justify;
        assert_eq!(parse_text_align("center"), Some(Justify::Center));
        assert_eq!(parse_text_align(" Right "), Some(Justify::Right));
        assert_eq!(parse_text_align("middleish"), None);
    }
}
