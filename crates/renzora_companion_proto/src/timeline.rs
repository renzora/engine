//! How one frame ran, worked out from its spans.
//!
//! Per-system totals say what cost time, not why a frame took as long as it
//! did. A schedule of a thousand cheap systems can take four milliseconds
//! with no system above a tenth of one, and the reason is never in any one
//! system: it is threads sitting idle at sync points, an exclusive system
//! holding every thread, or the executor itself taking time to start each
//! task. This module lays a frame out the way it actually ran:
//!
//! - **Each thread's time**, split into work (systems and anything inside
//!   them), scheduling (the executor's own spans, which include the run
//!   conditions it evaluates) and idle (no span at all: waiting).
//! - **Each schedule's critical path**: the chain of spans that decided when
//!   the schedule finished, found by walking back from its end. Each step is
//!   the span that finished last before the next one started, and the time
//!   between them is time the chain spent waiting rather than working. The
//!   whole schedule's wall time is exactly the chain's work plus its waits.
//!
//! The chain comes from the timing, not from the schedule's dependency
//! graph, on purpose: the multithreaded executor also holds systems back for
//! conflicting data access, which the graph does not show and the timing
//! does. What the timing cannot tell is which spans belong to which schedule
//! when two worlds share the task pool, so the game sends its systems list
//! ([`SystemInfo`]) and a schedule with one is limited to its own systems.
//! A schedule without one (the render world's) uses every span inside its
//! time and is marked approximate.
//!
//! With the schedule's shape as well ([`ScheduleShape`]: its ordering graph
//! and its conflicting pairs), each step says why it started when it did
//! ([`Hold`]): ordered after the step before it, kept apart from it by
//! conflicting access or an exclusive system, after a sync point, or free,
//! when nothing held it back and the time before it was the executor's.
//! Edges from `chain_weak` and friends count as ordering: Bevy drops the ones
//! between systems that do not conflict, and does not say which it dropped.

use std::collections::{HashMap, HashSet};

use crate::frame::{ProfileFrame, ScheduleShape, Span, SystemInfo};

/// What a span is, for laying out how a frame ran.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SpanKind {
    /// Holds other work rather than doing its own: a schedule, a world's frame.
    Wrapper,
    /// The executor deciding what runs next: evaluating run conditions,
    /// starting tasks, collecting finished ones.
    Executor,
    /// A sync point (`apply_deferred`): commands applied with every other
    /// system of the schedule stopped.
    Sync,
    /// An exclusive system: `&mut World`, nothing else in its schedule runs.
    Exclusive,
    /// A system, or a span inside one.
    Work,
}

/// Spans that contain the whole frame, or a whole schedule, rather than doing
/// work of their own.
pub fn is_wrapper(name: &str) -> bool {
    name == "main app"
        || name == "update"
        || name.starts_with("schedule:")
        // The system that runs a schedule the profiler wraps so it is timed
        // (`renzora_profiler::Timed`): the whole schedule, not work of its own.
        || name.contains("time_unspanned_schedules")
        // "sub app: RenderApp", "sub app: RenderExtractApp": the whole render
        // world's frame, which outranked every real system in a live editor.
        || name.starts_with("sub app:")
        || name.contains("executor")
        || name == "main_render_schedule"
        || name == "bevy_render::run_render_schedule"
        // Bevy 0.20 runs each camera's render graph as a schedule from here.
        || name == "bevy_core_pipeline::schedule::camera_driver"
        || name == "camera_schedule"
}

/// The executor's own span. Bevy enters it each time the multithreaded
/// executor wakes to start ready systems, so its total is what scheduling
/// costs, run conditions included (they are evaluated inside it).
pub fn is_executor(name: &str) -> bool {
    name == "multithreaded executor"
}

/// Which systems are exclusive, which belong to which schedule, and what
/// orders each schedule's systems.
#[derive(Clone, Debug, Default)]
pub struct SystemIndex {
    by_schedule: HashMap<u32, HashSet<u32>>,
    exclusive: HashSet<u32>,
    shapes: HashMap<u32, Shape>,
}

