//! A frame's profile, and how the recorder's events become one.
//!
//! [`Edge`] and [`SpanEvent`] are what `renzora::profiling` records, and are
//! re-exported from there. They are defined here because pairing them into
//! [`Span`]s is plain data work the companion does too, and the companion
//! links no Bevy.

use std::collections::HashMap;

/// Whether a span started or ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Enter,
    Exit,
}

/// One span starting or ending.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpanEvent {
    /// `renzora::profiling::now_ns` when it happened.
    pub at_ns: u64,
    /// The span's name, from `renzora::profiling::intern`;
    /// `renzora::profiling::name` turns it back into text.
    pub name: u32,
    pub edge: Edge,
    /// The thread's running count of heap allocations at this edge, and of the
    /// bytes they asked for (see `renzora::profiling::thread_allocations`). A
    /// span's allocations are its exit's count less its enter's. Zero in a
    /// build without the counting allocator, and in tests.
    pub allocs: u64,
    pub alloc_bytes: u64,
    /// The same for frees: how many, and the bytes they gave back.
    pub frees: u64,
    pub free_bytes: u64,
}

/// The heap allocations made inside one span name during a frame, summed over
/// every run of it on every thread. Inclusive, like span times: a schedule's
/// count includes its systems'.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Allocations {
    pub name: u32,
    pub count: u32,
    pub bytes: u64,
    /// Frees inside the span, and the bytes they gave back. Allocated less
    /// freed is what the span kept: a span that keeps memory frame after frame
    /// is growing something.
    pub frees: u32,
    pub freed_bytes: u64,
}

/// No stack: a sample whose stack could not be read, or a large allocation
/// made where stacks are not captured.
pub const NO_STACK: u32 = u32::MAX;

/// One look at a thread by the sampling profiler: where it was, and whether
/// it had run since the look before.
///
/// Spans say how long a system took; samples say what inside it took the
/// time, and where a thread outside any system spends its CPU. A thread that
/// did not run at all since its last sample is `running: false`, and its
/// stack is then where it is blocked: a lock, the GPU, the disk, a pool
/// waiting for work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    pub thread: u32,
    /// `renzora::profiling::now_ns` when the thread was stopped and read.
    pub at_ns: u64,
    /// The call stack, or [`NO_STACK`]. From the game it is a raw stack of
    /// return addresses (see [`crate::wire::GamePacket::RawStacks`]) and
    /// [`Sample::pc`] is where the thread was; the companion names both and
    /// rewrites the sample to a named stack (see
    /// [`crate::wire::GamePacket::Stacks`]) with `pc` 0.
    ///
    /// Split that way because the innermost address is different in nearly
    /// every sample of a running thread, while the return addresses above it
    /// are the call path, of which a program has a few thousand. Interned
    /// whole, every sample was a new stack.
    pub stack: u32,
    /// The address the thread was at, or 0 when the stack says it all.
    pub pc: u64,
    /// Whether the thread ran at all since its previous sample.
    pub running: bool,
}

/// A thread being put on or taken off a CPU core, exactly, from the
/// operating system's scheduler. Only recorded where the engine may trace the
/// kernel (Windows, run as administrator).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Switch {
    pub thread: u32,
    pub at_ns: u64,
    /// Put on a core (`true`) or taken off one.
    pub on: bool,
    /// The core.
    pub cpu: u16,
    /// For a thread taken off: why it left, as Windows' `KWAIT_REASON`
    /// (see [`wait_reason_name`]).
    pub reason: u8,
    /// For a thread taken off: its state afterwards, as Windows'
    /// `KTHREAD_STATE`. 1 (ready) means it wanted to keep running and was
    /// pushed off; 5 (waiting) means it stopped to wait for something.
    pub state: u8,
}

