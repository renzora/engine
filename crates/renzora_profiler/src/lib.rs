//! Per-frame profiles from the recorder, for the companion's profiler.
//!
//! `renzora_diagnostics_api::profiling` records when each span starts and ends, per thread.
//! Once a frame, while recording is on, [`collect_frame`] drains those events
//! and turns them into a [`ProfileFrame`]: the spans that finished, each render
//! pass's GPU time and a few counters. The last [`HISTORY`] frames are kept in
//! [`Profiler`]; the companion's stream reads them from there.
//!
//! In every build and cheap while off: one atomic load a frame, and nothing
//! else, until something calls `renzora_diagnostics_api::profiling::set_recording(true)`.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use bevy::diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin};
use bevy::ecs::entity::Entities;
use bevy::prelude::*;
use renzora_diagnostics_api::profiling;

#[cfg(not(target_arch = "wasm32"))]
pub mod server;

// `--bench`: the engine recording itself to disk, unwatched.
#[cfg(not(target_arch = "wasm32"))]
mod bench;
// Exact context switches and hardware counters, where the kernel allows it.
#[cfg(windows)]
mod etw;
#[cfg(not(target_arch = "wasm32"))]
mod images;
pub mod resources;
pub mod sampler;

// The stream format and the frame types live in `renzora_companion_proto`, so
// the companion can read a profile without linking Bevy. Re-exported here so
// every `renzora_profiler::wire` and `renzora_profiler::ProfileFrame` still
// resolves.
pub use renzora_companion_proto::frame::{
    Counter, GpuPass, ProfileFrame, ScheduleShape, Span, SpanBuilder, SystemInfo,
};
pub use renzora_companion_proto::wire;

/// Frames kept for whoever reads them. About two seconds at 60 fps.
///
/// Short on purpose. Each companion is streamed every frame as it is made and
/// is never sent older ones, so this only has to cover a companion's writer
/// falling briefly behind. At the editor's load a frame is about 5,500 spans
/// (176 KB): six hundred of them were 105 MB of editor memory nothing read.
pub const HISTORY: usize = 120;

/// The recent frames, newest last, and the state that builds them.
#[derive(Resource, Default)]
pub struct Profiler {
    /// Shared, so a frame goes to every companion's writer thread without
    /// being copied.
    frames: VecDeque<Arc<ProfileFrame>>,
    builder: SpanBuilder,
    /// When the frame being recorded began; `None` until the first mark after
    /// recording starts.
    mark_ns: Option<u64>,
    next_index: u64,
    /// Every system of the main world's schedules, for the companion to tell
    /// exclusive systems and each schedule's own systems apart (see
    /// `renzora_companion_proto::timeline`). Rebuilt only when the schedules
    /// change, and counted by `systems_revision` so the server sends it then.
    systems: Arc<Vec<SystemInfo>>,
    /// Each schedule's ordering and conflicts, rebuilt with `systems`.
    shapes: Arc<Vec<ScheduleShape>>,
    systems_revision: u64,
}

impl Profiler {
    /// The recorded frames, oldest first.
    pub fn frames(&self) -> impl DoubleEndedIterator<Item = &ProfileFrame> {
        self.frames.iter().map(|f| &**f)
    }

    /// Frames with an index of `index` or more, for a reader catching up.
    pub fn frames_since(&self, index: u64) -> impl Iterator<Item = &ProfileFrame> {
        self.frames().filter(move |f| f.index >= index)
    }

    /// [`Self::frames_since`], as shared handles to hand to another thread.
    /// Newest first in the search, since a reader is almost always one frame
    /// behind: this is called every frame and should not walk the history.
    /// Only the server calls it, and there is no server on the web.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn shared_since(&self, index: u64) -> impl Iterator<Item = &Arc<ProfileFrame>> {
        let behind = self.frames.iter().rev().take_while(|f| f.index >= index).count();
        self.frames.iter().skip(self.frames.len() - behind)
    }

    /// The systems list and its revision; see [`Profiler::systems`].
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn systems(&self) -> (u64, &Arc<Vec<SystemInfo>>, &Arc<Vec<ScheduleShape>>) {
        (self.systems_revision, &self.systems, &self.shapes)
    }
}

#[derive(Default)]
pub struct ProfilerPlugin;