/// A [`ScheduleShape`] arranged for walking backwards from a system.
#[derive(Clone, Debug, Default)]
struct Shape {
    systems: usize,
    by_name: HashMap<u32, Vec<u32>>,
    /// Per node, the nodes with an edge to it.
    preds: Vec<Vec<u32>>,
    /// Conflicting system pairs, smaller index first.
    conflicts: HashSet<(u32, u32)>,
}

impl Shape {
    fn new(shape: &ScheduleShape) -> Self {
        let nodes = shape.systems.len() + shape.sets as usize * 2;
        let mut preds = vec![Vec::new(); nodes];
        for &(a, b) in &shape.edges {
            if (a as usize) < nodes && (b as usize) < nodes {
                preds[b as usize].push(a);
            }
        }
        let mut by_name: HashMap<u32, Vec<u32>> = HashMap::new();
        for (i, name) in shape.systems.iter().enumerate() {
            by_name.entry(*name).or_default().push(i as u32);
        }
        Self {
            systems: shape.systems.len(),
            by_name,
            preds,
            conflicts: shape.conflicts.iter().map(|&(a, b)| (a.min(b), a.max(b))).collect(),
        }
    }

    fn ids(&self, name: u32) -> &[u32] {
        self.by_name.get(&name).map(Vec::as_slice).unwrap_or(&[])
    }
}

/// Why a step of a critical path started when it did, relative to the step
/// before it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Hold {
    /// No shape for the schedule: not known.
    #[default]
    Unknown,
    /// The first step: nothing before it on the path.
    Start,
    /// Ordered after the step before it (`.after`, `.chain`, a set order).
    Ordered,
    /// The two may not run together: they conflict on data and have no order.
    Conflict,
    /// One of the two is an exclusive system, which runs alone.
    Exclusive,
    /// It is a sync point, or the step before it was one.
    Sync,
    /// Nothing held it back: it was free to start once the step before it
    /// ended, and the time between them was the executor's.
    Free,
}

impl SystemIndex {
    pub fn new(systems: &[SystemInfo]) -> Self {
        let mut index = Self::default();
        for s in systems {
            index.by_schedule.entry(s.schedule).or_default().insert(s.name);
            if s.exclusive {
                index.exclusive.insert(s.name);
            }
        }
        index
    }

    /// Add each schedule's ordering and conflicts, replacing any before.
    pub fn set_shapes(&mut self, shapes: &[ScheduleShape]) {
        self.shapes = shapes.iter().map(|s| (s.schedule, Shape::new(s))).collect();
    }

    pub fn has_shapes(&self) -> bool {
        !self.shapes.is_empty()
    }

    pub fn is_empty(&self) -> bool {
        self.by_schedule.is_empty()
    }

    pub fn is_exclusive(&self, name: u32) -> bool {
        self.exclusive.contains(&name)
    }

    /// The systems of the schedule whose span name is `schedule`.
    pub fn schedule(&self, schedule: u32) -> Option<&HashSet<u32>> {
        self.by_schedule.get(&schedule)
    }
}

/// What a span is: by its name, and by the systems list for exclusivity.
pub fn classify(name: u32, text: &str, index: &SystemIndex) -> SpanKind {
    if is_executor(text) {
        SpanKind::Executor
    } else if is_wrapper(text) {
        SpanKind::Wrapper
    } else if text == "apply_deferred" {
        SpanKind::Sync
    } else if index.is_exclusive(name) {
        SpanKind::Exclusive
    } else {
        SpanKind::Work
    }
}

/// One thread's share of a frame, in nanoseconds. `work + scheduling + idle`
/// is the frame's length; `sync` and `exclusive` are parts of `work`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThreadUse {
    pub thread: u32,
    pub work_ns: u64,
    pub scheduling_ns: u64,
    pub idle_ns: u64,
    pub sync_ns: u64,
    pub exclusive_ns: u64,
}