/// A `KWAIT_REASON` in words. Only the reasons a game thread actually shows
/// are named; the rest print as their number.
pub fn wait_reason_name(reason: u8) -> String {
    match reason {
        0 => "executive (a kernel object: event, mutex, I/O)".into(),
        1 => "free page".into(),
        2 => "page in".into(),
        4 => "delay (sleep)".into(),
        5 => "suspended".into(),
        6 => "user request (WaitFor... or a lock)".into(),
        7 => "executive".into(),
        13 => "user request".into(),
        15 => "event pair".into(),
        16 => "queue (a thread pool or I/O port)".into(),
        17 => "LPC receive".into(),
        18 => "LPC reply".into(),
        19 => "virtual memory".into(),
        20 => "page out".into(),
        32 => "preempted (another thread took the core)".into(),
        33 => "yield".into(),
        34 => "fast mutex".into(),
        35 => "guarded mutex".into(),
        36 => "rundown".into(),
        37 => "alert by thread id (a user-mode lock or park)".into(),
        38 => "deferred preempt".into(),
        other => format!("reason {other}"),
    }
}

/// One log line written while recording.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogMessage {
    pub thread: u32,
    pub at_ns: u64,
    /// 1 error, 2 warn, 3 info, 4 debug, 5 trace.
    pub level: u8,
    /// The module that wrote it, interned.
    pub target: u32,
    pub text: String,
}

/// Large allocations still alive, made while recording, grouped by the call
/// stack that made them: what memory a scene is holding on to, and where it
/// came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiveAllocations {
    /// The allocating stack, or [`NO_STACK`]: raw return addresses from the
    /// game, a named stack once the companion has named it, as for
    /// [`Sample::stack`].
    pub stack: u32,
    pub count: u32,
    pub bytes: u64,
    /// When the oldest of them was made.
    pub oldest_ns: u64,
}

/// A small picture of what the window showed, a few times a second, so a
/// slow frame can be matched to what was on screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameImage {
    /// When the window's contents were read.
    pub at_ns: u64,
    pub width: u16,
    pub height: u16,
    /// Rows top to bottom, three bytes a pixel.
    pub rgb: Vec<u8>,
}

/// One span: a system run, or anything else the engine wrapped in a span.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    /// The thread it ran on; `renzora::profiling::thread_name` names it.
    pub thread: u32,
    /// Interned; `renzora::profiling::name` gives the text.
    pub name: u32,
    pub start_ns: u64,
    pub end_ns: u64,
    /// How many spans it sits inside on its thread; 0 is outermost.
    pub depth: u16,
}

/// One render pass's GPU time, as Bevy's render diagnostics measured it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpuPass {
    pub name: u32,
    pub ms: f32,
    /// Nesting in Bevy's diagnostic path; 0 is a top-level pass.
    pub depth: u8,
}

/// A number sampled once a frame: entity count, frame time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Counter {
    pub name: u32,
    pub value: f64,
}

/// One system of the profiled game's main world, as its schedule holds it.
///
/// Spans say when a system ran, not where it sits in the frame, and a
/// timeline built from spans alone cannot tell an exclusive system (which
/// stops every thread while it runs) from one that just happened to run
/// alone, or a main-world system from a render-world one sharing the task
/// pool. This is what tells them apart. Sent when the set of systems changes,
/// not with every frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SystemInfo {
    /// The system's name, interned like a span name, so it matches the
    /// system's spans.
    pub name: u32,
    /// The schedule it is in, interned as `schedule: <label>`, the same text
    /// as the schedule's own span.
    pub schedule: u32,
    /// Takes `&mut World`: nothing else in its schedule runs while it does.
    pub exclusive: bool,
    /// Holds commands or other deferred work, which a sync point applies.
    pub deferred: bool,
}

/// What orders one schedule's systems, and which of them conflict.
///
/// With this, the companion can say why each step of a critical path waited
/// for the one before it: ordered after it, held back by conflicting data
/// access, or neither (free to run, and only started late). Bevy keeps its
/// flattened ordering graph to itself, so this is rebuilt from the schedule's
/// public graphs: every system is a node, and every set two (its start and
/// its end), so a set ordered before another orders all its members without
/// listing every pair.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScheduleShape {
    /// The schedule, interned as `schedule: <label>` like its span.
    pub schedule: u32,
    /// Each system's interned name; a system's index here is its node.
    pub systems: Vec<u32>,
    /// How many sets: their nodes follow the systems, start then end.
    pub sets: u32,
    /// "Runs before" edges between nodes.
    pub edges: Vec<(u32, u32)>,
    /// Pairs of systems (by index) with conflicting access and no ordering
    /// between them: the executor never runs them together.
    pub conflicts: Vec<(u32, u32)>,
}

