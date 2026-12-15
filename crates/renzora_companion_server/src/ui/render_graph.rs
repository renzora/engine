//! The Render screen: the render graph as nodes, in the order they ran.
//!
//! Bevy 0.20's render graph is a set of schedules (`Core3d`, `Core2d`, a
//! camera's custom one), run once per camera. Their systems run inside a
//! `schedule: Core3d` span, so the recorded spans already say which pass ran,
//! in what order, for how long, for every camera. Nothing extra is sent: this
//! screen reads the selected frame, finds each camera's schedule span, and
//! lays its passes out as nodes, numbered in run order and coloured by time
//! (GPU time where Bevy measured the pass, CPU time otherwise).
//!
//! Ported from the engine companion's `ui::render_graph`. The finding of the
//! passes is unchanged; the drawing is egui painter calls instead of ember's
//! node graph widget.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind};

use renzora_companion_proto::frame::{ProfileFrame, Span};

use super::profiler::Profiler;
use super::{short, BAD, FAINT, MUTED, PANEL, WARN};
use crate::capture::Capture;

/// Spacing of passes that ran at once, side by side in a row. `COL_W` is the
/// slot a node sits in (node width + a small gutter); `ROW_H` is the vertical
/// step between waves, which must be large enough for one node plus the wire
/// to the next row.
///
/// Both the column width and the node width are clamped so the whole graph
/// fits the viewport when it can — a widest-wave of six on a 1200 px window
/// shrinks node slots to ~180 px rather than overflowing the right edge and
/// forcing a horizontal scroll to read any single row. Below the minimum, we
/// stop shrinking and let the scroll area do its job.
const COL_W_MAX: f32 = 220.0;
const COL_W_MIN: f32 = 130.0;
const NODE_GUTTER: f32 = 12.0;
const ROW_H: f32 = 76.0;
const NODE_H: f32 = 50.0;
/// Width of the category-tinted strip on the left of a node. Doubles as the
/// visual key to what kind of pass this is (shadow / prepass / lighting /
/// post / UI / compute / sky / other) without a label.
const STRIP_W: f32 = 5.0;
/// Height of the cost bar at the bottom of a node. `heat(ms)` fills it up to
/// `ms / FRAME_BUDGET_MS` of the node's width, so a pass at a quarter of a
/// 60 Hz frame reads as a quarter-full bar before you look at the number.
const COST_BAR_H: f32 = 3.0;
/// 1000 / 60 — the frame a Bevy editor is normally aiming for. Not chosen to
/// shame: any single pass taking a quarter of the budget is worth seeing at
/// a glance, and that is what the cost bar is sized to show.
const FRAME_BUDGET_MS: f64 = 16.666_7;
/// Frames looked back over to decide which systems belong to a render
/// schedule. Enough that a main-world system has run outside the schedule's
/// window at least once, few enough to stay cheap once a second.
const CLASSIFY_FRAMES: usize = 120;
/// Live, the graph is worked out again this often: one that rebuilds every
/// frame cannot be read.
const REFRESH: Duration = Duration::from_secs(1);

/// One pass as the screen shows it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Pass {
    pub name: String,
    pub cpu_ms: f64,
    pub gpu_ms: Option<f32>,
    pub start_ns: u64,
    pub end_ns: u64,
}

/// One camera's run of a render schedule.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ScheduleRun {
    pub schedule: String,
    pub passes: Vec<Pass>,
}

#[derive(Default)]
pub(super) struct RenderGraph {
    runs: Vec<ScheduleRun>,
    camera: usize,
    selected: Option<usize>,
    /// When the runs were worked out, and for which selected frame.
    refreshed: Option<(Instant, Option<u64>)>,
    /// Scroll the graph to its middle on the next draw: a wide graph opened
    /// at its left edge, showing the first row's empty margin.
    center: bool,
}