/// One step of a critical path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PathStep {
    pub name: u32,
    pub thread: u32,
    pub start_ns: u64,
    pub end_ns: u64,
    pub kind: SpanKind,
    /// From this span's end to the start of the next step (or the schedule's
    /// end): time the path spent waiting, not working.
    pub wait_after_ns: u64,
    /// Why it started when it did, relative to the step before it.
    pub hold: Hold,
    /// When the last system it was ordered after (of those that ran) ended:
    /// the earliest it could have started. `None` without a shape, or with
    /// nothing before it that ran.
    pub ready_ns: Option<u64>,
}

/// One run of one schedule in the frame.
#[derive(Clone, Debug, PartialEq)]
pub struct ScheduleRun {
    /// The schedule's span name, `schedule: <label>`.
    pub name: u32,
    pub thread: u32,
    pub start_ns: u64,
    pub end_ns: u64,
    /// No systems list for it: every span inside its time was considered,
    /// which in a schedule sharing the task pool with another world can
    /// include the other world's systems.
    pub approximate: bool,
    /// Spans that ran in it (outermost only).
    pub spans: u32,
    /// Their time added up across threads.
    pub work_ns: u64,
    pub sync_points: u32,
    pub sync_ns: u64,
    pub exclusive_runs: u32,
    pub exclusive_ns: u64,
    /// The critical path, in time order.
    pub path: Vec<PathStep>,
    /// From the schedule's start to the path's first span.
    pub lead_in_ns: u64,
}

impl ScheduleRun {
    pub fn wall_ns(&self) -> u64 {
        self.end_ns.saturating_sub(self.start_ns)
    }
    /// Time the path spent in spans.
    pub fn path_work_ns(&self) -> u64 {
        self.path.iter().map(|s| s.end_ns - s.start_ns).sum()
    }
    /// Time the path spent between spans; `path_work_ns + path_wait_ns` is
    /// the wall time.
    pub fn path_wait_ns(&self) -> u64 {
        self.lead_in_ns + self.path.iter().map(|s| s.wait_after_ns).sum::<u64>()
    }

    /// The path's steps and the waits before them, totalled by why each
    /// step started when it did: `(hold, steps, wait_ns)`, largest wait
    /// first. The wait before the first step is the lead-in.
    pub fn waits_by_hold(&self) -> Vec<(Hold, u32, u64)> {
        let mut totals: HashMap<Hold, (u32, u64)> = HashMap::new();
        for (i, step) in self.path.iter().enumerate() {
            let wait = match i.checked_sub(1) {
                Some(j) => self.path[j].wait_after_ns,
                None => self.lead_in_ns,
            };
            let e = totals.entry(step.hold).or_default();
            e.0 += 1;
            e.1 += wait;
        }
        let mut out: Vec<(Hold, u32, u64)> = totals.into_iter().map(|(h, (n, ns))| (h, n, ns)).collect();
        out.sort_by_key(|&(h, n, ns)| (std::cmp::Reverse(ns), std::cmp::Reverse(n), h as u8));
        out
    }
}

/// How one frame ran.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrameReport {
    pub index: u64,
    pub start_ns: u64,
    pub end_ns: u64,
    /// Every thread with a span near the frame, by thread id.
    pub threads: Vec<ThreadUse>,
    /// Every schedule that started in the frame, in start order.
    pub schedules: Vec<ScheduleRun>,
}

