//! One builder per element: the ember widget for its tag, from its attributes,
//! tied to its value where it has one. See the module docs for the tag list.

use bevy::prelude::*;

use super::source::{bind_bool, bind_choice, bind_number, bind_text, NumberMap, Source};
use super::{Attrs, ElementKind, MarkupElement};
use crate::font::EmberFonts;
use crate::theme::text_muted;
use crate::widgets::*;

/// What [`build`] made.
pub(super) struct Built {
    pub widget: Entity,
    /// Stretch the widget to the element's width (it was sized for an
    /// inspector row).
    pub fill_width: bool,
    /// Also fill the element's height, when the template sets one.
    pub fill_height: bool,
}

impl Built {
    fn fixed(widget: Entity) -> Self {
        Self { widget, fill_width: false, fill_height: false }
    }
    fn filling(widget: Entity) -> Self {
        Self { widget, fill_width: true, fill_height: false }
    }
    /// Fills the element both ways: a code editor, a scroll area.
    fn tall(widget: Entity) -> Self {
        Self { widget, fill_width: true, fill_height: true }
    }
}

fn tone(attrs: &Attrs) -> Tone {
    match attrs.text("tone") {
        "info" => Tone::Info,
        "success" => Tone::Success,
        "warn" | "warning" => Tone::Warn,
        "error" => Tone::Error,
        _ => Tone::Neutral,
    }
}

/// A `<range>`'s two thumbs as fractions of its track. Like `<knob>` and
/// `<fader>`, the widget works in 0..1 and `min`/`max` say what `low` and
/// `high` are measured in. Without them `low="20" high="70"` clamped both
/// thumbs to the far end, where they drew as one.
pub(super) fn range_thumbs(a: &Attrs) -> (f32, f32) {
    let (min, max) = (a.number("min", 0.0), a.number("max", 1.0));
    let span = max - min;
    let unit = |v: f32| if span.abs() > f32::EPSILON { (v - min) / span } else { 0.0 };
    (unit(a.number("low", min + 0.25 * span)), unit(a.number("high", min + 0.75 * span)))
}

/// A plain column holding `children`, for a container's content.
fn column(commands: &mut Commands, children: &[Entity]) -> Entity {
    let content = commands
        .spawn((Node { flex_direction: FlexDirection::Column, width: Val::Percent(100.0), ..default() }, Name::new("content")))
        .id();
    commands.entity(content).add_children(children);
    content
}

/// A choice's labels and the value each stands for. `values` defaults to the
/// labels. With no `options`, a `language` element lists the loaded packs and a
/// `ui_theme` element the game's themes.
pub(super) fn choice_options(el: &MarkupElement, themes: &[String]) -> (Vec<String>, Vec<String>) {
    if !el.attrs.has("options") {
        if el.source == Source::Setting("language".into()) {
            let packs = renzora_lang_api::available();
            return (
                packs.iter().map(|p| p.name.clone()).collect(),
                packs.iter().map(|p| p.code.clone()).collect(),
            );
        }
        if el.source == Source::Setting("ui_theme".into()) {
            return (themes.to_vec(), themes.to_vec());
        }
    }
    let labels = el.attrs.list("options");
    let values = if el.attrs.has("values") { el.attrs.list("values") } else { labels.clone() };
    (labels, values)
}

fn refs(items: &[String]) -> Vec<&str> {
    items.iter().map(String::as_str).collect()
}

/// What a tag builds when this build leaves its widget out (one of ember's
/// heavy-widget features is off, which a lean export does when the scan finds
/// no use of it). A visible note, and a warning naming the export toggle,
/// rather than a blank box nobody can explain.
#[allow(dead_code)]
fn left_out(commands: &mut Commands, fonts: &EmberFonts, tag: &str, toggle: &str) -> Built {
    warn!("[markup] <{tag}> is not in this build: turn on \"{toggle}\" in the export's Features tab");
    let note = commands
        .spawn((
            Text::new(format!("<{tag}> is not in this build")),
            crate::font::ui_font(&fonts.ui, 11.0),
            TextColor(crate::theme::rgb(text_muted())),
        ))
        .id();
    Built::fixed(note)
}

