//! What the call-stack samples, the kernel's context switches, the live large
//! allocations and the log say about a stretch of frames.
//!
//! Spans say which system took the time; samples say what inside it did, and
//! what a thread was doing when it was in no system at all. A sample is a
//! thread's call stack, read 250 times a second by default, with whether the
//! thread ran since the one before. Each counts for the time since its
//! thread's previous sample, so a thread the sampler looks at less often (one
//! that has been idle a while) still adds up to its real time.
//!
//! A thread that did not run was waiting, and its stack says on what: the
//! frames are matched against [`WAITS`]. A thread that ran but whose
//! innermost frame is a kernel wait stub ran briefly and then blocked, and
//! counts as waiting too.
//!
//! Used by the summary (`crate::analysis`) and the profiler window.

use std::collections::HashMap;

use renzora_companion_proto::frame::{wait_reason_name, ProfileFrame, NO_STACK};
use serde_json::{json, Value};

use crate::capture::{is_wrapper, Capture};

/// The most time one sample may stand for: at the default 250 Hz the sampler
/// looks at a long-idle thread every 50 ticks, 200 ms, and a gap longer than
/// that is the sampler not running (recording paused, the process stalled).
const MAX_WEIGHT_NS: u64 = 250_000_000;
/// What a thread's first sample stands for: one tick at the default rate.
const FIRST_WEIGHT_NS: u64 = 4_000_000;
/// Functions listed per system.
const PER_SYSTEM: usize = 6;

/// Innermost frames that are the kernel's wait entry points: a thread sampled
/// here is blocked, whether or not it ran since the last sample. Matched
/// without the `Nt`/`Zw` prefix, since dbghelp names the stub by either.
const WAIT_STUBS: &[&str] = &[
    "WaitFor",
    "DelayExecution",
    "RemoveIoCompletion",
    "MsgWaitForMultipleObjects",
    "UserGetMessage",
    "AlertByThreadId",
    "SignalAndWait",
    "ReplyWaitReceivePort",
];

/// What a waiting thread waits on, by the first frame (innermost first) that
/// names it. A lock is checked over the whole stack before anything else: a
/// thread blocked on a mutex inside a task pool is blocked on the mutex.
const WAITS: &[(&str, &[&str])] = &[
    (
        "lock",
        &[
            "AcquireSRWLock",
            "RtlAcquireSRW",
            "EnterCriticalSection",
            "RtlpWaitOnCriticalSection",
            "parking_lot::raw_mutex",
            "parking_lot::raw_rwlock",
            "parking_lot_core::parking_lot::park",
            "sync::mutex",
            "sync::rwlock",
            "futex::Mutex",
            "lock_contended",
            "write_contended",
            "read_contended",
        ],
    ),
    ("GPU or driver", &["wgpu", "d3d12", "dxgi", "D3D12", "vulkan", "Present", "nvwgf", "nvoglv", "amdxc", "igd"]),
    ("disk or network", &["NtReadFile", "NtWriteFile", "NtCreateFile", "NtQueryDirectory", "ReadFile", "WriteFile", "WSA", "recv"]),
    ("sleep", &["thread::sleep", "SleepEx", "NtDelayExecution", "spin_sleep"]),
    ("window events", &["GetMessage", "MsgWaitForMultipleObjects", "PeekMessage", "winit"]),
    ("task pool (no work)", &["async_executor", "bevy_tasks::task_pool", "bevy_tasks::thread_executor"]),
    (
        "channel, condvar or park",
        &["Condvar", "SleepConditionVariable", "thread::park", "parking::", "crossbeam", "async_channel", "event_listener", "mpsc", "mpmc"],
    ),
];

/// Frames that belong to the lock itself rather than to whoever took it,
/// skipped to find the lock's caller.
const LOCK_INTERNALS: &[&str] =
    &["ntdll!", "KERNELBASE!", "kernel32!", "std::sys", "std::sync", "parking_lot", "lock_api", "core::", "WaitOnAddress"];

