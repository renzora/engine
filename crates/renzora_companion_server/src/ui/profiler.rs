//! The Profiler screen: a frame graph, a zoomable timeline, the slowest spans.
//!
//! Ported from the engine companion's `ui::profiler`, which drew both graphs
//! as meshes on a camera of their own; here they are egui painter calls. The
//! behaviour is the same: the graph shows the newest frames as bars, a click
//! picks one, and the timeline shows every thread's spans around it, zoomed
//! with the wheel and panned by dragging, following the newest frame twice a
//! second while recording.
//!
//! The focused frame is also laid out by `renzora_companion_proto::timeline`:
//! sync points, exclusive systems and the executor get colours of their own
//! in the timeline, each lane says how busy its thread was, the spans on each
//! schedule's critical path are outlined, and the panel on the right totals
//! it per thread and per schedule.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke};

use renzora_companion_proto::frame::{ProfileFrame, Span};
use renzora_companion_proto::timeline::{self, FrameReport, Hold, SpanKind, ThreadUse};

use super::{fmt_ms, short, ACCENT, FAINT, HOVER, MUTED, PANEL, WARN};
use crate::capture::{frame_ms, is_wrapper, slowest_in, Capture};

/// The frame-time line on the graph.
const BUDGET_MS: f32 = 16.6;
/// Width of the thread-name column inside the timeline.
const LANE_LABEL_W: f32 = 132.0;
const ROW_H: f32 = 22.0;
const MAX_DEPTH: u16 = 5;
const SLOWEST_ROWS: usize = 12;
/// Bar width and gap on the frame graph.
const BAR: f32 = 4.0;
const GAP: f32 = 1.0;
/// How often a following timeline steps to the newest frame: every frame
/// redrew a different one thirty times a second, which no one can read.
const FOLLOW_EVERY: Duration = Duration::from_millis(500);
/// Vertical drag distance that scrolls the timeline by one thread lane.
const LANE_DRAG_PX: f32 = 40.0;
/// Roughly how wide a character of a span label is, for cutting labels to
/// their bar without measuring thousands of strings a frame.
const CHAR_W: f32 = 7.0;

const TEXT_ON_BAR: Color32 = Color32::from_rgb(244, 246, 250);
const OVERLAPPED: Color32 = Color32::from_rgb(96, 98, 112);
const OVERLAPPED_STRIP: Color32 = Color32::from_rgb(150, 152, 170);
const SLOW: Color32 = Color32::from_rgb(185, 138, 74);
const GPU_BAR: Color32 = Color32::from_rgb(106, 79, 181);
/// A sync point: every thread of its schedule waits for it.
const SYNC_BAR: Color32 = Color32::from_rgb(196, 70, 60);
/// An exclusive system: nothing else in its schedule runs beside it.
const EXCLUSIVE_BAR: Color32 = Color32::from_rgb(214, 120, 30);
/// The executor starting tasks and checking run conditions.
const EXECUTOR_BAR: Color32 = Color32::from_rgb(84, 88, 100);
/// The outline on spans of a critical path.
const PATH: Color32 = Color32::from_rgb(255, 226, 110);

/// The timeline's window onto time, in the recorder's nanoseconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct TimelineView {
    pub start_ns: u64,
    pub width_ns: u64,
    /// Move to the newest frame as frames arrive.
    pub follow: bool,
    /// The start of the frame the view was last moved to. Following keeps the
    /// view's offset from it, so a zoom made while following holds as the
    /// view steps from frame to frame.
    pub followed_start_ns: u64,
    /// The first thread lane shown: the timeline scrolls by whole lanes, so
    /// no lane is ever cut in half under the ruler.
    pub first_lane: usize,
}

impl Default for TimelineView {
    fn default() -> Self {
        Self { start_ns: 0, width_ns: 20_000_000, follow: true, followed_start_ns: 0, first_lane: 0 }
    }
}

#[derive(Default)]
pub(super) struct Profiler {
    /// The frame the header and "Fit frame" are about. `None` follows the
    /// newest one.
    pub selected: Option<u64>,
    pub view: TimelineView,
    followed_at: Option<Instant>,
    drag_lanes: f32,
    /// The focused frame laid out, with what it was worked out from: the
    /// frame, whether its successor had arrived (late spans are in it) and
    /// the systems list's size. Redone only when one of those changes.
    report: Option<(u64, bool, usize, FrameReport)>,
    /// Leave the critical path unmarked.
    hide_path: bool,
    /// The window's picture, the samples and the log in view.
    inspect: super::samples::Inspect,
}