/// Lay out how `frame` ran. `next` is the frame after it, if there is one: a
/// span is stored in the frame it finished in, so work that started in this
/// frame and ended after its mark is in the next one.
pub fn analyze_frame(
    frame: &ProfileFrame,
    next: Option<&ProfileFrame>,
    names: &HashMap<u32, String>,
    index: &SystemIndex,
) -> FrameReport {
    let (start, end) = (frame.start_ns, frame.end_ns);
    let spans: Vec<&Span> = frame
        .spans
        .iter()
        .chain(next.into_iter().flat_map(|n| n.spans.iter()))
        .filter(|s| s.end_ns > start && s.start_ns < end)
        .collect();

    let mut kinds: HashMap<u32, SpanKind> = HashMap::new();
    let mut kind_of = |name: u32| -> SpanKind {
        *kinds
            .entry(name)
            .or_insert_with(|| classify(name, names.get(&name).map(String::as_str).unwrap_or(""), index))
    };
    let tagged: Vec<(&Span, SpanKind)> = spans.iter().map(|s| (*s, kind_of(s.name))).collect();
    let is_schedule = |name: u32| names.get(&name).is_some_and(|n| n.starts_with("schedule:"));

    FrameReport {
        index: frame.index,
        start_ns: start,
        end_ns: end,
        threads: thread_use(&tagged, start, end),
        schedules: schedule_runs(&tagged, start, end, index, &is_schedule),
    }
}

fn thread_use(spans: &[(&Span, SpanKind)], start: u64, end: u64) -> Vec<ThreadUse> {
    #[derive(Default)]
    struct Lists {
        busy: Vec<(u64, u64)>,
        exec: Vec<(u64, u64)>,
        sync: Vec<(u64, u64)>,
        exclusive: Vec<(u64, u64)>,
        /// Spans run inside an executor span on the same thread.
        inlined: Vec<(u64, u64)>,
    }
    let mut per: HashMap<u32, Lists> = HashMap::new();
    // Executor spans by thread, to find systems run inside one.
    let mut executors: HashMap<u32, Vec<&Span>> = HashMap::new();
    for (span, kind) in spans {
        if *kind == SpanKind::Executor {
            executors.entry(span.thread).or_default().push(span);
        }
    }
    for list in executors.values_mut() {
        list.sort_by_key(|e| e.start_ns);
    }
    // Spans on one thread nest, so an executor span holding this one is
    // among the last few to start before it.
    let inside_executor = |span: &Span| {
        let Some(list) = executors.get(&span.thread) else { return false };
        let before = list.partition_point(|e| e.start_ns <= span.start_ns);
        list[..before]
            .iter()
            .rev()
            .take(4)
            .any(|e| e.depth < span.depth && span.end_ns <= e.end_ns)
    };
    for (span, kind) in spans {
        let lists = per.entry(span.thread).or_default();
        if *kind == SpanKind::Wrapper {
            continue;
        }
        let iv = (span.start_ns.max(start), span.end_ns.min(end));
        if iv.1 <= iv.0 {
            continue;
        }
        lists.busy.push(iv);
        match kind {
            SpanKind::Executor => lists.exec.push(iv),
            SpanKind::Sync => lists.sync.push(iv),
            SpanKind::Exclusive => lists.exclusive.push(iv),
            _ => {}
        }
        // A system the executor ran in place, inside its own span (Bevy's
        // executor does this for systems too cheap to be worth a task), is
        // work, not scheduling.
        if *kind != SpanKind::Executor && inside_executor(span) {
            lists.inlined.push(iv);
        }
    }
    let window = end.saturating_sub(start);
    let mut out: Vec<ThreadUse> = per
        .into_iter()
        .map(|(thread, mut l)| {
            let busy = union_len(&mut l.busy);
            // The executor's spans are inside `busy`, so what is left of it
            // is systems' own work. A schedule run from inside an exclusive
            // system puts executor spans inside that system's span; they
            // count as scheduling, and the system keeps only its own time.
            let scheduling = union_len(&mut l.exec).saturating_sub(union_len(&mut l.inlined));
            ThreadUse {
                thread,
                work_ns: busy.saturating_sub(scheduling),
                scheduling_ns: scheduling,
                idle_ns: window.saturating_sub(busy),
                sync_ns: union_len(&mut l.sync),
                exclusive_ns: union_len(&mut l.exclusive),
            }
        })
        .collect();
    out.sort_by_key(|t| t.thread);
    out
}