/// A frame's function, without its module where it has a name; the module is
/// all an unnamed function has.
pub(crate) fn function(frame: &str) -> &str {
    if frame.contains("(unnamed function") {
        return frame;
    }
    frame.split_once('!').map_or(frame, |(_, f)| f)
}

/// A frame's `file:line`, if it has one.
pub(crate) fn location(frame: &str) -> Option<(&str, u32)> {
    let (_, at) = frame.rsplit_once(" @ ")?;
    let (file, line) = at.rsplit_once(':')?;
    Some((file, line.parse().ok()?))
}

/// A frame without its location: one function, wherever in it the sample
/// landed.
pub(crate) fn without_location(frame: &str) -> &str {
    frame.rsplit_once(" @ ").map_or(frame, |(f, _)| f)
}

/// What a waiting stack waits on. `None` for a thread that was running.
pub(crate) fn wait_kind(frames: &[&str]) -> &'static str {
    let (lock, rest) = WAITS.split_first().expect("lock is first");
    if frames.iter().any(|f| lock.1.iter().any(|m| f.contains(m))) {
        return lock.0;
    }
    for frame in frames {
        if let Some((kind, _)) = rest.iter().find(|(_, markers)| markers.iter().any(|m| frame.contains(m))) {
            return kind;
        }
    }
    "other"
}

/// Who took the lock a stack waits on: the first frame outside the lock.
fn lock_caller<'a>(frames: &[&'a str]) -> Option<&'a str> {
    let first = frames.iter().position(|f| WAITS[0].1.iter().any(|m| f.contains(m)))?;
    frames[first..].iter().find(|f| !LOCK_INTERNALS.iter().any(|m| f.contains(m))).copied()
}

/// One sample, placed: which thread, how long it stands for, whether it was
/// running, its stack, and the innermost work span it fell in.
pub(crate) struct Placed<'a> {
    pub thread: u32,
    pub at_ns: u64,
    pub weight_ns: u64,
    pub running: bool,
    pub frames: Vec<&'a str>,
    /// The innermost non-wrapper span the sample fell inside, if any.
    pub span: Option<u32>,
}

/// Every sample in `frames`, weighted and placed in its span.
pub(crate) fn place<'a>(capture: &'a Capture, frames: &[&ProfileFrame]) -> Vec<Placed<'a>> {
    // Each thread's spans across the window, by start: a sample can arrive in
    // a frame after the one it was taken in, so look across all of them.
    let mut spans: HashMap<u32, Vec<(u64, u64, u32)>> = HashMap::new();
    for frame in frames {
        for s in &frame.spans {
            spans.entry(s.thread).or_default().push((s.start_ns, s.end_ns, s.name));
        }
    }
    for list in spans.values_mut() {
        list.sort_unstable();
    }
    let mut samples: Vec<_> = frames.iter().flat_map(|f| f.samples.iter()).collect();
    samples.sort_by_key(|s| (s.thread, s.at_ns));
    let mut out = Vec::with_capacity(samples.len());
    let mut previous: Option<(u32, u64)> = None;
    for s in samples {
        let weight_ns = match previous {
            Some((thread, at)) if thread == s.thread => s.at_ns.saturating_sub(at).min(MAX_WEIGHT_NS),
            _ => FIRST_WEIGHT_NS,
        };
        previous = Some((s.thread, s.at_ns));
        let frames: Vec<&str> = if s.stack == NO_STACK {
            Vec::new()
        } else {
            capture.stacks.get(&s.stack).map(|ids| ids.iter().map(|id| capture.name(*id)).collect()).unwrap_or_default()
        };
        let blocked = frames.first().is_some_and(|leaf| WAIT_STUBS.iter().any(|w| leaf.contains(w)));
        let span = spans.get(&s.thread).and_then(|list| innermost(list, s.at_ns)).filter(|n| !is_wrapper(capture.name(*n)));
        out.push(Placed { thread: s.thread, at_ns: s.at_ns, weight_ns, running: s.running && !blocked, frames, span });
    }
    out
}

/// The innermost span holding `at`: on one thread spans nest, so it is the
/// latest-starting one that has not ended.
fn innermost(spans: &[(u64, u64, u32)], at: u64) -> Option<u32> {
    let end = spans.partition_point(|s| s.0 <= at);
    spans[..end].iter().rev().find(|s| s.1 > at).map(|s| s.2)
}

