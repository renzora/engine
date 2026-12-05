//! The profiler's side panel below the machine graphs: what the window showed
//! around the focused frame, what the call-stack samples in the timeline's
//! view say ran and waited, the log lines in view, and the source of a
//! sampled function.
//!
//! Everything here reads what is in the timeline's view, not the whole
//! capture: zoom onto one slow system and the functions listed are the ones
//! that ran inside it.

use std::collections::HashMap;

use eframe::egui::{self, Color32, RichText};
use renzora_companion_proto::frame::ProfileFrame;

use super::{fmt_ms, ACCENT, MUTED, WARN};
use crate::capture::Capture;
use crate::sampling::{self, Placed};

/// Rows of functions listed.
const FUNCTION_ROWS: usize = 14;
/// Log lines listed.
const LOG_ROWS: usize = 20;
/// Lines shown either side of a source line.
const SOURCE_CONTEXT: usize = 14;
/// Frames looked back for a picture: four a second at 60 fps is one every
/// fifteen frames, so this covers a frame without one of its own.
const PICTURE_LOOKBACK: u64 = 30;
const ERROR: Color32 = Color32::from_rgb(220, 70, 60);

/// One sampled function in view.
struct Row {
    function: String,
    ms: f64,
    /// The source line most of its samples were on, if the PDB had lines.
    line: Option<(String, u32)>,
}

/// What the view's samples say, worked out once per view and capture change.
#[derive(Default)]
struct InView {
    key: (u64, u64, u64),
    samples: usize,
    running: Vec<Row>,
    waiting: Vec<(&'static str, f64)>,
}

/// A source file open at one line.
struct Source {
    file: String,
    line: u32,
    text: Result<Vec<String>, String>,
}

#[derive(Default)]
pub(super) struct Inspect {
    picture: Option<(u64, egui::TextureHandle)>,
    in_view: InView,
    source: Option<Source>,
}

impl Inspect {
    pub(super) fn ui(&mut self, ui: &mut egui::Ui, capture: &Capture, focused: Option<&ProfileFrame>, view: (u64, u64)) {
        self.picture(ui, capture, focused);
        self.refresh(capture, view);
        let n = self.in_view.samples;
        if n > 0 {
            ui.add_space(8.0);
            ui.label(RichText::new(format!("Sampled in view  ·  {n} samples  ·  click a line for its source")).color(MUTED));
            let mut open = None;
            egui::Grid::new("sampled").num_columns(2).striped(true).show(ui, |ui| {
                for row in &self.in_view.running {
                    ui.monospace(RichText::new(fmt_ms(row.ms)).size(11.0));
                    let text = RichText::new(super::short(&row.function)).size(11.0);
                    let response = match &row.line {
                        Some(_) => ui.link(text.color(ACCENT)),
                        None => ui.label(text),
                    };
                    if response.on_hover_text(&row.function).clicked() {
                        open = row.line.clone();
                    }
                    ui.end_row();
                }
            });
            if let Some((file, line)) = open {
                let text = std::fs::read_to_string(&file)
                    .map(|t| t.lines().map(str::to_string).collect())
                    .map_err(|e| format!("{file} is not readable on this machine: {e}"));
                self.source = Some(Source { file, line, text });
            }
            if !self.in_view.waiting.is_empty() {
                ui.label(RichText::new("Waiting, by what the stack was blocked in").color(MUTED).size(11.0));
                for (kind, ms) in &self.in_view.waiting {
                    ui.monospace(RichText::new(format!("{:>9}  {kind}", fmt_ms(*ms))).size(11.0));
                }
            }
        }
        log(ui, capture, view);
    }

