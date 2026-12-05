//! Questions about the capture, answered for the editor (and through it, an
//! MCP client): what is being profiled, where the time goes, and what made
//! the slow frames slow.
//!
//! A question arrives as an ordinary job whose kind starts with `profiler.`;
//! the server answers it straight from [`Profiling`] rather than queueing it,
//! since it reads the live capture and takes no time worth a worker.
//!
//! Answers are JSON, with times in milliseconds rounded to a microsecond:
//! meant to be read by a person or a model, not fed back into a tool.
//!
//! Ported from the engine companion's `app::analysis`, unchanged in what it
//! answers.

use std::collections::HashMap;
use std::sync::mpsc::Sender;

use renzora_companion_proto::frame::ProfileFrame;
use renzora_companion_proto::job_args::{ProfilerFrameQuery, ProfilerQuery, ProfilerRecord};
use renzora_companion_proto::timeline::Hold;
use serde::Serialize;
use serde_json::{json, Value};

use crate::capture::{frame_ms, is_wrapper, Capture};
use crate::games::{ConnState, Profiling};
use crate::server::Event;

/// The window a question covers when it does not say.
const DEFAULT_SECONDS: f32 = 5.0;
const DEFAULT_LIMIT: usize = 15;
/// What a 60 Hz frame may take.
const BUDGET_MS: f64 = 1000.0 / 60.0;

/// The questions answered here, announced to the editor in the hello.
pub(crate) const KINDS: &[&str] =
    &["profiler.record", "profiler.status", "profiler.summary", "profiler.spikes", "profiler.frame"];

/// Whether a job kind is a question for this module.
pub(crate) fn is_question(kind: &str) -> bool {
    kind.starts_with("profiler.")
}

/// Answer one question. `profiler.record` may connect or start recording.
pub(crate) fn answer(kind: &str, payload: &str, profiling: &mut Profiling, events: &Sender<Event>) -> Result<String, String> {
    match kind {
        "profiler.record" => serde_json::from_str::<ProfilerRecord>(payload)
            .map_err(|e| e.to_string())
            .and_then(|args| record(&args, profiling, events)),
        "profiler.status" => Ok(status(profiling).to_string()),
        "profiler.frame" => serde_json::from_str::<ProfilerFrameQuery>(payload)
            .map_err(|e| e.to_string())
            .and_then(|q| {
                let capture = &profiling.capture;
                let window = window(capture, q.seconds.unwrap_or(DEFAULT_SECONDS));
                if window.is_empty() {
                    return Err(no_frames(profiling));
                }
                frame_layout(capture, &window, &q).map(|v| v.to_string())
            }),
        "profiler.summary" | "profiler.spikes" => serde_json::from_str::<ProfilerQuery>(payload)
            .map_err(|e| e.to_string())
            .and_then(|q| {
                let capture = &profiling.capture;
                let window = window(capture, q.seconds.unwrap_or(DEFAULT_SECONDS));
                if window.is_empty() {
                    return Err(no_frames(profiling));
                }
                // High enough to list every system: the cheap ones at the bottom
                // are exactly the idle systems a frame pays to start for nothing,
                // and a cap of 100 cut them all off.
                let limit = q.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, 5000);
                Ok(if kind == "profiler.summary" {
                    summary(capture, &window, limit)
                } else {
                    spikes(capture, &window, limit.min(10), q.over_ms)
                }
                .to_string())
            }),
        other => Err(format!("the companion has no question called {other}")),
    }
}

/// Every answer about a saved capture at once, for `renzora-companion
/// --analyze` (which `cargo renzora bench` runs on a bench's capture): the
/// summary, the slowest frames, and the median frame laid out. The same
/// functions the live questions use, so a bench reads exactly as a profile
/// recorded through the editor does.
///
/// `seconds` of 0 or less means the whole capture.
pub(crate) fn offline(capture: &Capture, seconds: f32, limit: usize) -> Result<Value, String> {
    let seconds = if seconds > 0.0 { seconds } else { f32::MAX };
    let frames = window(capture, seconds);
    if frames.is_empty() {
        return Err("the capture holds no frames".into());
    }
    let limit = limit.clamp(1, 5000);
    let median = frame_layout(capture, &frames, &ProfilerFrameQuery { limit: Some(limit.min(15)), ..Default::default() })?;
    Ok(json!({
        "source": capture.source,
        "build": capture.build,
        "summary": summary(capture, &frames, limit),
        "spikes": spikes(capture, &frames, 10, None),
        "median_frame": median,
    }))
}

/// The per-pass counters the engine sends as `<prefix>: <pass>` (see
/// `renzora_profiler::gpu_passes`), and the key each gets beside its pass in
/// the summary.
const PASS_DETAILS: [(&str, &str); 4] = [
    ("GPU pass CPU encode (ms)", "cpu_encode_ms"),
    ("GPU pass vertex invocations", "vertices"),
    ("GPU pass fragment invocations", "fragments"),
    ("GPU pass compute invocations", "compute_invocations"),
];

/// The per-thread counters the engine sends as `<prefix>: <thread>` (see
/// `renzora_profiler::resources`), and the key each gets in `threads`.
const THREAD_DETAILS: [(&str, &str); 7] = [
    ("Thread CPU (%)", "cpu_percent"),
    ("Thread waiting for a core (%)", "waiting_for_core_percent"),
    // The CPU's own counters, per frame, from the kernel trace (see
    // `renzora_profiler::etw`); only when run as administrator.
    ("Thread cycles (M)", "cycles_millions_per_frame"),
    ("Thread instructions (M)", "instructions_millions_per_frame"),
    ("Thread IPC", "instructions_per_cycle"),
    ("Thread cache misses (K)", "cache_misses_thousands_per_frame"),
    ("Thread branch mispredicts (K)", "branch_mispredicts_thousands_per_frame"),
];

/// The resource counters the headline and a comparison show (see
/// `renzora_profiler::resources`), in that order.
const RESOURCE_COUNTERS: [&str; 9] = [
    "CPU: this process (cores)",
    "CPU: other processes (cores)",
    "CPU: whole machine (%)",
    "RAM: working set (MB)",
    "RAM: committed (MB)",
    "RAM: page faults (per s)",
    "GPU memory: allocated (MB)",
    // Every live texture and buffer costs every render pass some tracking on
    // the render thread, so these are in the headline beside the memory.
    "GPU objects: textures",
    "GPU objects: buffers",
];

/// Another program using more than this many cores while recording makes the
/// run's absolute times suspect, and the headline says so.
const BUSY_MACHINE_CORES: f64 = 1.0;

/// A counter's mean over the window, from an [`offline`] answer.
fn counter_mean(answer: &Value, name: &str) -> Option<f64> {
    answer
        .pointer("/summary/counters")?
        .as_array()?
        .iter()
        .find(|c| c["name"] == name)?
        .get("mean")?
        .as_f64()
}