impl Profiler {
    /// The capture was replaced: nothing selected in it, follow from the start.
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(super) fn ui(&mut self, ui: &mut egui::Ui, capture: &Capture, live: bool) {
        if live {
            self.follow_newest(capture);
        }
        self.refresh_report(capture);
        egui::Panel::top("frame-graph").resizable(false).exact_size(160.0).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Frames  ·  click one to inspect it").color(MUTED));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.monospace(self.stats(capture));
                });
            });
            self.frame_graph(ui, capture);
        });
        egui::Panel::bottom("slowest").resizable(false).show(ui, |ui| self.slowest(ui, capture));
        egui::Panel::right("frame-breakdown")
            .resizable(true)
            .default_size(330.0)
            .min_size(220.0)
            .show(ui, |ui| self.breakdown(ui, capture));
        self.toolbar(ui, capture);
        self.timeline(ui, capture);
        self.inspect.source_window(ui.ctx());
    }

    /// Lay out the focused frame again if it, its successor or the systems
    /// list changed since last time.
    fn refresh_report(&mut self, capture: &Capture) {
        let Some(frame) = self.focus(capture) else {
            self.report = None;
            return;
        };
        // The newest frame has no successor yet while recording; the
        // following one is shown, and it fills in once the next arrives.
        // The shapes come in a packet after the systems list, so either one
        // arriving redoes the layout.
        let key = (frame.index, capture.frame(frame.index + 1).is_some(), capture.systems.len() + capture.shapes.len());
        if self.report.as_ref().is_some_and(|(i, n, s, _)| (*i, *n, *s) == key) {
            return;
        }
        self.report = capture.analyze(frame.index).map(|r| (key.0, key.1, key.2, r));
    }

    /// The focused frame's breakdown: each thread's share of it, and each
    /// schedule's wall time, critical path, sync points and exclusive
    /// systems. A schedule's name zooms the timeline onto it.
    fn breakdown(&mut self, ui: &mut egui::Ui, capture: &Capture) {
        let Some((_, _, _, report)) = &self.report else {
            ui.label(RichText::new("How the focused frame ran appears here.").color(MUTED));
            return;
        };
        let frame_ns = report.end_ns.saturating_sub(report.start_ns).max(1);
        let ms = |ns: u64| fmt_ms(ns as f64 / 1e6);
        let mut zoom_to = None;
        let mut toggle_path = false;
        let index = report.index;
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("Frame {index}")).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let label = if self.hide_path { "Show path" } else { "Hide path" };
                if ui.button(label).on_hover_text("Outline each schedule's critical path in the timeline").clicked() {
                    toggle_path = true;
                }
            });
        });
        if capture.systems.is_empty() {
            ui.label(
                RichText::new("No systems list from this game: exclusive systems are not marked and every path is approximate.")
                    .color(WARN)
                    .size(11.0),
            );
        }
        legend(ui);
        let focused = capture.frame(index);
        let view = (self.view.start_ns, self.view.start_ns + self.view.width_ns);
        let inspect = &mut self.inspect;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            machine(ui, capture, focused);
            inspect.ui(ui, capture, focused, view);

            ui.add_space(8.0);
            ui.label(RichText::new("Threads  ·  work / scheduling / idle  ·  on a core").color(MUTED));
            let mut threads: Vec<&ThreadUse> = report.threads.iter().filter(|t| t.work_ns + t.scheduling_ns > 0).collect();
            threads.sort_by_cached_key(|t| lane_order(capture.thread_name(t.thread)));
            egui::Grid::new("threads").num_columns(3).striped(true).show(ui, |ui| {
                for t in threads {
                    let name = capture.thread_name(t.thread);
                    ui.monospace(RichText::new(short_thread(name)).size(11.0));
                    usage_bar(ui, t, frame_ns);
                    // The thread's share of a core around this frame, beside
                    // how busy its spans say it was: the gap is time inside
                    // systems spent off the core (see `Thread CPU (%)`).
                    let cpu = focused.and_then(|f| counter(capture, f, &format!("Thread CPU (%): {name}")));
                    ui.monospace(RichText::new(cpu.map_or_else(String::new, |c| format!("{c:.0}%"))).size(11.0).color(MUTED))
                        .on_hover_text("Share of a core this thread was running, sampled four times a second");
                    ui.end_row();
                }
            });

            ui.add_space(8.0);
            ui.label(RichText::new("Schedules  ·  by wall time").color(MUTED));
            let mut runs: Vec<_> = report.schedules.iter().filter(|r| r.wall_ns() >= 20_000).collect();
            runs.sort_by_key(|r| std::cmp::Reverse(r.wall_ns()));
            for run in runs {
                let name = capture.name(run.name).trim_start_matches("schedule: ");
                ui.horizontal(|ui| {
                    let title = RichText::new(format!("{name}{}", if run.approximate { " ~" } else { "" })).strong();
                    if ui.link(title).on_hover_text("Zoom the timeline onto it").clicked() {
                        zoom_to = Some((run.start_ns, run.end_ns));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.monospace(ms(run.wall_ns()));
                    });
                });
                let wait = run.path_wait_ns();
                let lines = [
                    format!(
                        "path {} work + {} waiting ({:.0}%) over {} steps",
                        ms(run.path_work_ns()),
                        ms(wait),
                        wait as f64 * 100.0 / run.wall_ns().max(1) as f64,
                        run.path.len()
                    ),
                    format!(
                        "{} spans, {:.2}x parallel  ·  {} sync ({})  ·  {} exclusive ({})",
                        run.spans,
                        run.work_ns as f64 / run.wall_ns().max(1) as f64,
                        run.sync_points,
                        ms(run.sync_ns),
                        run.exclusive_runs,
                        ms(run.exclusive_ns)
                    ),
                ];
                for line in lines {
                    ui.label(RichText::new(line).color(MUTED).size(11.0));
                }
                // Why the path's steps waited, when the game sent its shape.
                let holds: Vec<String> = run
                    .waits_by_hold()
                    .iter()
                    .filter(|(hold, _, _)| !matches!(hold, Hold::Unknown | Hold::Start))
                    .map(|(hold, steps, ns)| format!("{} {steps} ({})", hold_label(*hold), ms(*ns)))
                    .collect();
                if !holds.is_empty() {
                    ui.label(RichText::new(format!("waits: {}", holds.join("  ·  "))).color(MUTED).size(11.0));
                }
                ui.add_space(3.0);
            }
        });
        if toggle_path {
            self.hide_path = !self.hide_path;
        }
        if let Some((start, end)) = zoom_to {
            let pad = (end - start) / 40;
            self.view.start_ns = start.saturating_sub(pad);
            self.view.width_ns = (end - start + pad * 2).max(10_000);
            self.view.follow = false;
            // Hold the frame the schedule is in, rather than following on.
            self.selected = Some(index);
        }
    }

    /// The frame the view is about: the selected one, or the newest.
    fn focus<'a>(&self, capture: &'a Capture) -> Option<&'a ProfileFrame> {
        self.selected.and_then(|i| capture.frame(i)).or_else(|| capture.frames.back())
    }

    /// While following, step the view to the newest frame every
    /// [`FOLLOW_EVERY`], keeping its zoom and its offset into the frame.
    fn follow_newest(&mut self, capture: &Capture) {
        let Some(frame) = capture.frames.back() else { return };
        if !self.view.follow || frame.start_ns == self.view.followed_start_ns {
            return;
        }
        if self.followed_at.is_some_and(|t| t.elapsed() < FOLLOW_EVERY) {
            return;
        }
        self.followed_at = Some(Instant::now());
        if self.view.followed_start_ns == 0 {
            // The first frame: fit it, which also sets a sensible zoom.
            fit_frame(&mut self.view, frame);
            return;
        }
        let offset = self.view.start_ns as i64 - self.view.followed_start_ns as i64;
        self.view.start_ns = (frame.start_ns as i64 + offset).max(0) as u64;
        self.view.followed_start_ns = frame.start_ns;
    }

    fn stats(&self, capture: &Capture) -> String {
        let Some(frame) = self.focus(capture) else { return String::new() };
        let gpu_ms: f32 = frame.gpu.iter().filter(|p| p.depth == 0).map(|p| p.ms).sum();
        let mut threads: Vec<u32> = frame.spans.iter().map(|s| s.thread).collect();
        threads.sort_unstable();
        threads.dedup();
        let mut parts = vec![
            format!("Frame {}", frame.index),
            format!("CPU {:.2} ms", frame_ms(frame)),
            if gpu_ms > 0.0 { format!("GPU {gpu_ms:.2} ms") } else { "GPU not timed".into() },
            format!("{} spans", frame.spans.len()),
        ];
        if let Some(n) = frame.counters.iter().find(|c| capture.name(c.name) == "Entities").map(|c| c.value) {
            parts.push(format!("{n:.0} entities"));
        }
        parts.push(format!("{} threads", threads.len()));
        parts.join("  ·  ")
    }

    fn frame_graph(&mut self, ui: &mut egui::Ui, capture: &Capture) {
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 4.0, PANEL);
        if capture.frames.is_empty() {
            empty(&painter, rect, "No frames yet. Pick a game to profile, then press Record.");
            return;
        }
        let frames = visible_frames(capture, rect.width());
        let max_ms = frames.iter().map(|f| frame_ms(f)).fold(BUDGET_MS * 1.5, f32::max);
        let scale = rect.height() / max_ms;
        let selected = self.selected.or(frames.last().map(|f| f.index));
        let view_end = self.view.start_ns + self.view.width_ns;
        for (i, frame) in frames.iter().enumerate() {
            let ms = frame_ms(frame);
            let h = (ms * scale).max(1.0);
            let x = rect.left() + i as f32 * (BAR + GAP);
            if frame.end_ns > self.view.start_ns && frame.start_ns < view_end {
                painter.rect_filled(Rect::from_min_size(Pos2::new(x - 1.0, rect.top()), egui::vec2(BAR + 2.0, rect.height())), 0.0, HOVER);
            }
            let overlapped = capture.overlapped.contains(&frame.index);
            let color = if Some(frame.index) == selected {
                WARN
            } else if overlapped {
                // Recorded while a companion job ran: its time is not the
                // game's alone, so it is greyed rather than judged.
                OVERLAPPED
            } else if ms > BUDGET_MS {
                SLOW
            } else {
                ACCENT
            };
            painter.rect_filled(Rect::from_min_size(Pos2::new(x, rect.bottom() - h), egui::vec2(BAR, h)), 0.0, color);
            if overlapped {
                painter.rect_filled(Rect::from_min_size(Pos2::new(x, rect.top()), egui::vec2(BAR, 3.0)), 0.0, OVERLAPPED_STRIP);
            }
        }
        let line_y = rect.bottom() - BUDGET_MS * scale;
        painter.line_segment([Pos2::new(rect.left(), line_y), Pos2::new(rect.right(), line_y)], Stroke::new(1.0, MUTED));
        painter.text(Pos2::new(rect.right() - 6.0, line_y - 2.0), Align2::RIGHT_BOTTOM, format!("{BUDGET_MS} ms"), FontId::proportional(11.0), MUTED);

        if response.clicked() {
            if let Some(pos) = response.interact_pointer_pos() {
                let at = ((pos.x - rect.left()) / (BAR + GAP)).max(0.0) as usize;
                if let Some(frame) = frames.get(at.min(frames.len().saturating_sub(1))) {
                    self.selected = Some(frame.index);
                    fit_frame(&mut self.view, frame);
                    self.view.follow = false;
                }
            }
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui, capture: &Capture) {
        let origin = capture.frames.front().map_or(0.0, |f| f.start_ns as f64 / 1e6);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Timeline").strong());
            ui.monospace(
                RichText::new(format!(
                    "{} to {}  ·  {} shown",
                    fmt_ms(self.view.start_ns as f64 / 1e6 - origin),
                    fmt_ms((self.view.start_ns + self.view.width_ns) as f64 / 1e6 - origin),
                    fmt_ms(self.view.width_ns as f64 / 1e6)
                ))
                .color(MUTED),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let follow = egui::Button::selectable(self.view.follow, "Follow");
                if ui.add(follow).clicked() {
                    self.selected = None;
                    if let Some(frame) = capture.frames.back() {
                        // Onto the newest frame now, at the zoom already chosen.
                        let offset = self.view.start_ns as i64 - self.view.followed_start_ns as i64;
                        self.view.start_ns = (frame.start_ns as i64 + offset).max(0) as u64;
                        self.view.followed_start_ns = frame.start_ns;
                    }
                    self.view.follow = true;
                }
                if ui.button("3 frames").clicked() {
                    if let Some(frame) = self.focus(capture) {
                        let before = capture.frame(frame.index.saturating_sub(1)).unwrap_or(frame);
                        let after = capture.frame(frame.index + 1).unwrap_or(frame);
                        self.view.start_ns = before.start_ns;
                        self.view.width_ns = after.end_ns.saturating_sub(before.start_ns).max(1);
                        self.view.followed_start_ns = before.start_ns;
                        self.view.follow = false;
                    }
                }
                if ui.button("Fit frame").clicked() {
                    if let Some(frame) = self.focus(capture) {
                        fit_frame(&mut self.view, frame);
                        self.view.follow = self.selected.is_none();
                    }
                }
                if ui.button(">").on_hover_text("Pan right").clicked() {
                    pan(&mut self.view, 0.25);
                    self.view.follow = false;
                }
                // Zooming keeps following: it is how you pick how much of
                // each frame to watch.
                if ui.button("+").on_hover_text("Zoom in").clicked() {
                    zoom(&mut self.view, 0.5, 0.5);
                }
                if ui.button("-").on_hover_text("Zoom out").clicked() {
                    zoom(&mut self.view, 2.0, 0.5);
                }
                if ui.button("<").on_hover_text("Pan left").clicked() {
                    pan(&mut self.view, -0.25);
                    self.view.follow = false;
                }
                ui.label(RichText::new("wheel: zoom   drag: pan").color(MUTED));
            });
        });
    }

    fn timeline(&mut self, ui: &mut egui::Ui, capture: &Capture) {
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        self.timeline_input(ui, rect, &response);
        let painter = ui.painter_at(rect);
        let report = self.report.as_ref().map(|(_, _, _, r)| r);
        draw_timeline(&painter, rect, capture, &self.view, report, !self.hide_path);
    }

    /// Wheel zoom around the pointer, Shift+wheel and drag to pan, Ctrl+wheel
    /// or the wheel over the thread names to scroll the lanes.
    fn timeline_input(&mut self, ui: &egui::Ui, rect: Rect, response: &egui::Response) {
        let track_w = (rect.width() - LANE_LABEL_W).max(1.0) as f64;
        if let Some(pointer) = response.hover_pos() {
            let anchor = ((pointer.x - rect.left() - LANE_LABEL_W) as f64 / track_w).clamp(0.0, 1.0);
            // Over the thread names there is no time under the pointer to
            // zoom around, so the wheel scrolls the lanes there.
            let over_names = pointer.x < rect.left() + LANE_LABEL_W;
            let wheels: Vec<(egui::Vec2, egui::Modifiers)> = ui.input(|i| {
                i.events
                    .iter()
                    .filter_map(|e| match e {
                        egui::Event::MouseWheel { delta, modifiers, .. } => Some((*delta, *modifiers)),
                        _ => None,
                    })
                    .collect()
            });
            for (delta, modifiers) in wheels {
                let amount = delta.y + delta.x;
                if amount == 0.0 {
                    continue;
                }
                if modifiers.ctrl || modifiers.command || over_names {
                    if delta.y > 0.0 {
                        self.view.first_lane = self.view.first_lane.saturating_sub(1);
                    } else if delta.y < 0.0 {
                        self.view.first_lane += 1;
                    }
                } else if modifiers.shift {
                    pan(&mut self.view, if amount > 0.0 { -0.15 } else { 0.15 });
                    self.view.follow = false;
                } else {
                    zoom(&mut self.view, if amount > 0.0 { 0.8 } else { 1.25 }, anchor);
                }
            }
        }
        if response.dragged() {
            let delta = response.drag_delta();
            if delta.x != 0.0 {
                let ns_per_px = self.view.width_ns as f64 / track_w;
                self.view.start_ns = (self.view.start_ns as f64 - delta.x as f64 * ns_per_px).max(0.0) as u64;
                self.view.follow = false;
            }
            // Dragging moves up and down too, a lane per LANE_DRAG_PX.
            self.drag_lanes += delta.y;
            while self.drag_lanes >= LANE_DRAG_PX {
                self.drag_lanes -= LANE_DRAG_PX;
                self.view.first_lane = self.view.first_lane.saturating_sub(1);
            }
            while self.drag_lanes <= -LANE_DRAG_PX {
                self.drag_lanes += LANE_DRAG_PX;
                self.view.first_lane += 1;
            }
        } else {
            self.drag_lanes = 0.0;
        }
    }

    fn slowest(&self, ui: &mut egui::Ui, capture: &Capture) {
        ui.label(RichText::new("Slowest in view").color(MUTED));
        let rows = slowest_in(capture, self.view.start_ns, self.view.start_ns + self.view.width_ns, SLOWEST_ROWS);
        ui.columns(3, |columns| {
            for (i, (name, ms, runs)) in rows.iter().enumerate() {
                let column = &mut columns[i / (SLOWEST_ROWS / 3)];
                // Cut to what fits beside the numbers in a third of the window.
                const ROOM: usize = 28;
                let name = short(capture.name(*name));
                let name: String = if name.chars().count() > ROOM {
                    name.chars().take(ROOM - 1).chain(std::iter::once('…')).collect()
                } else {
                    name.to_string()
                };
                column.monospace(RichText::new(format!("{ms:>7.2} ms  x{runs:<3} {name}")).size(12.0));
            }
        });
    }
}