/// Everything recorded between two frame marks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProfileFrame {
    /// Counts up from the first frame recorded in this session.
    pub index: u64,
    pub start_ns: u64,
    pub end_ns: u64,
    /// Spans that FINISHED in this frame. A span still running at the frame
    /// mark (a render system on its own thread) lands in the frame it ends in,
    /// with its true start.
    pub spans: Vec<Span>,
    pub gpu: Vec<GpuPass>,
    pub counters: Vec<Counter>,
    /// Heap allocations by span name, for the spans that finished in this
    /// frame and allocated or freed anything.
    pub allocations: Vec<Allocations>,
    /// Samples taken since the last frame. Stacks are named on a background
    /// thread, so a sample can arrive a frame or more after it was taken;
    /// place samples by `at_ns`, not by the frame that carries them.
    pub samples: Vec<Sample>,
    /// Exact context switches since the last frame, where they are recorded.
    pub switches: Vec<Switch>,
    /// Log lines written since the last frame.
    pub messages: Vec<LogMessage>,
    /// The large allocations alive now, on the frames that measured them
    /// (about once a second); `None` on the rest.
    pub live: Option<Vec<LiveAllocations>>,
    /// A picture of the window, on the frames that have one.
    pub image: Option<FrameImage>,
}

/// A span's open state while it waits for its exit: name, start, and the
/// thread's allocation and free counts at the start.
type OpenSpan = (u32, u64, [u64; 4]);

/// Pairs each thread's enters with their exits, across frames.
#[derive(Default)]
pub struct SpanBuilder {
    /// Per thread, the spans entered and not yet exited, innermost last.
    open: HashMap<u32, Vec<OpenSpan>>,
    /// Allocations, bytes, frees and freed bytes of the spans closed since
    /// [`Self::take_allocations`].
    allocations: HashMap<u32, [u64; 4]>,
}

impl SpanBuilder {
    /// Feed one thread's events in order; returns the spans they closed.
    ///
    /// An exit with no matching enter (recording switched on mid-span) is
    /// dropped. An exit that does not match the innermost span closes the
    /// nearest match and everything inside it, so one lost event cannot leave
    /// a thread's stack wrong for the rest of the session.
    pub fn feed(&mut self, thread: u32, events: &[SpanEvent], out: &mut Vec<Span>) {
        let stack = self.open.entry(thread).or_default();
        for event in events {
            let counts = [event.allocs, event.alloc_bytes, event.frees, event.free_bytes];
            match event.edge {
                Edge::Enter => stack.push((event.name, event.at_ns, counts)),
                Edge::Exit => {
                    let Some(at) = stack.iter().rposition(|(name, ..)| *name == event.name) else {
                        continue;
                    };
                    let (name, start_ns, before) = stack[at];
                    stack.truncate(at);
                    let delta: [u64; 4] = std::array::from_fn(|i| counts[i].saturating_sub(before[i]));
                    if delta[0] > 0 || delta[2] > 0 {
                        let total = self.allocations.entry(name).or_default();
                        for (t, d) in total.iter_mut().zip(delta) {
                            *t += d;
                        }
                    }
                    out.push(Span {
                        thread,
                        name,
                        start_ns,
                        end_ns: event.at_ns,
                        depth: at as u16,
                    });
                }
            }
        }
    }

    /// The allocations of every span closed since the last call, by name.
    pub fn take_allocations(&mut self) -> Vec<Allocations> {
        let narrow = |n: u64| n.min(u64::from(u32::MAX)) as u32;
        self.allocations
            .drain()
            .map(|(name, [count, bytes, frees, freed_bytes])| Allocations {
                name,
                count: narrow(count),
                bytes,
                frees: narrow(frees),
                freed_bytes,
            })
            .collect()
    }