/// One [`offline`] answer in a few lines for a terminal: frame times and the
/// schedules and systems that cost the most.
pub(crate) fn headline(answer: &Value) -> String {
    let s = &answer["summary"];
    let f = &s["frame_ms"];
    let mut out = format!(
        "{} frames over {} s: {} fps, frame ms mean {} p50 {} p95 {} p99 {} max {}, gpu {} ms\n",
        s["frames"], s["seconds"], s["fps"], f["mean"], f["p50"], f["p95"], f["p99"], f["max"], s["gpu_ms_per_frame"]
    );
    let resources: Vec<String> = RESOURCE_COUNTERS
        .iter()
        .filter_map(|name| Some(format!("{name} {}", counter_mean(answer, name)?)))
        .collect();
    if !resources.is_empty() {
        out += &format!("  {}\n", resources.join(", "));
    }
    if let Some(other) = counter_mean(answer, "CPU: other processes (cores)").filter(|c| *c > BUSY_MACHINE_CORES) {
        out += &format!(
            "  warning: other programs used {other:.1} cores while recording, so these times may be slower than this build really is\n"
        );
    }
    let list = |key: &str, title: &str, n: usize| -> String {
        let mut text = format!("{title}\n");
        for item in s[key].as_array().into_iter().flatten().take(n) {
            text += &format!("  {:>8} ms  {}\n", item["ms_per_frame"], item["name"].as_str().unwrap_or("?"));
        }
        text
    };
    out += &list("schedules", "schedules:", 8);
    out += &list("slowest_systems", "slowest systems:", 10);
    let allocators: Vec<&Value> = s["allocations"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|a| !is_wrapper(a["name"].as_str().unwrap_or("")))
        .take(8)
        .collect();
    if !allocators.is_empty() {
        out += "most allocations (per frame):\n";
        for a in allocators {
            out += &format!("  {:>8}  {:>9} KB  {}\n", a["per_frame"], a["kb_per_frame"], a["name"].as_str().unwrap_or("?"));
        }
    }
    let off_core: Vec<&Value> = s["threads"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| t["off_core_percent"].as_f64().is_some_and(|p| p >= OFF_CORE_NOTICE_PERCENT))
        .collect();
    if !off_core.is_empty() {
        out += "threads inside systems but off their core:\n";
        for t in off_core {
            out += &format!(
                "  {:>5}% of the time ({}% in spans, {}% on a core)  {}\n",
                t["off_core_percent"], t["in_spans_percent"], t["cpu_percent"], t["thread"].as_str().unwrap_or("?")
            );
        }
    }
    let outside: Vec<&Value> = s["threads"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| t["cpu_outside_spans_percent"].as_f64().is_some_and(|p| p >= OFF_CORE_NOTICE_PERCENT))
        .collect();
    if !outside.is_empty() {
        out += "threads busy outside any system (scheduling, the event loop):\n";
        for t in outside {
            out += &format!(
                "  {:>5}% of a core ({}% on a core, {}% in spans)  {}\n",
                t["cpu_outside_spans_percent"], t["cpu_percent"], t["in_spans_percent"], t["thread"].as_str().unwrap_or("?")
            );
        }
    }
    out += &sampled_headline(s);
    out
}

/// The headline's lines from the samples, the kernel trace, live memory and
/// the log; nothing for a capture without them.
fn sampled_headline(s: &Value) -> String {
    let mut out = String::new();
    let items = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let text = |v: &Value| v.as_str().unwrap_or("?").to_string();
    let sampling = &s["sampling"];
    if !sampling.is_null() {
        out += &format!("hottest functions (sampled, self ms per frame, {} samples):\n", sampling["samples"]);
        for f in items(&sampling["functions"]).iter().take(10) {
            out += &format!("  {:>8}  ({:>8} incl)  {}\n", f["self_ms_per_frame"], f["inclusive_ms_per_frame"], shorten_wide(&text(&f["function"])));
        }
        for t in items(&sampling["outside_systems"]).iter().take(2) {
            out += &format!("outside any system on {} ({} ms a frame), in:\n", text(&t["thread"]), t["cpu_ms_per_frame"]);
            for f in items(&t["functions"]).iter().take(5) {
                out += &format!("  {:>8}  {}\n", f["ms_per_frame"], shorten_wide(&text(&f["function"])));
            }
        }
        let locks = items(&sampling["locks"]);
        if !locks.is_empty() {
            out += "blocked on locks (ms per frame):\n";
            for l in locks.iter().take(5) {
                let system = l["system"].as_str().map(|s| format!(" in {}", shorten(s))).unwrap_or_default();
                out += &format!("  {:>8}  {}{system}\n", l["blocked_ms_per_frame"], shorten_wide(&text(&l["taken_in"])));
            }
        }
    }
    match s["context_switches"]["threads"].as_array() {
        Some(threads) => {
            out += "on a core, exactly (kernel trace):\n";
            for t in threads.iter().take(6) {
                let why = items(&t["off_core"]).first().map(|o| format!(", off mostly for {}", text(&o["why"]))).unwrap_or_default();
                out += &format!(
                    "  {:>5}%  {:>6} switches a frame{why}  {}\n",
                    t["on_core_percent"], t["switches_per_frame"], text(&t["thread"])
                );
            }
        }
        None if !sampling.is_null() => out += "  (no exact context switches or hardware counters: run as administrator for them)\n",
        None => {}
    }
    let live = &s["live_memory"];
    if !live.is_null() {
        out += &format!(
            "large allocations alive: {} MB at the start, {} MB at the end; largest:\n",
            live["live_large_mb_at_start"], live["live_large_mb_at_end"]
        );
        for g in items(&live["groups"]).iter().take(3) {
            let from = items(&g["from"]).first().map(&text).unwrap_or_else(|| "?".into());
            out += &format!("  {:>8} MB  x{}  {}\n", g["mb"], g["count"], shorten_wide(&from));
        }
    }
    let log = &s["log"];
    if log["errors"].as_u64().unwrap_or(0) + log["warnings"].as_u64().unwrap_or(0) > 0 {
        out += &format!("log while recording: {} errors, {} warnings\n", log["errors"], log["warnings"]);
        for l in items(&log["lines"]).iter().take(5) {
            out += &format!("  {} x{}: {}\n", text(&l["level"]), l["times"], text(&l["text"]).chars().take(110).collect::<String>());
        }
    }
    out
}

/// [`shorten`] for the headline's wider column.
fn shorten_wide(name: &str) -> String {
    if name.chars().count() > 100 {
        let tail: String = name.chars().rev().take(99).collect::<Vec<_>>().into_iter().rev().collect();
        format!("…{tail}")
    } else {
        name.to_string()
    }
}

/// A thread inside spans this much more of the time than it was on a core is
/// worth naming in the headline: below it, the gap is sampling noise.
const OFF_CORE_NOTICE_PERCENT: f64 = 10.0;