fn ms(ns: u64, frames: f64) -> f64 {
    (ns as f64 / 1e6 / frames * 1000.0).round() / 1000.0
}

/// Sum `weight` per key, largest first.
fn ranked<K: std::hash::Hash + Eq>(items: impl IntoIterator<Item = (K, u64)>) -> Vec<(K, u64)> {
    let mut totals: HashMap<K, u64> = HashMap::new();
    for (key, ns) in items {
        *totals.entry(key).or_default() += ns;
    }
    let mut list: Vec<(K, u64)> = totals.into_iter().collect();
    list.sort_by_key(|(_, ns)| std::cmp::Reverse(*ns));
    list
}

/// Frame names with their sampled time, largest first.
pub(crate) type Ranked<'a> = Vec<(&'a str, u64)>;

/// The functions running samples spent their time in, by self time
/// (innermost frame) and inclusive time (anywhere on the stack).
pub(crate) fn hot_functions<'a>(samples: impl Iterator<Item = &'a Placed<'a>> + Clone) -> (Ranked<'a>, Ranked<'a>) {
    let running = samples.filter(|s| s.running && !s.frames.is_empty());
    let own = ranked(running.clone().map(|s| (without_location(s.frames[0]), s.weight_ns)));
    let inclusive = ranked(running.flat_map(|s| {
        let mut seen: Vec<&str> = Vec::new();
        for f in &s.frames {
            let f = without_location(f);
            if !seen.contains(&f) {
                seen.push(f);
            }
        }
        seen.into_iter().map(move |f| (f, s.weight_ns))
    }));
    (own, inclusive)
}

