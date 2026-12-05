//! The minimap: the whole file drawn small down the right edge of the editor,
//! a pixel per character and a short bar per line, with a band over the part
//! on screen. Click or drag it to move the view there.
//!
//! It is one image, not a node per line. A file of a few thousand lines would
//! otherwise be a few thousand UI nodes for bevy_ui to lay out, which is the
//! cost the row reconciler in `code_render` exists to avoid. The pixels are
//! drawn on the CPU from the same token colours the text uses, so a theme
//! switch recolours the minimap with everything else.
//!
//! A file taller than the strip scrolls the strip in step with the view (the
//! top of the file at the top of the scroll range, its end at the end), so
//! every line keeps a readable bar instead of the file being squashed to fit.

use std::hash::{DefaultHasher, Hash, Hasher};

use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::ui::ComputedNode;

use bevy::window::SystemCursorIcon;

use crate::cursor_icon::HoverCursor;
use crate::interaction::PASS_THROUGH;
use crate::theme::*;
use crate::UiInteraction;

use super::highlight::tokenize;
use super::layout;
use super::{CodeEditor, SCROLLBAR_W, TAB_WIDTH};

/// Width of the strip, in logical px. One pixel per column, so this is also how
/// many columns of each line it shows.
pub(crate) const WIDTH: f32 = 80.0;
/// Narrowest view that still gets a minimap. Below this the strip would take a
/// large share of the columns the code itself needs.
pub(crate) const MIN_VIEW_W: f32 = 320.0;
/// Vertical px per line.
const PITCH: usize = 3;
/// Height of a line's bar inside its pitch; the remaining px is the gap that
/// keeps consecutive lines apart.
const BAR_H: usize = 2;
/// How often the buffer is hashed to see whether the minimap is stale. Edits
/// reach the buffer from many places (typing, undo, a reload, a rename
/// rewriting an open script), and checking the result is simpler and more
/// reliable than flagging every one of them. A keystroke shows up within this.
const CHECK_EVERY: f32 = 0.15;
/// Bars are drawn a little translucent so the strip reads as an overview and
/// not as a second copy of the text competing with it.
const BAR_ALPHA: u8 = 170;

/// A run of same-coloured, non-blank columns on one line.
struct Run {
    col: u16,
    len: u16,
    rgba: [u8; 4],
}

/// The strip. Holds the per-line runs it last drew from, so scrolling a long
/// file redraws the image without re-highlighting anything.
#[derive(Component)]
pub(crate) struct CodeMinimap {
    editor: Entity,
    image: Entity,
    slider: Entity,
    handle: Option<Handle<Image>>,
    lines: Vec<Vec<Run>>,
    text_hash: u64,
    palette: Option<SyntaxPalette>,
    /// The theme accent the band was last coloured from.
    accent: (u8, u8, u8),
    /// `(text_hash, first line, line count)` of the image on screen.
    drawn: Option<(u64, usize, usize)>,
    next_check: f32,
}

/// Spawn the (hidden) strip for `editor`. It is a child of the code viewport,
/// pass-through like the scrollbar, so presses on it reach the viewport and
/// `code_pointer` decides what they mean.
pub(crate) fn spawn(commands: &mut Commands, editor: Entity) -> Entity {
    let image = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Px(WIDTH),
                height: Val::Px(0.0),
                ..default()
            },
            ImageNode::default(),
            PASS_THROUGH,
            Name::new("code-minimap-image"),
        ))
        .id();
    let (band_fill, band_edge) = band_colors(accent());
    let slider = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                right: Val::Px(0.0),
                top: Val::Px(0.0),
                height: Val::Px(0.0),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(2.0)),
                ..default()
            },
            BackgroundColor(band_fill),
            BorderColor::all(band_edge),
            PASS_THROUGH,
            Name::new("code-minimap-slider"),
        ))
        .id();
    let root = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(SCROLLBAR_W),
                top: Val::Px(0.0),
                bottom: Val::Px(0.0),
                width: Val::Px(WIDTH),
                overflow: Overflow::clip(),
                // Hidden until `code_minimap` finds the toggle on.
                display: Display::None,
                ..default()
            },
            // Opaque, so a long line running under the strip does not show
            // through it.
            BackgroundColor(rgb(window_bg())),
            PASS_THROUGH,
            // Only so the strip can carry its own cursor: the topmost hovered
            // node with one wins. Still pass-through, so the press reaches the
            // code viewport underneath, which is what `code_pointer` reads.
            UiInteraction::default(),
            HoverCursor(SystemCursorIcon::Pointer),
            CodeMinimap {
                editor,
                image,
                slider,
                handle: None,
                lines: Vec::new(),
                text_hash: 0,
                palette: None,
                accent: accent(),
                drawn: None,
                next_check: 0.0,
            },
            Name::new("code-minimap"),
        ))
        .id();
    commands.entity(root).add_children(&[image, slider]);
    root
}