fn schedule_runs(
    spans: &[(&Span, SpanKind)],
    start: u64,
    end: u64,
    index: &SystemIndex,
    is_schedule: &dyn Fn(u32) -> bool,
) -> Vec<ScheduleRun> {
    let mut runs: Vec<ScheduleRun> = Vec::new();
    for (schedule, _) in spans
        .iter()
        .filter(|(s, k)| *k == SpanKind::Wrapper && s.start_ns >= start && s.start_ns < end && is_schedule(s.name))
    {
        let systems = index.schedule(schedule.name);
        let (a, b) = (schedule.start_ns, schedule.end_ns);
        let inside = |s: &Span| s.start_ns >= a && s.end_ns <= b;
        let mut candidates: Vec<(&Span, SpanKind)> = spans
            .iter()
            .filter(|(s, k)| {
                inside(s)
                    && match systems {
                        Some(set) => set.contains(&s.name) || (*k == SpanKind::Sync && s.thread == schedule.thread),
                        None => matches!(k, SpanKind::Work | SpanKind::Sync | SpanKind::Exclusive),
                    }
            })
            .map(|(s, k)| (*s, *k))
            .collect();
        outermost(&mut candidates);

        let mut run = ScheduleRun {
            name: schedule.name,
            thread: schedule.thread,
            start_ns: a,
            end_ns: b,
            approximate: systems.is_none(),
            spans: candidates.len() as u32,
            work_ns: 0,
            sync_points: 0,
            sync_ns: 0,
            exclusive_runs: 0,
            exclusive_ns: 0,
            path: Vec::new(),
            lead_in_ns: 0,
        };
        for (s, k) in &candidates {
            let ns = s.end_ns - s.start_ns;
            run.work_ns += ns;
            match k {
                SpanKind::Sync => {
                    run.sync_points += 1;
                    run.sync_ns += ns;
                }
                SpanKind::Exclusive => {
                    run.exclusive_runs += 1;
                    run.exclusive_ns += ns;
                }
                _ => {}
            }
        }
        let (mut path, lead_in) = critical_path(&mut candidates, a, b);
        if let Some(shape) = index.shapes.get(&schedule.name) {
            label_holds(&mut path, &candidates, shape);
        }
        run.path = path;
        run.lead_in_ns = lead_in;
        runs.push(run);
    }
    runs.sort_by_key(|r| (r.start_ns, r.thread));
    runs
}

/// Keep only spans not inside another candidate on the same thread: a
/// system's own inner spans are part of it, not steps of their own.
fn outermost(spans: &mut Vec<(&Span, SpanKind)>) {
    spans.sort_by_key(|(s, _)| (s.thread, s.start_ns, std::cmp::Reverse(s.end_ns)));
    let mut kept: Vec<(&Span, SpanKind)> = Vec::with_capacity(spans.len());
    let mut cover: Option<(u32, u64)> = None;
    for &(s, k) in spans.iter() {
        if let Some((thread, until)) = cover {
            if thread == s.thread && s.end_ns <= until {
                continue;
            }
        }
        cover = Some((s.thread, s.end_ns));
        kept.push((s, k));
    }
    *spans = kept;
}

/// Walk back from `end`: each step is the span that finished last before the
/// previous step started. Returns the steps in time order, and the time from
/// `start` to the first of them.
fn critical_path(spans: &mut [(&Span, SpanKind)], start: u64, end: u64) -> (Vec<PathStep>, u64) {
    // By end time; of spans ending together, the longest last, so it is the
    // one picked (it is the one that held the next step back longest).
    spans.sort_by_key(|(s, _)| (s.end_ns, std::cmp::Reverse(s.start_ns)));
    let mut path = Vec::new();
    let mut cursor = end;
    let mut limit = spans.len();
    loop {
        let at = spans[..limit].partition_point(|(s, _)| s.end_ns <= cursor);
        if at == 0 {
            break;
        }
        let (s, kind) = spans[at - 1];
        path.push(PathStep {
            name: s.name,
            thread: s.thread,
            start_ns: s.start_ns,
            end_ns: s.end_ns,
            kind,
            wait_after_ns: cursor - s.end_ns,
            hold: Hold::Unknown,
            ready_ns: None,
        });
        cursor = s.start_ns;
        // Strictly fewer candidates each step, so a zero-length span cannot
        // be picked forever.
        limit = at - 1;
    }
    path.reverse();
    (path, cursor.saturating_sub(start))
}