/// The summary's `sampling` section; `None` when the capture has no samples.
pub(crate) fn summary(capture: &Capture, frames: &[&ProfileFrame], limit: usize) -> Option<Value> {
    let placed = place(capture, frames);
    if placed.is_empty() {
        return None;
    }
    let n = frames.len().max(1) as f64;
    let function_rows = |list: &[(&str, u64)], take: usize| -> Vec<Value> {
        list.iter().take(take).map(|(f, ns)| json!({"function": function(f), "ms_per_frame": ms(*ns, n)})).collect()
    };

    let (own, inclusive) = hot_functions(placed.iter());

    // Per system: what ran inside it, and what it waited on.
    let mut by_span: HashMap<u32, Vec<&Placed>> = HashMap::new();
    for s in placed.iter() {
        if let Some(span) = s.span {
            by_span.entry(span).or_default().push(s);
        }
    }
    let mut systems: Vec<(u32, u64, Vec<&Placed>)> =
        by_span.into_iter().map(|(span, list)| (span, list.iter().map(|s| s.weight_ns).sum(), list)).collect();
    systems.sort_by_key(|s| std::cmp::Reverse(s.1));
    let systems: Vec<Value> = systems
        .iter()
        .take(limit)
        .map(|(span, total, list)| {
            let running: u64 = list.iter().filter(|s| s.running).map(|s| s.weight_ns).sum();
            let (own, _) = hot_functions(list.iter().copied());
            let waits = ranked(list.iter().filter(|s| !s.running).map(|s| (wait_kind(&s.frames), s.weight_ns)));
            json!({
                "system": capture.name(*span),
                "sampled_ms_per_frame": ms(*total, n),
                "running_percent": (running as f64 / (*total).max(1) as f64 * 1000.0).round() / 10.0,
                "functions": function_rows(&own, PER_SYSTEM),
                "waiting": waits
                    .iter()
                    .take(PER_SYSTEM)
                    .map(|(k, ns)| json!({"on": k, "ms_per_frame": ms(*ns, n)}))
                    .collect::<Vec<_>>(),
            })
        })
        .collect();

    // Per thread: CPU spent outside any system, and what the waiting was on.
    let mut threads: HashMap<u32, Vec<&Placed>> = HashMap::new();
    for s in placed.iter() {
        threads.entry(s.thread).or_default().push(s);
    }
    let mut outside: Vec<(u64, Value)> = Vec::new();
    let mut waits: Vec<(u64, Value)> = Vec::new();
    for (thread, list) in &threads {
        let free: Vec<&Placed> = list.iter().copied().filter(|s| s.running && s.span.is_none()).collect();
        let cpu: u64 = free.iter().map(|s| s.weight_ns).sum();
        if cpu > 0 {
            let (own, inclusive) = hot_functions(free.iter().copied());
            outside.push((
                cpu,
                json!({
                    "thread": capture.thread_name(*thread),
                    "cpu_ms_per_frame": ms(cpu, n),
                    "functions": function_rows(&own, 8),
                    "callers": function_rows(&inclusive, 12),
                }),
            ));
        }
        let waiting = ranked(list.iter().filter(|s| !s.running).map(|s| (wait_kind(&s.frames), s.weight_ns)));
        let total: u64 = waiting.iter().map(|w| w.1).sum();
        if total > 0 {
            waits.push((
                total,
                json!({
                    "thread": capture.thread_name(*thread),
                    "waiting_ms_per_frame": ms(total, n),
                    "on": waiting
                        .iter()
                        .take(PER_SYSTEM)
                        .map(|(k, ns)| json!({"on": k, "ms_per_frame": ms(*ns, n)}))
                        .collect::<Vec<_>>(),
                }),
            ));
        }
    }
    outside.sort_by_key(|o| std::cmp::Reverse(o.0));
    waits.sort_by_key(|o| std::cmp::Reverse(o.0));

    // Lock contention: who was blocked taking a lock, and where.
    let locks = ranked(
        placed
            .iter()
            .filter(|s| !s.running && wait_kind(&s.frames) == "lock")
            .map(|s| ((lock_caller(&s.frames).map(without_location).unwrap_or("?"), s.span), s.weight_ns)),
    );
    let locks: Vec<Value> = locks
        .iter()
        .take(limit)
        .map(|((caller, span), ns)| {
            json!({
                "taken_in": function(caller),
                "system": span.map(|s| capture.name(s)),
                "blocked_ms_per_frame": ms(*ns, n),
            })
        })
        .collect();

    let running: u64 = placed.iter().filter(|s| s.running).map(|s| s.weight_ns).sum();
    Some(json!({
        "samples": placed.len(),
        "cpu_ms_per_frame": ms(running, n),
        "functions": own.iter().take(limit).map(|(f, ns)| {
            let all = inclusive.iter().find(|(g, _)| g == f).map_or(*ns, |(_, a)| *a);
            json!({"function": function(f), "self_ms_per_frame": ms(*ns, n), "inclusive_ms_per_frame": ms(all, n)})
        }).collect::<Vec<_>>(),
        "functions_inclusive": function_rows(&inclusive, limit),
        "systems": systems,
        // Every list here follows `limit`. These two listed every thread the
        // process had, each with twenty function rows, which made a summary
        // asked for fifteen rows 160 KB: more than a tool reply can carry, so
        // the answer arrived as a file instead of an answer.
        "outside_systems": outside.into_iter().take(limit).map(|o| o.1).collect::<Vec<_>>(),
        "waiting": waits.into_iter().take(limit).map(|w| w.1).collect::<Vec<_>>(),
        "locks": locks,
        "note": "From call stacks sampled 250 times a second by default, each counting for the time since its thread's previous one. functions is where running threads were, by self time (the innermost frame) with the inclusive time beside it. systems says what ran inside each system and what it waited on. outside_systems is CPU spent in no system: callers lists every function on those stacks, so the executor, the event loop or the render handoff shows by name. waiting is time a thread did not run, by what its stack was blocked in; locks is the lock waits, by the function that took the lock. A build without debug info names only exported functions; the rest read as unnamed with their offset.",
    }))
}