/// Whether `x` (viewport-local, logical px) falls on the minimap strip.
pub(crate) fn contains_x(ed: &CodeEditor, x: f32) -> bool {
    let right = ed.view_w - SCROLLBAR_W;
    ed.minimap_visible() && x >= right - WIDTH && x < right
}

/// Move the view to the line under `y` on a strip `strip_h` tall, centring it.
///
/// A file that fits maps a pixel row to its own line. A longer one maps the
/// strip proportionally, like a scrollbar track: the strip scrolls with the
/// view, so mapping to "the line drawn under the pointer" would move that line
/// as soon as the view moved, and a drag would chase itself.
pub(crate) fn scroll_to(ed: &mut CodeEditor, y: f32, strip_h: f32) {
    let lines = ed.text.len();
    if lines == 0 || strip_h <= 0.0 {
        return;
    }
    let fit = ((strip_h as usize) / PITCH).max(1);
    let line = if lines <= fit {
        y.max(0.0) as usize / PITCH
    } else {
        ((y / strip_h).clamp(0.0, 1.0) * (lines - 1) as f32).round() as usize
    }
    .min(lines - 1);
    let rows = ed.rows();
    let row = layout::row_of(&rows, line, 0);
    let scroll = row.saturating_sub(ed.visible / 2).min(ed.max_scroll(rows.len()));
    if ed.scroll != scroll {
        ed.scroll = scroll;
        ed.dirty = true;
    }
}

/// Keep each strip in step with its editor: shown or hidden, re-highlighted
/// when the text or theme changed, redrawn when the visible window of lines
/// moved, and the on-screen band placed over the lines in view.
pub(crate) fn code_minimap(
    time: Res<Time>,
    mut images: ResMut<Assets<Image>>,
    mut maps: Query<(&mut CodeMinimap, &ComputedNode, &mut Node, &mut BackgroundColor)>,
    editors: Query<&CodeEditor>,
    mut parts: Query<&mut Node, Without<CodeMinimap>>,
    mut image_nodes: Query<&mut ImageNode>,
    mut band: Query<(&mut BackgroundColor, &mut BorderColor), Without<CodeMinimap>>,
) {
    let now = time.elapsed_secs();
    for (mut map, cn, mut node, mut bg) in &mut maps {
        let Ok(ed) = editors.get(map.editor) else {
            continue;
        };
        if !ed.minimap_visible() {
            if node.display != Display::None {
                node.display = Display::None;
            }
            continue;
        }

        let sp = syntax_palette();
        if map.palette != Some(sp) {
            map.palette = Some(sp);
            map.lines.clear();
            bg.0 = rgb(window_bg());
        }
        let acc = accent();
        if map.accent != acc {
            map.accent = acc;
            if let Ok((mut fill, mut edge)) = band.get_mut(map.slider) {
                let (f, e) = band_colors(acc);
                fill.0 = f;
                *edge = BorderColor::all(e);
            }
        }
        if map.lines.is_empty() || now >= map.next_check {
            map.next_check = now + CHECK_EVERY;
            let hash = hash_text(&ed.text);
            if map.lines.is_empty() || hash != map.text_hash {
                map.lines = line_runs(ed);
                map.text_hash = hash;
                map.drawn = None;
            }
        }

        // Shown before its size is read: a hidden node is laid out at zero
        // size, so waiting for a height before showing it waits forever. Its
        // image is 0 px tall until the first raster, so this frame shows only
        // the empty strip.
        if node.display != Display::Flex {
            node.display = Display::Flex;
        }

        // The strip's own height, which is the viewport's: it is pinned top
        // and bottom. Zero until the layout after it was shown.
        let strip_h = cn.size().y * cn.inverse_scale_factor();
        if strip_h <= 0.0 {
            continue;
        }
        let fit = ((strip_h as usize) / PITCH).max(1);
        let lines = map.lines.len();
        let rows = ed.rows();
        let max_scroll = ed.max_scroll(rows.len());
        let first = if lines <= fit || max_scroll == 0 {
            0
        } else {
            let t = (ed.scroll as f32 / max_scroll as f32).clamp(0.0, 1.0);
            ((lines - fit) as f32 * t).round() as usize
        };
        let count = fit.min(lines - first.min(lines));

        if map.drawn != Some((map.text_hash, first, count)) {
            let image = raster(&map.lines[first..first + count]);
            let h = image.height() as f32;
            let handle = match &map.handle {
                Some(handle) => {
                    // Same handle, new pixels: the node keeps pointing at it.
                    let _ = images.insert(handle.id(), image);
                    handle.clone()
                }
                None => {
                    let handle = images.add(image);
                    map.handle = Some(handle.clone());
                    handle
                }
            };
            if let Ok(mut img) = image_nodes.get_mut(map.image) {
                if img.image != handle {
                    img.image = handle;
                }
            }
            if let Ok(mut n) = parts.get_mut(map.image) {
                n.height = Val::Px(h);
            }
            map.drawn = Some((map.text_hash, first, count));
        }

        // The band over the lines in view, in buffer lines so a fold or a
        // wrapped line still covers what is actually on screen.
        let top_line = rows.get(ed.scroll).map_or(0, |r| r.line);
        let last_row = (ed.scroll + ed.visible).min(rows.len()).saturating_sub(1);
        let bottom_line = rows.get(last_row).map_or(top_line, |r| r.line);
        let top = (top_line as f32 - first as f32) * PITCH as f32;
        let height = (bottom_line + 1).saturating_sub(top_line) as f32 * PITCH as f32;
        let drawn_h = (count * PITCH) as f32;
        let top = top.clamp(0.0, drawn_h);
        let height = height.min(drawn_h - top).max(PITCH as f32);
        if let Ok(mut n) = parts.get_mut(map.slider) {
            if n.top != Val::Px(top) {
                n.top = Val::Px(top);
            }
            if n.height != Val::Px(height) {
                n.height = Val::Px(height);
            }
        }
    }
}