impl Plugin for ProfilerPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Profiler>();

        let editor = app
            .world()
            .get_resource::<renzora_project_api::EditorSession>()
            .is_some_and(|s| s.0);
        // A game started with a key (Play, a profiling export) may be profiled.
        // The editor is given its access by the companion, which owns the key.
        #[cfg(not(target_arch = "wasm32"))]
        if !editor {
            let name = app
                .world()
                .get_resource::<renzora_project_api::CurrentProject>()
                .map(|p| p.config.name.clone())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| "Game".to_string());
            // From the command line (Play), or baked in by an export with
            // "Allow profiling" on, which also opens it to the network: a
            // profiling build is usually on a phone or headset.
            let baked = app
                .world()
                .get_resource::<renzora_project_api::CurrentProject>()
                .and_then(|p| p.config.profiling_key.clone());
            let access = renzora_diagnostics_api::profiling::ProfilingAccess::from_args(name.clone()).or_else(|| {
                baked.map(|key| renzora_diagnostics_api::profiling::ProfilingAccess { key, lan: true, name })
            });
            if let Some(access) = access {
                app.insert_resource(access);
            }
        }
        // A bench run (`--bench`) records itself, so it is profilable too.
        let profilable = editor
            || app.world().contains_resource::<renzora_diagnostics_api::profiling::ProfilingAccess>()
            || renzora_diagnostics_api::bench::BenchArgs::active();

        // GPU pass times come from Bevy's render diagnostics, which time every
        // pass every frame once added and cannot be added later. So they are on
        // where profiling is possible and off in a normal shipped game.
        if profilable && !app.is_plugin_added::<bevy::render::diagnostic::RenderDiagnosticsPlugin>() {
            app.add_plugins(bevy::render::diagnostic::RenderDiagnosticsPlugin);
        }

        #[cfg(not(target_arch = "wasm32"))]
        app.add_systems(
            First,
            (collect_frame, server::start_server, server::stream).chain(),
        );
        #[cfg(not(target_arch = "wasm32"))]
        bench::register(app);
        // Pictures of the window, in `Last` so the request rides this frame's
        // render.
        #[cfg(not(target_arch = "wasm32"))]
        app.add_systems(Last, images::request);
        // Probes' reports, in `Last` so a report sees the frame's finished
        // state, and apart from the frame stream: a companion can watch
        // probes without recording.
        app.init_resource::<renzora_diagnostics_api::probes::ProbeRegistry>()
            .init_resource::<renzora_diagnostics_api::probes::WatchedProbes>();
        #[cfg(not(target_arch = "wasm32"))]
        app.add_systems(Last, server::serve_probes);
        #[cfg(target_arch = "wasm32")]
        app.add_systems(First, collect_frame);
    }

    fn finish(&self, app: &mut App) {
        // In `finish`, after every plugin has built: plugins place their own
        // schedules with `MainScheduleOrder::insert_after(PostUpdate, ..)`, which
        // panics once `PostUpdate` is no longer in the list.
        time_unspanned_schedules(app);
        // GPU memory for the resource counters. A headless app has no render
        // world and goes without.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(render_app) = app.get_sub_app_mut(bevy::render::RenderApp) {
            render_app.add_systems(
                bevy::render::Render,
                resources::watch_gpu_memory
                    .run_if(bevy::ecs::schedule::common_conditions::resource_exists::<bevy::render::renderer::RenderDevice>),
            );
        }
    }
}

/// A main schedule run from inside a schedule of its own, so it is timed.
///
/// Bevy gives a schedule its span when the schedule is created, and a span made
/// before a tracing subscriber exists is disabled for good. `PostUpdate`, `Last`
/// and `RunFixedMainLoop` are created before `LogPlugin` installs the recorder,
/// so their time showed only as a gap in the main world (about 4.5 ms of an
/// idle editor frame) with no schedule to put it in. This label's schedule is
/// created afterwards, so its span records, and it reads as the schedule it
/// runs (`schedule: PostUpdate`).
#[derive(bevy::ecs::schedule::ScheduleLabel, Clone, PartialEq, Eq, Hash)]
struct Timed(bevy::ecs::intern::Interned<dyn bevy::ecs::schedule::ScheduleLabel>);

impl std::fmt::Debug for Timed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.0)
    }
}

/// The main schedules Bevy creates before the recorder exists.
fn untimed_labels() -> [bevy::ecs::schedule::InternedScheduleLabel; 3] {
    use bevy::ecs::schedule::ScheduleLabel;
    [RunFixedMainLoop.intern(), PostUpdate.intern(), Last.intern()]
}

/// The [`Timed`] wrappers' own labels.
fn timed_labels() -> [bevy::ecs::schedule::InternedScheduleLabel; 3] {
    use bevy::ecs::schedule::ScheduleLabel;
    untimed_labels().map(|l| Timed(l).intern())
}