/// Two [`offline`] answers side by side, as text for a terminal: the frame
/// times, each schedule, and the systems that moved most. What `cargo renzora
/// bench --compare` prints. `before` is the saved run, `after` the new one.
///
/// Systems are matched by name and only those that moved by at least
/// [`NOTICE_MS`] are listed: across two runs of an unchanged build most
/// systems wobble by a few microseconds, and a list of every one of them buries
/// the few that a change actually moved.
pub(crate) fn compare(before: &Value, after: &Value) -> String {
    const NOTICE_MS: f64 = 0.02;
    let num = |v: &Value, path: &[&str]| -> Option<f64> {
        let mut v = v;
        for key in path {
            v = v.get(*key)?;
        }
        v.as_f64()
    };
    let per_name = |v: &Value, list: &str| -> Vec<(String, f64)> {
        v.pointer(&format!("/summary/{list}"))
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|i| Some((i.get("name")?.as_str()?.to_string(), i.get("ms_per_frame")?.as_f64()?)))
                    .collect()
            })
            .unwrap_or_default()
    };
    let row = |label: &str, a: Option<f64>, b: Option<f64>| -> String {
        match (a, b) {
            (Some(a), Some(b)) => {
                let pct = if a.abs() > f64::EPSILON { format!("{:+.1}%", (b - a) / a * 100.0) } else { String::new() };
                format!("  {label:<44} {a:>9.3} {b:>9.3} {:>+9.3} {pct:>8}\n", b - a)
            }
            (Some(a), None) => format!("  {label:<44} {a:>9.3} {:>9}\n", "gone"),
            (None, Some(b)) => format!("  {label:<44} {:>9} {b:>9.3}\n", "new"),
            (None, None) => String::new(),
        }
    };
    let header = |title: &str| format!("\n{title}\n  {:<44} {:>9} {:>9} {:>9} {:>8}\n", "", "before", "after", "change", "");

    let mut out = header("frame (ms)");
    for key in ["mean", "p50", "p95", "p99", "max"] {
        out += &row(key, num(before, &["summary", "frame_ms", key]), num(after, &["summary", "frame_ms", key]));
    }
    out += &row("fps", num(before, &["summary", "fps"]), num(after, &["summary", "fps"]));
    out += &row("gpu ms", num(before, &["summary", "gpu_ms_per_frame"]), num(after, &["summary", "gpu_ms_per_frame"]));

    // What the machine was doing: a run slower everywhere with another
    // program's CPU use up is the machine, not the change.
    let mut machine = String::new();
    for name in RESOURCE_COUNTERS {
        machine += &row(name, counter_mean(before, name), counter_mean(after, name));
    }
    if !machine.is_empty() {
        out += &header("machine (mean)");
        out += &machine;
    }

    out += &header("schedules (ms per frame)");
    let after_schedules = per_name(after, "schedules");
    let before_schedules = per_name(before, "schedules");
    for (name, a) in &before_schedules {
        let b = after_schedules.iter().find(|(n, _)| n == name).map(|(_, b)| *b);
        out += &row(name, Some(*a), b);
    }
    for (name, b) in after_schedules.iter().filter(|(n, _)| !before_schedules.iter().any(|(m, _)| m == n)) {
        out += &row(name, None, Some(*b));
    }

    // Systems missing from one side's list fell below its cut-off, so they
    // count as zero there rather than as gone.
    let before_systems = per_name(before, "slowest_systems");
    let after_systems = per_name(after, "slowest_systems");
    let mut names: Vec<&String> = before_systems.iter().chain(&after_systems).map(|(n, _)| n).collect();
    names.sort();
    names.dedup();
    let lookup = |list: &[(String, f64)], name: &str| list.iter().find(|(n, _)| n == name).map_or(0.0, |(_, v)| *v);
    let mut moved: Vec<(&String, f64, f64)> = names
        .into_iter()
        .map(|n| (n, lookup(&before_systems, n), lookup(&after_systems, n)))
        .filter(|(_, a, b)| (b - a).abs() >= NOTICE_MS)
        .collect();
    moved.sort_by(|x, y| (y.2 - y.1).abs().total_cmp(&(x.2 - x.1).abs()));
    out += &header(&format!("systems that moved by {NOTICE_MS} ms or more"));
    if moved.is_empty() {
        out += "  (none)\n";
    }
    for (name, a, b) in moved.into_iter().take(25) {
        out += &row(&shorten(name), Some(a), Some(b));
    }

    // Allocations a frame, by span: what a change made allocate more or less.
    // Below the cut-off on one side counts as zero, as for systems.
    let allocs = |v: &Value| -> Vec<(String, f64)> {
        v.pointer("/summary/allocations")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|i| Some((i.get("name")?.as_str()?.to_string(), i.get("per_frame")?.as_f64()?)))
                    .collect()
            })
            .unwrap_or_default()
    };
    let (before_allocs, after_allocs) = (allocs(before), allocs(after));
    if !before_allocs.is_empty() || !after_allocs.is_empty() {
        let mut names: Vec<&String> = before_allocs.iter().chain(&after_allocs).map(|(n, _)| n).collect();
        names.sort();
        names.dedup();
        let mut moved: Vec<(&String, f64, f64)> = names
            .into_iter()
            .map(|n| (n, lookup(&before_allocs, n), lookup(&after_allocs, n)))
            .filter(|(_, a, b)| (b - a).abs() >= NOTICE_ALLOCATIONS)
            .collect();
        moved.sort_by(|x, y| (y.2 - y.1).abs().total_cmp(&(x.2 - x.1).abs()));
        out += &header(&format!("allocations a frame that moved by {NOTICE_ALLOCATIONS} or more"));
        if moved.is_empty() {
            out += "  (none)\n";
        }
        for (name, a, b) in moved.into_iter().take(25) {
            out += &row(&shorten(name), Some(a), Some(b));
        }
    }

    // Sampled self time by function: what moved inside the systems.
    let functions = |v: &Value| -> Vec<(String, f64)> {
        v.pointer("/summary/sampling/functions")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|i| Some((i.get("function")?.as_str()?.to_string(), i.get("self_ms_per_frame")?.as_f64()?)))
                    .collect()
            })
            .unwrap_or_default()
    };
    let (before_functions, after_functions) = (functions(before), functions(after));
    if !before_functions.is_empty() && !after_functions.is_empty() {
        let mut names: Vec<&String> = before_functions.iter().chain(&after_functions).map(|(n, _)| n).collect();
        names.sort();
        names.dedup();
        let mut moved: Vec<(&String, f64, f64)> = names
            .into_iter()
            .map(|n| (n, lookup(&before_functions, n), lookup(&after_functions, n)))
            .filter(|(_, a, b)| (b - a).abs() >= NOTICE_FUNCTION_MS)
            .collect();
        moved.sort_by(|x, y| (y.2 - y.1).abs().total_cmp(&(x.2 - x.1).abs()));
        out += &header(&format!("sampled functions (self ms a frame) that moved by {NOTICE_FUNCTION_MS} or more"));
        if moved.is_empty() {
            out += "  (none)\n";
        }
        for (name, a, b) in moved.into_iter().take(20) {
            out += &row(&shorten(name), Some(a), Some(b));
        }
    }
    out
}

/// Sampled milliseconds a frame a function must move by to be listed: samples
/// a millisecond apart are noisier than span times.
const NOTICE_FUNCTION_MS: f64 = 0.05;

/// Allocations a frame a span must move by to be listed in a comparison.
const NOTICE_ALLOCATIONS: f64 = 5.0;

/// A name cut to the comparison's column, keeping its end: the end of a
/// system's path is the part that tells systems apart.
fn shorten(name: &str) -> String {
    if name.chars().count() > 44 {
        let tail: String = name.chars().rev().take(43).collect::<Vec<_>>().into_iter().rev().collect();
        format!("…{tail}")
    } else {
        name.to_string()
    }
}

fn no_frames(profiling: &Profiling) -> String {
    match (&profiling.state, profiling.recording) {
        (ConnState::Connected, true) => "recording, but no frames have arrived yet: ask again in a second".into(),
        (ConnState::Connected, false) => "connected but not recording: start with profiler_record".into(),
        _ => "nothing is being profiled: start with profiler_record (the editor itself is the game \"Editor\")".into(),
    }
}

/// Start or stop recording, connecting first when asked to or when nothing is
/// connected. Connecting starts recording by itself once the game answers.
fn record(args: &ProfilerRecord, profiling: &mut Profiling, events: &Sender<Event>) -> Result<String, String> {
    if !args.on {
        profiling.record(false);
        return Ok("recording stopped; the capture is kept for questions".into());
    }
    let connected = profiling.state == ConnState::Connected;
    let wanted = args.game.as_deref().map(str::to_lowercase);
    let current = profiling.game.as_ref().map(|g| g.name.to_lowercase());
    let switch = match (&wanted, &current) {
        (Some(want), Some(cur)) => !cur.contains(want.as_str()),
        (Some(_), None) => true,
        (None, _) => !connected,
    };
    if !switch {
        profiling.record(true);
        return Ok(format!(
            "recording {}; frames arrive continuously, ask profiler_summary after a few seconds",
            profiling.game.as_ref().map_or("", |g| g.name.as_str())
        ));
    }
    let found: Vec<_> = profiling.games.values().map(|(g, _)| g.clone()).collect();
    let pick = match &wanted {
        Some(want) => found.iter().find(|g| g.name.to_lowercase().contains(want.as_str())),
        // Nothing named: the editor, the one game always there.
        None => found.iter().find(|g| g.name == "Editor").or_else(|| found.first()),
    };
    let Some(game) = pick.cloned() else {
        let names: Vec<&str> = found.iter().map(|g| g.name.as_str()).collect();
        return Err(format!("no game matches; these can be profiled: {}", names.join(", ")));
    };
    let line = format!(
        "connecting to {} ({}); recording starts when it answers, usually within a second",
        game.name,
        game.place()
    );
    profiling.connect(game, events);
    Ok(line)
}

fn status(profiling: &Profiling) -> Value {
    let capture = &profiling.capture;
    let seconds = match (capture.frames.front(), capture.frames.back()) {
        (Some(a), Some(b)) => b.end_ns.saturating_sub(a.start_ns) as f64 / 1e9,
        _ => 0.0,
    };
    json!({
        "profiling": profiling.game.as_ref().map(|g| g.name.clone()),
        "connection": match &profiling.state {
            ConnState::Idle => "idle".to_string(),
            ConnState::Connecting => "connecting".to_string(),
            ConnState::Connected => "connected".to_string(),
            ConnState::Failed(why) => format!("failed: {why}"),
        },
        "recording": profiling.recording,
        "frames_captured": capture.frames.len(),
        "seconds_captured": round(seconds),
        "games_available": profiling.games.values().map(|(g, _)| json!({"name": g.name, "where": g.place()})).collect::<Vec<_>>(),
    })
}