/// What family of work a pass is doing. The screen's left strip is tinted by
/// this so a reader can tell shadow passes from lighting from post at a
/// glance without having to read the name. Classified by substring matching
/// on the pass name, which is what Bevy's own schedule labels are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Category {
    /// Depth/normal prepass, visibility, early-Z: what the main pass reads.
    Prepass,
    /// Shadow caster passes (directional / point / spot / per-view).
    Shadow,
    /// The main geometry pass: opaque, transmissive, alpha.
    Main,
    /// Sky, atmosphere, clouds, environment prefilter.
    Sky,
    /// Lighting and GI that run after geometry: deferred lighting,
    /// reflections, Solari, SSAO/SSIL applied as a pass.
    Lighting,
    /// Post-processing: tonemap, bloom, DOF, motion blur, TAA, OIT resolve,
    /// upscale.
    Post,
    /// UI, overlays, gizmos, debug draws.
    Ui,
    /// Setup work that is not rendering a view: buffer allocation, GPU
    /// preprocessing, indirect-draw builds, bin unpacking.
    Compute,
    /// Did not match any of the above. Most editor / game custom passes
    /// land here; a slot kept so the colour palette stays finite.
    Other,
}

impl Category {
    /// The accent colour for this category on PANEL. Tuned to be distinct at
    /// a glance (not just a hue shift): shadow is violet, main is green,
    /// lighting is warm amber, post is orange, compute is teal.
    fn color(self) -> Color32 {
        match self {
            Category::Prepass => Color32::from_rgb(90, 180, 200),
            Category::Shadow => Color32::from_rgb(170, 120, 210),
            Category::Main => Color32::from_rgb(120, 200, 130),
            Category::Sky => Color32::from_rgb(130, 170, 230),
            Category::Lighting => Color32::from_rgb(230, 185, 95),
            Category::Post => Color32::from_rgb(230, 135, 90),
            Category::Ui => Color32::from_rgb(170, 175, 190),
            Category::Compute => Color32::from_rgb(95, 190, 180),
            Category::Other => MUTED,
        }
    }

    /// The name shown in the detail line and (when there is room) on hover.
    fn label(self) -> &'static str {
        match self {
            Category::Prepass => "prepass",
            Category::Shadow => "shadow",
            Category::Main => "main",
            Category::Sky => "sky",
            Category::Lighting => "lighting",
            Category::Post => "post",
            Category::Ui => "ui",
            Category::Compute => "compute",
            Category::Other => "other",
        }
    }
}

/// Guess a pass's [`Category`] from its name. The matches are ordered so a
/// name containing both "shadow" and "lighting" lands in the right bucket:
/// shadow passes come first because `per_view_shadow_pass` would otherwise
/// read as main (the "pass" suffix is on every one of these).
fn categorize(name: &str) -> Category {
    let n = name.to_ascii_lowercase();
    // UI / overlay / debug first — a gizmo pass named `overlay_opaque` must
    // not drift into Main just because it has "opaque" in it.
    if n.contains("ui")
        || n.contains("gizmo")
        || n.contains("overlay")
        || n.contains("wireframe")
        || n.contains("outline")
    {
        return Category::Ui;
    }
    if n.contains("shadow") {
        return Category::Shadow;
    }
    if n.contains("prepass") || n.contains("visibility") || n.contains("any_match_filter") {
        return Category::Prepass;
    }
    if n.contains("sky") || n.contains("atmosphere") || n.contains("clouds") || n.contains("environment") {
        return Category::Sky;
    }
    if n.contains("light")
        || n.contains("reflect")
        || n.contains("solari")
        || n.contains("gi_")
        || n.contains("irradiance")
        || n.contains("deferred")
    {
        return Category::Lighting;
    }
    if n.contains("tonemap")
        || n.contains("bloom")
        || n.contains("dof")
        || n.contains("depth_of_field")
        || n.contains("motion_blur")
        || n.contains("temporal_anti_alias")
        || n.contains("taa")
        || n.contains("fxaa")
        || n.contains("smaa")
        || n.contains("ssao")
        || n.contains("ssil")
        || n.contains("oit_resolve")
        || n.contains("upscale")
        || n.contains("volumetric_fog")
        || n.contains("fog")
        || n.contains("post")
    {
        return Category::Post;
    }
    if n.contains("opaque") || n.contains("transmissive") || n.contains("transparent") || n.contains("alpha") {
        return Category::Main;
    }
    if n.contains("allocate_uniforms")
        || n.contains("preprocess")
        || n.contains("unpack_bins")
        || n.contains("build_indir")
        || n.contains("downsample")
        || n.contains("msaa_writeback")
        || n.contains("writeback")
    {
        return Category::Compute;
    }
    Category::Other
}