/// A counter's value in one frame, by name.
fn counter(capture: &Capture, frame: &ProfileFrame, name: &str) -> Option<f64> {
    frame.counters.iter().find(|c| capture.name(c.name) == name).map(|c| c.value)
}

/// The graphs of the machine around the game, over the frames the graph
/// shows, as [`MACHINE_GRAPHS`]: what the engine and everything else used of
/// the CPU, memory, GPU memory and allocations. Then the focused frame's
/// heaviest allocators. Absent figures (an old build, a platform without
/// them) leave their graph out.
fn machine(ui: &mut egui::Ui, capture: &Capture, focused: Option<&ProfileFrame>) {
    let frames: Vec<&ProfileFrame> = capture.frames.iter().rev().take(MACHINE_FRAMES).rev().collect();
    let mut any = false;
    for (name, title, unit) in MACHINE_GRAPHS {
        let values: Vec<f64> = frames.iter().filter_map(|f| counter(capture, f, name)).collect();
        let Some(&now) = values.last() else { continue };
        if !any {
            ui.label(RichText::new("Machine").color(MUTED));
            any = true;
        }
        sparkline(ui, &values, title, &format!("{now:.1} {unit}"));
    }
    let allocations: Vec<f64> = frames.iter().map(|f| frame_allocations(capture, f) as f64).collect();
    if allocations.iter().any(|a| *a > 0.0) {
        if !any {
            ui.label(RichText::new("Machine").color(MUTED));
        }
        let now = focused.map_or(0, |f| frame_allocations(capture, f));
        sparkline(ui, &allocations, "Allocations", &format!("{now} this frame"));
        if let Some(frame) = focused {
            let mut top: Vec<_> = frame.allocations.iter().filter(|a| !is_wrapper(capture.name(a.name))).collect();
            top.sort_by_key(|a| std::cmp::Reverse(a.count));
            egui::Grid::new("allocators").num_columns(3).striped(true).show(ui, |ui| {
                for a in top.into_iter().take(ALLOCATOR_ROWS) {
                    ui.monospace(RichText::new(format!("{}", a.count)).size(11.0));
                    ui.monospace(RichText::new(format!("{:.1} KB", a.bytes as f64 / 1024.0)).size(11.0).color(MUTED));
                    ui.label(RichText::new(short(capture.name(a.name))).size(11.0)).on_hover_text(capture.name(a.name));
                    ui.end_row();
                }
            });
        }
    }
}