    /// Forget every open span, for when recording stops.
    pub fn reset(&mut self) {
        self.open.clear();
        self.allocations.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(at_ns: u64, name: u32, edge: Edge) -> SpanEvent {
        SpanEvent { at_ns, name, edge, allocs: 0, alloc_bytes: 0, frees: 0, free_bytes: 0 }
    }

    /// A span's allocations and frees are those made between its edges, its
    /// children's included, summed over every run of it.
    #[test]
    fn a_span_counts_the_allocations_made_inside_it() {
        let at = |at_ns, name, edge, allocs, alloc_bytes, frees| SpanEvent {
            at_ns,
            name,
            edge,
            allocs,
            alloc_bytes,
            frees,
            free_bytes: frees * 10,
        };
        let mut builder = SpanBuilder::default();
        let mut out = Vec::new();
        builder.feed(
            0,
            &[
                at(0, 1, Edge::Enter, 100, 1000, 50),
                at(1, 2, Edge::Enter, 102, 1100, 50),
                at(2, 2, Edge::Exit, 105, 1400, 51),
                at(3, 1, Edge::Exit, 110, 2000, 54),
                // A second run of 2 that allocates nothing.
                at(4, 2, Edge::Enter, 110, 2000, 54),
                at(5, 2, Edge::Exit, 110, 2000, 54),
                // A span that only frees.
                at(6, 3, Edge::Enter, 110, 2000, 54),
                at(7, 3, Edge::Exit, 110, 2000, 56),
            ],
            &mut out,
        );
        let mut allocations = builder.take_allocations();
        allocations.sort_by_key(|a| a.name);
        assert_eq!(
            allocations,
            vec![
                Allocations { name: 1, count: 10, bytes: 1000, frees: 4, freed_bytes: 40 },
                Allocations { name: 2, count: 3, bytes: 300, frees: 1, freed_bytes: 10 },
                Allocations { name: 3, count: 0, bytes: 0, frees: 2, freed_bytes: 20 },
            ]
        );
        assert!(builder.take_allocations().is_empty(), "taken once");
    }

    #[test]
    fn nested_spans_pair_up_with_their_depth() {
        let mut builder = SpanBuilder::default();
        let mut out = Vec::new();
        builder.feed(
            0,
            &[ev(0, 1, Edge::Enter), ev(2, 2, Edge::Enter), ev(5, 2, Edge::Exit), ev(9, 1, Edge::Exit)],
            &mut out,
        );
        assert_eq!(
            out,
            vec![
                Span { thread: 0, name: 2, start_ns: 2, end_ns: 5, depth: 1 },
                Span { thread: 0, name: 1, start_ns: 0, end_ns: 9, depth: 0 },
            ]
        );
    }

    /// A render system that starts before the frame mark and ends after it
    /// comes out whole, in the later frame.
    #[test]
    fn a_span_can_cross_a_frame_mark() {
        let mut builder = SpanBuilder::default();
        let mut first = Vec::new();
        builder.feed(3, &[ev(10, 7, Edge::Enter)], &mut first);
        assert!(first.is_empty());
        let mut second = Vec::new();
        builder.feed(3, &[ev(25, 7, Edge::Exit)], &mut second);
        assert_eq!(second, vec![Span { thread: 3, name: 7, start_ns: 10, end_ns: 25, depth: 0 }]);
    }

    #[test]
    fn threads_are_paired_separately() {
        let mut builder = SpanBuilder::default();
        let mut out = Vec::new();
        builder.feed(0, &[ev(0, 1, Edge::Enter)], &mut out);
        builder.feed(1, &[ev(1, 1, Edge::Enter), ev(4, 1, Edge::Exit)], &mut out);
        assert_eq!(out, vec![Span { thread: 1, name: 1, start_ns: 1, end_ns: 4, depth: 0 }]);
    }

    #[test]
    fn a_lost_event_does_not_wreck_the_stack() {
        let mut builder = SpanBuilder::default();
        let mut out = Vec::new();
        // An exit for a span that was entered before recording began.
        builder.feed(0, &[ev(0, 9, Edge::Exit)], &mut out);
        assert!(out.is_empty());
        // An inner span whose exit was lost: closing the outer one clears it.
        builder.feed(0, &[ev(1, 1, Edge::Enter), ev(2, 2, Edge::Enter), ev(8, 1, Edge::Exit)], &mut out);
        assert_eq!(out, vec![Span { thread: 0, name: 1, start_ns: 1, end_ns: 8, depth: 0 }]);
        out.clear();
        builder.feed(0, &[ev(9, 3, Edge::Enter), ev(10, 3, Edge::Exit)], &mut out);
        assert_eq!(out[0].depth, 0, "the lost inner span no longer counts as open");
    }
}