/// Swap each untimed main schedule in the frame order for a [`Timed`] wrapper
/// that runs it. A wrapper costs one exclusive system per frame on a
/// single-threaded executor. If Bevy ever creates these schedules late enough
/// to record them itself, the profile shows each one twice, nested, and this
/// can go.
fn time_unspanned_schedules(app: &mut App) {
    use bevy::app::MainScheduleOrder;
    use bevy::ecs::schedule::{ScheduleLabel, SingleThreadedExecutor};

    for label in untimed_labels() {
        let timed = Timed(label);
        {
            let Some(mut order) = app.world_mut().get_resource_mut::<MainScheduleOrder>() else {
                return;
            };
            let Some(slot) = order.labels.iter_mut().find(|l| **l == label) else {
                continue;
            };
            *slot = timed.intern();
        }
        let mut schedule = Schedule::new(timed);
        schedule.set_executor(SingleThreadedExecutor::new());
        schedule.add_systems(move |world: &mut World| world.run_schedule(label));
        app.add_schedule(schedule);
    }
}

/// What [`count_ui`] reads from each UI node.
type UiNodeData = (
    &'static ComputedNode,
    &'static InheritedVisibility,
    &'static bevy::ui::UiGlobalTransform,
    Option<&'static bevy::ui::CalculatedClip>,
    Option<&'static bevy::text::TextLayoutInfo>,
);

/// Close the frame that just ended, if recording.
///
/// In `First`, so the mark sits between one frame's last system and the next
/// frame's first. The render world runs on its own thread and its spans land
/// in whichever frame they finish in, with their real times.
#[allow(clippy::too_many_arguments)]
pub fn collect_frame(
    mut profiler: ResMut<Profiler>,
    diagnostics: Option<Res<DiagnosticsStore>>,
    entities: &Entities,
    schedules: Option<Res<Schedules>>,
    ui_nodes: Query<UiNodeData>,
    mut system_counts: Local<(u32, Vec<Counter>)>,
    mut last_counts: Local<(Vec<Counter>, usize)>,
    mut ui_counts: Local<Vec<Counter>>,
    mut machine: Local<resources::Machine>,
) {
    #[cfg(windows)]
    etw::follow_recording();
    if !profiling::is_recording() {
        if profiler.mark_ns.is_some() {
            // Stopped: forget half-open spans and everything waiting for a
            // frame, so the next recording starts clean.
            profiler.mark_ns = None;
            profiler.builder.reset();
            profiling::drain();
            discard_side_records();
        }
        return;
    }
    let now = profiling::now_ns();
    let Some(start_ns) = profiler.mark_ns.replace(now) else {
        // The first mark only starts the clock; events before it belong to a
        // frame that was already half over when recording began.
        sampler::ensure_started();
        profiling::drain();
        discard_side_records();
        return;
    };

    // Sized like the last frame's, which the next is usually close to, so it
    // does not grow through a dozen reallocations every frame.
    let mut spans = Vec::with_capacity(profiler.frames.back().map_or(0, |f| f.spans.len()));
    for thread in profiling::drain() {
        profiler.builder.feed(thread.thread, &thread.events, &mut spans);
        profiling::recycle(thread);
    }
    let (gpu, pass_counters) = diagnostics.as_deref().map(gpu_passes).unwrap_or_default();
    let mut counters = vec![Counter {
        name: profiling::intern("Entities"),
        value: entities.count_spawned() as f64,
    }];
    counters.extend(pass_counters);
    counters.extend_from_slice(machine.counters(now));
    #[cfg(windows)]
    counters.extend(
        etw::drain_hardware_counters(HARDWARE_COUNTER_THREADS)
            .into_iter()
            .map(|(name, value)| Counter { name: profiling::intern(&name), value }),
    );
    if let Some(ms) = diagnostics
        .as_deref()
        .and_then(|d| d.get(&FrameTimeDiagnosticsPlugin::FRAME_TIME))
        .and_then(|d| d.value())
    {
        counters.push(Counter {
            name: profiling::intern("Frame time (ms)"),
            value: ms,
        });
    }
    // How many systems each schedule holds. A system a run condition skips
    // leaves no span, so a frame whose systems add up to far less than its
    // length can only be explained with these: each system is still checked
    // and scheduled every frame whether it runs or not. Recounted about once
    // a second; schedules rarely change. `First` and `Main` are running while
    // this does, so they are out of `Schedules` and not counted.
    if let Some(schedules) = schedules.as_deref() {
        let (frames, cached) = &mut *system_counts;
        if *frames == 0 || cached.is_empty() {
            cached.clear();
            let mut total = 0usize;
            // The wrappers print as the schedule they run, so counting them
            // would list `systems: PostUpdate` twice, once with one system.
            let wrappers = timed_labels();
            let mut initialized = 0usize;
            for (label, schedule) in schedules.iter() {
                if wrappers.iter().any(|w| &**w == label) {
                    continue;
                }
                let n = schedule.systems_len();
                total += n;
                initialized += usize::from(schedule.systems().is_ok());
                cached.push(Counter {
                    name: profiling::intern(&format!("systems: {label:?}")),
                    value: n as f64,
                });
            }
            cached.push(Counter {
                name: profiling::intern("systems: total"),
                value: total as f64,
            });
            // The list itself costs a name per system, so it is rebuilt only
            // when it can differ: a schedule's count moved, or a schedule ran
            // for the first time (a panel opened), which lists its systems
            // without changing how many it has.
            if last_counts.0 != *cached || last_counts.1 != initialized {
                *last_counts = (cached.clone(), initialized);
                let (systems, shapes) = systems_list(schedules, &wrappers);
                profiler.systems = Arc::new(systems);
                profiler.shapes = Arc::new(shapes);
                profiler.systems_revision += 1;
            }
        }
        if *frames == 0 || ui_counts.is_empty() {
            *ui_counts = count_ui(&ui_nodes);
        }
        *frames = (*frames + 1) % 60;
        counters.extend(cached.iter().cloned());
        counters.extend(ui_counts.iter().cloned());
    }

    let index = profiler.next_index;
    profiler.next_index += 1;
    if profiler.frames.len() == HISTORY {
        profiler.frames.pop_front();
    }
    let allocations = profiler.builder.take_allocations();
    #[cfg(windows)]
    let switches = etw::drain_switches();
    #[cfg(not(windows))]
    let switches = Vec::new();
    #[cfg(not(target_arch = "wasm32"))]
    let image = images::take();
    #[cfg(target_arch = "wasm32")]
    let image = None;
    profiler.frames.push_back(Arc::new(ProfileFrame {
        index,
        start_ns,
        end_ns: now,
        spans,
        gpu,
        counters,
        allocations,
        samples: sampler::drain_samples(),
        switches,
        messages: profiling::drain_messages(),
        live: sampler::take_live(),
        image,
    }));
}