/// The frames that ended within the last `seconds` of the capture.
fn window(capture: &Capture, seconds: f32) -> Vec<&ProfileFrame> {
    let Some(newest) = capture.frames.back() else { return Vec::new() };
    let from = newest.end_ns.saturating_sub((seconds.max(0.0) as f64 * 1e9) as u64);
    capture.frames.iter().filter(|f| f.end_ns >= from).collect()
}

fn round(ms: f64) -> f64 {
    (ms * 1000.0).round() / 1000.0
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let at = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted[at.min(sorted.len() - 1)]
}

/// Per span name across `frames`: total ms, runs, and the longest single run.
#[derive(Default, Clone, Copy)]
struct Tally {
    total_ms: f64,
    runs: u32,
    max_ms: f64,
}

fn tally<'a>(frames: impl IntoIterator<Item = &'a ProfileFrame>) -> HashMap<u32, Tally> {
    let mut out: HashMap<u32, Tally> = HashMap::new();
    for frame in frames {
        for span in &frame.spans {
            let ms = span.end_ns.saturating_sub(span.start_ns) as f64 / 1e6;
            let t = out.entry(span.name).or_default();
            t.total_ms += ms;
            t.runs += 1;
            t.max_ms = t.max_ms.max(ms);
        }
    }
    out
}

/// Whether a GPU pass counts toward the frame's GPU total: true unless a pass
/// it is nested in (by its `/` path) was timed too, which already includes it.
///
/// Not "depth 0", which it was: a group like Solari's `solari_lighting` times
/// only its children (`solari_lighting/initial` and the rest), so with depth 0
/// alone a frame spending 32 ms in Solari reported 3 ms of GPU.
fn is_outermost_pass(path: &str, timed: impl Fn(&str) -> bool) -> bool {
    let mut end = path.len();
    while let Some(i) = path[..end].rfind('/') {
        if timed(&path[..i]) {
            return false;
        }
        end = i;
    }
    true
}