/// Fill and border of the on-screen band, from the theme accent. The fill is
/// kept faint so the code bars under it stay readable; the border carries the
/// band's edges.
fn band_colors(accent: (u8, u8, u8)) -> (Color, Color) {
    (rgb(accent).with_alpha(0.12), rgb(accent).with_alpha(0.45))
}

fn hash_text(text: &[String]) -> u64 {
    let mut h = DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

/// Colour every line of the buffer into runs, with the editor's own
/// highlighter (threading its cross-line state, so block comments colour
/// correctly) or the fallback tokenizer.
fn line_runs(ed: &CodeEditor) -> Vec<Vec<Run>> {
    let normal = syntax_palette().normal;
    let mut out = Vec::with_capacity(ed.text.len());
    if let Some(hl) = ed.highlighter.as_ref() {
        let mut st = 0u32;
        for line in &ed.text {
            let (toks, next) = hl(line, st);
            st = next;
            let mut spans: Vec<(&str, [u8; 4])> = Vec::with_capacity(toks.len() + 1);
            let mut off = 0usize;
            for t in toks {
                let end = (off + t.len).min(line.len());
                if end > off && line.is_char_boundary(off) && line.is_char_boundary(end) {
                    spans.push((&line[off..end], t.color.to_srgba().to_u8_array()));
                }
                off = end;
            }
            if off < line.len() && line.is_char_boundary(off) {
                spans.push((&line[off..], rgb_bytes(normal)));
            }
            out.push(runs(spans.into_iter()));
        }
    } else {
        for line in &ed.text {
            let toks = tokenize(line);
            out.push(runs(toks.iter().map(|(s, c)| (s.as_str(), rgb_bytes(*c)))));
        }
    }
    out
}

fn rgb_bytes((r, g, b): (u8, u8, u8)) -> [u8; 4] {
    [r, g, b, 255]
}

/// Turn a line's coloured spans into runs of visible columns. Whitespace is
/// left empty (a tab is [`TAB_WIDTH`] columns of it), which is what makes the
/// strip show the file's indentation and shape.
fn runs<'a>(spans: impl Iterator<Item = (&'a str, [u8; 4])>) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    let mut col = 0usize;
    let max = WIDTH as usize;
    for (text, mut rgba) in spans {
        rgba[3] = BAR_ALPHA;
        for ch in text.chars() {
            if col >= max {
                return out;
            }
            if ch == '\t' {
                col += TAB_WIDTH;
                continue;
            }
            if ch.is_whitespace() {
                col += 1;
                continue;
            }
            match out.last_mut() {
                Some(r) if r.rgba == rgba && r.col as usize + r.len as usize == col => r.len += 1,
                _ => out.push(Run { col: col as u16, len: 1, rgba }),
            }
            col += 1;
        }
    }
    out
}