/// Threads whose hardware counters a frame carries, the busiest.
#[cfg(windows)]
const HARDWARE_COUNTER_THREADS: usize = 12;

/// Throw away what the sampler, the kernel trace, the log and the window
/// pictures gathered for frames that will not be recorded.
fn discard_side_records() {
    sampler::drain_samples();
    sampler::take_live();
    profiling::drain_messages();
    #[cfg(windows)]
    {
        etw::drain_switches();
        etw::drain_hardware_counters(usize::MAX);
    }
    #[cfg(not(target_arch = "wasm32"))]
    images::take();
}

/// How much UI the renderer draws: the visible nodes, the glyphs of their
/// text, and the visible nodes their clip has cut away entirely.
///
/// The UI renderer rebuilds its vertices for every drawn node and glyph each
/// frame, changed or not, so its cost follows these counts and not how much
/// of the UI moved. A node clipped away entirely (a list row scrolled out of
/// its panel) is still prepared and then drawn as nothing, which is why it is
/// counted on its own. Counted from the main world, so it is what extraction
/// will hand the renderer, not the renderer's own count.
fn count_ui(nodes: &Query<UiNodeData>) -> Vec<Counter> {
    let (mut drawn, mut glyphs, mut clipped_out, mut clipped_glyphs) = (0usize, 0usize, 0usize, 0usize);
    for (node, visible, transform, clip, text) in nodes {
        if !visible.get() || node.is_empty() {
            continue;
        }
        drawn += 1;
        let n_glyphs = text.map_or(0, |t| t.glyphs.len());
        glyphs += n_glyphs;
        // Fully clipped by its own state, or by any one ancestor's clip rect.
        // Unrotated UI is assumed when mapping the node into a clip's space,
        // which is all the editor has.
        let half = node.size() * 0.5;
        let center = transform.translation;
        let cut_away = clip.is_some_and(|c| match c.rects() {
            None => true,
            Some(rects) => rects.iter().any(|r| {
                let at = r.world_to_clip_local.transform_point2(center);
                Rect::from_center_half_size(at, half).intersect(r.rect).is_empty()
            }),
        });
        if cut_away {
            clipped_out += 1;
            clipped_glyphs += n_glyphs;
        }
    }
    [
        ("UI nodes drawn", drawn),
        ("UI glyphs drawn", glyphs),
        ("UI nodes clipped out", clipped_out),
        ("UI glyphs clipped out", clipped_glyphs),
    ]
    .into_iter()
    .map(|(name, value)| Counter { name: profiling::intern(name), value: value as f64 })
    .collect()
}