impl RenderGraph {
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(super) fn ui(&mut self, ui: &mut egui::Ui, capture: &Capture, profiler: &Profiler, live: bool) {
        self.refresh(capture, profiler.selected, live);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Render passes in run order").strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(self.runs.len() > 1, egui::Button::new("Next camera")).clicked() {
                    self.camera = (self.camera + 1) % self.runs.len();
                    self.selected = None;
                    self.center = true;
                }
            });
        });
        let line = match self.runs.get(self.camera) {
            Some(run) => format!(
                "{} · camera {} of {} · {} passes · fill = GPU time where measured, CPU time otherwise",
                run.schedule,
                self.camera + 1,
                self.runs.len(),
                run.passes.len()
            ),
            None => "No render schedule in the recorded frames yet. Connect to a game and record.".to_string(),
        };
        ui.label(RichText::new(line).color(MUTED));
        let Some(run) = self.runs.get(self.camera) else { return };
        let detail = match self.selected.and_then(|i| run.passes.get(i).map(|p| (i, p))) {
            Some((i, pass)) => format!(
                "{} of {}  ·  {}  ·  {}  ·  CPU {:.3} ms  ·  GPU {}  ·  {}",
                i + 1,
                run.passes.len(),
                categorize(&pass.name).label(),
                short(&pass.name),
                pass.cpu_ms,
                pass.gpu_ms.map_or("not timed".into(), |g| format!("{g:.3} ms")),
                pass.name,
            ),
            None => "Click a node to see its times · left strip = category · bottom bar = share of the 16.67 ms frame".into(),
        };
        ui.label(RichText::new(detail).color(MUTED).monospace());
        ui.add_space(6.0);

        let columns = waves(&run.passes);
        // The longest pass of each wave is what the next wave waited for, so
        // the wire from one row to the next is the run's critical path.
        let longest: Vec<usize> = columns
            .iter()
            .map(|wave| *wave.iter().max_by(|a, b| run.passes[**a].cpu_ms.total_cmp(&run.passes[**b].cpu_ms)).unwrap_or(&wave[0]))
            .collect();

        // Fit the graph to the viewport width WITHOUT horizontal scrolling:
        // pick a column width that gives each node at least `COL_W_MIN`
        // pixels, work out how many columns that leaves room for, and wrap
        // a wave that is wider onto a second row (and a third, …). Horizontal
        // scrolling in a graph this dense was the actual complaint: ten
        // concurrent passes fell off the right edge of a 1200 px window and
        // the viewport was mostly blank while rows rearranged around them.
        let viewport = ui.available_width().max(400.0);
        let avail = (viewport - 40.0).max(COL_W_MIN);
        let widest = columns.iter().map(Vec::len).max().unwrap_or(1).max(1) as f32;
        let col_w = (avail / widest).clamp(COL_W_MIN, COL_W_MAX);
        let max_cols_per_row = ((avail / col_w).floor() as usize).max(1);
        let node_w = col_w - NODE_GUTTER;

        // One visual row per `max_cols_per_row` passes of a wave, so a wave
        // of twelve on an eight-wide viewport takes two rows.
        let total_rows: usize = columns.iter().map(|w| w.len().div_ceil(max_cols_per_row)).sum();
        let size = egui::vec2(viewport, 24.0 + total_rows as f32 * ROW_H);
        let mut clicked = None;
        let scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
        self.center = false;
        let selected = self.selected;
        scroll.show(ui, |ui| {
            let (rect, response) = ui.allocate_exact_size(size, Sense::click());
            let painter = ui.painter_at(rect);
            let hover = response.hover_pos();

            // Lay out each wave onto one or more rows. A wave wider than
            // `max_cols_per_row` wraps to the next row at column 0, so the
            // reader sees it as one contiguous block (the next wave begins
            // on a fresh row below the last wrapped chunk).
            let mut boxes: HashMap<usize, Rect> = HashMap::new();
            let mut row = 0usize;
            for wave in &columns {
                for chunk in wave.chunks(max_cols_per_row) {
                    let y = rect.top() + 12.0 + row as f32 * ROW_H;
                    for (col, &i) in chunk.iter().enumerate() {
                        boxes.insert(
                            i,
                            Rect::from_min_size(
                                Pos2::new(rect.left() + 20.0 + col as f32 * col_w, y),
                                egui::vec2(node_w, NODE_H),
                            ),
                        );
                    }
                    row += 1;
                }
            }

            // Wires first so the nodes cover their ends cleanly. The wire
            // runs from the previous wave's longest pass (what the next
            // wave waited for) down to the first pass of the next wave,
            // which is always on a fresh row directly under that wave's
            // longest — so the Z-route is simply a vertical step with a
            // short horizontal offset. Drawing to each pass of the next
            // wave (the old behaviour) turned into a fan of crossing
            // diagonals on a graph with more than a handful of waves.
            for wave_idx in 1..columns.len() {
                let Some(from) = boxes.get(&longest[wave_idx - 1]) else { continue };
                let Some(first_next) = columns[wave_idx].first() else { continue };
                let Some(to) = boxes.get(first_next) else { continue };
                draw_critical_wire(&painter, *from, *to);
            }

            for (i, pass) in run.passes.iter().enumerate() {
                let Some(&node) = boxes.get(&i) else { continue };
                let ms = pass.gpu_ms.map_or(pass.cpu_ms, f64::from);
                let category = categorize(&pass.name);
                let is_selected = selected == Some(i);
                let is_hovered = hover.is_some_and(|p| node.contains(p));
                draw_node(&painter, node, i, pass, ms, category, is_selected, is_hovered);
            }

            if response.clicked() {
                if let Some(pos) = response.interact_pointer_pos() {
                    clicked = Some(boxes.iter().find(|(_, r)| r.contains(pos)).map(|(i, _)| *i));
                }
            }
        });
        if let Some(pick) = clicked {
            self.selected = pick;
        }
    }

    /// Work the runs out again for the selected frame, or the newest while
    /// live, at most once a [`REFRESH`].
    fn refresh(&mut self, capture: &Capture, selected: Option<u64>, live: bool) {
        let stale = match self.refreshed {
            None => true,
            Some((at, for_frame)) => for_frame != selected || (live && selected.is_none() && at.elapsed() >= REFRESH),
        };
        if !stale {
            return;
        }
        self.refreshed = Some((Instant::now(), selected));
        // The newest frame that ran a render schedule, at or before the
        // selection.
        let newest = capture
            .frames
            .iter()
            .rev()
            .filter(|f| selected.is_none_or(|w| f.index <= w))
            .find(|f| f.spans.iter().any(|s| capture.name(s.name).starts_with("schedule: Core")))
            .map(|f| f.index);
        let runs = match newest {
            Some(newest) => {
                let mut frames: Vec<&ProfileFrame> =
                    capture.frames.iter().rev().filter(|f| f.index <= newest).take(CLASSIFY_FRAMES).collect();
                frames.reverse();
                schedule_runs(capture, &frames)
            }
            None => Vec::new(),
        };
        if runs != self.runs {
            // A different set of passes: an index into the old one means
            // nothing now, and the graph has a new shape to open on.
            if runs.get(self.camera).map(|r| r.passes.len()) != self.runs.get(self.camera).map(|r| r.passes.len()) {
                self.selected = None;
                self.center = true;
            }
            self.runs = runs;
            if self.camera >= self.runs.len() {
                self.camera = 0;
            }
        }
    }
}