/// Say why each step of `path` started when it did. `ran` is every span the
/// schedule ran, so a system skipped by its run condition can be walked
/// through: a system ordered after a skipped one is really waiting on
/// whatever the skipped one was waiting on.
fn label_holds(path: &mut [PathStep], ran: &[(&Span, SpanKind)], shape: &Shape) {
    let mut ended: HashMap<u32, u64> = HashMap::new();
    for (span, _) in ran {
        for &id in shape.ids(span.name) {
            ended.insert(id, span.end_ns);
        }
    }
    // Stamped rather than cleared, so each step's walk costs only the nodes
    // it visits.
    let mut seen = vec![0u32; shape.preds.len()];
    let mut stamp = 0u32;
    let mut stack: Vec<u32> = Vec::new();
    let mut waited: Vec<u32> = Vec::new();
    for i in 0..path.len() {
        let step = path[i];
        // What this step waited for: the nearest systems ordered before it
        // that ran, walking through sets and skipped systems.
        stamp += 1;
        waited.clear();
        for &id in shape.ids(step.name) {
            seen[id as usize] = stamp;
            stack.push(id);
        }
        while let Some(node) = stack.pop() {
            for &p in &shape.preds[node as usize] {
                if seen[p as usize] == stamp {
                    continue;
                }
                seen[p as usize] = stamp;
                if (p as usize) < shape.systems && ended.contains_key(&p) {
                    waited.push(p);
                } else {
                    stack.push(p);
                }
            }
        }
        path[i].ready_ns = waited.iter().filter_map(|p| ended.get(p)).max().copied();
        let Some(prev) = i.checked_sub(1).map(|j| path[j]) else {
            path[i].hold = Hold::Start;
            continue;
        };
        let before = shape.ids(prev.name);
        let now = shape.ids(step.name);
        path[i].hold = if step.kind == SpanKind::Sync || prev.kind == SpanKind::Sync {
            Hold::Sync
        } else if before.iter().any(|a| waited.contains(a)) {
            Hold::Ordered
        } else if step.kind == SpanKind::Exclusive || prev.kind == SpanKind::Exclusive {
            Hold::Exclusive
        } else if before.iter().any(|&a| now.iter().any(|&b| shape.conflicts.contains(&(a.min(b), a.max(b))))) {
            Hold::Conflict
        } else {
            Hold::Free
        };
    }
}

/// Total length covered by the intervals, overlaps counted once.
fn union_len(intervals: &mut [(u64, u64)]) -> u64 {
    intervals.sort_unstable();
    let mut total = 0;
    let mut current: Option<(u64, u64)> = None;
    for &(a, b) in intervals.iter() {
        match current {
            Some((ca, cb)) if a <= cb => current = Some((ca, cb.max(b))),
            Some((ca, cb)) => {
                total += cb - ca;
                current = Some((a, b));
            }
            None => current = Some((a, b)),
        }
    }
    total + current.map_or(0, |(a, b)| b - a)
}

#[cfg(test)]
mod tests {
    use super::*;

    const UPDATE: u32 = 1;
    const A: u32 = 2;
    const B: u32 = 3;
    const C: u32 = 4;
    const SYNC: u32 = 5;
    const EXEC: u32 = 6;
    const EXCL: u32 = 7;
    const OTHER: u32 = 8;

    fn names() -> HashMap<u32, String> {
        [
            (UPDATE, "schedule: Update"),
            (A, "game::a"),
            (B, "game::b"),
            (C, "game::c"),
            (SYNC, "apply_deferred"),
            (EXEC, "multithreaded executor"),
            (EXCL, "game::exclusive"),
            (OTHER, "render::other_world"),
        ]
        .into_iter()
        .map(|(k, v)| (k, v.to_string()))
        .collect()
    }