/// Every system of every schedule in `schedules`, named as its spans are.
///
/// A schedule that has never run has no executable yet and is left out; it
/// is listed once it has run and its count moves. `First` and `Main` are
/// running while this does, so they are never in it: their few systems show
/// in the timeline without a schedule to check them against.
fn systems_list(
    schedules: &Schedules,
    wrappers: &[bevy::ecs::schedule::InternedScheduleLabel],
) -> (Vec<SystemInfo>, Vec<ScheduleShape>) {
    use bevy::ecs::system::System;
    let mut out = Vec::new();
    let mut shapes = Vec::new();
    for (label, schedule) in schedules.iter() {
        if wrappers.iter().any(|w| &**w == label) {
            continue;
        }
        let Ok(systems) = schedule.systems_with_access() else { continue };
        let schedule_name = profiling::intern(&format!("schedule: {label:?}"));
        let mut keys = Vec::new();
        for (key, system) in systems {
            let name = profiling::intern(&system.name().to_string());
            keys.push((key, name));
            out.push(SystemInfo {
                name,
                schedule: schedule_name,
                exclusive: system.access().is_exclusive(),
                deferred: system.has_deferred(),
            });
        }
        shapes.push(schedule_shape(schedule_name, schedule, &keys));
    }
    (out, shapes)
}

/// One schedule's ordering and conflicts, as `renzora_companion_proto`'s
/// [`ScheduleShape`] describes them: systems are nodes `0..n`, each set gets
/// a start and an end node after them. A set ordered before something orders
/// its end before it; a member runs after its set's start and before its
/// end; a nested set's start and end sit inside its parent's.
fn schedule_shape(name: u32, schedule: &Schedule, keys: &[(bevy::ecs::schedule::SystemKey, u32)]) -> ScheduleShape {
    use bevy::ecs::schedule::{NodeId, SystemSetKey};
    let index: HashMap<_, u32> = keys.iter().enumerate().map(|(i, (k, _))| (*k, i as u32)).collect();
    let first_set = keys.len() as u32;
    let mut sets: HashMap<SystemSetKey, u32> = HashMap::new();
    let mut set_nodes = |key: SystemSetKey| {
        let next = sets.len() as u32;
        let i = *sets.entry(key).or_insert(next);
        (first_set + 2 * i, first_set + 2 * i + 1)
    };
    let graph = schedule.graph();
    let mut edges = Vec::new();
    for (from, to) in graph.dependency().all_edges() {
        let from = match from {
            NodeId::System(k) => index.get(&k).copied(),
            NodeId::Set(k) => Some(set_nodes(k).1),
        };
        let to = match to {
            NodeId::System(k) => index.get(&k).copied(),
            NodeId::Set(k) => Some(set_nodes(k).0),
        };
        if let (Some(a), Some(b)) = (from, to) {
            edges.push((a, b));
        }
    }
    for (parent, child) in graph.hierarchy().all_edges() {
        let NodeId::Set(parent) = parent else { continue };
        let (start, end) = set_nodes(parent);
        match child {
            NodeId::System(k) => {
                if let Some(&i) = index.get(&k) {
                    edges.push((start, i));
                    edges.push((i, end));
                }
            }
            NodeId::Set(k) => {
                let (child_start, child_end) = set_nodes(k);
                edges.push((start, child_start));
                edges.push((child_end, end));
            }
        }
    }
    let conflicts = graph
        .conflicting_systems()
        .0
        .iter()
        .filter_map(|(a, b, _)| Some((*index.get(a)?, *index.get(b)?)))
        .collect();
    ScheduleShape {
        schedule: name,
        systems: keys.iter().map(|(_, n)| *n).collect(),
        sets: sets.len() as u32,
        edges,
        conflicts,
    }
}