/// A frame's allocations: the outermost recorded scopes, the main and render
/// worlds' frames, which hold everything recorded inside them.
fn frame_allocations(capture: &Capture, frame: &ProfileFrame) -> u64 {
    frame
        .allocations
        .iter()
        .filter(|a| matches!(capture.name(a.name), "main app" | "sub app: RenderApp"))
        .map(|a| u64::from(a.count))
        .sum()
}

/// One small graph: a title, the latest value, and a line over `values`
/// scaled to their own range.
fn sparkline(ui: &mut egui::Ui, values: &[f64], title: &str, now: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).size(11.0));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.monospace(RichText::new(now).size(11.0));
        });
    });
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), SPARKLINE_H), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2.0, PANEL);
    if values.len() < 2 {
        return;
    }
    let (lo, hi) = values.iter().fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
    // A flat line sits in the middle rather than on an edge.
    let span = if hi - lo > f64::EPSILON { hi - lo } else { 1.0 };
    let points: Vec<Pos2> = values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let x = rect.left() + rect.width() * i as f32 / (values.len() - 1) as f32;
            let t = if hi - lo > f64::EPSILON { ((v - lo) / span) as f32 } else { 0.5 };
            Pos2::new(x, rect.bottom() - 2.0 - t * (rect.height() - 4.0))
        })
        .collect();
    painter.add(egui::Shape::line(points, Stroke::new(1.2, ACCENT)));
}