/// Heat colour for a pass's time: muted at the cold end, warm→hot as the
/// pass gets more expensive. Now used only for the cost bar at the bottom of
/// a node — the body itself stays theme-neutral so the ms number and name
/// stay readable at every cost. Thresholds aim for one visible step per
/// order of magnitude: under 100 µs reads as free, 0.1-0.5 ms is one block
/// of ~30 passes, and anything past 4 ms is a candidate for attention.
fn heat(ms: f64) -> Color32 {
    match ms {
        m if m < 0.1 => Color32::from_rgb(90, 110, 150),
        m if m < 0.5 => Color32::from_rgb(110, 165, 215),
        m if m < 1.5 => Color32::from_rgb(230, 185, 95),
        m if m < 4.0 => Color32::from_rgb(230, 135, 90),
        _ => Color32::from_rgb(220, 90, 85),
    }
}

/// Draw one pass's node: panel body, category strip on the left, the pass
/// name + index up top, the big ms number centred, and a cost bar across the
/// bottom whose width is the pass's share of a 60 Hz frame budget.
fn draw_node(
    painter: &egui::Painter,
    node: Rect,
    index: usize,
    pass: &Pass,
    ms: f64,
    category: Category,
    is_selected: bool,
    is_hovered: bool,
) {
    // Body: theme-neutral panel, one shade up on hover so the pointer gets
    // a response without reading the stroke.
    let body_fill = if is_hovered { FAINT } else { PANEL };
    painter.rect_filled(node, 6.0, body_fill);

    // Category strip on the left: the first thing the eye catches, so shadow
    // passes feel distinct from main geometry without a label.
    let strip = Rect::from_min_size(node.min, egui::vec2(STRIP_W, node.height()));
    painter.rect_filled(strip, 6.0, category.color());
    // Cover the right side of the strip's rounded rect so it reads as a
    // vertical bar flush with the body rather than a floating pill.
    let strip_cap = Rect::from_min_size(
        Pos2::new(node.min.x + STRIP_W * 0.5, node.min.y),
        egui::vec2(STRIP_W * 0.5, node.height()),
    );
    painter.rect_filled(strip_cap, 0.0, category.color());

    // Content area starts after the strip, with a little breathing room.
    let content_left = node.min.x + STRIP_W + 8.0;
    let content_right = node.max.x - 8.0;
    let content_w = (content_right - content_left).max(0.0);

    // Title and ms number live on two lines of their own, so a narrow node
    // just truncates the title instead of overlapping the number. Budget:
    // the ms text and its unit are right-aligned on the lower half and the
    // index + name owns the upper half from the strip to the right padding.
    // At ~6.5 px per proportional char at 12.5 pt, this is how many fit.
    let title_chars = ((content_w / 6.5) as usize).max(4);
    let title: String = format!("{} · {}", index + 1, short(&pass.name)).chars().take(title_chars).collect();
    painter.text(
        Pos2::new(content_left, node.min.y + 5.0),
        Align2::LEFT_TOP,
        title,
        FontId::proportional(12.5),
        Color32::from_gray(225),
    );

    // The ms reading is the thing someone scanning this screen cares about:
    // bottom-right, big, right-aligned so passes of very different costs
    // line up at the decimal point. Shrink the digit font on a narrow node
    // so a wide widest-wave does not clip the number onto the strip.
    let ms_size = if content_w > 110.0 { 17.0 } else { 14.5 };
    let ms_y = node.max.y - COST_BAR_H - 4.0;
    painter.text(
        Pos2::new(content_right, ms_y),
        Align2::RIGHT_BOTTOM,
        format!("{ms:.3}"),
        FontId::monospace(ms_size),
        Color32::WHITE,
    );
    // The unit sits to the LEFT of the number on the same baseline (rather
    // than under it, where the shrunk node had no vertical room for two
    // stacked lines). GPU vs CPU is a load-bearing distinction here: Bevy
    // only measures GPU time for passes whose system name matches the pass,
    // so a CPU row means "the GPU timing has not been attributed", not
    // "this pass was cheap on the GPU". Right-edge of the unit sits one
    // digit's width to the left of the ms number so they do not collide.
    let unit = if pass.gpu_ms.is_some() { "GPU" } else { "CPU" };
    let unit_color = if pass.gpu_ms.is_some() { Color32::from_gray(185) } else { MUTED };
    // Approximate width of "0.000" at ms_size — just enough to clear it.
    let digit_pad = ms_size * 3.3;
    painter.text(
        Pos2::new(content_right - digit_pad, ms_y),
        Align2::RIGHT_BOTTOM,
        unit,
        FontId::proportional(10.5),
        unit_color,
    );

    // Cost bar across the bottom: the pass's share of a 16.67 ms frame.
    // Visible even for cheap passes because anything < 1 % reads as a sliver
    // at the left — that itself is useful information, so it is not clamped
    // to an invisible minimum.
    let bar_y = node.max.y - COST_BAR_H;
    let bar_track = Rect::from_min_size(
        Pos2::new(node.min.x + STRIP_W, bar_y),
        egui::vec2(node.width() - STRIP_W, COST_BAR_H),
    );
    painter.rect_filled(bar_track, 0.0, Color32::from_gray(45));
    let share = (ms / FRAME_BUDGET_MS).min(1.0).max(0.0) as f32;
    if share > 0.0 {
        let bar = Rect::from_min_size(
            Pos2::new(node.min.x + STRIP_W, bar_y),
            egui::vec2((node.width() - STRIP_W) * share, COST_BAR_H),
        );
        // Over budget: the bar saturates in BAD so a single pass eating a
        // whole frame is unmissable on the overview.
        let fill = if ms >= FRAME_BUDGET_MS { BAD } else { heat(ms) };
        painter.rect_filled(bar, 0.0, fill);
    }

    // Selection stroke last so it covers the strip/bar edges.
    if is_selected {
        painter.rect_stroke(node, 6.0, Stroke::new(2.0, WARN), StrokeKind::Outside);
    } else if is_hovered {
        painter.rect_stroke(node, 6.0, Stroke::new(1.0, Color32::from_gray(80)), StrokeKind::Outside);
    }
}