/// The summary's `context_switches` section, from the kernel's exact record.
/// `None` when there is none (not run as administrator, or not Windows).
pub(crate) fn switches(capture: &Capture, frames: &[&ProfileFrame], limit: usize) -> Option<Value> {
    let mut all: Vec<_> = frames.iter().flat_map(|f| f.switches.iter()).collect();
    if all.is_empty() {
        return None;
    }
    let (Some(first), Some(last)) = (frames.first(), frames.last()) else { return None };
    let wall = last.end_ns.saturating_sub(first.start_ns).max(1) as f64;
    let n = frames.len().max(1) as f64;
    all.sort_by_key(|s| (s.thread, s.at_ns));
    let mut out: Vec<(u64, Value)> = Vec::new();
    for thread_switches in all.chunk_by(|a, b| a.thread == b.thread) {
        let thread = thread_switches[0].thread;
        let (mut on_ns, mut off): (u64, HashMap<String, u64>) = (0, HashMap::new());
        let mut cores: HashMap<u16, u32> = HashMap::new();
        for pair in thread_switches.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let span = b.at_ns.saturating_sub(a.at_ns);
            if a.on && !b.on {
                on_ns += span;
                *cores.entry(a.cpu).or_default() += 1;
            } else if !a.on && b.on {
                // Ready or deferred-ready: it could have run, but had no core.
                let why = if matches!(a.state, 1 | 7) { "preempted (ready, no free core)".to_string() } else { wait_reason_name(a.reason) };
                *off.entry(why).or_default() += span;
            }
        }
        let switched_out = thread_switches.iter().filter(|s| !s.on).count();
        let off = ranked(off);
        out.push((
            on_ns,
            json!({
                "thread": capture.thread_name(thread),
                "on_core_percent": (on_ns as f64 / wall * 1000.0).round() / 10.0,
                "switches_per_frame": (switched_out as f64 / n * 10.0).round() / 10.0,
                "cores_used": cores.len(),
                "off_core": off.iter().take(6).map(|(why, ns)| json!({"why": why, "ms_per_frame": ms(*ns, n)})).collect::<Vec<_>>(),
            }),
        ));
    }
    out.sort_by_key(|o| std::cmp::Reverse(o.0));
    Some(json!({
        "threads": out.into_iter().take(limit.max(16)).map(|o| o.1).collect::<Vec<_>>(),
        "note": "Exact, from the kernel: on_core_percent is the share of the time each thread was on a core; off_core is the time between being switched out and back in, by why it left. preempted means it could have run but another thread had the core; a wait reason means it blocked. Moving between many cores costs cache warmth.",
    }))
}

/// The summary's `live_memory` section: large allocations made while
/// recording and still alive at the end, by the stack that made them.
pub(crate) fn live(capture: &Capture, frames: &[&ProfileFrame], limit: usize) -> Option<Value> {
    fn snapshot<'f>(f: &&'f ProfileFrame) -> Option<(u64, &'f Vec<renzora_companion_proto::frame::LiveAllocations>)> {
        f.live.as_ref().map(|l| (f.end_ns, l))
    }
    let firstsnap = frames.iter().find_map(snapshot)?;
    let lastsnap = frames.iter().rev().find_map(snapshot)?;
    let total = |l: &Vec<renzora_companion_proto::frame::LiveAllocations>| l.iter().map(|g| g.bytes).sum::<u64>() as f64 / 1048576.0;
    let groups: Vec<Value> = lastsnap
        .1
        .iter()
        .take(limit)
        .map(|g| {
            let frames: Vec<&str> = capture.stacks.get(&g.stack).map(|s| s.iter().map(|id| capture.name(*id)).collect()).unwrap_or_default();
            // The allocator's own frames say nothing about who allocated.
            let from: Vec<&str> = frames
                .iter()
                .copied()
                .filter(|f| !["alloc::", "__rust", "renzora_diagnostics_api::allocations", "hashbrown::raw", "RawVec", "HeapAlloc", "RtlAllocateHeap", "ntdll!", "<renzora_diagnostics_api"].iter().any(|m| f.contains(m)))
                .take(6)
                .map(function)
                .collect();
            json!({
                "mb": (g.bytes as f64 / 1048576.0 * 100.0).round() / 100.0,
                "count": g.count,
                "age_s": (lastsnap.0.saturating_sub(g.oldest_ns) as f64 / 1e8).round() / 10.0,
                "from": from,
            })
        })
        .collect();
    Some(json!({
        "live_large_mb_at_start": (total(firstsnap.1) * 10.0).round() / 10.0,
        "live_large_mb_at_end": (total(lastsnap.1) * 10.0).round() / 10.0,
        "groups": groups,
        "note": "Heap allocations of 64 KB or more made while recording and not yet freed, grouped by the stack that made them, largest first. Growing from start to end with the scene unchanged is memory being kept that perhaps should not be. Only what Renzora's allocator sees (not Bevy's own image, not GPU memory).",
    }))
}