/// The counters graphed under Machine: name, title, unit.
const MACHINE_GRAPHS: [(&str, &str, &str); 5] = [
    ("CPU: this process (cores)", "CPU, this game", "cores"),
    ("CPU: other processes (cores)", "CPU, other programs", "cores"),
    ("RAM: committed (MB)", "RAM committed", "MB"),
    ("GPU memory: allocated (MB)", "GPU memory", "MB"),
    ("RAM: page faults (per s)", "Page faults", "/s"),
];
/// Frames the machine graphs span, the newest ones.
const MACHINE_FRAMES: usize = 600;
const SPARKLINE_H: f32 = 26.0;
/// The focused frame's allocators listed under the graph.
const ALLOCATOR_ROWS: usize = 6;

/// A [`Hold`] in the breakdown's words.
fn hold_label(hold: Hold) -> &'static str {
    match hold {
        Hold::Unknown => "unknown",
        Hold::Start => "start",
        Hold::Ordered => "ordered",
        Hold::Conflict => "conflict",
        Hold::Exclusive => "exclusive",
        Hold::Sync => "sync",
        Hold::Free => "free",
    }
}

/// What each colour in the timeline means.
fn legend(ui: &mut egui::Ui) {
    ui.horizontal_wrapped(|ui| {
        for (color, text) in [
            (SYNC_BAR, "sync point"),
            (EXCLUSIVE_BAR, "exclusive"),
            (EXECUTOR_BAR, "executor"),
            (PATH, "critical path"),
        ] {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), Sense::hover());
            if color == PATH {
                ui.painter().rect_stroke(rect, 0.0, Stroke::new(1.5, PATH), egui::StrokeKind::Inside);
            } else {
                ui.painter().rect_filled(rect, 0.0, color);
            }
            ui.label(RichText::new(text).color(MUTED).size(11.0));
        }
    });
}

/// One thread's frame as a bar: work, then scheduling, then idle, with the
/// busy share written after it.
fn usage_bar(ui: &mut egui::Ui, t: &ThreadUse, frame_ns: u64) {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(130.0, 12.0), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, FAINT);
    let share = |ns: u64| (ns as f32 / frame_ns as f32).clamp(0.0, 1.0) * rect.width();
    let work = share(t.work_ns);
    let scheduling = share(t.scheduling_ns);
    painter.rect_filled(Rect::from_min_size(rect.min, egui::vec2(work, rect.height())), 0.0, ACCENT);
    painter.rect_filled(
        Rect::from_min_size(Pos2::new(rect.left() + work, rect.top()), egui::vec2(scheduling, rect.height())),
        0.0,
        EXECUTOR_BAR,
    );
    let busy = (t.work_ns + t.scheduling_ns) as f64 * 100.0 / frame_ns as f64;
    ui.monospace(RichText::new(format!("{busy:>3.0}%")).size(11.0));
    response.on_hover_text(format!(
        "work {}  ·  scheduling {}  ·  idle {}\nsync points {}  ·  exclusive {}",
        fmt_ms(t.work_ns as f64 / 1e6),
        fmt_ms(t.scheduling_ns as f64 / 1e6),
        fmt_ms(t.idle_ns as f64 / 1e6),
        fmt_ms(t.sync_ns as f64 / 1e6),
        fmt_ms(t.exclusive_ns as f64 / 1e6),
    ));
}