/// The wire that traces the critical path from one wave to the next: out of
/// the bottom of the previous wave's longest pass, down into the gutter
/// between rows, across to the destination column, and down into its top.
///
/// Three straight segments beat a diagonal in a dense graph: the eye tracks
/// the step and the corner reads as "depends on" rather than as a line
/// chasing a point. Both ends of the step are drawn as a small dot so the
/// endpoints are unambiguous even when several wires cluster near one node.
fn draw_critical_wire(painter: &egui::Painter, from: Rect, to: Rect) {
    let start = from.center_bottom();
    let end = to.center_top();
    let mid_y = (start.y + end.y) * 0.5;
    let stroke = Stroke::new(1.5, Color32::from_rgb(120, 125, 140));
    painter.line_segment([start, Pos2::new(start.x, mid_y)], stroke);
    painter.line_segment([Pos2::new(start.x, mid_y), Pos2::new(end.x, mid_y)], stroke);
    painter.line_segment([Pos2::new(end.x, mid_y), end], stroke);
    painter.circle_filled(start, 2.0, stroke.color);
    painter.circle_filled(end, 2.0, stroke.color);
}

/// The render schedule runs in `frame`: one per camera per schedule.
fn runs_in(capture: &Capture, frame: &ProfileFrame) -> Vec<(Span, String)> {
    let mut runs: Vec<(Span, String)> = frame
        .spans
        .iter()
        .filter_map(|s| {
            let schedule = capture.name(s.name).strip_prefix("schedule: ")?;
            matches!(schedule, "Core3d" | "Core2d").then(|| (*s, schedule.to_string()))
        })
        .collect();
    runs.sort_by_key(|(s, _)| s.start_ns);
    runs
}

