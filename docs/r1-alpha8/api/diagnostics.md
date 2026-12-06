# Diagnostics API

What the engine reports about itself: debug probes for the companion, the profiler's recorder, the timeline of the last project load, captured warnings, per-file content problems, and the tables the debug panels read. Plugin authors use it to add their own readouts and to report on their own work; most game code never needs it.

**Crate:** `renzora_diagnostics_api` · **Plugins and scripts:** `renzora::probes`, `renzora::profiling`, `renzora::load_timeline`, `renzora::content_problems`, `renzora::runtime_warnings`, `renzora::diagnostics`

Each part is its own module; nothing is at the root. `renzora::runtime_warnings` is missing on Android and iOS, and `renzora::diagnostics` needs the `diagnostics` feature, which a plugin has by default. Several of these modules keep process-wide buffers, and there is one copy of each for the engine, the editor and every plugin.

## Probes

`renzora::probes`. A probe is a debug readout shown in the [companion](/docs/r1-alpha8/editor-dev/companion): a function that builds a report from the `World`, which the companion draws. A probe is built only while someone watches it, a few times a second. Full guide: [Debug Probes](/docs/r1-alpha8/extending/probes).

| Name | Kind | What it is |
|---|---|---|
| `renzora::probes::RegisterProbe` | trait | `register_probe(def)` on `App`. The same `id` again replaces the earlier probe |
| `renzora::probes::ProbeDef` | struct | `id`, `title`, `icon` (Phosphor name), `category` (groups the companion's list), `build: fn(&mut World) -> ProbeReport` (keep it to reading), `act: Option<fn(&mut World, &str, Option<bool>)>` (called with a control's id, and a toggle's new value) |
| `renzora::probes::ProbeReport` | struct | `sections`. `section(title)` starts one, `item(item)` adds to the last |
| `renzora::probes::ProbeSection` | struct | `title`, `items` |
| `renzora::probes::ProbeItem` | enum | `Figure`, `Stat`, `Series`, `Bar`, `Table`, `Note`, `Toggle`, `Button`. Build with `ProbeItem::figure(label, value, unit, level)`, `stat(label, value)`, `stat_at(label, value, level)`, `series(label, values, unit)`, `bar(label, fraction, value, level)`, `table(&columns, rows)`, `note(text, level)`, `toggle(id, label, on)`, `button(id, label)` |
| `renzora::probes::ProbeLevel` | enum | How a value is coloured: `Normal` (default), `Good`, `Warn`, `Bad`, `Muted` |
| `renzora::probes::probe_watched(id)` | function | Run condition: true while the companion watches probe `id`. Gate any per-frame gathering on it |
| `renzora::probes::ProbeRegistry` | resource | Every registered probe |
| `renzora::probes::WatchedProbes` | resource | The ids being watched now |

```rust
use renzora::probes::{probe_watched, ProbeDef, ProbeItem, ProbeLevel, ProbeReport, RegisterProbe};

fn build(world: &mut World) -> ProbeReport {
    let enemies = world.query::<&Enemy>().iter(world).count();
    let spawning = world.get_resource::<SpawningOn>().is_some_and(|s| s.0);
    let mut report = ProbeReport::default();
    report
        .section("Enemies")
        .item(ProbeItem::figure("Alive", enemies.to_string(), "enemies", ProbeLevel::Normal))
        .item(ProbeItem::toggle("spawning", "Spawning", spawning));
    report
}

fn act(world: &mut World, item: &str, value: Option<bool>) {
    if item == "spawning" {
        world.insert_resource(SpawningOn(value.unwrap_or(false)));
    }
}

app.register_probe(ProbeDef {
    id: "my_game.enemies",
    title: "Enemies",
    icon: "skull",
    category: "Gameplay",
    build,
    act: Some(act),
})
.add_systems(Update, record_history.run_if(probe_watched("my_game.enemies")));
```

## The load timeline

`renzora::load_timeline`. Loading a project is many pieces of work in many crates. Each one marks the timeline when it is reached, so a slow load reads back as a list of stages with times and memory. Every stage is also a log line.

| Name | Kind | What it is |
|---|---|---|
| `renzora::load_timeline::LoadTimeline` | resource | The current or last load |
| `mark(stage, detail)` | method | Record that `stage` was reached, the first time only. Ignored when no load is running, so call it freely |
| `begin(project)`, `finish()`, `give_up(waiting_on)` | method | Start a load, end it and log the whole timeline, or end it naming what never arrived. The engine calls these |
| `has(stage)`, `is_running()`, `running_for()`, `finished()`, `generation()`, `marks()`, `report()` | method | Read it back. `finished()` is the whole load's length; `generation()` changes with every new load; `report()` is the timeline as text |
| `note_frame(frame)`, `set_appendix(text)`, `set_gpu_probe(probe)`, `has_gpu_probe()` | method | Count stalled frames, add text under the report, and record GPU memory at every stage |
| `renzora::load_timeline::LoadMark` | struct | One stage: `stage`, `at` (time since the load began), `detail`, `memory` |
| `renzora::load_timeline::ProcessMemory` | struct | `resident`, `committed`, `gpu` (bytes) |
| `renzora::load_timeline::GpuMemory` | struct | `allocated`, `reserved` |
| `renzora::load_timeline::GpuMemoryProbe` | type | `Box<dyn Fn() -> Option<GpuMemory>>` |
| `renzora::load_timeline::process_memory()` | function | This process's memory now, where the platform reports it (Windows and Linux) |
| `renzora::load_timeline::STALL` | constant | 250 ms: a load frame at least this long counts as a stall |
| `renzora::load_timeline::AssetMemory` | resource | What each kind of asset holds. `set(row)` keeps a row current; `set_probe(kind, f)` and `set_world_probe(name, f)` measure only when a report is asked for; `has_probe`, `rows`, `report()`, `report_in(world)` |
| `renzora::load_timeline::AssetMemoryRow` | struct | `kind` (such as `"meshes (CPU copies)"`), `count`, `bytes`, `in_process` (false for GPU memory, which is shown but kept out of the total), `note` |
| `renzora::load_timeline::AssetMemoryProbe`, `AssetMemoryWorldProbe` | type | `Box<dyn Fn() -> AssetMemoryRow>` and `Box<dyn Fn(&World) -> Vec<AssetMemoryRow>>` |

```rust
use renzora::load_timeline::{AssetMemory, AssetMemoryRow, LoadTimeline};

fn mark_my_stage(mut timeline: ResMut<LoadTimeline>) {
    timeline.mark("navmesh baked", "12 tiles");
}

fn print_last_load(timeline: Res<LoadTimeline>) {
    if let Some(total) = timeline.finished() {
        info!("last load took {total:?}\n{}", timeline.report());
    }
}

fn report_my_assets(mut memory: ResMut<AssetMemory>) {
    memory.set(AssetMemoryRow {
        kind: "navmeshes",
        count: 3,
        bytes: 4 * 1024 * 1024,
        in_process: true,
        note: String::new(),
    });
}
```

## Content problems

`renzora::content_problems`. Problems in authored files, shown in the editor's Problems panel and kept per file: a new check of a file replaces what was known about it. See [Editor Features from Code](/docs/r1-alpha8/extending/editor-api#content-problems).

| Name | Kind | What it is |
|---|---|---|
| `renzora::content_problems::ContentProblems` | resource | Problems by project-relative path, in path order |
| `set(path, problems)` | method | Replace everything for `path`; an empty list clears it, so call it after every check |
| `set_severity(path, severity, problems)` | method | Replace only the rows of one severity, for two producers sharing a file |
| `clear_path`, `get`, `is_empty`, `iter`, `error_count`, `warning_count` | method | Clear and read |
| `renzora::content_problems::ContentProblem` | struct | `severity`, `message`, `line` (where a line exists), `node_id` (a material graph node, where one is to blame) |
| `renzora::content_problems::ProblemSeverity` | enum | `Warning`, `Error` |

```rust
use renzora::content_problems::{ContentProblem, ContentProblems, ProblemSeverity};

fn check_level(path: &str, mut problems: ResMut<ContentProblems>) {
    problems.set(
        path.to_string(),
        vec![ContentProblem {
            severity: ProblemSeverity::Error,
            message: "unknown tile id 42".to_string(),
            line: Some(7),
            node_id: None,
        }],
    );
}
```

## Runtime warnings

`renzora::runtime_warnings` (not on Android or iOS). Every `WARN` and `ERROR` log line from anywhere in the process, captured into a ring buffer for the Scene Diagnostics view. An exact repeat of the newest entry raises its `count` instead of adding a row.

| Name | Kind | What it is |
|---|---|---|
| `renzora::runtime_warnings::recent_warnings()` | function | A copy of the buffer, newest last |
| `renzora::runtime_warnings::CapturedWarning` | struct | `timestamp`, `level`, `target` (the module that logged it), `message`, `count`. `age()` |
| `renzora::runtime_warnings::WarningLevel` | enum | `Warn`, `Error` |
| `renzora::runtime_warnings::MAX_WARNINGS` | constant | 200 entries kept |
| `renzora::runtime_warnings::runtime_warnings_layer` | function | The log layer that fills the buffer. The engine installs it at startup |

```rust
use renzora::runtime_warnings::{recent_warnings, WarningLevel};

fn errors_so_far() -> usize {
    recent_warnings().iter().filter(|w| w.level == WarningLevel::Error).map(|w| w.count as usize).sum()
}
```

## Debug-panel tables

`renzora::diagnostics`. Timing tables the material resolver and the scripting system fill in, and the counts they publish, for debug panels and probes to read.

| Name | Kind | What it is |
|---|---|---|
| `renzora::diagnostics::MaterialCacheCounts` | resource | Materials the resolver holds: `standard`, `graph`, `code`, `master_meta`. `total()` |
| `renzora::diagnostics::ScriptInventory` | resource | `entities_with_script`, `total_attachments`, `backend_count`, `scripts_folder` |
| `renzora::diagnostics::material::MaterialPerfStats` | resource | `per_path` (a `MaterialPerf` per material file), `total_cache_hits`, `total_compiles`, `total_failures`, `total_compile_time`, `recent_failures`. `snapshot()`, and the `record_*` methods the resolver calls |
| `renzora::diagnostics::material::MaterialPerf` | struct | `kind`, `cache_hits`, `compile_count`, `fail_count`, `last_compile`, `max_compile`, `last_error` |
| `renzora::diagnostics::material::MaterialKind` | enum | `Unknown`, `Standard`, `Graph`, `Code`. `label()` |
| `renzora::diagnostics::material::MAX_RECENT_FAILURES` | constant | 20 failures kept |
| `renzora::diagnostics::script::ScriptPerfStats` | resource | `per_script` (a `ScriptPerf` per script path), `frame`. `snapshot()` (slowest first), `totals()`, and the `record_*` and `tick_frame` methods the scripting system calls |
| `renzora::diagnostics::script::ScriptPerf` | struct | `last_on_update`, `avg_on_update`, `max_on_update`, `on_update_calls`, `last_on_ready`, `last_on_rpc`, `last_on_ui`, `error_count`, `last_error`, `recent_on_update`, `last_seen_frame` |
| `renzora::diagnostics::script::ScriptPerfTotals` | struct | `script_count`, `total_last_update`, `total_avg_update`, `total_calls`, `total_errors`, `scripts_with_errors` |
| `renzora::diagnostics::script::ROLLING_WINDOW` | constant | 60 frames in the `on_update` average |

```rust
use renzora::diagnostics::script::ScriptPerfStats;
use renzora::diagnostics::ScriptInventory;

fn slowest_scripts(stats: Res<ScriptPerfStats>, inventory: Res<ScriptInventory>) {
    for (path, perf) in stats.snapshot().into_iter().take(5) {
        info!("{}: {:?} (avg {:?})", path.display(), perf.last_on_update, perf.avg_on_update);
    }
    let totals = stats.totals();
    info!("{} scripts on {} entities", totals.script_count, inventory.entities_with_script);
}
```

## The profiler's recorder

`renzora::profiling`. A log layer that timestamps every span (each Bevy system run is one) into a buffer per thread while recording is on. The engine's profiler drains it once a frame; a plugin rarely needs more than `is_recording` and `now_ns`. See [Companion](/docs/r1-alpha8/editor-dev/companion) and [Bench](/docs/r1-alpha8/editor-dev/bench).

| Name | Kind | What it is |
|---|---|---|
| `renzora::profiling::set_recording(on)`, `is_recording()` | function | Turn recording on or off (off by default), and ask |
| `renzora::profiling::now_ns()` | function | Nanoseconds on the recorder's clock, shared by every thread |
| `renzora::profiling::drain()` | function | Every span event since the last drain, as one `ThreadEvents` per thread that recorded something |
| `renzora::profiling::recycle(events)` | function | Hand a drained buffer back so the next drain reuses it instead of allocating. Optional |
| `renzora::profiling::ThreadEvents` | struct | `thread` (a recorder id), `events` |
| `renzora::profiling::SpanEvent` | struct | `at_ns`, `name` (an interned id), `edge`, `allocs`, `alloc_bytes` (the thread's running allocation counts at this edge) |
| `renzora::profiling::Edge` | enum | `Enter`, `Exit` |
| `renzora::profiling::dropped()` | function | Events thrown away because nothing drained for a long time |
| `renzora::profiling::intern(text)`, `name(id)`, `name_count()`, `names_from(first)` | function | The shared name table: span, pass and counter names as numbers |
| `renzora::profiling::intern_stack(frames)`, `stack_count()`, `stacks_from(first)` | function | The same for call stacks |
| `renzora::profiling::drain_messages()` | function | Log lines written while recording, as `LogMessage` (`thread`, `at_ns`, `level` 1 to 5, `target`, `text`) |
| `renzora::profiling::register_thread(os_id, name)` | function | Give a thread that records no spans of its own a lane |
| `renzora::profiling::thread_name(id)`, `thread_count()`, `os_threads()`, `os_thread_id()` | function | About the recorded threads |
| `renzora::profiling::ProfilingAccess` | resource | Present when this process may be profiled from outside: `key`, `lan`, `name`. `ProfilingAccess::from_args(name)` reads `--profiling-key` and `--profiling-lan` |
| `renzora::profiling::machine_key()` | function | This machine's pairing key, kept in `~/.renzora/profiling_key`. Not on the web |
| `renzora::profiling::ProfileLayer` | struct | The log layer itself. The engine installs it at startup |

```rust
use renzora::profiling::{drain, now_ns, recycle, set_recording, thread_name};

set_recording(true);
let start = now_ns();
// ... the work ...
let took_ns = now_ns() - start;
for thread in drain() {
    let lane = thread_name(thread.thread);
    recycle(thread);
}
set_recording(false);
```

## Not re-exported to plugins

Two modules of this crate are for the engine binary alone and have no `renzora::` path:

| Name | Kind | What it is |
|---|---|---|
| `renzora_diagnostics_api::allocations` | module | The process's counting global allocator (`CountingAllocator`), per-thread counts (`thread_allocations`, `thread_counts`), and the table of large allocations made while recording (`set_tracking`, `live_large`, `LargeAllocation`, `untracked_large`, `LARGE`, `STACK_DEPTH`). The profiler turns tracking on with `set_recording` |
| `renzora_diagnostics_api::bench` | module | A `--bench` run's settings: `BenchArgs` (`out`, `seconds`, `settle`, `scenario`; `BenchArgs::get()`, `BenchArgs::active()`), and the bench window's `OFFSCREEN` position and `SIZE`. See [Bench](/docs/r1-alpha8/editor-dev/bench) |

## For engine crates

Engine crates depend on the layer directly, `renzora_diagnostics_api = { path = "../api/renzora_diagnostics_api" }`, and write `renzora_diagnostics_api::profiling::set_recording`, `renzora_diagnostics_api::load_timeline::LoadTimeline`. The `diagnostics` module needs the crate's `diagnostics` feature, which `renzora_shader` and `renzora_scripting` turn on.

Every path and example on this page is compiled by `crates/shared/renzora_sdk/tests/api_diagnostics.rs`.