/// A thread's name short enough for the breakdown's first column.
fn short_thread(name: &str) -> String {
    name.replace("Async Compute Task Pool", "Async").replace("Compute Task Pool", "Compute").replace("IO Task Pool", "IO")
}

fn fit_frame(view: &mut TimelineView, frame: &ProfileFrame) {
    let len = frame.end_ns.saturating_sub(frame.start_ns).max(1);
    let pad = len / 40;
    view.start_ns = frame.start_ns.saturating_sub(pad);
    view.width_ns = len + pad * 2;
    view.followed_start_ns = frame.start_ns;
}

/// Zoom by `factor` keeping the time under `anchor` (0..1 across) in place.
fn zoom(view: &mut TimelineView, factor: f64, anchor: f64) {
    let at = view.start_ns as f64 + view.width_ns as f64 * anchor;
    // 10 µs to 10 s across.
    let width = (view.width_ns as f64 * factor).clamp(10_000.0, 10_000_000_000.0);
    view.start_ns = (at - width * anchor).max(0.0) as u64;
    view.width_ns = width as u64;
}

fn pan(view: &mut TimelineView, fraction: f64) {
    let delta = view.width_ns as f64 * fraction;
    view.start_ns = (view.start_ns as f64 + delta).max(0.0) as u64;
}

/// The newest frames that fit `width` points of graph, oldest first.
fn visible_frames(capture: &Capture, width: f32) -> Vec<&ProfileFrame> {
    let n = ((width / (BAR + GAP)).floor() as usize).max(1);
    let skip = capture.frames.len().saturating_sub(n);
    capture.frames.iter().skip(skip).collect()
}

/// One muted line in the middle: what a view shows before there is any data.
fn empty(painter: &egui::Painter, rect: Rect, message: &str) {
    painter.text(rect.center(), Align2::CENTER_CENTER, message, FontId::proportional(14.0), MUTED);
}

/// What colour a span is, from its name: a rough grouping so the eye can find
/// physics or rendering in a busy frame.
fn span_color(name: &str) -> Color32 {
    let n = name.to_ascii_lowercase();
    if ["render", "pass", "extract", "queue", "prepare", "pipeline", "command_buffer"].iter().any(|k| n.contains(k)) {
        Color32::from_rgb(106, 79, 181)
    } else if ["avian", "rapier", "physics", "collision", "solver"].iter().any(|k| n.contains(k)) {
        Color32::from_rgb(35, 120, 110)
    } else if n.contains("script") {
        Color32::from_rgb(154, 101, 22)
    } else if ["ui", "ember", "text", "layout"].iter().any(|k| n.contains(k)) {
        Color32::from_rgb(148, 65, 111)
    } else {
        Color32::from_rgb(59, 93, 170)
    }
}