/// Bookkeeping spans that are not passes: the executor, its condition checks
/// and the command flushes between systems.
fn is_machinery(name: &str) -> bool {
    name == "apply"
        || name.contains("executor")
        || name.starts_with("check_conditions")
        || name.ends_with("(commands)")
        || name.contains("apply_deferred")
        || name == "par_for_each"
}

/// The span names that belong to a render schedule: across `frames`, every run
/// of them fell inside a `Core3d`/`Core2d` window, and at least one did.
///
/// The schedule's systems run on the task pool's threads, not the thread the
/// schedule span is on, and nothing in a span says which world or schedule its
/// system belongs to. With pipelined rendering the main world's systems run on
/// the same threads at the same time, so overlapping the window in one frame
/// proves nothing. Over a hundred frames a main-world system also runs outside
/// every window, and a render system never does.
fn render_schedule_names(capture: &Capture, frames: &[&ProfileFrame]) -> HashSet<u32> {
    let mut windows: Vec<(u64, u64)> =
        frames.iter().flat_map(|f| runs_in(capture, f)).map(|(s, _)| (s.start_ns, s.end_ns)).collect();
    windows.sort_unstable();
    let inside = |s: &Span| {
        let at = windows.partition_point(|w| w.0 <= s.start_ns);
        at > 0 && s.end_ns <= windows[at - 1].1
    };
    let mut seen: HashMap<u32, (u32, u32)> = HashMap::new();
    for span in frames.iter().flat_map(|f| f.spans.iter()) {
        let entry = seen.entry(span.name).or_default();
        if inside(span) {
            entry.0 += 1;
        } else {
            entry.1 += 1;
        }
    }
    seen.into_iter()
        .filter(|(name, (inn, out))| {
            *inn > 0 && *out == 0 && !is_machinery(capture.name(*name)) && !capture.name(*name).starts_with("schedule: ")
        })
        .map(|(name, _)| name)
        .collect()
}