/// Draw `lines` into an image [`WIDTH`] px wide and [`PITCH`] px per line.
fn raster(lines: &[Vec<Run>]) -> Image {
    let w = WIDTH as usize;
    let h = (lines.len() * PITCH).max(1);
    let mut px = vec![0u8; w * h * 4];
    for (i, runs) in lines.iter().enumerate() {
        let y0 = i * PITCH;
        for r in runs {
            let a = r.col as usize;
            let b = (a + r.len as usize).min(w);
            for y in y0..(y0 + BAR_H).min(h) {
                for x in a..b {
                    let o = (y * w + x) * 4;
                    px[o..o + 4].copy_from_slice(&r.rgba);
                }
            }
        }
    }
    let mut image = Image::new(
        Extent3d { width: w as u32, height: h as u32, depth_or_array_layers: 1 },
        TextureDimension::D2,
        px,
        TextureFormat::Rgba8UnormSrgb,
        // Kept on the CPU too: the next redraw replaces the asset under the
        // same handle, and the copy is small (80 px wide, 3 px per line).
        RenderAssetUsages::default(),
    );
    // Hard pixel edges; filtering would smear a 1 px column into a blur.
    image.sampler = ImageSampler::nearest();
    image
}

#[cfg(test)]
mod tests {
    use super::super::code_editor_for_test as mk;
    use super::*;

    const RED: [u8; 4] = [255, 0, 0, 255];

    #[test]
    fn indentation_and_gaps_stay_empty() {
        let r = runs([("    let a = 1;", RED)].into_iter());
        let cols: Vec<(u16, u16)> = r.iter().map(|r| (r.col, r.len)).collect();
        assert_eq!(cols, [(4, 3), (8, 1), (10, 1), (12, 2)]);
        assert!(r.iter().all(|r| r.rgba[3] == BAR_ALPHA));
    }

    #[test]
    fn a_tab_is_a_full_indent_stop() {
        let r = runs([("\tx", RED)].into_iter());
        assert_eq!((r[0].col as usize, r[0].len), (TAB_WIDTH, 1));
    }

    #[test]
    fn a_long_line_stops_at_the_strip_edge() {
        let long = "x".repeat(500);
        let r = runs([(long.as_str(), RED)].into_iter());
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].len as usize, WIDTH as usize);
    }

    #[test]
    fn the_image_is_one_pitch_per_line() {
        let lines = vec![runs([("ab", RED)].into_iter()), Vec::new(), runs([("c", RED)].into_iter())];
        let img = raster(&lines);
        assert_eq!((img.width(), img.height()), (WIDTH as u32, (3 * PITCH) as u32));
    }

    /// The strip starts hidden, and a hidden node is laid out at zero size.
    /// Waiting for a height before showing it left it hidden for good, while
    /// the text area had already narrowed to make room for it.
    #[test]
    fn a_hidden_strip_is_shown_before_it_has_a_size() {
        use bevy::ecs::system::RunSystemOnce;

        let mut world = World::new();
        world.init_resource::<Time>();
        world.init_resource::<Assets<Image>>();
        let mut ed = mk("fn main() {}");
        ed.show_minimap = true;
        ed.view_w = 800.0;
        let editor = world.spawn(ed).id();
        let strip = spawn(&mut world.commands(), editor);
        world.flush();

        world.run_system_once(code_minimap).unwrap();
        assert_eq!(world.get::<Node>(strip).unwrap().display, Display::Flex);
    }

    #[test]
    fn clicking_a_short_file_centres_the_line_under_the_pointer() {
        let text: Vec<String> = (0..60).map(|i| format!("line {i}")).collect();
        let mut ed = mk(&text.join("\n"));
        ed.visible = 10;
        // Line 40 sits at y = 40 * PITCH on a strip that fits the whole file.
        scroll_to(&mut ed, (40 * PITCH) as f32 + 1.0, 600.0);
        assert_eq!(ed.scroll, 35);
    }

    #[test]
    fn clicking_the_bottom_of_a_long_file_reaches_its_end() {
        let text: Vec<String> = (0..5000).map(|i| format!("line {i}")).collect();
        let mut ed = mk(&text.join("\n"));
        ed.visible = 40;
        scroll_to(&mut ed, 600.0, 600.0);
        assert_eq!(ed.scroll, ed.max_scroll(5000));
    }
}