fn draw_timeline(
    painter: &egui::Painter,
    rect: Rect,
    capture: &Capture,
    view: &TimelineView,
    report: Option<&FrameReport>,
    show_path: bool,
) {
    painter.rect_filled(rect, 4.0, PANEL);
    if capture.frames.is_empty() {
        empty(painter, rect, "Each thread's systems appear here, frame by frame.");
        return;
    }
    let label = |pos: Pos2, text: String, color: Color32| {
        painter.text(pos, Align2::LEFT_TOP, text, FontId::proportional(12.0), color);
    };
    let track_x = rect.left() + LANE_LABEL_W;
    let track_w = (rect.width() - LANE_LABEL_W).max(1.0);
    let end_ns = view.start_ns + view.width_ns;
    let px = |ns: u64| track_x + ((ns as f64 - view.start_ns as f64) / view.width_ns as f64 * track_w as f64) as f32;
    let origin = capture.frames.front().map_or(0, |f| f.start_ns);

    // Ruler, counted from the start of the frame the view begins in. Counted
    // from the start of the capture, a minute in, every tick of a 20 ms view
    // read "98.73 s" and the ruler said nothing.
    let anchor = capture.frames.iter().rev().find(|f| f.start_ns <= view.start_ns).map_or(origin, |f| f.start_ns);
    let step = tick_step(view.width_ns as f64 / 1e6);
    let mut t = ((view.start_ns as f64 - anchor as f64) / 1e6 / step).ceil() * step;
    while anchor as f64 + t * 1e6 <= end_ns as f64 {
        let x = px((anchor as f64 + t * 1e6).max(0.0) as u64);
        let text = if t.abs() < step / 2.0 { "0".to_string() } else { format!("+{}", fmt_ms(t)) };
        painter.line_segment([Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())], Stroke::new(1.0, FAINT));
        label(Pos2::new(x + 3.0, rect.top() + 2.0), text, MUTED);
        t += step;
    }

    // Frames in range, and the spans that overlap the view.
    const SLACK_NS: u64 = 1_000_000_000;
    let frames: Vec<&ProfileFrame> = capture
        .frames
        .iter()
        .filter(|f| f.end_ns > view.start_ns && f.start_ns < end_ns.saturating_add(SLACK_NS))
        .collect();
    for frame in &frames {
        if frame.start_ns >= view.start_ns && frame.start_ns <= end_ns {
            let x = px(frame.start_ns);
            painter.line_segment([Pos2::new(x, rect.top() + 16.0), Pos2::new(x, rect.bottom())], Stroke::new(1.0, MUTED));
            label(
                Pos2::new(x + 4.0, rect.bottom() - 16.0),
                format!("frame {} · {:.1} ms", frame.index, frame_ms(frame)),
                MUTED,
            );
        }
    }

    // Log lines as marks under the ruler: a warning or error at the moment a
    // frame went slow is often the reason it did. Info lines are faint.
    for frame in &frames {
        for m in frame.messages.iter().filter(|m| m.at_ns >= view.start_ns && m.at_ns <= end_ns && m.level <= 3) {
            let x = px(m.at_ns);
            let color = match m.level {
                1 => Color32::from_rgb(220, 70, 60),
                2 => WARN,
                _ => FAINT,
            };
            painter.line_segment([Pos2::new(x, rect.top() + 16.0), Pos2::new(x, rect.top() + 26.0)], Stroke::new(2.0, color));
        }
    }

    // The focused frame's critical path steps, by thread, name and start,
    // and each thread's share of that frame.
    let path: HashSet<(u32, u32, u64)> = match (report, show_path) {
        (Some(r), true) => r
            .schedules
            .iter()
            .flat_map(|s| s.path.iter())
            .map(|s| (s.thread, s.name, s.start_ns))
            .collect(),
        _ => HashSet::new(),
    };
    let usage: HashMap<u32, &ThreadUse> = report.map(|r| r.threads.iter().map(|t| (t.thread, t)).collect()).unwrap_or_default();
    let frame_ns = report.map_or(1, |r| r.end_ns.saturating_sub(r.start_ns).max(1));
    let mut kinds: HashMap<u32, SpanKind> = HashMap::new();

    // One lane per thread with work in view: main, then render, then the
    // rest by name. Wrappers (the app update, `schedule: Main`, the render
    // sub-app) are left out: they span the whole frame, which the frame
    // markers already show, and stacked five deep they took most of every
    // lane before any work appeared. The executor's own span is kept, in
    // grey: it is where scheduling time goes.
    let mut threads: Vec<u32> = frames
        .iter()
        .flat_map(|f| f.spans.iter())
        .filter(|s| s.end_ns > view.start_ns && s.start_ns < end_ns)
        .map(|s| s.thread)
        .collect();
    threads.sort_unstable();
    threads.dedup();
    threads.sort_by_cached_key(|t| lane_order(capture.thread_name(*t)));
    let lanes: Vec<(u32, Vec<&Span>)> = threads
        .into_iter()
        .map(|thread| {
            let spans: Vec<&Span> = frames
                .iter()
                .flat_map(|f| f.spans.iter())
                .filter(|s| s.thread == thread && s.end_ns > view.start_ns && s.start_ns < end_ns)
                .filter(|s| {
                    let name = capture.name(s.name);
                    timeline::is_executor(name) || !is_wrapper(name)
                })
                .collect();
            (thread, spans)
        })
        .filter(|(_, spans)| !spans.is_empty())
        .collect();
    let first = view.first_lane.min(lanes.len().saturating_sub(1));
    let mut y = rect.top() + 22.0;
    if first > 0 {
        label(Pos2::new(rect.left() + 6.0, y), format!("{first} threads above: wheel over the names, or Ctrl + wheel"), MUTED);
        y += 18.0;
    }
    // Kept free at the bottom for the GPU lane and the "more threads" line.
    let gpu_room = ROW_H + 8.0 + 18.0 + 4.0;
    let lane_count = lanes.len();
    for (shown, (thread, spans)) in lanes.into_iter().enumerate().skip(first) {
        let base = spans.iter().map(|s| s.depth).min().unwrap_or(0);
        let depth = spans.iter().map(|s| (s.depth - base).min(MAX_DEPTH)).max().unwrap_or(0);
        let lane_h = ROW_H * (depth as f32 + 1.0) + 6.0;
        if y + lane_h > rect.bottom() - 18.0 - gpu_room {
            label(
                Pos2::new(rect.left() + 6.0, y),
                format!("{} threads below: wheel over the names, or Ctrl + wheel", lane_count - shown),
                MUTED,
            );
            y += 18.0;
            break;
        }
        painter.rect_filled(Rect::from_min_size(Pos2::new(rect.left(), y), egui::vec2(rect.width(), lane_h)), 0.0, FAINT);
        painter.text(
            Pos2::new(rect.left() + 6.0, y + 3.0),
            Align2::LEFT_TOP,
            capture.thread_name(thread),
            FontId::proportional(13.0),
            Color32::WHITE,
        );
        if let Some(t) = usage.get(&thread) {
            let busy = (t.work_ns + t.scheduling_ns) as f64 * 100.0 / frame_ns as f64;
            painter.text(
                Pos2::new(rect.left() + 6.0, y + 18.0),
                Align2::LEFT_TOP,
                format!("{busy:.0}% busy, {} idle", fmt_ms(t.idle_ns as f64 / 1e6)),
                FontId::proportional(10.5),
                MUTED,
            );
        }
        // Where the last label in each row ends: spans can overlap in one row
        // (work stolen onto this thread inside a system), and their labels
        // printed over each other into an unreadable smear.
        let mut label_end = [f32::MIN; MAX_DEPTH as usize + 1];
        for span in spans {
            let d = (span.depth - base).min(MAX_DEPTH) as f32;
            let x0 = px(span.start_ns.max(view.start_ns)).max(track_x);
            let x1 = px(span.end_ns.min(end_ns));
            let w = x1 - x0;
            // Narrower than a third of a point: invisible either way, and at
            // wide zooms there are thousands of these.
            if w < 0.33 {
                continue;
            }
            let name = capture.name(span.name);
            let ry = y + 3.0 + d * ROW_H;
            let kind =
                *kinds.entry(span.name).or_insert_with(|| timeline::classify(span.name, name, &capture.system_index));
            let color = match kind {
                SpanKind::Sync => SYNC_BAR,
                SpanKind::Exclusive => EXCLUSIVE_BAR,
                SpanKind::Executor => EXECUTOR_BAR,
                _ => span_color(name),
            };
            let bar = Rect::from_min_size(Pos2::new(x0, ry), egui::vec2(w.max(1.0), ROW_H - 2.0));
            painter.rect_filled(bar, 0.0, color);
            if path.contains(&(span.thread, span.name, span.start_ns)) {
                painter.rect_stroke(bar, 0.0, Stroke::new(1.5, PATH), egui::StrokeKind::Inside);
            }
            if w > 56.0 {
                let ms = span.end_ns.saturating_sub(span.start_ns) as f64 / 1e6;
                let text = if w > 160.0 { format!("{}  {}", short(name), fmt_ms(ms)) } else { short(name).to_string() };
                let max_chars = ((w - 8.0) / CHAR_W).max(1.0) as usize;
                let text: String = text.chars().take(max_chars).collect();
                let row = d as usize;
                if x0 + 4.0 >= label_end[row] {
                    label_end[row] = x0 + 4.0 + text.chars().count() as f32 * CHAR_W;
                    label(Pos2::new(x0 + 4.0, ry + 3.0), text, TEXT_ON_BAR);
                }
            }
        }
        y += lane_h + 4.0;
    }

    // The GPU, as passes laid end to end: Bevy reports how long each pass
    // took, not when it started.
    if let Some(frame) = frames.iter().rev().find(|f| !f.gpu.is_empty() && f.start_ns <= end_ns) {
        if y + ROW_H + 8.0 < rect.bottom() - 18.0 {
            painter.rect_filled(Rect::from_min_size(Pos2::new(rect.left(), y), egui::vec2(rect.width(), ROW_H + 6.0)), 0.0, FAINT);
            painter.text(Pos2::new(rect.left() + 6.0, y + 3.0), Align2::LEFT_TOP, "GPU (in order)", FontId::proportional(13.0), Color32::WHITE);
            let mut at = frame.start_ns;
            for pass in frame.gpu.iter().filter(|p| p.depth == 0) {
                let len = (pass.ms as f64 * 1e6) as u64;
                let x0 = px(at.max(view.start_ns)).max(track_x);
                let x1 = px((at + len).min(end_ns));
                if x1 - x0 >= 0.33 {
                    painter.rect_filled(Rect::from_min_size(Pos2::new(x0, y + 3.0), egui::vec2((x1 - x0).max(1.0), ROW_H - 2.0)), 0.0, GPU_BAR);
                    if x1 - x0 > 48.0 {
                        let max_chars = ((x1 - x0 - 8.0) / CHAR_W).max(1.0) as usize;
                        let text: String = short(capture.name(pass.name)).chars().take(max_chars).collect();
                        label(Pos2::new(x0 + 4.0, y + 5.0), text, TEXT_ON_BAR);
                    }
                }
                at += len;
            }
        }
    }
}