/// Every render schedule run in the newest of `frames`, in the order they
/// started, with the passes that ran in each, on whatever thread.
pub(crate) fn schedule_runs(capture: &Capture, frames: &[&ProfileFrame]) -> Vec<ScheduleRun> {
    let Some(frame) = frames.last() else { return Vec::new() };
    let render = render_schedule_names(capture, frames);
    // Per camera (the k-th run of a frame), every run's passes across the
    // frames, as offsets from the run's start.
    let cameras = runs_in(capture, frame);
    let mut seen: Vec<HashMap<u32, Vec<(u64, u64)>>> = vec![HashMap::new(); cameras.len()];
    let mut run_counts = vec![0usize; cameras.len()];
    for (index, f) in frames.iter().enumerate() {
        // A span finishing just after the frame mark is stored in the next
        // frame, so each frame's runs look at its own spans and the next's.
        let nearby: Vec<&Span> = frames[index..frames.len().min(index + 2)].iter().flat_map(|f| f.spans.iter()).collect();
        for (k, (run, _)) in runs_in(capture, f).into_iter().enumerate().take(cameras.len()) {
            run_counts[k] += 1;
            for span in outer_passes(&nearby, &render, &run) {
                seen[k].entry(span.name).or_default().push((span.start_ns - run.start_ns, span.end_ns - run.start_ns));
            }
        }
    }
    cameras
        .into_iter()
        .enumerate()
        .map(|(k, (_, schedule))| {
            // In at least half the runs: a pass that ran once is noise, and
            // one flickering in and out would rebuild the graph each time.
            let mut passes: Vec<(u64, u64, u32, f64)> = seen[k]
                .iter()
                .filter(|(_, runs)| runs.len() * 2 >= run_counts[k].max(1))
                .map(|(name, runs)| {
                    let mut starts: Vec<u64> = runs.iter().map(|r| r.0).collect();
                    let mut ends: Vec<u64> = runs.iter().map(|r| r.1).collect();
                    starts.sort_unstable();
                    ends.sort_unstable();
                    let cpu = runs.iter().map(|r| r.1.saturating_sub(r.0)).sum::<u64>() as f64 / runs.len() as f64 / 1e6;
                    (starts[starts.len() / 2], ends[ends.len() / 2], *name, cpu)
                })
                .collect();
            // By median start, rounded so two passes a few microseconds apart
            // do not trade places from one refresh to the next; then by name.
            const STEADY_NS: u64 = 50_000;
            passes.sort_by_key(|(start, _, name, _)| (start / STEADY_NS, capture.name(*name).to_string()));
            ScheduleRun {
                schedule,
                passes: passes
                    .into_iter()
                    .map(|(start_ns, end_ns, name, cpu_ms)| {
                        let name = capture.name(name).to_string();
                        Pass { gpu_ms: gpu_for(capture, frame, &name), cpu_ms, start_ns, end_ns, name }
                    })
                    .collect(),
            }
        })
        .collect()
}

/// The passes of one schedule `run`: render-schedule spans inside its time,
/// without the spans nested inside them (a span inside a system is part of
/// that pass, not a pass of its own).
fn outer_passes<'a>(spans: &[&'a Span], render: &HashSet<u32>, run: &Span) -> Vec<&'a Span> {
    let mut inside: Vec<&Span> = spans
        .iter()
        .copied()
        .filter(|s| render.contains(&s.name) && s.start_ns >= run.start_ns && s.end_ns <= run.end_ns)
        .collect();
    inside.sort_by_key(|s| (s.start_ns, s.depth));
    let mut outer: Vec<&Span> = Vec::new();
    for span in inside {
        let nested = outer.iter().any(|o| o.thread == span.thread && o.start_ns <= span.start_ns && span.end_ns <= o.end_ns);
        if !nested {
            outer.push(span);
        }
    }
    outer
}

/// Group passes into waves that ran at the same time: a pass joins the
/// current wave while it starts before every pass in the wave has finished.
pub(crate) fn waves(passes: &[Pass]) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = Vec::new();
    let mut wave_end = 0u64;
    for (i, pass) in passes.iter().enumerate() {
        match out.last_mut() {
            Some(wave) if pass.start_ns < wave_end => {
                wave.push(i);
                wave_end = wave_end.max(pass.end_ns);
            }
            _ => {
                out.push(vec![i]);
                wave_end = pass.end_ns;
            }
        }
    }
    out
}

