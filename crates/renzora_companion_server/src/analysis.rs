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
    let gpu_total: f64 = gpu.values().filter(|(_, _, d)| *d == 0).map(|(ms, runs, _)| ms / *runs as f64).sum();
    let mut gpu: Vec<(u32, f64)> = gpu.into_iter().map(|(name, (ms, runs, _))| (name, ms / runs as f64)).collect();
    gpu.sort_by(|a, b| b.1.total_cmp(&a.1));

    let counters: Vec<Value> = frames
        .last()
        .map(|f| f.counters.iter().map(|c| json!({"name": capture.name(c.name), "value": c.value})).collect())
        .unwrap_or_default();

    let overlapped = frames.iter().filter(|f| capture.overlapped.contains(&f.index)).count();
    json!({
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
        "gpu_passes": gpu.iter().take(limit).map(|(name, ms)| json!({"pass": capture.name(*name), "ms": round(*ms)})).collect::<Vec<_>>(),
        "counters": counters,
    })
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