/// Where a thread's lane goes: main, render, then by name with the number in
/// it compared as a number, so "Pool (2)" comes before "Pool (10)".
fn lane_order(name: &str) -> (u8, String, u32) {
    let rank = match name {
        "main" => 0,
        n if n.starts_with("Render") => 1,
        _ => 2,
    };
    let number = name
        .split(|c: char| !c.is_ascii_digit())
        .find(|part| !part.is_empty())
        .and_then(|part| part.parse().ok())
        .unwrap_or(0);
    let text: String = name.chars().filter(|c| !c.is_ascii_digit()).collect();
    (rank, text, number)
}

/// A ruler step giving 5 to 10 ticks across `width_ms`.
fn tick_step(width_ms: f64) -> f64 {
    const STEPS: [f64; 13] = [0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 25.0, 50.0, 100.0];
    STEPS.into_iter().find(|s| width_ms / s <= 10.0).unwrap_or(250.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use renzora_companion_proto::wire::GamePacket;

    #[test]
    fn zoom_keeps_the_anchor_in_place() {
        let mut view = TimelineView { start_ns: 1_000_000, width_ns: 20_000_000, follow: true, followed_start_ns: 1_000_000, first_lane: 0 };
        let anchor_ns = view.start_ns as f64 + view.width_ns as f64 * 0.25;
        zoom(&mut view, 0.5, 0.25);
        let after = view.start_ns as f64 + view.width_ns as f64 * 0.25;
        assert!((after - anchor_ns).abs() < 2.0);
        assert_eq!(view.width_ns, 10_000_000);
        assert!(view.follow, "zooming keeps following");
    }

    /// Following moves the view frame to frame without touching its zoom or
    /// where in the frame it is looking.
    #[test]
    fn following_keeps_zoom_and_offset() {
        let mut profiler = Profiler {
            view: TimelineView { start_ns: 1_004_000, width_ns: 2_000_000, follow: true, followed_start_ns: 1_000_000, first_lane: 0 },
            ..Profiler::default()
        };
        let mut capture = Capture::default();
        capture.receive(GamePacket::Frame(ProfileFrame { index: 0, start_ns: 9_000_000, end_ns: 25_000_000, ..Default::default() }), false);
        profiler.follow_newest(&capture);
        assert_eq!(profiler.view.width_ns, 2_000_000);
        assert_eq!(profiler.view.start_ns, 9_004_000);
        assert_eq!(profiler.view.followed_start_ns, 9_000_000);
    }

    #[test]
    fn lanes_put_main_and_render_first_and_count_pools_numerically() {
        let mut names = vec!["Compute Task Pool (10)", "Render thread", "Compute Task Pool (2)", "main", "IO Task Pool (0)"];
        names.sort_by_key(|n| lane_order(n));
        assert_eq!(names, ["main", "Render thread", "Compute Task Pool (2)", "Compute Task Pool (10)", "IO Task Pool (0)"]);
    }

    #[test]
    fn ticks_stay_readable_at_any_zoom() {
        for width in [0.05, 0.3, 2.0, 16.6, 60.0, 900.0] {
            let n = width / tick_step(width);
            assert!((0.5..=10.0).contains(&n), "width {width} ms gave {n} ticks");
        }
    }
}
