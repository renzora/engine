//! Every path and example on docs/r1-alpha8/api/diagnostics.md, compiled. A failure here means the page needs the same change.
//!
//! Default features only, the set a plugin gets (`diagnostics` is one of them):
//!
//! ```sh
//! cargo test --profile dist -p renzora_sdk --test api_diagnostics
//! ```

#![allow(unused_imports, dead_code, unused_variables)]

use renzora_sdk as renzora;

use renzora::bevy::prelude::*;
// Bevy's derives name `bevy_ecs` in a package with no `bevy` dependency of its
// own, which this one is. A plugin depends on `bevy` and needs no such line.
use renzora::bevy::ecs as bevy_ecs;

// Probes.
use renzora::probes::{
    probe_watched, ProbeDef, ProbeItem, ProbeLevel, ProbeRegistry, ProbeReport, ProbeSection, RegisterProbe,
    WatchedProbes,
};

// Load timeline.
use renzora::load_timeline::{
    process_memory, AssetMemory, AssetMemoryProbe, AssetMemoryRow, AssetMemoryWorldProbe, GpuMemory, GpuMemoryProbe,
    LoadMark, LoadTimeline, ProcessMemory, STALL,
};

// Content problems.
use renzora::content_problems::{ContentProblem, ContentProblems, ProblemSeverity};

// Runtime warnings.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use renzora::runtime_warnings::{recent_warnings, runtime_warnings_layer, CapturedWarning, WarningLevel, MAX_WARNINGS};

// Debug-panel tables.
use renzora::diagnostics::{MaterialCacheCounts, ScriptInventory};
use renzora::diagnostics::material::{MaterialKind, MaterialPerf, MaterialPerfStats, MAX_RECENT_FAILURES};
use renzora::diagnostics::script::{ScriptPerf, ScriptPerfStats, ScriptPerfTotals, ROLLING_WINDOW};

// Profiling.
use renzora::profiling::{
    drain, drain_messages, dropped, intern, intern_stack, is_recording, name, name_count, names_from, now_ns,
    os_thread_id, os_threads, recycle, register_thread, set_recording, stack_count, stacks_from, thread_count,
    thread_name, Edge, LogMessage, ProfileLayer, ProfilingAccess, SpanEvent, ThreadEvents,
};
#[cfg(not(target_arch = "wasm32"))]
use renzora::profiling::machine_key;

// ── Examples, in page order ─────────────────────────────────────────────────

#[derive(Component)]
struct Enemy;

#[derive(Resource, Default)]
struct SpawningOn(bool);

#[derive(Resource, Default)]
struct EnemyHistory(Vec<f32>);

fn build(world: &mut World) -> ProbeReport {
    let enemies = world.query::<&Enemy>().iter(world).count();
    let spawning = world.get_resource::<SpawningOn>().is_some_and(|s| s.0);
    let mut report = ProbeReport::default();
    report
        .section("Enemies")
        .item(ProbeItem::figure("Alive", enemies.to_string(), "enemies", ProbeLevel::Normal))
        .item(ProbeItem::toggle("spawning", "Spawning", spawning));
    if enemies > 500 {
        report.item(ProbeItem::note("Over the 500 the AI budget assumes.", ProbeLevel::Warn));
    }
    report
}

fn act(world: &mut World, item: &str, value: Option<bool>) {
    if item == "spawning" {
        world.insert_resource(SpawningOn(value.unwrap_or(false)));
    }
}

fn record_history(mut history: ResMut<EnemyHistory>, enemies: Query<&Enemy>) {
    history.0.push(enemies.iter().count() as f32);
}

fn probes(app: &mut App) {
    app.init_resource::<EnemyHistory>()
        .register_probe(ProbeDef {
            id: "my_game.enemies",
            title: "Enemies",
            icon: "skull",
            category: "Gameplay",
            build,
            act: Some(act),
        })
        .add_systems(Update, record_history.run_if(probe_watched("my_game.enemies")));
}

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

fn after_a_clean_check(path: &str, mut problems: ResMut<ContentProblems>) {
    problems.set(path.to_string(), Vec::new());
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn errors_so_far() -> usize {
    recent_warnings().iter().filter(|w| w.level == WarningLevel::Error).map(|w| w.count as usize).sum()
}

fn slowest_scripts(stats: Res<ScriptPerfStats>, inventory: Res<ScriptInventory>) {
    for (path, perf) in stats.snapshot().into_iter().take(5) {
        info!("{}: {:?} (avg {:?})", path.display(), perf.last_on_update, perf.avg_on_update);
    }
    let totals = stats.totals();
    info!("{} scripts on {} entities", totals.script_count, inventory.entities_with_script);
}

fn time_it() {
    set_recording(true);
    let start = now_ns();
    // ... the work ...
    let took_ns = now_ns() - start;
    for thread in drain() {
        let lane = thread_name(thread.thread);
        recycle(thread);
    }
    set_recording(false);
}

#[test]
fn every_documented_path_resolves() {}