pub(super) fn build(
    commands: &mut Commands,
    fonts: &EmberFonts,
    themes: &[String],
    el: &MarkupElement,
    children: Vec<Entity>,
    depth: usize,
) -> Built {
    let a = &el.attrs;
    let ui = &fonts.ui;
    let source = el.source.clone();
    match el.kind {
        // ── Values ──────────────────────────────────────────────────────────
        ElementKind::Dropdown | ElementKind::Segmented | ElementKind::Radio => {
            let (labels, values) = choice_options(el, themes);
            let selected = a.count("selected", 0);
            let w = match el.kind {
                ElementKind::Dropdown => dropdown(commands, fonts, &refs(&labels), selected),
                ElementKind::Segmented => segmented(commands, ui, &refs(&labels), selected),
                _ => radio_group(commands, ui, &refs(&labels), selected),
            };
            bind_choice(commands, w, source, values);
            Built::fixed(w)
        }
        ElementKind::Switch => {
            let w = toggle_switch(commands, a.starts_on());
            bind_bool(commands, w, source);
            Built::fixed(w)
        }
        ElementKind::Checkbox => {
            let w = checkbox(commands, a.starts_on());
            bind_bool(commands, w, source);
            Built::fixed(w)
        }
        ElementKind::Slider => {
            let (min, max) = (a.number("min", 0.0), a.number("max", 1.0));
            let w = slider_ranged(commands, a.number("value", min), min, max);
            bind_number(commands, w, source, NumberMap { unit_range: None, step: a.number("step", 0.0) });
            Built::filling(w)
        }
        ElementKind::Fader | ElementKind::Knob => {
            // Both work in 0..1; `min`/`max` give the range of what they drive.
            let (min, max) = (a.number("min", 0.0), a.number("max", 1.0));
            let start = a.number("value", min);
            let unit = if (max - min).abs() > f32::EPSILON { (start - min) / (max - min) } else { 0.0 };
            let w = if el.kind == ElementKind::Fader {
                if a.text("direction") == "horizontal" {
                    fader_horizontal(commands, unit)
                } else {
                    fader(commands, unit)
                }
            } else {
                #[cfg(feature = "gauge")]
                {
                    knob(commands, unit)
                }
                #[cfg(not(feature = "gauge"))]
                return left_out(commands, fonts, "knob", "Gauge and knob");
            };
            bind_number(commands, w, source, NumberMap { unit_range: Some((min, max)), step: a.number("step", 0.0) });
            Built::fixed(w)
        }
        ElementKind::SpinSlider => {
            let (min, max) = (a.number("min", 0.0), a.number("max", 1.0));
            let w = spin_slider(commands, ui, a.text("label"), a.number("value", min), min, max);
            bind_number(commands, w, source, NumberMap { unit_range: None, step: a.number("step", 0.0) });
            Built::filling(w)
        }
        ElementKind::DragValue => {
            let step = a.number("step", 0.1);
            let w = drag_value(commands, ui, a.text("label"), text_muted(), a.number("value", 0.0), step);
            bind_number(commands, w, source, NumberMap { unit_range: None, step: 0.0 });
            Built::fixed(w)
        }
        ElementKind::Field | ElementKind::Password | ElementKind::Search => {
            let (placeholder, value) = (a.text("placeholder"), a.text("value"));
            let w = match el.kind {
                ElementKind::Field => text_input(commands, ui, placeholder, value),
                ElementKind::Password => password_input(commands, ui, placeholder, value),
                _ => search_input(commands, fonts, placeholder, value),
            };
            bind_text(commands, w, source);
            Built::filling(w)
        }

        // ── Interactive, with their own state ───────────────────────────────
        ElementKind::Toggle => Built::fixed(toggle(commands, a.starts_on())),
        ElementKind::Stepper => {
            Built::fixed(number_stepper(commands, ui, a.number("value", 0.0), a.number("step", 1.0)))
        }
        ElementKind::Range => {
            let (low, high) = range_thumbs(a);
            Built::filling(range(commands, low, high))
        }
        ElementKind::XyPad => Built::fixed(xy_pad(commands, a.number("x", 0.5), a.number("y", 0.5))),
        ElementKind::Vector => {
            // Tag names cannot hold digits, so one `<vector>` sized by its values.
            let v = a.numbers("value");
            let at = |i: usize| v.get(i).copied().unwrap_or(0.0);
            Built::filling(match v.len() {
                0..=2 => vec2_edit(commands, ui, at(0), at(1)),
                3 => vec3_edit(commands, ui, at(0), at(1), at(2)),
                _ => vec4_edit(commands, ui, at(0), at(1), at(2), at(3)),
            })
        }
        ElementKind::ColorPicker => {
            let c = a.numbers("color");
            let at = |i: usize| c.get(i).copied().unwrap_or(128.0).clamp(0.0, 255.0) as u8;
            Built::fixed(color_picker(commands, (at(0), at(1), at(2))))
        }
        #[cfg(feature = "color_picker")]
        ElementKind::HsvPicker => Built::fixed(hsv_picker(
            commands,
            a.number("hue", 0.6),
            a.number("saturation", 0.7),
            a.number("value", 0.9),
        )),
        #[cfg(not(feature = "color_picker"))]
        ElementKind::HsvPicker => left_out(commands, fonts, "hsv_picker", "Colour picker"),
        #[cfg(feature = "curve_editor")]
        ElementKind::Curve => {
            let p = a.numbers("points");
            let at = |i: usize, d: f32| p.get(i).copied().unwrap_or(d);
            Built::fixed(curve_editor(commands, Vec2::new(at(0, 0.25), at(1, 0.1)), Vec2::new(at(2, 0.75), at(3, 0.9))))
        }
        #[cfg(not(feature = "curve_editor"))]
        ElementKind::Curve => left_out(commands, fonts, "curve", "Curve editor"),
        ElementKind::Multiline => Built::tall(textarea(commands, ui, a.text("placeholder"), &a.prose("value"))),
        ElementKind::TagsInput => {
            let tags = a.list("tags");
            Built::filling(tags_input(commands, fonts, &refs(&tags)))
        }
        ElementKind::MultiSelect => {
            let items = a.items();
            let on: Vec<bool> = {
                let picked = a.list("selected");
                items.iter().map(|i| picked.contains(i)).collect()
            };
            Built::fixed(multi_select(commands, ui, &refs(&items), &on))
        }
        ElementKind::ListGroup => {
            let items = a.items();
            Built::fixed(list_group(commands, ui, &refs(&items), a.count("active", 0)))
        }
        ElementKind::Pagination => {
            Built::fixed(pagination(commands, ui, a.count("pages", 5), a.count("active", 0)))
        }
        ElementKind::Hamburger => {
            let items = a.items();
            Built::fixed(hamburger(commands, fonts, &refs(&items)))
        }
        ElementKind::IconButton => Built::fixed(icon_button(commands, fonts, a.text("icon"))),
        ElementKind::IconLabelButton => {
            Built::fixed(icon_label_button(commands, fonts, a.text("icon"), a.text("label")))
        }

        // ── Display ─────────────────────────────────────────────────────────
        ElementKind::Badge => Built::fixed(badge(commands, ui, a.text("text"), tone(a))),
        ElementKind::Chip => Built::fixed(chip(commands, fonts, a.text("text"))),
        ElementKind::Alert => Built::filling(alert(commands, fonts, tone(a), a.text("title"), a.text("text"))),
        ElementKind::Toast => Built::fixed(toast(commands, fonts, tone(a), a.text("text"))),
        ElementKind::Validation => {
            Built::fixed(validation(commands, fonts, tone(a), a.text("value"), a.text("text")))
        }
        ElementKind::Card => Built::fixed(card(commands, ui, a.text("title"), a.text("text"))),
        ElementKind::Divider => Built::filling(divider(commands)),
        ElementKind::Spinner => Built::fixed(spinner(commands)),
        ElementKind::Skeleton => {
            // `length`/`thickness`, since `width`/`height` style the element.
            Built::fixed(skeleton(commands, a.number("length", 160.0), a.number("thickness", 12.0)))
        }
        ElementKind::Progress => Built::filling(if a.flag("indeterminate") {
            progress_indeterminate(commands, a.number("length", 160.0), a.number("thickness", 6.0))
        } else {
            progress(commands, a.number("value", 0.0))
        }),
        #[cfg(feature = "gauge")]
        ElementKind::Gauge => Built::fixed(gauge(commands, fonts, a.number("value", 0.0))),
        #[cfg(not(feature = "gauge"))]
        ElementKind::Gauge => left_out(commands, fonts, "gauge", "Gauge and knob"),
        ElementKind::FloatingLabel => {
            Built::filling(floating_label(commands, ui, a.text("label"), a.text("value")))
        }
        ElementKind::InputGroup => {
            Built::filling(input_group(commands, ui, a.text("addon"), a.text("placeholder")))
        }
        ElementKind::Breadcrumb => {
            let items = a.items();
            Built::fixed(breadcrumb(commands, fonts, &refs(&items)))
        }
        ElementKind::Navbar => {
            let links = a.list("links");
            Built::filling(navbar(commands, fonts, a.text("brand"), &refs(&links)))
        }
        ElementKind::Table => {
            // `rows="a,b;c,d"`: rows split by `;`, cells by `,`.
            let headers = a.list("headers");
            let rows: Vec<Vec<String>> = a
                .text("rows")
                .split(';')
                .filter(|r| !r.trim().is_empty())
                .map(|r| r.split(',').map(|c| c.trim().to_string()).collect())
                .collect();
            let row_refs: Vec<Vec<&str>> = rows.iter().map(|r| refs(r)).collect();
            let row_slices: Vec<&[&str]> = row_refs.iter().map(Vec::as_slice).collect();
            Built::fixed(table(commands, ui, &refs(&headers), &row_slices))
        }
        // Flex tracks share out the element's width, so it fills.
        ElementKind::Grid => Built::filling(grid(commands, ui, a.count("count", 6), a.count("columns", 3))),
        ElementKind::Markdown => Built::filling(markdown_view(commands, fonts, &a.prose("text"))),
        ElementKind::CodeBlock => Built::filling(code_block(commands, fonts, &a.prose("text"))),
        #[cfg(feature = "code_editor")]
        ElementKind::CodeEditor => Built::tall(code_editor(commands, &a.prose("text"))),
        #[cfg(not(feature = "code_editor"))]
        ElementKind::CodeEditor => left_out(commands, fonts, "code_editor", "Code editor"),
        #[cfg(feature = "chart")]
        ElementKind::LineChart => Built::fixed(line_chart(commands, fonts, &a.numbers("values"))),
        #[cfg(feature = "chart")]
        ElementKind::BarChart => Built::fixed(bar_chart(commands, &a.numbers("values"))),
        #[cfg(feature = "chart")]
        ElementKind::Sparkline => Built::fixed(sparkline(commands, &a.numbers("values"))),
        #[cfg(not(feature = "chart"))]
        ElementKind::LineChart | ElementKind::BarChart | ElementKind::Sparkline => {
            let tag = match el.kind {
                ElementKind::LineChart => "line_chart",
                ElementKind::BarChart => "bar_chart",
                _ => "sparkline",
            };
            left_out(commands, fonts, tag, "Charts")
        }
        #[cfg(feature = "waveform")]
        ElementKind::Waveform => Built::fixed(waveform(commands, &a.numbers("values"))),
        #[cfg(not(feature = "waveform"))]
        ElementKind::Waveform => left_out(commands, fonts, "waveform", "Waveform and audio player"),
        ElementKind::VuMeter => Built::fixed(vu_meter(commands)),
        ElementKind::MixerStrip => {
            Built::fixed(mixer_strip(commands, fonts, a.text("label"), a.number("value", 0.8)))
        }

        // ── Containers ──────────────────────────────────────────────────────
        ElementKind::Accordion => {
            let content = column(commands, &children);
            Built::filling(accordion_section(commands, fonts, a.text("title"), content, a.flag("open")))
        }
        ElementKind::Scroll => {
            let content = column(commands, &children);
            Built::tall(scroll_view(commands, content))
        }
        ElementKind::Tabs => {
            // One tab per markup child, labelled from `labels` in order.
            let labels = a.list("labels");
            Built::tall(tabs(commands, ui, &refs(&labels), children))
        }
        ElementKind::Popover => {
            let content = column(commands, &children);
            Built::fixed(popover(commands, fonts, a.text("label"), content))
        }
        ElementKind::Tree => {
            Built::filling(tree_node(commands, fonts, a.text("label"), depth, children, a.flag("open")))
        }
    }
}