    fn span(thread: u32, name: u32, start_ns: u64, end_ns: u64, depth: u16) -> Span {
        Span { thread, name, start_ns, end_ns, depth }
    }

    fn index() -> SystemIndex {
        let sys = |name, exclusive| SystemInfo { name, schedule: UPDATE, exclusive, deferred: false };
        SystemIndex::new(&[sys(A, false), sys(B, false), sys(C, false), sys(EXCL, true)])
    }

    /// Update runs 0..100 on thread 0. `a` (thread 1, 0..30) and `b` (thread
    /// 2, 5..20) run together; a sync point at 32..40; then `c` at 45..90 on
    /// thread 1 while another world's span runs late on thread 2. The path is
    /// a, sync, c: `b` finished first, and the other world's span is not in
    /// Update's list.
    fn frame() -> ProfileFrame {
        ProfileFrame {
            index: 3,
            start_ns: 0,
            end_ns: 100,
            spans: vec![
                span(0, UPDATE, 0, 100, 0),
                span(0, EXEC, 0, 2, 1),
                span(1, A, 2, 30, 0),
                span(2, B, 5, 20, 0),
                span(0, SYNC, 32, 40, 1),
                span(1, C, 45, 90, 0),
                span(2, OTHER, 50, 95, 0),
            ],
            ..Default::default()
        }
    }

    #[test]
    fn the_critical_path_is_the_chain_that_set_the_end() {
        let report = analyze_frame(&frame(), None, &names(), &index());
        let update = &report.schedules[0];
        assert!(!update.approximate);
        let steps: Vec<u32> = update.path.iter().map(|s| s.name).collect();
        assert_eq!(steps, [A, SYNC, C]);
        assert_eq!(update.lead_in_ns, 2);
        assert_eq!(update.path.iter().map(|s| s.wait_after_ns).collect::<Vec<_>>(), [2, 5, 10]);
        assert_eq!(update.path_work_ns() + update.path_wait_ns(), update.wall_ns());
        assert_eq!(update.sync_points, 1);
        assert_eq!(update.spans, 4, "a, b, the sync point and c; not the other world's span");
    }

    #[test]
    fn without_a_systems_list_every_span_counts_and_it_says_so() {
        let report = analyze_frame(&frame(), None, &names(), &SystemIndex::default());
        let update = &report.schedules[0];
        assert!(update.approximate);
        assert_eq!(update.path.last().map(|s| s.name), Some(OTHER));
    }

    #[test]
    fn each_thread_splits_into_work_scheduling_and_idle() {
        let report = analyze_frame(&frame(), None, &names(), &index());
        let main = report.threads.iter().find(|t| t.thread == 0).unwrap();
        assert_eq!((main.work_ns, main.scheduling_ns, main.idle_ns, main.sync_ns), (8, 2, 90, 8));
        let one = report.threads.iter().find(|t| t.thread == 1).unwrap();
        assert_eq!((one.work_ns, one.idle_ns), (28 + 45, 100 - 73));
        for t in &report.threads {
            assert_eq!(t.work_ns + t.scheduling_ns + t.idle_ns, 100);
        }
    }

    /// A system the executor ran in place, inside its own span, is work and
    /// a step of the path.
    #[test]
    fn a_system_run_inside_the_executor_is_work() {
        let f = ProfileFrame {
            index: 0,
            start_ns: 0,
            end_ns: 100,
            spans: vec![
                span(0, UPDATE, 0, 100, 0),
                span(0, EXEC, 0, 40, 1),
                span(0, A, 5, 30, 2),
            ],
            ..Default::default()
        };
        let report = analyze_frame(&f, None, &names(), &index());
        let main = report.threads.iter().find(|t| t.thread == 0).unwrap();
        assert_eq!((main.work_ns, main.scheduling_ns, main.idle_ns), (25, 15, 60));
        assert_eq!(report.schedules[0].path.iter().map(|s| s.name).collect::<Vec<_>>(), [A]);
    }