/// What the frames cost and where it went.
fn summary(capture: &Capture, frames: &[&ProfileFrame], limit: usize) -> Value {
    let n = frames.len() as f64;
    let mut times: Vec<f64> = frames.iter().map(|f| frame_ms(f) as f64).collect();
    times.sort_by(f64::total_cmp);
    let mean = times.iter().sum::<f64>() / n;

    let tallied = tally(frames.iter().copied());
    // The wrappers the system list leaves out: whole schedules, the main and
    // render worlds' frames. Shown apart, because they answer a different
    // question than the systems do. A schedule much longer than the systems
    // seen inside it is spending its time on systems a run condition skipped
    // (no span, still scheduled) or on the executor itself; a frame much longer
    // than `main app` spent the difference outside the main world altogether,
    // waiting on the window, the render thread or the event loop.
    let mut schedules: Vec<(u32, Tally)> =
        tallied.iter().filter(|(name, _)| is_wrapper(capture.name(**name))).map(|(n, t)| (*n, *t)).collect();
    schedules.sort_by(|a, b| b.1.total_ms.total_cmp(&a.1.total_ms));
    let main_app_ms = schedules
        .iter()
        .find(|(name, _)| capture.name(*name) == "main app")
        .map(|(_, t)| t.total_ms / n);
    let schedules: Vec<Value> = schedules
        .iter()
        .take(limit.max(20))
        .map(|(name, t)| {
            json!({
                "name": capture.name(*name),
                "ms_per_frame": round(t.total_ms / n),
                "runs_per_frame": round(t.runs as f64 / n),
                "longest_run_ms": round(t.max_ms),
            })
        })
        .collect();

    // Time in the main world that no recorded schedule covers. Some schedules
    // never record a span: Bevy makes a schedule's span when the schedule is
    // created, and the ones made before the log layer is installed (`Main`,
    // `RunFixedMainLoop`, and whichever others a plugin added systems to that
    // early) keep a disabled one for good. So rather than trust the list, this
    // takes each frame's `main app` span and subtracts the schedules recorded
    // directly inside it (same thread, one level down).
    let main_app_id = capture.names.iter().find(|(_, n)| n.as_str() == "main app").map(|(id, _)| *id);
    let unattributed_ms = main_app_id.map(|main_id| {
        let mut total = 0.0;
        for frame in frames {
            for app in frame.spans.iter().filter(|s| s.name == main_id) {
                let covered: u64 = frame
                    .spans
                    .iter()
                    .filter(|s| {
                        s.thread == app.thread
                            && s.depth == app.depth + 1
                            && s.start_ns >= app.start_ns
                            && s.end_ns <= app.end_ns
                            && capture.name(s.name).starts_with("schedule:")
                    })
                    .map(|s| s.end_ns.saturating_sub(s.start_ns))
                    .sum();
                total += app.end_ns.saturating_sub(app.start_ns).saturating_sub(covered) as f64 / 1e6;
            }
        }
        total / n
    });

    // Which crates start the most systems a frame. The executor pays for every
    // system it starts whether or not it then does anything, so a crate whose
    // systems run every idle frame doing nothing is the place to add run
    // conditions. Grouped by the first path segment of the span name; spans
    // that are not paths (inner spans like "material_binding: walk model")
    // are left out.
    let mut crates: HashMap<String, (f64, u32)> = HashMap::new();
    for (name, t) in tallied.iter().filter(|(name, _)| !is_wrapper(capture.name(**name))) {
        let text = capture.name(*name);
        let Some((krate, _)) = text.split_once("::") else { continue };
        let krate = krate.trim_start_matches('<');
        let e = crates.entry(krate.to_string()).or_default();
        e.0 += t.total_ms;
        e.1 += t.runs;
    }
    let mut crates: Vec<(String, (f64, u32))> = crates.into_iter().collect();
    crates.sort_by_key(|c| std::cmp::Reverse(c.1 .1));
    let crates: Vec<Value> = crates
        .iter()
        .take(limit.max(20))
        .map(|(krate, (ms, runs))| {
            json!({
                "crate": krate,
                "runs_per_frame": round(*runs as f64 / n),
                "ms_per_frame": round(ms / n),
            })
        })
        .collect();

    let mut systems: Vec<(u32, Tally)> =
        tallied.into_iter().filter(|(name, _)| !is_wrapper(capture.name(*name))).collect();
    systems.sort_by(|a, b| b.1.total_ms.total_cmp(&a.1.total_ms));
    let systems: Vec<Value> = systems
        .iter()
        .take(limit)
        .map(|(name, t)| {
            json!({
                "name": capture.name(*name),
                "ms_per_frame": round(t.total_ms / n),
                "share_of_frame": format!("{:.1}%", t.total_ms / n / mean * 100.0),
                "longest_run_ms": round(t.max_ms),
                "runs_per_frame": round(t.runs as f64 / n),
            })
        })
        .collect();

    let mut gpu: HashMap<u32, (f64, u32, u8)> = HashMap::new();
    for frame in frames {
        for pass in &frame.gpu {
            let e = gpu.entry(pass.name).or_insert((0.0, 0, pass.depth));
            e.0 += pass.ms as f64;
            e.1 += 1;
        }
    }
    let gpu_total: f64 = gpu
        .iter()
        .filter(|(name, _)| is_outermost_pass(capture.name(**name), |p| gpu.keys().any(|k| capture.name(*k) == p)))
        .map(|(_, (ms, runs, _))| ms / *runs as f64)
        .sum();
    let mut gpu: Vec<(u32, f64)> = gpu.into_iter().map(|(name, (ms, runs, _))| (name, ms / runs as f64)).collect();
    gpu.sort_by(|a, b| b.1.total_cmp(&a.1));

    // Every counter over the window: the last value (what this used to give
    // alone), and its mean, least and most, so memory growing or another
    // program taking the CPU partway through shows. The per-pass ones
    // (`<what>: <pass>`) go beside their pass instead, where they explain it.
    let mut by_counter: HashMap<u32, (f64, u32, f64, f64, f64)> = HashMap::new();
    let mut order: Vec<u32> = Vec::new();
    for frame in frames {
        for c in &frame.counters {
            let e = by_counter.entry(c.name).or_insert_with(|| {
                order.push(c.name);
                (0.0, 0, f64::MAX, f64::MIN, 0.0)
            });
            e.0 += c.value;
            e.1 += 1;
            e.2 = e.2.min(c.value);
            e.3 = e.3.max(c.value);
            e.4 = c.value;
        }
    }
    let mut pass_details: HashMap<String, serde_json::Map<String, Value>> = HashMap::new();
    let mut thread_details: HashMap<String, serde_json::Map<String, Value>> = HashMap::new();
    let mut counters: Vec<Value> = Vec::new();
    for name in order {
        let (sum, n, min, max, last) = by_counter[&name];
        let mean = sum / n as f64;
        let text = capture.name(name);
        if let Some((what, pass)) = PASS_DETAILS.iter().find_map(|(prefix, key)| {
            Some((*key, text.strip_prefix(prefix)?.strip_prefix(": ")?))
        }) {
            pass_details.entry(pass.to_string()).or_default().insert(what.into(), json!(round(mean)));
            continue;
        }
        if let Some((what, thread)) = THREAD_DETAILS.iter().find_map(|(prefix, key)| {
            Some((*key, text.strip_prefix(prefix)?.strip_prefix(": ")?))
        }) {
            thread_details.entry(thread.to_string()).or_default().insert(what.into(), json!(round(mean)));
            continue;
        }
        counters.push(json!({"name": text, "value": last, "mean": round(mean), "min": round(min), "max": round(max)}));
    }

    let allocations = allocations_summary(capture, frames, limit);
    let threads = threads_summary(capture, frames, thread_details);
    let sampling = crate::sampling::summary(capture, frames, limit);
    let switches = crate::sampling::switches(capture, frames, limit);
    let live_memory = crate::sampling::live(capture, frames, limit);
    let log = crate::sampling::log(capture, frames, limit);
    let images = frames.iter().filter(|f| f.image.is_some()).count();

    let overlapped = frames.iter().filter(|f| capture.overlapped.contains(&f.index)).count();
    json!({
        "sampling": sampling,
        "context_switches": switches,
        "context_switches_note": if switches.is_none() {
            "No exact context switches or hardware counters: the kernel trace needs the engine run as administrator (on Windows). Waiting is still estimated from the samples."
        } else {
            "Exact, from the kernel trace."
        },
        "live_memory": live_memory,
        "log": log,
        "frames_with_a_picture": images,
        "game": capture.source,
        "frames": frames.len(),
        "frames_overlapping_companion_work": overlapped,
        "overlap_note": if overlapped > 0 {
            "Some frames were recorded while the companion ran a job someone started anyway; their times include that competition for the machine."
        } else {
            "No companion work ran during these frames."
        },
        "seconds": round(frames.last().map_or(0, |l| l.end_ns.saturating_sub(frames[0].start_ns)) as f64 / 1e9),
        "fps": round(1000.0 / mean),
        "frame_ms": {
            "mean": round(mean),
            "p50": round(percentile(&times, 0.5)),
            "p95": round(percentile(&times, 0.95)),
            "p99": round(percentile(&times, 0.99)),
            "max": round(times.last().copied().unwrap_or(0.0)),
            "over_16_6_ms": times.iter().filter(|t| **t > BUDGET_MS).count(),
            "over_33_3_ms": times.iter().filter(|t| **t > BUDGET_MS * 2.0).count(),
        },
        "note": "System times are inclusive (a span's time includes spans inside it) and summed over every thread, so they can add up to more than a frame.",
        "slowest_systems": systems,
        "schedules": schedules,
        "schedules_note": "Wall time of whole schedules and worlds, each including everything inside it. A schedule far longer than its systems is paying for skipped systems or the executor; frame time minus 'main app' is time outside the main world (waiting on the window, render thread or event loop). The 'systems: <schedule>' counters say how many systems each schedule holds.",
        "outside_main_app_ms": main_app_ms.map(|m| round(mean - m)),
        "main_app_not_in_a_recorded_schedule_ms": unattributed_ms.map(round),
        "system_runs_by_crate": crates,
        "gpu_ms_per_frame": round(gpu_total),
        "gpu_passes": gpu
            .iter()
            .take(limit)
            .map(|(name, ms)| {
                let pass = capture.name(*name);
                let mut entry = serde_json::Map::new();
                entry.insert("pass".into(), json!(pass));
                entry.insert("ms".into(), json!(round(*ms)));
                if let Some(details) = pass_details.get(pass) {
                    entry.extend(details.clone());
                }
                Value::Object(entry)
            })
            .collect::<Vec<_>>(),
        "gpu_passes_note": "ms is GPU time. cpu_encode_ms is the render thread's time recording the pass's commands. vertices, fragments and compute_invocations are shader invocations a frame, where the GPU supports pipeline statistics: a pass slow for its fragment count is fill-bound, for its vertex count geometry-bound.",
        "counters": counters,
        "allocations": allocations,
        "allocations_note": "Heap allocations made inside each span per frame, children included, like span times; frees_per_frame are the frees, and net_kb_per_frame what the span kept (negative: it freed more than it made, memory made elsewhere). Counted by Renzora's allocator, which sees the engine, the editor, the contract, the UI and native plugins, but not allocations inside Bevy's own image (Bevy's non-generic internals); a lean export counts everything. Empty when the build has no counting allocator.",
        "threads": threads,
        "threads_note": "Per thread: in_spans_percent is how much of the time it was inside a system or other work span (the wrappers around whole schedules and worlds are not counted); cpu_percent how much it was actually on a core. off_core_percent is time inside systems while not running, at least: blocked on a lock, the GPU or the disk, or pushed off its core by another thread or program. cpu_outside_spans_percent is the other way round, CPU spent outside any system: the executor scheduling systems and checking run conditions, the event loop, a task pool looking for work. waiting_for_core_percent (Linux only) is time ready to run with no free core.",
    })
}

/// The span names that allocate most per frame. See `allocations_note`.
fn allocations_summary(capture: &Capture, frames: &[&ProfileFrame], limit: usize) -> Vec<Value> {
    let n = frames.len().max(1) as f64;
    let mut by_name: HashMap<u32, [u64; 4]> = HashMap::new();
    for frame in frames {
        for a in &frame.allocations {
            let e = by_name.entry(a.name).or_default();
            e[0] += u64::from(a.count);
            e[1] += a.bytes;
            e[2] += u64::from(a.frees);
            e[3] += a.freed_bytes;
        }
    }
    let mut list: Vec<(u32, [u64; 4])> = by_name.into_iter().collect();
    list.sort_by_key(|a| std::cmp::Reverse(a.1[0]));
    list.into_iter()
        .take(limit)
        .map(|(name, [count, bytes, frees, freed])| {
            json!({
                "name": capture.name(name),
                "per_frame": round(count as f64 / n),
                "kb_per_frame": round(bytes as f64 / n / 1024.0),
                "frees_per_frame": round(frees as f64 / n),
                "net_kb_per_frame": round((bytes as f64 - freed as f64) / n / 1024.0),
            })
        })
        .collect()
}