/// The GPU time Bevy measured for the pass a system records, if its pass name
/// matches the system's own (`main_opaque_pass_3d` for
/// `...::main_opaque_pass_3d`). Passes and systems are named independently,
/// so an unmatched system is simply not timed on the GPU here.
fn gpu_for(capture: &Capture, frame: &ProfileFrame, system: &str) -> Option<f32> {
    let leaf = short(system);
    frame
        .gpu
        .iter()
        .find(|p| {
            let pass = capture.name(p.name);
            pass.rsplit('/').next().unwrap_or(pass) == leaf
        })
        .map(|p| p.ms)
}

#[cfg(test)]
mod tests {
    use super::*;
    use renzora_companion_proto::frame::GpuPass;
    use renzora_companion_proto::wire::GamePacket;

    fn span(thread: u32, name: u32, start_ns: u64, end_ns: u64, depth: u16) -> Span {
        Span { thread, name, start_ns, end_ns, depth }
    }

    /// The schedule span is on the render thread; its systems run on pool
    /// threads, beside a main-world system that overlaps the window in one
    /// frame and runs outside it in the other.
    #[test]
    fn passes_are_found_on_any_thread_and_main_world_systems_are_not() {
        let mut capture = Capture::default();
        capture.receive(
            GamePacket::Names(vec![
                (0, "schedule: Core3d".into()),
                (1, "bevy_core_pipeline::core_3d::main_opaque_pass_3d".into()),
                (2, "bevy_core_pipeline::tonemapping::tonemapping".into()),
                (3, "apply".into()),
                (4, "main_opaque_pass_3d".into()),
                (5, "game::ai".into()),
                (6, "multithreaded executor".into()),
            ]),
            false,
        );
        let frame = |base: u64, ai_at: u64| ProfileFrame {
            spans: vec![
                span(1, 0, base, base + 100, 2),
                span(1, 6, base, base + 100, 3),
                span(1, 3, base + 52, base + 53, 4),
                span(2, 1, base + 10, base + 50, 0),
                span(3, 2, base + 60, base + 80, 0),
                span(4, 5, ai_at, ai_at + 3, 0),
            ],
            gpu: vec![GpuPass { name: 4, ms: 6.9, depth: 0 }],
            ..Default::default()
        };
        let a = frame(0, 55);
        let b = frame(1000, 1200);
        let runs = schedule_runs(&capture, &[&a, &b]);
        assert_eq!(runs.len(), 1);
        let names: Vec<&str> = runs[0].passes.iter().map(|p| short(&p.name)).collect();
        assert_eq!(names, vec!["main_opaque_pass_3d", "tonemapping"]);
        assert_eq!(runs[0].passes[0].gpu_ms, Some(6.9));
        assert_eq!(runs[0].passes[1].gpu_ms, None);
    }

    /// Two passes that start microseconds apart swap places from frame to
    /// frame; the graph built from them must not swap with them.
    #[test]
    fn near_simultaneous_passes_keep_one_order() {
        let mut capture = Capture::default();
        capture.receive(
            GamePacket::Names(vec![
                (0, "schedule: Core3d".into()),
                (1, "game::render::b_pass".into()),
                (2, "game::render::a_pass".into()),
            ]),
            false,
        );
        let frame = |base: u64, a_first: bool| {
            let (a, b) = if a_first { (base + 10_000, base + 12_000) } else { (base + 12_000, base + 10_000) };
            ProfileFrame {
                spans: vec![span(1, 0, base, base + 100_000, 2), span(2, 2, a, a + 5_000, 0), span(3, 1, b, b + 5_000, 0)],
                ..Default::default()
            }
        };
        let order = |frames: &[ProfileFrame]| {
            let refs: Vec<&ProfileFrame> = frames.iter().collect();
            schedule_runs(&capture, &refs)[0].passes.iter().map(|p| p.name.clone()).collect::<Vec<_>>()
        };
        let one = order(&[frame(0, true), frame(1_000_000, false), frame(2_000_000, true)]);
        let two = order(&[frame(0, false), frame(1_000_000, true), frame(2_000_000, false)]);
        assert_eq!(one, two);
        assert_eq!(one, ["game::render::a_pass", "game::render::b_pass"]);
    }

    #[test]
    fn passes_that_overlap_share_a_wave() {
        let pass = |start_ns, end_ns| Pass { name: String::new(), cpu_ms: 0.0, gpu_ms: None, start_ns, end_ns };
        let passes = [pass(0, 10), pass(2, 6), pass(8, 12), pass(12, 20), pass(21, 22)];
        assert_eq!(waves(&passes), vec![vec![0, 1, 2], vec![3], vec![4]]);
    }
}