    #[test]
    fn an_exclusive_system_is_named_as_one() {
        let mut f = frame();
        f.spans.push(span(0, EXCL, 91, 99, 1));
        let report = analyze_frame(&f, None, &names(), &index());
        let update = &report.schedules[0];
        assert_eq!((update.exclusive_runs, update.exclusive_ns), (1, 8));
        assert_eq!(update.path.last().map(|s| s.kind), Some(SpanKind::Exclusive));
        assert_eq!(report.threads[0].exclusive_ns, 8);
    }

    /// A span inside a system is part of it, not a step of its own.
    #[test]
    fn inner_spans_are_not_steps() {
        let mut f = frame();
        f.spans.push(span(1, B, 50, 60, 1));
        let report = analyze_frame(&f, None, &names(), &index());
        let steps: Vec<u32> = report.schedules[0].path.iter().map(|s| s.name).collect();
        assert_eq!(steps, [A, SYNC, C]);
    }

    /// Work that ended after the frame mark is in the next frame's spans.
    #[test]
    fn a_span_finishing_in_the_next_frame_still_counts() {
        let mut f = frame();
        f.spans.retain(|s| s.name != C);
        let next = ProfileFrame { index: 4, start_ns: 100, end_ns: 200, spans: vec![span(1, C, 45, 90, 0)], ..Default::default() };
        let report = analyze_frame(&f, Some(&next), &names(), &index());
        assert_eq!(report.schedules[0].path.last().map(|s| s.name), Some(C));
    }

    /// a, then b (ordered after a through a system its condition skipped),
    /// then c (no order with b, but they conflict), then exclusive-free d
    /// that nothing holds back. b is also in a set ordered after a set
    /// holding a, which must not confuse it.
    #[test]
    fn each_step_says_why_it_waited() {
        const SKIPPED: u32 = 9;
        const D: u32 = 10;
        let mut names = names();
        names.insert(SKIPPED, "game::skipped".into());
        names.insert(D, "game::d".into());
        let f = ProfileFrame {
            index: 0,
            start_ns: 0,
            end_ns: 100,
            spans: vec![
                span(0, UPDATE, 0, 100, 0),
                span(1, A, 0, 30, 0),
                span(2, B, 35, 50, 0),
                span(1, C, 52, 90, 0),
                span(2, D, 92, 98, 0),
            ],
            ..Default::default()
        };
        let sys = |name| SystemInfo { name, schedule: UPDATE, exclusive: false, deferred: false };
        let mut index = SystemIndex::new(&[sys(A), sys(B), sys(C), sys(SKIPPED), sys(D)]);
        // Systems 0..5 are a, b, c, skipped, d; set 0 is nodes 5 (start)
        // and 6 (end) holding a, set 1 is 7 and 8 holding b.
        index.set_shapes(&[ScheduleShape {
            schedule: UPDATE,
            systems: vec![A, B, C, SKIPPED, D],
            sets: 2,
            edges: vec![(5, 0), (0, 6), (7, 1), (1, 8), (6, 3), (3, 7)],
            conflicts: vec![(2, 1)],
        }]);
        let report = analyze_frame(&f, None, &names, &index);
        let update = &report.schedules[0];
        let holds: Vec<Hold> = update.path.iter().map(|s| s.hold).collect();
        assert_eq!(holds, [Hold::Start, Hold::Ordered, Hold::Conflict, Hold::Free]);
        assert_eq!(update.path[1].ready_ns, Some(30), "b could start once a ended");
        assert_eq!(update.path[2].ready_ns, None, "nothing that ran is ordered before c");
        let by_hold = update.waits_by_hold();
        assert_eq!(by_hold.iter().find(|h| h.0 == Hold::Ordered).map(|h| h.2), Some(5));
    }

    #[test]
    fn overlapping_intervals_count_once() {
        assert_eq!(union_len(&mut [(0, 10), (5, 15), (20, 25)]), 20);
        assert_eq!(union_len(&mut []), 0);
    }
}