/// Each thread's time inside spans set beside its time on a core. See
/// `threads_note`.
///
/// Time inside spans counts only the spans that are work, not the wrappers
/// around whole schedules and worlds ([`is_wrapper`]): the main thread sits
/// inside `main app` for its whole frame, waiting for its workers much of it,
/// and counting that read as the main thread being stalled a third of the time.
/// A thread's work spans can nest, so their intervals are merged.
fn threads_summary(
    capture: &Capture,
    frames: &[&ProfileFrame],
    mut details: HashMap<String, serde_json::Map<String, Value>>,
) -> Vec<Value> {
    let (Some(first), Some(last)) = (frames.first(), frames.last()) else {
        return Vec::new();
    };
    let wall_ns = last.end_ns.saturating_sub(first.start_ns).max(1) as f64;
    let mut intervals: HashMap<u32, Vec<(u64, u64)>> = HashMap::new();
    for frame in frames {
        for s in frame.spans.iter().filter(|s| !is_wrapper(capture.name(s.name))) {
            intervals.entry(s.thread).or_default().push((s.start_ns, s.end_ns));
        }
    }
    let in_spans: HashMap<u32, u64> = intervals
        .into_iter()
        .map(|(thread, mut list)| {
            list.sort_unstable();
            let (mut total, mut open): (u64, Option<(u64, u64)>) = (0, None);
            for (start, end) in list {
                open = match open {
                    Some((s, e)) if start <= e => Some((s, e.max(end))),
                    Some((s, e)) => {
                        total += e - s;
                        Some((start, end))
                    }
                    None => Some((start, end)),
                };
            }
            total += open.map_or(0, |(s, e)| e.saturating_sub(s));
            (thread, total)
        })
        .collect();
    let mut out: Vec<(f64, Value)> = Vec::new();
    for (thread, ns) in in_spans {
        let name = capture.thread_name(thread).to_string();
        let in_spans_percent = (ns as f64 / wall_ns * 100.0).min(100.0);
        let mut entry = details.remove(&name).unwrap_or_default();
        let cpu = entry.get("cpu_percent").and_then(Value::as_f64);
        if let Some(cpu) = cpu {
            entry.insert("off_core_percent".into(), json!(round((in_spans_percent - cpu).max(0.0))));
            entry.insert("cpu_outside_spans_percent".into(), json!(round((cpu - in_spans_percent).max(0.0))));
        }
        entry.insert("thread".into(), json!(name));
        entry.insert("in_spans_percent".into(), json!(round(in_spans_percent)));
        out.push((in_spans_percent, Value::Object(entry)));
    }
    // Threads that used the CPU without recording a span: the profiler's own
    // sampler and symbol threads, and anything else registered. Listed after
    // the rest, busiest first, so their cost is seen too.
    let mut quiet: Vec<(f64, Value)> = details
        .into_iter()
        .filter_map(|(name, mut entry)| {
            let cpu = entry.get("cpu_percent").and_then(Value::as_f64).filter(|c| *c >= 0.5)?;
            entry.insert("thread".into(), json!(name));
            entry.insert("in_spans_percent".into(), json!(0.0));
            entry.insert("cpu_outside_spans_percent".into(), json!(round(cpu)));
            Some((cpu, Value::Object(entry)))
        })
        .collect();
    quiet.sort_by(|a, b| b.0.total_cmp(&a.0));
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    out.extend(quiet.into_iter().map(|(cpu, v)| (-cpu, v)));
    out.into_iter().map(|(_, v)| v).collect()
}

/// How one frame ran: each thread's work, scheduling and idle time, and for
/// each schedule its sync points, exclusive systems and critical path (see
/// `renzora_companion_proto::timeline`). The totals in `summary` say what cost
/// time; this says why the frame took as long as it did.
fn frame_layout(capture: &Capture, frames: &[&ProfileFrame], q: &ProfilerFrameQuery) -> Result<Value, String> {
    let (frame, chosen) = match q.frame {
        Some(i) => {
            let frame = capture.frame(i).ok_or_else(|| {
                let first = capture.frames.front().map_or(0, |f| f.index);
                let last = capture.frames.back().map_or(0, |f| f.index);
                format!("frame {i} is not in the capture, which holds frames {first} to {last}")
            })?;
            (frame, format!("frame {i}, as asked"))
        }
        None => {
            // The newest frame's late spans have not arrived yet (a span is
            // stored in the frame it finishes in), so it is not the default.
            let mut by_time: Vec<&ProfileFrame> = frames.to_vec();
            by_time.sort_by(|a, b| frame_ms(a).total_cmp(&frame_ms(b)));
            match q.pick.as_deref().unwrap_or("median") {
                "median" => (by_time[by_time.len() / 2], "the median frame of the window".to_string()),
                "slowest" => (by_time[by_time.len() - 1], "the slowest frame of the window".to_string()),
                "newest" => (frames[frames.len() - 1], "the newest frame".to_string()),
                other => return Err(format!("pick is median, slowest or newest, not {other}")),
            }
        }
    };
    let report = capture.analyze(frame.index).ok_or("the frame left the capture while it was read")?;
    let ms = |ns: u64| round(ns as f64 / 1e6);
    let pct = |part: u64, whole: u64| format!("{:.0}%", part as f64 * 100.0 / whole.max(1) as f64);
    let frame_ns = report.end_ns - report.start_ns;

    let mut threads: Vec<_> = report.threads.iter().filter(|t| t.work_ns + t.scheduling_ns > 0).collect();
    threads.sort_by_key(|t| std::cmp::Reverse(t.work_ns + t.scheduling_ns));
    let threads: Vec<Value> = threads
        .iter()
        .map(|t| {
            json!({
                "thread": capture.thread_name(t.thread),
                "work_ms": ms(t.work_ns),
                "scheduling_ms": ms(t.scheduling_ns),
                "idle_ms": ms(t.idle_ns),
                "busy": pct(t.work_ns + t.scheduling_ns, frame_ns),
                "sync_ms": ms(t.sync_ns),
                "exclusive_ms": ms(t.exclusive_ns),
            })
        })
        .collect();

    let wanted = q.schedule.as_deref().map(str::to_lowercase);
    let matches = |name: &str| wanted.as_deref().is_some_and(|w| name.to_lowercase().contains(w));
    let mut runs: Vec<_> = report
        .schedules
        .iter()
        .filter(|r| r.wall_ns() >= 20_000 || matches(capture.name(r.name)))
        .collect();
    runs.sort_by_key(|r| std::cmp::Reverse(r.wall_ns()));
    let limit = q.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, 200);
    let schedules: Vec<Value> = runs
        .iter()
        .take(limit)
        .map(|run| {
            let name = capture.name(run.name);
            let mut longest: Vec<_> = run.path.iter().collect();
            longest.sort_by_key(|s| std::cmp::Reverse(s.end_ns - s.start_ns));
            // Each wait sits between a step and the one after it.
            let mut waits: Vec<(u64, &str, &str)> = run
                .path
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    let next = run.path.get(i + 1).map_or("(schedule end)", |n| capture.name(n.name));
                    (s.wait_after_ns, capture.name(s.name), next)
                })
                .collect();
            if let Some(first) = run.path.first() {
                waits.push((run.lead_in_ns, "(schedule start)", capture.name(first.name)));
            }
            waits.sort_by_key(|w| std::cmp::Reverse(w.0));
            // Which crates' orderings make up the path: a long chain of
            // ordered steps is a chain someone declared, and the crate pairs
            // say whose.
            let mut ordered: HashMap<(String, String), u32> = HashMap::new();
            for pair in run.path.windows(2) {
                if pair[1].hold == Hold::Ordered {
                    let krate = |name: u32| capture.name(name).split("::").next().unwrap_or("?").trim_start_matches('<').to_string();
                    *ordered.entry((krate(pair[0].name), krate(pair[1].name))).or_default() += 1;
                }
            }
            let mut ordered: Vec<((String, String), u32)> = ordered.into_iter().collect();
            ordered.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            let mut row = json!({
                "schedule": name,
                "thread": capture.thread_name(run.thread),
                "wall_ms": ms(run.wall_ns()),
                "approximate": run.approximate,
                "spans_run": run.spans,
                "work_ms_all_threads": ms(run.work_ns),
                "parallelism": round(run.work_ns as f64 / run.wall_ns().max(1) as f64),
                "sync_points": run.sync_points,
                "sync_ms": ms(run.sync_ns),
                "exclusive_runs": run.exclusive_runs,
                "exclusive_ms": ms(run.exclusive_ns),
                "critical_path": {
                    "steps": run.path.len(),
                    "work_ms": ms(run.path_work_ns()),
                    "wait_ms": ms(run.path_wait_ns()),
                    "waiting": pct(run.path_wait_ns(), run.wall_ns()),
                    "longest_steps": longest.iter().take(6).map(|s| json!({
                        "name": capture.name(s.name),
                        "ms": ms(s.end_ns - s.start_ns),
                        "kind": kind_name(s.kind),
                        "thread": capture.thread_name(s.thread),
                    })).collect::<Vec<_>>(),
                    "longest_waits": waits.iter().take(6).map(|(ns, after, before)| json!({
                        "ms": ms(*ns),
                        "after": after,
                        "before": before,
                    })).collect::<Vec<_>>(),
                    "why_steps_waited": run.waits_by_hold().iter().map(|(hold, steps, ns)| json!({
                        "reason": hold_name(*hold),
                        "steps": steps,
                        "wait_ms": ms(*ns),
                    })).collect::<Vec<_>>(),
                    "ordered_steps_by_crate": ordered.iter().take(12).map(|((a, b), n)| json!({
                        "after": a,
                        "before": b,
                        "steps": n,
                    })).collect::<Vec<_>>(),
                },
            });
            if matches(name) {
                // Every step, one line each: offset from the schedule's
                // start, the step's length, the wait after it, why it
                // started when it did, kind, thread, name. Lines, not
                // objects, so a long path stays readable.
                let steps: Vec<String> = run
                    .path
                    .iter()
                    .take(1000)
                    .map(|s| {
                        format!(
                            "+{:.3} {:.3}ms wait {:.3}ms {} {} [{}] {}",
                            (s.start_ns - run.start_ns) as f64 / 1e6,
                            (s.end_ns - s.start_ns) as f64 / 1e6,
                            s.wait_after_ns as f64 / 1e6,
                            hold_name(s.hold),
                            kind_name(s.kind),
                            capture.thread_name(s.thread),
                            capture.name(s.name),
                        )
                    })
                    .collect();
                row["critical_path"]["all_steps"] = json!(steps);
            }
            row
        })
        .collect();

    Ok(json!({
        "game": capture.source,
        "frame": report.index,
        "chosen": chosen,
        "frame_ms": ms(frame_ns),
        "systems_list": if capture.systems.is_empty() {
            "none: this game sent no systems list, so exclusive systems are not marked and every schedule's path is approximate"
        } else {
            "received"
        },
        "threads": threads,
        "schedules": schedules,
        "note": "Per thread, work + scheduling + idle is the frame. Scheduling is the executor's own spans, run conditions included; idle is a thread with no span, waiting. A schedule's critical path is the chain of spans that decided when it ended, walked back from its end: each step is what finished last before the next began, so the path's work plus its waits is the schedule's wall time. Waits on the path are time the schedule spent between spans: starting tasks, sync points' handover, conditions, or systems held back for conflicting access. Parallelism is the schedule's span time summed over threads divided by its wall time. Approximate schedules had no systems list and may include another world's spans. why_steps_waited says why each path step started when it did, relative to the step before it: ordered (declared after it, through sets and skipped systems), conflict (conflicting data access and no order, so never run together), exclusive, sync (a sync point on either side), or free (nothing held it back: the wait before it was the executor's). ordered_steps_by_crate says whose ordering the chain is made of. Pass schedule (e.g. \"Update\") to list its whole path.",
    }))
}