/// Every render pass Bevy's render diagnostics timed recently, at every depth.
///
/// Empty unless `RenderDiagnosticsPlugin` is in the app and the GPU supports
/// timestamp queries. A pass that stopped running keeps its last value in the
/// store forever, so anything measured well before the newest pass is left
/// out rather than reported as still costing time.
///
/// Alongside each pass's GPU time, the rest of what Bevy measures for it, as
/// counters named `<what>: <pass>`: the CPU time spent recording its commands,
/// and, where the GPU supports pipeline statistics, how many vertex, fragment
/// and compute shader invocations it ran. GPU time alone says a pass is slow;
/// these say whether it is slow because it shades too many pixels, runs too
/// many vertices, or costs the render thread to record.
fn gpu_passes(diagnostics: &DiagnosticsStore) -> (Vec<GpuPass>, Vec<Counter>) {
    const STALE_AFTER: Duration = Duration::from_millis(500);
    /// The measurements kept, by path suffix, and the counter name each
    /// becomes. `None` is the GPU time, which is the pass itself.
    const MEASURED: [(&str, Option<&str>); 5] = [
        ("/elapsed_gpu", None),
        ("/elapsed_cpu", Some("GPU pass CPU encode (ms)")),
        ("/vertex_shader_invocations", Some("GPU pass vertex invocations")),
        ("/fragment_shader_invocations", Some("GPU pass fragment invocations")),
        ("/compute_shader_invocations", Some("GPU pass compute invocations")),
    ];

    let mut found = Vec::new();
    let mut newest = None;
    for diagnostic in diagnostics.iter() {
        let path = diagnostic.path().as_str();
        let Some((pass, kind)) = MEASURED
            .iter()
            .find_map(|(suffix, kind)| Some((path.strip_suffix(suffix)?, *kind)))
        else {
            continue;
        };
        let Some(measurement) = diagnostic.measurement() else {
            continue;
        };
        // A pass that runs once per camera is timed once per camera under the
        // same name, and the store keeps every one as its own measurement. The
        // latest alone is whichever camera ran last: the viewport's overlay
        // camera, which runs SSIL, the shadow pass and the post effects with
        // nothing to do, so their real cost on the scene camera showed as
        // 0.001 ms and SSIL's 4 ms went missing. Bevy stamps a frame's whole
        // batch with one `Instant` (`sync_diagnostics`), so the frame's runs
        // are exactly the measurements sharing the latest one's time.
        let value: f64 = diagnostic
            .measurements()
            .filter(|m| m.time == measurement.time)
            .map(|m| m.value)
            .sum();
        let pass = pass.strip_prefix("render/").unwrap_or(pass);
        newest = Some(newest.map_or(measurement.time, |n: bevy::platform::time::Instant| {
            n.max(measurement.time)
        }));
        found.push((pass.to_string(), kind, value, measurement.time));
    }
    let Some(newest) = newest else {
        return (Vec::new(), Vec::new());
    };
    let mut passes = Vec::new();
    let mut counters = Vec::new();
    for (pass, kind, value, time) in found {
        if newest.saturating_duration_since(time) >= STALE_AFTER {
            continue;
        }
        match kind {
            None => passes.push(GpuPass {
                depth: pass.matches('/').count().min(u8::MAX as usize) as u8,
                name: profiling::intern(&pass),
                ms: value as f32,
            }),
            Some(what) => counters.push(Counter {
                name: profiling::intern(&format!("{what}: {pass}")),
                value,
            }),
        }
    }
    (passes, counters)
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// The process-wide recorder is switched by these tests, so they take turns.
    pub(crate) static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// A pass timed once per camera reports the frame's total, not whichever
    /// camera ran last: the scene camera's 4 ms of SSIL must not be replaced
    /// by the overlay camera's empty run.
    #[test]
    fn a_pass_timed_per_camera_reports_its_frame_total() {
        use bevy::diagnostic::{Diagnostic, DiagnosticMeasurement, DiagnosticPath};

        let path = DiagnosticPath::new("render/ssil/elapsed_gpu");
        let mut diagnostic = Diagnostic::new(path.clone());
        let earlier = bevy::platform::time::Instant::now();
        let frame = earlier + Duration::from_millis(16);
        // Last frame's runs are not this frame's.
        diagnostic.add_measurement(DiagnosticMeasurement { time: earlier, value: 9.0 });
        diagnostic.add_measurement(DiagnosticMeasurement { time: frame, value: 4.0 });
        diagnostic.add_measurement(DiagnosticMeasurement { time: frame, value: 0.001 });
        let mut store = DiagnosticsStore::default();
        store.add(diagnostic);

        let (passes, _) = gpu_passes(&store);
        assert_eq!(passes.len(), 1);
        assert!((passes[0].ms - 4.001).abs() < 1e-4, "got {}", passes[0].ms);
        assert_eq!(passes[0].depth, 0);
    }

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins(ProfilerPlugin);
        app
    }

    /// Wrapping a main schedule must not change what runs: each wrapped
    /// schedule's systems still run exactly once a frame, in frame order.
    #[test]
    fn wrapped_schedules_still_run_once_a_frame_in_order() {
        #[derive(Resource, Default)]
        struct Ran(Vec<&'static str>);

        // Its `collect_frame` drains the process-wide recorder too.
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut app = app();
        app.init_resource::<Ran>()
            .add_systems(Update, |mut r: ResMut<Ran>| r.0.push("update"))
            .add_systems(PostUpdate, |mut r: ResMut<Ran>| r.0.push("post_update"))
            .add_systems(Last, |mut r: ResMut<Ran>| r.0.push("last"));
        app.finish();
        app.cleanup();
        app.update();
        app.update();
        assert_eq!(
            app.world().resource::<Ran>().0,
            ["update", "post_update", "last", "update", "post_update", "last"]
        );
    }

    #[test]
    fn nothing_is_kept_while_not_recording() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        profiling::set_recording(false);
        let mut app = app();
        for _ in 0..5 {
            app.update();
        }
        assert_eq!(app.world().resource::<Profiler>().frames().count(), 0);
    }

    #[test]
    fn each_frame_after_the_first_mark_is_kept_in_order() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut app = app();
        profiling::set_recording(true);
        for _ in 0..4 {
            app.update();
        }
        profiling::set_recording(false);
        let profiler = app.world().resource::<Profiler>();
        let frames: Vec<&ProfileFrame> = profiler.frames().collect();
        assert_eq!(frames.len(), 3, "the first update only starts the clock");
        assert!(frames.windows(2).all(|w| w[0].index + 1 == w[1].index && w[0].end_ns == w[1].start_ns));
        let entities = profiling::intern("Entities");
        assert!(frames.iter().all(|f| f.counters.iter().any(|c| c.name == entities)));
    }

    /// The whole chain: Bevy's own system spans (the `trace` feature), through
    /// the recorder layer, out as named spans in a frame.
    #[test]
    fn a_bevy_system_shows_up_as_a_span_named_for_it() {
        use bevy::ecs::schedule::SingleThreadedExecutor;
        use bevy::log::tracing_subscriber::prelude::*;

        fn busy_work() {
            std::hint::black_box((0..1000u64).sum::<u64>());
        }

        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let subscriber = bevy::log::tracing_subscriber::Registry::default()
            .with(profiling::ProfileLayer);
        bevy::log::tracing::subscriber::with_default(subscriber, || {
            let mut app = app();
            // The test's subscriber is this thread's only, so keep every
            // system on this thread.
            app.edit_schedule(Update, |s| {
                s.set_executor(SingleThreadedExecutor::new());
            });
            app.edit_schedule(First, |s| {
                s.set_executor(SingleThreadedExecutor::new());
            });
            app.add_systems(Update, busy_work);
            profiling::set_recording(true);
            for _ in 0..3 {
                app.update();
            }
            profiling::set_recording(false);

            let profiler = app.world().resource::<Profiler>();
            let names: Vec<String> = profiler
                .frames()
                .flat_map(|f| f.spans.iter())
                .filter_map(|s| profiling::name(s.name))
                .collect();
            assert!(
                names.iter().any(|n| n.ends_with("busy_work")),
                "no busy_work span among {names:?}"
            );
            let span = profiler
                .frames()
                .flat_map(|f| f.spans.iter())
                .find(|s| profiling::name(s.name).is_some_and(|n| n.ends_with("busy_work")))
                .unwrap();
            assert!(span.end_ns >= span.start_ns);
        });
    }

    /// The game's server over a real socket: a wrong key is turned away; the
    /// right one gets a hello, and once it asks to record, names, threads and
    /// frames.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_companion_with_the_key_receives_frames() {
        use crate::wire::{ControlPacket, GamePacket};
        use std::net::TcpStream;
        use std::time::Duration;

        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        profiling::set_recording(false);
        let mut app = app();
        app.insert_resource(profiling::ProfilingAccess {
            key: "test-key".into(),
            lan: false,
            name: "probe".into(),
        });
        app.update();
        let port = app.world().resource::<server::Server>().port;
        assert_ne!(port, 0);

        // The wrong key: the server closes on it without a word.
        let mut wrong = TcpStream::connect(("127.0.0.1", port)).unwrap();
        wrong.write_all(&ControlPacket::Hello { version: wire::VERSION, key: "guess".into() }.encode()).unwrap();
        wrong.set_read_timeout(Some(Duration::from_secs(6))).unwrap();
        assert!(!matches!(GamePacket::read(&mut wrong), Ok(Some(_))));

        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        stream
            .write_all(&ControlPacket::Hello { version: wire::VERSION, key: "test-key".into() }.encode())
            .unwrap();
        // The server hands the connection over on its next frame.
        let mut hello = None;
        for _ in 0..50 {
            app.update();
            if hello.is_none() {
                stream.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
                if let Ok(Some(packet)) = GamePacket::read(&mut stream) {
                    hello = Some(packet);
                    break;
                }
            }
        }
        assert!(matches!(hello, Some(GamePacket::Hello { ref name, .. }) if name == "probe"));

        stream.write_all(&ControlPacket::Record(true).encode()).unwrap();
        stream.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        let (mut names, mut frames, mut systems) = (false, 0, false);
        for _ in 0..200 {
            app.update();
            while let Ok(Some(packet)) = GamePacket::read(&mut stream) {
                match packet {
                    GamePacket::Names(_) => names = true,
                    GamePacket::Frame(_) => frames += 1,
                    GamePacket::Systems(list) => {
                        assert!(names, "the names a systems list uses arrive before it");
                        systems = !list.is_empty();
                    }
                    _ => {}
                }
            }
            if names && systems && frames >= 3 {
                break;
            }
        }
        assert!(profiling::is_recording(), "a recording companion turns the recorder on");
        assert!(names, "names arrive before frames that use them");
        assert!(systems, "the schedules' systems are listed");
        assert!(frames >= 3, "got {frames} frames");

        drop(stream);
        for _ in 0..50 {
            app.update();
            if !profiling::is_recording() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!profiling::is_recording(), "recording stops when the companion leaves");
    }

    /// A set ordered before another orders their members, and two unordered
    /// systems writing one resource are listed as conflicting.
    #[test]
    fn a_schedule_shape_orders_set_members_and_lists_conflicts() {
        #[derive(SystemSet, Clone, Debug, PartialEq, Eq, Hash)]
        enum Phase {
            First,
            Second,
        }
        #[derive(Resource, Default)]
        struct Shared(u32);
        fn early() {}
        fn late() {}
        fn write_one(mut s: ResMut<Shared>) {
            s.0 += 1;
        }
        fn write_two(mut s: ResMut<Shared>) {
            s.0 += 2;
        }

        let mut world = World::new();
        world.init_resource::<Shared>();
        let mut schedule = Schedule::new(Update);
        schedule.configure_sets(Phase::First.before(Phase::Second));
        schedule.add_systems((early.in_set(Phase::First), late.in_set(Phase::Second), write_one, write_two));
        schedule.run(&mut world);

        let keys: Vec<_> = schedule
            .systems()
            .unwrap()
            .map(|(k, s)| (k, profiling::intern(&s.name().to_string())))
            .collect();
        let shape = schedule_shape(0, &schedule, &keys);
        let node = |suffix: &str| {
            shape.systems.iter().position(|n| profiling::name(*n).is_some_and(|t| t.ends_with(suffix))).unwrap() as u32
        };
        let reaches = |from: u32, to: u32| {
            let mut stack = vec![from];
            let mut seen = std::collections::HashSet::new();
            while let Some(n) = stack.pop() {
                if n == to {
                    return true;
                }
                if seen.insert(n) {
                    stack.extend(shape.edges.iter().filter(|(a, _)| *a == n).map(|(_, b)| *b));
                }
            }
            false
        };
        assert!(reaches(node("::early"), node("::late")), "early's set is ordered before late's");
        assert!(!reaches(node("::late"), node("::early")));
        let (one, two) = (node("::write_one"), node("::write_two"));
        assert!(shape.conflicts.iter().any(|&(a, b)| (a, b) == (one, two) || (a, b) == (two, one)));
    }

    #[test]
    fn history_is_bounded() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut app = app();
        profiling::set_recording(true);
        for _ in 0..(HISTORY + 20) {
            app.update();
        }
        profiling::set_recording(false);
        let profiler = app.world().resource::<Profiler>();
        assert_eq!(profiler.frames().count(), HISTORY);
        assert_eq!(profiler.frames_since(HISTORY as u64 + 10).count(), 9);
    }
}