    /// The source window, if a line was opened.
    pub(super) fn source_window(&mut self, ctx: &egui::Context) {
        let Some(source) = &self.source else { return };
        let mut open = true;
        egui::Window::new(format!("{}:{}", source.file.rsplit(['/', '\\']).next().unwrap_or(&source.file), source.line))
            .open(&mut open)
            .default_size([620.0, 420.0])
            .show(ctx, |ui| {
                ui.label(RichText::new(&source.file).color(MUTED).size(11.0));
                match &source.text {
                    Err(e) => {
                        ui.label(RichText::new(e).color(WARN));
                    }
                    Ok(lines) => {
                        let at = source.line.saturating_sub(1) as usize;
                        let from = at.saturating_sub(SOURCE_CONTEXT);
                        let to = (at + SOURCE_CONTEXT + 1).min(lines.len());
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            for (i, line) in lines.iter().enumerate().take(to).skip(from) {
                                let text = RichText::new(format!("{:>5}  {line}", i + 1)).monospace().size(12.0);
                                ui.label(if i == at { text.color(ACCENT).strong() } else { text });
                            }
                        });
                    }
                }
            });
        if !open {
            self.source = None;
        }
    }

    /// The newest picture of the window at or before the focused frame.
    fn picture(&mut self, ui: &mut egui::Ui, capture: &Capture, focused: Option<&ProfileFrame>) {
        let Some(frame) = focused else { return };
        let image = (0..PICTURE_LOOKBACK)
            .filter_map(|back| capture.frame(frame.index.checked_sub(back)?))
            .find_map(|f| f.image.as_ref());
        let Some(image) = image else { return };
        if self.picture.as_ref().is_none_or(|(at, _)| *at != image.at_ns) {
            let pixels = egui::ColorImage::from_rgb([image.width as usize, image.height as usize], &image.rgb);
            let texture = ui.ctx().load_texture("profiled-window", pixels, egui::TextureOptions::LINEAR);
            self.picture = Some((image.at_ns, texture));
        }
        let Some((at, texture)) = &self.picture else { return };
        ui.add_space(8.0);
        let ago = frame.end_ns.saturating_sub(*at) as f64 / 1e6;
        ui.label(RichText::new(format!("The window, {} before this frame ended", fmt_ms(ago))).color(MUTED));
        let width = ui.available_width().min(image.width as f32 * 1.5);
        let size = egui::vec2(width, width * image.height as f32 / image.width.max(1) as f32);
        ui.add(egui::Image::new(egui::load::SizedTexture::new(texture.id(), size)));
    }

    /// Work out the view's samples again if the view or the capture moved.
    fn refresh(&mut self, capture: &Capture, (start, end): (u64, u64)) {
        let key = (start, end, capture.revision);
        if self.in_view.key == key {
            return;
        }
        // A sample can arrive a frame or two after it was taken.
        const SLACK_NS: u64 = 200_000_000;
        let frames: Vec<&ProfileFrame> = capture
            .frames
            .iter()
            .filter(|f| f.end_ns > start && f.start_ns < end.saturating_add(SLACK_NS))
            .collect();
        let placed: Vec<Placed> = sampling::place(capture, &frames).into_iter().filter(|s| s.at_ns >= start && s.at_ns < end).collect();
        let (own, _) = sampling::hot_functions(placed.iter());
        let running = own
            .iter()
            .take(FUNCTION_ROWS)
            .map(|(f, ns)| Row { function: sampling::function(f).to_string(), ms: *ns as f64 / 1e6, line: best_line(&placed, f) })
            .collect();
        let mut waiting: HashMap<&'static str, u64> = HashMap::new();
        for s in placed.iter().filter(|s| !s.running) {
            *waiting.entry(sampling::wait_kind(&s.frames)).or_default() += s.weight_ns;
        }
        let mut waiting: Vec<(&'static str, f64)> = waiting.into_iter().map(|(k, ns)| (k, ns as f64 / 1e6)).collect();
        waiting.sort_by(|a, b| b.1.total_cmp(&a.1));
        self.in_view = InView { key, samples: placed.len(), running, waiting };
    }
}

/// The source line most of a function's running samples were on.
fn best_line(samples: &[Placed], function: &str) -> Option<(String, u32)> {
    let mut lines: HashMap<(&str, u32), u64> = HashMap::new();
    for s in samples.iter().filter(|s| s.running) {
        let Some(leaf) = s.frames.first() else { continue };
        if sampling::without_location(leaf) != function {
            continue;
        }
        if let Some(at) = sampling::location(leaf) {
            *lines.entry(at).or_default() += s.weight_ns;
        }
    }
    lines.into_iter().max_by_key(|(_, ns)| *ns).map(|((file, line), _)| (file.to_string(), line))
}

/// The log lines written in view.
fn log(ui: &mut egui::Ui, capture: &Capture, (start, end): (u64, u64)) {
    let lines: Vec<_> = capture
        .frames
        .iter()
        .filter(|f| f.end_ns > start && f.start_ns < end.saturating_add(1_000_000_000))
        .flat_map(|f| f.messages.iter())
        .filter(|m| m.at_ns >= start && m.at_ns < end && m.level <= 3)
        .collect();
    if lines.is_empty() {
        return;
    }
    ui.add_space(8.0);
    ui.label(RichText::new(format!("Log in view  ·  {} lines", lines.len())).color(MUTED));
    for m in lines.iter().take(LOG_ROWS) {
        let color = match m.level {
            1 => ERROR,
            2 => WARN,
            _ => MUTED,
        };
        ui.label(RichText::new(&m.text).size(11.0).color(color)).on_hover_text(capture.name(m.target));
    }
}