/// The summary's `log` section: warnings and errors while recording, the same
/// line counted once.
pub(crate) fn log(capture: &Capture, frames: &[&ProfileFrame], limit: usize) -> Option<Value> {
    let messages: Vec<(u64, &renzora_companion_proto::frame::LogMessage)> =
        frames.iter().flat_map(|f| f.messages.iter().map(move |m| (f.index, m))).collect();
    if messages.is_empty() {
        return None;
    }
    let count = |level: u8| messages.iter().filter(|(_, m)| m.level == level).count();
    let mut lines: Vec<(u8, &str, &str, u64, u32)> = Vec::new();
    for (frame, m) in messages.iter().filter(|(_, m)| m.level <= 2) {
        match lines.iter_mut().find(|l| l.2 == m.text) {
            Some(line) => line.4 += 1,
            None => lines.push((m.level, capture.name(m.target), &m.text, *frame, 1)),
        }
    }
    Some(json!({
        "errors": count(1),
        "warnings": count(2),
        "info": count(3),
        "debug_and_trace": count(4) + count(5),
        "lines": lines.iter().take(limit).map(|(level, target, text, frame, times)| json!({
            "level": if *level == 1 { "error" } else { "warn" },
            "target": target,
            "text": text,
            "first_frame": frame,
            "times": times,
        })).collect::<Vec<_>>(),
        "note": "Log lines written while recording. Writing a line costs time on the thread that writes it, and a line written every frame is a cost every frame.",
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use renzora_companion_proto::frame::{Sample, Span, Switch};
    use renzora_companion_proto::wire::GamePacket;

    fn capture() -> Capture {
        let mut capture = Capture::default();
        capture.receive(
            GamePacket::Names(vec![
                (0, "game!physics::step @ src/physics.rs:10".into()),
                (1, "game!physics::solve @ src/physics.rs:40".into()),
                (2, "ntdll!NtWaitForAlertByThreadId".into()),
                (3, "game!parking_lot::raw_mutex::RawMutex::lock_slow".into()),
                (4, "game!physics::broadphase @ src/physics.rs:90".into()),
                (5, "physics::step".into()),
                (6, "schedule: Update".into()),
                (7, "game!bevy_ecs::executor::run".into()),
            ]),
            false,
        );
        capture.receive(GamePacket::Threads(vec![(0, "main".into())]), false);
        capture.receive(GamePacket::Stacks(vec![(0, vec![1, 0]), (1, vec![2, 3, 4, 0]), (2, vec![7])]), false);
        capture
    }

    fn span(name: u32, start_ns: u64, end_ns: u64, depth: u16) -> Span {
        Span { thread: 0, name, start_ns, end_ns, depth }
    }

    /// The per-thread lists keep to `limit` like every other list: a process
    /// has dozens of threads, and listing them all made a summary too large
    /// to come back as an answer.
    #[test]
    fn per_thread_lists_follow_the_limit() {
        let mut capture = capture();
        let mut samples = Vec::new();
        for thread in 0..5 {
            for i in 0..4u64 {
                let at_ns = i * 2_000_000;
                samples.push(Sample { thread, at_ns, stack: 2, pc: 0, running: true });
                samples.push(Sample { thread, at_ns: at_ns + 1_000_000, stack: 1, pc: 0, running: false });
            }
        }
        capture.receive(
            GamePacket::Frame(ProfileFrame { index: 0, start_ns: 0, end_ns: 10_000_000, samples, ..Default::default() }),
            false,
        );
        let frames: Vec<&ProfileFrame> = capture.frames.iter().collect();
        let s = summary(&capture, &frames, 2).unwrap();
        assert_eq!(s["outside_systems"].as_array().unwrap().len(), 2);
        assert_eq!(s["waiting"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn samples_split_a_system_into_running_and_lock_waits() {
        let mut capture = capture();
        let sample = |at_ns, stack, running| Sample { thread: 0, at_ns, stack, pc: 0, running };
        capture.receive(
            GamePacket::Frame(ProfileFrame {
                index: 0,
                start_ns: 0,
                end_ns: 10_000_000,
                spans: vec![span(6, 0, 10_000_000, 0), span(5, 1_500_000, 9_000_000, 1)],
                samples: vec![
                    sample(0, 2, true),
                    sample(1_000_000, 2, true),
                    // Inside the system: 3 ms solving, then 4 ms on a lock
                    // taken in the broadphase (a running sample whose leaf is
                    // the wait stub counts as blocked).
                    sample(2_000_000, 0, true),
                    sample(3_000_000, 0, true),
                    sample(4_000_000, 0, true),
                    sample(5_000_000, 1, true),
                    sample(6_000_000, 1, false),
                    sample(7_000_000, 1, false),
                    sample(8_000_000, 1, false),
                    // Between systems: the executor.
                    sample(9_500_000, 2, true),
                ],
                ..Default::default()
            }),
            false,
        );
        let frames: Vec<&ProfileFrame> = capture.frames.iter().collect();
        let s = summary(&capture, &frames, 10).unwrap();
        let system = &s["systems"][0];
        assert_eq!(system["system"], "physics::step");
        assert_eq!(system["sampled_ms_per_frame"], 7.0);
        assert_eq!(system["functions"][0]["function"], "physics::solve");
        assert_eq!(system["functions"][0]["ms_per_frame"], 3.0);
        assert_eq!(system["waiting"][0]["on"], "lock");
        assert_eq!(system["waiting"][0]["ms_per_frame"], 4.0);
        assert_eq!(s["locks"][0]["taken_in"], "physics::broadphase");
        assert_eq!(s["locks"][0]["system"], "physics::step");
        let outside = &s["outside_systems"][0];
        assert_eq!(outside["functions"][0]["function"], "bevy_ecs::executor::run");
        assert_eq!(outside["cpu_ms_per_frame"], 6.5, "the first sample's tick (4 ms), 1 ms and the last sample's 1.5 ms");
    }

    #[test]
    fn switches_give_exact_time_on_a_core_and_why_it_left() {
        let mut capture = capture();
        let sw = |at_ns, on, reason, state| Switch { thread: 0, at_ns, on, cpu: 3, reason, state };
        capture.receive(
            GamePacket::Frame(ProfileFrame {
                index: 0,
                start_ns: 0,
                end_ns: 10_000_000,
                switches: vec![sw(0, true, 0, 0), sw(4_000_000, false, 6, 5), sw(6_000_000, true, 0, 0), sw(8_000_000, false, 0, 1), sw(9_000_000, true, 0, 0)],
                ..Default::default()
            }),
            false,
        );
        let frames: Vec<&ProfileFrame> = capture.frames.iter().collect();
        let s = switches(&capture, &frames, 10).unwrap();
        let t = &s["threads"][0];
        assert_eq!(t["on_core_percent"], 60.0);
        assert_eq!(t["off_core"][0]["ms_per_frame"], 2.0);
        assert!(t["off_core"][0]["why"].as_str().unwrap().starts_with("user request"));
        assert!(t["off_core"][1]["why"].as_str().unwrap().starts_with("preempted"));
    }

    #[test]
    fn frames_split_into_function_and_location() {
        assert_eq!(function("game!physics::step @ src/physics.rs:10"), "physics::step @ src/physics.rs:10");
        assert_eq!(location("game!physics::step @ C:/src/physics.rs:10"), Some(("C:/src/physics.rs", 10)));
        assert_eq!(location("ntdll!NtWaitForAlertByThreadId"), None);
    }
}