fn hold_name(hold: Hold) -> &'static str {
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

fn kind_name(kind: renzora_companion_proto::timeline::SpanKind) -> &'static str {
    use renzora_companion_proto::timeline::SpanKind;
    match kind {
        SpanKind::Wrapper => "wrapper",
        SpanKind::Executor => "executor",
        SpanKind::Sync => "sync",
        SpanKind::Exclusive => "exclusive",
        SpanKind::Work => "system",
    }
}

/// The slow frames, and for each, what took longer than it usually does.
///
/// "Usually" is the mean over the whole window, so a system that is always
/// slow does not crowd out the one that spiked: the list is ordered by how
/// much MORE each name took in this frame than in an average one.
fn spikes(capture: &Capture, frames: &[&ProfileFrame], limit: usize, over_ms: Option<f32>) -> Value {
    let n = frames.len() as f64;
    let usual: HashMap<u32, f64> =
        tally(frames.iter().copied()).into_iter().map(|(name, t)| (name, t.total_ms / n)).collect();
    let mut times: Vec<f64> = frames.iter().map(|f| frame_ms(f) as f64).collect();
    times.sort_by(f64::total_cmp);
    let median = percentile(&times, 0.5);

    let mut slow: Vec<&&ProfileFrame> = match over_ms {
        Some(over) => frames.iter().filter(|f| frame_ms(f) > over).collect(),
        None => frames.iter().collect(),
    };
    let matching = slow.len();
    slow.sort_by(|a, b| frame_ms(b).total_cmp(&frame_ms(a)));
    slow.truncate(limit);

    let detail: Vec<Value> = slow
        .iter()
        .map(|frame| {
            let mut extra: Vec<(u32, f64, f64)> = tally([**frame])
                .into_iter()
                .filter(|(name, _)| !is_wrapper(capture.name(*name)))
                .map(|(name, t)| (name, t.total_ms, t.total_ms - usual.get(&name).copied().unwrap_or(0.0)))
                .filter(|(_, _, extra)| *extra > 0.05)
                .collect();
            extra.sort_by(|a, b| b.2.total_cmp(&a.2));
            json!({
                "frame": frame.index,
                "overlapped_companion_work": capture.overlapped.contains(&frame.index),
                "ms": round(frame_ms(frame) as f64),
                "ms_over_median": round(frame_ms(frame) as f64 - median),
                "took_longer_than_usual": extra.iter().take(8).map(|(name, ms, more)| json!({
                    "name": capture.name(*name),
                    "ms": round(*ms),
                    "usual_ms": round(ms - more),
                })).collect::<Vec<_>>(),
            })
        })
        .collect();

    #[derive(Serialize)]
    struct Spikes {
        median_frame_ms: f64,
        frames_in_window: usize,
        frames_matching: usize,
        slowest: Vec<Value>,
    }
    serde_json::to_value(Spikes { median_frame_ms: round(median), frames_in_window: frames.len(), frames_matching: matching, slowest: detail })
        .unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;
    use renzora_companion_proto::frame::Span;
    use renzora_companion_proto::wire::GamePacket;

    #[test]
    fn a_nested_pass_counts_only_when_nothing_above_it_was_timed() {
        let timed = ["ssil", "ssil/ssil_gather", "solari_lighting/initial", "a/b/c", "a"];
        let has = |p: &str| timed.contains(&p);
        assert!(is_outermost_pass("ssil", has));
        assert!(!is_outermost_pass("ssil/ssil_gather", has));
        // Solari times its children and not the group.
        assert!(is_outermost_pass("solari_lighting/initial", has));
        assert!(!is_outermost_pass("a/b/c", has));
    }

    fn capture() -> Capture {
        let mut capture = Capture::default();
        capture.receive(
            GamePacket::Names(vec![(1, "game::physics".into()), (2, "game::ai".into()), (3, "schedule: Update".into())]),
            false,
        );
        // Ten frames of 10 ms: physics 4 ms, ai 1 ms; frame 7 has ai at 9 ms.
        for i in 0..10u64 {
            let start = i * 10_000_000;
            let ai = if i == 7 { 9_000_000 } else { 1_000_000 };
            capture.receive(
                GamePacket::Frame(ProfileFrame {
                    index: i,
                    start_ns: start,
                    end_ns: start + if i == 7 { 18_000_000 } else { 10_000_000 },
                    spans: vec![
                        Span { thread: 0, name: 3, start_ns: start, end_ns: start + 9_000_000, depth: 0 },
                        Span { thread: 0, name: 1, start_ns: start, end_ns: start + 4_000_000, depth: 1 },
                        Span { thread: 0, name: 2, start_ns: start + 4_000_000, end_ns: start + 4_000_000 + ai, depth: 1 },
                    ],
                    ..Default::default()
                }),
                false,
            );
        }
        capture
    }

    /// Counters are summed over the window, not read off the last frame, and
    /// a pass's own counters land beside that pass rather than in the list.
    #[test]
    fn counters_are_averaged_and_pass_details_sit_beside_their_pass() {
        use renzora_companion_proto::frame::{Counter, GpuPass};
        let mut capture = Capture::default();
        capture.receive(
            GamePacket::Names(vec![
                (1, "RAM: committed (MB)".into()),
                (2, "ssao".into()),
                (3, "GPU pass fragment invocations: ssao".into()),
                (4, "CPU: other processes (cores)".into()),
            ]),
            false,
        );
        for i in 0..4u64 {
            let start = i * 10_000_000;
            capture.receive(
                GamePacket::Frame(ProfileFrame {
                    index: i,
                    start_ns: start,
                    end_ns: start + 10_000_000,
                    gpu: vec![GpuPass { name: 2, ms: 1.0, depth: 0 }],
                    counters: vec![
                        Counter { name: 1, value: 100.0 + i as f64 * 10.0 },
                        Counter { name: 3, value: 2_000_000.0 },
                        Counter { name: 4, value: 3.0 },
                    ],
                    ..Default::default()
                }),
                false,
            );
        }
        let answer = offline(&capture, 0.0, 20).expect("an answer");
        let committed = answer["summary"]["counters"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == "RAM: committed (MB)")
            .expect("the memory counter")
            .clone();
        assert_eq!(committed["mean"], 115.0);
        assert_eq!(committed["min"], 100.0);
        assert_eq!(committed["max"], 130.0);
        assert_eq!(committed["value"], 130.0);
        assert!(answer["summary"]["counters"].as_array().unwrap().iter().all(|c| c["name"] != "GPU pass fragment invocations: ssao"));
        assert_eq!(answer["summary"]["gpu_passes"][0]["fragments"], 2_000_000.0);
        assert!(headline(&answer).contains("other programs used 3.0 cores"));
    }

    /// Allocations sum per span name across frames; a thread's CPU share is
    /// set beside its time inside spans, and the gap is named.
    #[test]
    fn allocations_and_off_core_time_are_summarised() {
        use renzora_companion_proto::frame::{Allocations, Counter};
        let mut capture = Capture::default();
        capture.receive(
            GamePacket::Names(vec![
                (1, "game::spawn_bullets".into()),
                (2, "Thread CPU (%): main".into()),
                (3, "main app".into()),
            ]),
            false,
        );
        capture.receive(GamePacket::Threads(vec![(0, "main".into())]), false);
        for i in 0..4u64 {
            let start = i * 10_000_000;
            capture.receive(
                GamePacket::Frame(ProfileFrame {
                    index: i,
                    start_ns: start,
                    end_ns: start + 10_000_000,
                    // Inside a system 80% of every frame, nested spans and the
                    // whole-frame wrapper around them counted once.
                    spans: vec![
                        Span { thread: 0, name: 3, start_ns: start, end_ns: start + 10_000_000, depth: 0 },
                        Span { thread: 0, name: 1, start_ns: start, end_ns: start + 8_000_000, depth: 1 },
                        Span { thread: 0, name: 1, start_ns: start + 1_000_000, end_ns: start + 2_000_000, depth: 2 },
                    ],
                    counters: vec![Counter { name: 2, value: 50.0 }],
                    allocations: vec![Allocations { name: 1, count: 40, bytes: 4096, frees: 10, freed_bytes: 1024 }],
                    ..Default::default()
                }),
                false,
            );
        }
        let answer = offline(&capture, 0.0, 20).expect("an answer");
        let s = &answer["summary"];
        assert_eq!(s["allocations"][0]["name"], "game::spawn_bullets");
        assert_eq!(s["allocations"][0]["per_frame"], 40.0);
        assert_eq!(s["allocations"][0]["kb_per_frame"], 4.0);
        let main = &s["threads"][0];
        assert_eq!(main["thread"], "main");
        assert_eq!(main["cpu_percent"], 50.0);
        assert_eq!(main["in_spans_percent"], 80.0);
        assert_eq!(main["off_core_percent"], 30.0);
        assert_eq!(main["cpu_outside_spans_percent"], 0.0);
        let text = headline(&answer);
        assert!(text.contains("game::spawn_bullets"), "{text}");
        assert!(text.contains("off their core"), "{text}");
    }

    #[test]
    fn the_summary_ranks_systems_and_leaves_out_wrappers() {
        let capture = capture();
        let frames: Vec<&ProfileFrame> = capture.frames.iter().collect();
        let s = summary(&capture, &frames, 10);
        let names: Vec<&str> =
            s["slowest_systems"].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["game::physics", "game::ai"]);
        assert_eq!(s["slowest_systems"][0]["ms_per_frame"], 4.0);
        assert_eq!(s["frame_ms"]["max"], 18.0);
        assert_eq!(s["frame_ms"]["over_16_6_ms"], 1);
    }

    #[test]
    fn a_spike_names_what_grew_not_what_is_always_slow() {
        let capture = capture();
        let frames: Vec<&ProfileFrame> = capture.frames.iter().collect();
        let s = spikes(&capture, &frames, 1, Some(15.0));
        assert_eq!(s["frames_matching"], 1);
        let slow = &s["slowest"][0];
        assert_eq!(slow["frame"], 7);
        // Physics costs more every frame, but it is ai that changed.
        assert_eq!(slow["took_longer_than_usual"][0]["name"], "game::ai");
        assert_eq!(slow["took_longer_than_usual"].as_array().unwrap().len(), 1);
    }

    /// The fixture's frames run physics then ai, one after the other, inside
    /// Update on one thread: that is the whole path, and with a systems list
    /// it is no longer approximate.
    #[test]
    fn a_frame_lays_out_its_threads_and_the_path_through_update() {
        use renzora_companion_proto::frame::SystemInfo;
        let mut capture = capture();
        let frames: Vec<&ProfileFrame> = capture.frames.iter().collect();
        let query = ProfilerFrameQuery { frame: Some(3), schedule: Some("update".into()), ..Default::default() };
        let v = frame_layout(&capture, &frames, &query).unwrap();
        assert_eq!(v["frame"], 3);
        let update = &v["schedules"][0];
        assert_eq!(update["schedule"], "schedule: Update");
        assert_eq!(update["approximate"], true);
        assert_eq!(update["critical_path"]["steps"], 2);
        assert_eq!(update["critical_path"]["longest_steps"][0]["name"], "game::physics");
        assert_eq!(update["critical_path"]["all_steps"].as_array().unwrap().len(), 2);
        // 4 ms of physics and 1 of ai; Update's own span is a wrapper.
        assert_eq!(v["threads"][0]["work_ms"], 5.0);

        let sys = |name| SystemInfo { name, schedule: 3, exclusive: name == 2, deferred: false };
        capture.receive(GamePacket::Systems(vec![sys(1), sys(2)]), false);
        let frames: Vec<&ProfileFrame> = capture.frames.iter().collect();
        let v = frame_layout(&capture, &frames, &query).unwrap();
        let update = &v["schedules"][0];
        assert_eq!(update["approximate"], false);
        assert_eq!(update["exclusive_runs"], 1);
        assert_eq!(v["threads"][0]["exclusive_ms"], 1.0);
        // Ten frames: the median is a usual one, the slowest is 7.
        let slowest = ProfilerFrameQuery { pick: Some("slowest".into()), ..Default::default() };
        assert_eq!(frame_layout(&capture, &frames, &slowest).unwrap()["frame"], 7);
    }

    #[test]
    fn the_window_keeps_only_recent_frames() {
        let capture = capture();
        // The newest frame ends at 100 ms; 11 ms back reaches frames 8 and 9
        // (frame 7 is the long one, ending at 88 ms).
        assert_eq!(window(&capture, 0.011).iter().map(|f| f.index).collect::<Vec<_>>(), [8, 9]);
    }

    #[test]
    fn asking_with_nothing_recorded_says_how_to_start() {
        let (events, _rx) = std::sync::mpsc::channel();
        let mut profiling = Profiling::new(String::new());
        let answer = answer("profiler.summary", "{}", &mut profiling, &events);
        assert!(answer.unwrap_err().contains("profiler_record"));
        let none = answer_record_with_no_games(&mut profiling, &events);
        assert!(none.unwrap_err().contains("no game matches"));
    }

    fn answer_record_with_no_games(profiling: &mut Profiling, events: &Sender<Event>) -> Result<String, String> {
        answer("profiler.record", r#"{"on":true}"#, profiling, events)
    }
}
