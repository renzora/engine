//! A bench run's recording: the engine profiling itself, unwatched, and
//! writing the profile to disk for `cargo renzora bench` to read.
//!
//! On only when the process was started with `--bench` (see
//! [`renzora_diagnostics_api::bench`]). The run waits for the project to load,
//! then works through its steps: each one applies its changes, settles,
//! records, and screenshots either end. Without a scenario there is one step,
//! "run", that changes nothing. Then the run exits.
//!
//! What it writes is exactly the packet stream a companion receives over its
//! socket (hello, names, threads, the systems list and every frame), so the
//! companion's `Capture::open` reads it back and the same analysis answers
//! questions about it. Encoding a frame is the expensive part, so it happens on
//! a writer thread, the way the profiler server's own sender does it: what a
//! bench adds to the frames it measures is what recording for a companion adds.
//!
//! # Scenarios
//!
//! `--bench-scenario <file.toml>` lists steps; changes build on the steps
//! before them, so a file reads as a sequence of edits:
//!
//! ```toml
//! settle = 3          # seconds after each step's changes (default 3)
//! seconds = 5         # recorded per step (default: --bench-seconds)
//!
//! [[step]]
//! name = "baseline"
//!
//! [[step]]
//! name = "ssil off"
//! set = [{ entity = "world_environment", component = "SsilSettings", field = "enabled", value = false }]
//!
//! [[step]]
//! name = "no environment"
//! despawn = ["world_environment"]
//! ```
//!
//! Entities are found by `Name`, components by short type name, fields by
//! dotted path: the same addressing scripts use, through the same setter
//! (`renzora_scripting_api::reflection::set_reflected_field`). Each step
//! writes `<out>/<NN>-<name>/` with its own capture and screenshots.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;
use std::time::Instant;

use bevy::prelude::*;
use bevy::render::view::screenshot::{save_to_disk, Screenshot};
use bevy::window::{PresentMode, PrimaryWindow, WindowMode, WindowPosition};
use renzora_diagnostics_api::bench::{BenchArgs, OFFSCREEN, SIZE};
use renzora_diagnostics_api::profiling;
use renzora_scripting_api::PropertyValue;

use crate::wire::{self, GamePacket};
use crate::{ProfileFrame, Profiler};

/// How long the project may take to reach the editor (or a game its first
/// frame) before the run gives up, so a project that fails to open ends the
/// run instead of hanging it.
const LOAD_TIMEOUT_SECS: f32 = 180.0;
/// How long after a step stops recording before the next one changes
/// anything, so its end screenshot shows the step and not the next one.
const BETWEEN_SECS: f32 = 0.75;
/// How long after the last step the run waits for its screenshot to be
/// written before exiting.
const FINISH_SECS: f32 = 1.5;
/// A step's settle when the scenario gives none.
const STEP_SETTLE_SECS: f32 = 3.0;

/// One change a step makes.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Set {
    entity: String,
    component: String,
    field: String,
    value: PropertyValue,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Step {
    name: String,
    set: Vec<Set>,
    despawn: Vec<String>,
    settle: f32,
    seconds: f32,
}

enum Phase {
    Loading,
    /// Step `.0`'s changes are applied; waiting out its settle.
    Settling(usize, Instant),
    Recording(usize, Instant),
    /// Between steps, or after the last one when `.0` is past the end.
    Between(usize, Instant),
    Done,
}

/// What goes to the writer thread.
enum Outgoing {
    Packet(Vec<u8>),
    /// Encoded there, not here: a frame is about 5,500 spans at the editor's
    /// load.
    Frame(Arc<ProfileFrame>),
    /// Flush and say so.
    Finish(Sender<()>),
}

#[derive(Resource)]
pub(crate) struct Bench {
    args: &'static BenchArgs,
    steps: Vec<Step>,
    /// Whether the steps write into folders of their own (a scenario) or
    /// straight into the output folder (a plain run).
    folders: bool,
    started: Instant,
    phase: Phase,
    writer: Option<Sender<Outgoing>>,
    names_sent: u32,
    threads_sent: u32,
    stacks_sent: u32,
    modules_sent: Option<u64>,
    systems_sent: Option<u64>,
    next_frame: u64,
    frames: u64,
    /// What each finished step recorded, and what it could not change.
    report: Vec<serde_json::Value>,
}

impl Bench {
    /// Whether the run is recording now, for the profiler server, which would
    /// otherwise switch recording off with no companion asking for it.
    pub(crate) fn recording(&self) -> bool {
        matches!(self.phase, Phase::Recording(..))
    }

    fn step_dir(&self, index: usize) -> PathBuf {
        if self.folders {
            self.args.out.join(format!("{:02}-{}", index + 1, slug(&self.steps[index].name)))
        } else {
            self.args.out.clone()
        }
    }
}

pub(crate) fn register(app: &mut App) {
    let Some(args) = BenchArgs::get() else { return };
    if let Err(e) = std::fs::create_dir_all(&args.out) {
        error!("[bench] cannot create {}: {e}", args.out.display());
        return;
    }
    let (steps, folders) = match &args.scenario {
        Some(path) => match std::fs::read_to_string(path).map_err(|e| e.to_string()).and_then(|t| parse_scenario(&t, args.seconds)) {
            Ok(steps) => (steps, true),
            Err(e) => {
                error!("[bench] cannot use the scenario {}: {e}", path.display());
                let _ = std::fs::write(args.out.join("error.txt"), format!("the scenario {}: {e}\n", path.display()));
                app.add_systems(First, |mut exit: MessageWriter<AppExit>| {
                    exit.write(AppExit::from_code(1));
                });
                return;
            }
        },
        None => (vec![Step { name: "run".into(), set: Vec::new(), despawn: Vec::new(), settle: args.settle, seconds: args.seconds }], false),
    };
    info!("[bench] {} step(s) after a {} s settle, into {}", steps.len(), args.settle, args.out.display());
    app.insert_resource(Bench {
        args,
        steps,
        folders,
        started: Instant::now(),
        phase: Phase::Loading,
        writer: None,
        names_sent: 0,
        threads_sent: 0,
        stacks_sent: 0,
        modules_sent: None,
        systems_sent: None,
        next_frame: 0,
        frames: 0,
        report: Vec::new(),
    });
    app.add_systems(First, drive.after(crate::collect_frame));
    app.add_systems(Last, keep_window_out_of_sight);
}

/// Read a scenario file. See the module docs for the format.
fn parse_scenario(text: &str, default_seconds: f32) -> Result<Vec<Step>, String> {
    let table: toml::Table = text.parse().map_err(|e| format!("{e}"))?;
    let number = |t: &toml::Table, key: &str| -> Option<f32> {
        t.get(key).and_then(|v| v.as_float().or_else(|| v.as_integer().map(|i| i as f64))).map(|v| v as f32)
    };
    let settle = number(&table, "settle").unwrap_or(STEP_SETTLE_SECS);
    let seconds = number(&table, "seconds").unwrap_or(default_seconds);
    let mut steps = Vec::new();
    for (i, step) in table.get("step").and_then(|s| s.as_array()).ok_or("no [[step]] entries")?.iter().enumerate() {
        let step = step.as_table().ok_or(format!("step {} is not a table", i + 1))?;
        let name = step.get("name").and_then(|n| n.as_str()).map(str::to_string).unwrap_or_else(|| format!("step {}", i + 1));
        let mut sets = Vec::new();
        for set in step.get("set").and_then(|s| s.as_array()).into_iter().flatten() {
            let field = |key: &str| {
                set.get(key).and_then(|v| v.as_str()).map(str::to_string).ok_or(format!("'{name}': a set needs '{key}'"))
            };
            let value = set.get("value").ok_or(format!("'{name}': a set needs 'value'"))?;
            sets.push(Set {
                entity: field("entity")?,
                component: field("component")?,
                field: field("field")?,
                value: property_value(value).ok_or(format!("'{name}': cannot use {value} as a value"))?,
            });
        }
        let despawn = step
            .get("despawn")
            .and_then(|d| d.as_array())
            .into_iter()
            .flatten()
            .filter_map(|d| d.as_str().map(str::to_string))
            .collect();
        steps.push(Step {
            settle: number(step, "settle").unwrap_or(settle),
            seconds: number(step, "seconds").unwrap_or(seconds),
            name,
            set: sets,
            despawn,
        });
    }
    if steps.is_empty() {
        return Err("no [[step]] entries".into());
    }
    Ok(steps)
}

fn property_value(value: &toml::Value) -> Option<PropertyValue> {
    let floats = |a: &Vec<toml::Value>| -> Option<Vec<f32>> {
        a.iter().map(|v| v.as_float().or_else(|| v.as_integer().map(|i| i as f64)).map(|f| f as f32)).collect()
    };
    Some(match value {
        toml::Value::Boolean(b) => PropertyValue::Bool(*b),
        toml::Value::Integer(i) => PropertyValue::Int(*i),
        toml::Value::Float(f) => PropertyValue::Float(*f as f32),
        toml::Value::String(s) => PropertyValue::String(s.clone()),
        toml::Value::Array(a) => match floats(a)?.as_slice() {
            [x, y, z] => PropertyValue::Vec3([*x, *y, *z]),
            [r, g, b, a] => PropertyValue::Color([*r, *g, *b, *a]),
            _ => return None,
        },
        _ => return None,
    })
}

/// Lower-case letters, digits and dashes, for a step's folder name.
fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

/// The thread that encodes and writes one capture. Ends when its sender is
/// dropped.
fn start_writer(path: &Path) -> Option<Sender<Outgoing>> {
    let file = match std::fs::File::create(path) {
        Ok(f) => f,
        Err(e) => {
            error!("[bench] cannot write {}: {e}", path.display());
            return None;
        }
    };
    let (tx, rx) = channel::<Outgoing>();
    std::thread::Builder::new()
        .name("bench-write".into())
        .spawn(move || {
            let mut out = std::io::BufWriter::new(file);
            for item in rx {
                let ok = match item {
                    Outgoing::Packet(bytes) => out.write_all(&bytes).is_ok(),
                    Outgoing::Frame(frame) => out.write_all(&GamePacket::encode_frame(&frame)).is_ok(),
                    Outgoing::Finish(done) => {
                        let _ = out.flush();
                        let _ = done.send(());
                        true
                    }
                };
                if !ok {
                    break;
                }
            }
        })
        .ok()?;
    Some(tx)
}

/// Move the run through its phases. Exclusive, because a step's changes are
/// reflected writes into the world.
fn drive(world: &mut World) {
    if !world.contains_resource::<Bench>() {
        return;
    }
    world.resource_scope(|world, mut bench: Mut<Bench>| step(world, &mut bench));
}

fn step(world: &mut World, bench: &mut Bench) {
    let now = Instant::now();
    let editor = world.get_resource::<renzora_project_api::EditorSession>().is_some_and(|s| s.0);
    match bench.phase {
        Phase::Loading => {
            // The editor is ready once it reaches the project; a game at its
            // first frame, the settle covering its own loading.
            let ready = !editor
                || world
                    .get_resource::<State<renzora_project_api::SplashState>>()
                    .is_some_and(|s| *s.get() == renzora_project_api::SplashState::Editor);
            if ready {
                // A game holds itself to its project's frame limit; a bench
                // measures the uncapped frame. In memory only, and on the copy
                // of the project a bench runs on.
                if let Some(mut project) = world.get_resource_mut::<renzora_project_api::CurrentProject>() {
                    if project.config.window.max_fps != 0 {
                        project.config.window.max_fps = 0;
                    }
                }
                info!("[bench] project ready; settling for {} s", bench.args.settle);
                // The first step's settle comes on top of the load's.
                let missed = apply_changes(world, &bench.steps[0]);
                bench.report.push(serde_json::json!({ "not_applied": missed }));
                bench.steps[0].settle += bench.args.settle;
                bench.phase = Phase::Settling(0, now);
            } else if bench.started.elapsed().as_secs_f32() > LOAD_TIMEOUT_SECS {
                error!("[bench] the project did not open within {LOAD_TIMEOUT_SECS} s; giving up");
                let _ = std::fs::write(
                    bench.args.out.join("error.txt"),
                    format!("the project did not open within {LOAD_TIMEOUT_SECS} s\n"),
                );
                bench.phase = Phase::Done;
                world.write_message(AppExit::from_code(1));
            }
        }
        Phase::Settling(index, since) => {
            if since.elapsed().as_secs_f32() < bench.steps[index].settle {
                return;
            }
            let dir = bench.step_dir(index);
            let _ = std::fs::create_dir_all(&dir);
            let Some(writer) = start_writer(&dir.join("capture.rcap")) else {
                bench.phase = Phase::Between(index + 1, now);
                return;
            };
            let hello = GamePacket::Hello {
                version: wire::VERSION,
                name: if editor { "Editor".into() } else { "Game".into() },
                platform: std::env::consts::OS.to_string(),
                build: renzora_platform_api::version::ENGINE_VERSION.to_string(),
            };
            let _ = writer.send(Outgoing::Packet(hello.encode()));
            bench.writer = Some(writer);
            // A new file starts from nothing: every name, thread and the
            // systems list go into it again.
            bench.names_sent = 0;
            bench.threads_sent = 0;
            bench.stacks_sent = 0;
            bench.modules_sent = None;
            bench.systems_sent = None;
            bench.frames = 0;
            // Only frames from now on, as for a companion that just connected.
            bench.next_frame = world.resource::<Profiler>().frames().next_back().map_or(0, |f| f.index + 1);
            screenshot(world, &dir, "start.png");
            profiling::set_recording(true);
            info!("[bench] recording '{}'", bench.steps[index].name);
            bench.phase = Phase::Recording(index, now);
        }
        Phase::Recording(index, since) => {
            send_new(bench, world.resource::<Profiler>());
            if since.elapsed().as_secs_f32() < bench.steps[index].seconds {
                return;
            }
            profiling::set_recording(false);
            screenshot(world, &bench.step_dir(index), "end.png");
            // What is held after the recording, not after loading: the load
            // report is taken the moment loading finishes, and on the Bistro
            // the GPU went on to gain a gigabyte and 1,600 textures before the
            // recording started, which only a report from here could name.
            if let Some(memory) = world.get_resource::<renzora_diagnostics_api::load_timeline::AssetMemory>() {
                let report = memory.report_in(world);
                let _ = std::fs::write(bench.step_dir(index).join("memory.txt"), report);
            }
            let _ = std::fs::write(bench.step_dir(index).join("cameras.txt"), camera_list(world));
            if let Some(writer) = bench.writer.take() {
                let (done, wait) = channel();
                if writer.send(Outgoing::Finish(done)).is_ok() {
                    let _ = wait.recv_timeout(std::time::Duration::from_secs(30));
                }
            }
            info!("[bench] '{}': {} frames", bench.steps[index].name, bench.frames);
            let folder = bench.step_dir(index).file_name().map(|n| n.to_string_lossy().into_owned());
            let (name, seconds, frames) = (bench.steps[index].name.clone(), bench.steps[index].seconds, bench.frames);
            if let Some(entry) = bench.report.get_mut(index) {
                entry["name"] = name.into();
                entry["frames"] = frames.into();
                entry["seconds"] = seconds.into();
                entry["folder"] = folder.into();
            }
            bench.phase = Phase::Between(index + 1, now);
        }
        Phase::Between(next, since) => {
            let last = next >= bench.steps.len();
            let wait = if last { FINISH_SECS } else { BETWEEN_SECS };
            if since.elapsed().as_secs_f32() < wait {
                return;
            }
            if !last {
                let missed = apply_changes(world, &bench.steps[next]);
                bench.report.push(serde_json::json!({ "not_applied": missed }));
                bench.phase = Phase::Settling(next, now);
                return;
            }
            let notes = serde_json::json!({
                "editor": editor,
                "settle": bench.args.settle,
                "window": [SIZE.0, SIZE.1],
                "build": renzora_platform_api::version::ENGINE_VERSION,
                "scenario": bench.args.scenario.as_ref().map(|p| p.display().to_string()),
                "steps": bench.report,
            });
            let _ = std::fs::write(bench.args.out.join("run.json"), format!("{notes:#}\n"));
            info!("[bench] done");
            bench.phase = Phase::Done;
            world.write_message(AppExit::Success);
        }
        Phase::Done => {}
    }
}

/// Make a step's changes. Returns a line for each one it could not make: an
/// entity no `Name` matches, a component or field that is not there, a value
/// that does not fit. Recorded in `run.json` and logged, rather than ending the
/// run, so one typo does not throw away the steps around it.
fn apply_changes(world: &mut World, step: &Step) -> Vec<String> {
    let mut missed = Vec::new();
    let find = |world: &mut World, name: &str| -> Option<Entity> {
        let mut names = world.query::<(Entity, &Name)>();
        names.iter(world).find(|(_, n)| n.as_str() == name).map(|(e, _)| e)
    };
    for name in &step.despawn {
        match find(world, name) {
            Some(entity) => {
                world.despawn(entity);
            }
            None => missed.push(format!("despawn {name}: no entity has that name")),
        }
    }
    for set in &step.set {
        let Some(entity) = find(world, &set.entity) else {
            missed.push(format!("{}: no entity has that name", set.entity));
            continue;
        };
        if !renzora_scripting_api::reflection::set_reflected_field(world, entity, &set.component, &set.field, &set.value) {
            missed.push(format!("{} {}.{}: not set (missing, or the value does not fit)", set.entity, set.component, set.field));
        }
    }
    for line in &missed {
        warn!("[bench] '{}': {line}", step.name);
    }
    missed
}

/// What the profiler server's `stream` sends a recording companion, sent to
/// the step's file instead.
fn send_new(bench: &mut Bench, profiler: &Profiler) {
    let Some(writer) = bench.writer.clone() else { return };
    // As in the server's `stream`: the file holds raw stacks and the module
    // list, and the companion names them when it reads the file.
    let stack_count = profiling::stack_count();
    let name_count = profiling::name_count();
    if bench.names_sent < name_count {
        let _ = writer.send(Outgoing::Packet(GamePacket::Names(profiling::names_from(bench.names_sent)).encode()));
        bench.names_sent = name_count;
    }
    let (modules_revision, modules) = crate::sampler::modules();
    if bench.modules_sent != Some(modules_revision) {
        let packet = GamePacket::Modules { symbol_path: crate::sampler::symbol_path(), modules };
        let _ = writer.send(Outgoing::Packet(packet.encode()));
        bench.modules_sent = Some(modules_revision);
    }
    if bench.stacks_sent < stack_count {
        let stacks = profiling::stacks_from(bench.stacks_sent).into_iter().take_while(|(id, _)| *id < stack_count).collect();
        let _ = writer.send(Outgoing::Packet(GamePacket::RawStacks(stacks).encode()));
        bench.stacks_sent = stack_count;
    }
    let thread_count = profiling::thread_count();
    if bench.threads_sent < thread_count {
        let threads = (bench.threads_sent..thread_count)
            .map(|id| (id, profiling::thread_name(id).unwrap_or_default()))
            .collect();
        let _ = writer.send(Outgoing::Packet(GamePacket::Threads(threads).encode()));
        bench.threads_sent = thread_count;
    }
    let (revision, systems, shapes) = profiler.systems();
    if bench.systems_sent != Some(revision) {
        let _ = writer.send(Outgoing::Packet(GamePacket::Systems(systems.to_vec()).encode()));
        let _ = writer.send(Outgoing::Packet(GamePacket::Shapes(shapes.to_vec()).encode()));
        bench.systems_sent = Some(revision);
    }
    for frame in profiler.shared_since(bench.next_frame) {
        bench.next_frame = frame.index + 1;
        bench.frames += 1;
        let _ = writer.send(Outgoing::Frame(frame.clone()));
    }
}

/// Every camera, active ones first: name, order, kind, target and size.
///
/// Bevy gives each active camera with its own target a full set of frame
/// textures (`main_texture_a`/`b`, `view_depth`, the prepass and G-buffer
/// ones), and an editor runs several cameras besides the viewport's: overlays,
/// previews, thumbnail captures. The memory report shows nine sets on the
/// Bistro; this says whose they are.
fn camera_list(world: &mut World) -> String {
    use bevy::camera::RenderTarget;
    use std::fmt::Write as _;
    let mut cameras = world.query::<(
        Entity,
        &Camera,
        Option<&RenderTarget>,
        Option<&Name>,
        Has<Camera3d>,
        Has<Camera2d>,
        Option<&ChildOf>,
    )>();
    let mut rows: Vec<(bool, String)> = Vec::new();
    for (entity, camera, target, name, is_3d, is_2d, parent) in cameras.iter(world) {
        let kind = if is_3d { "3d" } else if is_2d { "2d" } else { "other" };
        let target = match target {
            Some(RenderTarget::Window(_)) | None => "window".to_string(),
            Some(RenderTarget::Image(image)) => format!("image {:?}", image.handle.id()),
            Some(RenderTarget::TextureView(_)) => "texture view".to_string(),
            Some(RenderTarget::None { .. }) => "none".to_string(),
        };
        let size = camera
            .physical_target_size()
            .map_or_else(|| "?".to_string(), |s| format!("{}x{}", s.x, s.y));
        let name = name.map_or_else(|| format!("{entity}"), |n| n.as_str().to_string());
        let parent = parent
            .and_then(|p| world.get::<Name>(p.parent()))
            .map_or_else(String::new, |n| format!(" (under {n})"));
        rows.push((
            camera.is_active,
            format!(
                "{:<8} order {:>4}  {kind:<5} {size:>10}  {target}  {name}{parent}",
                if camera.is_active { "active" } else { "inactive" },
                camera.order
            ),
        ));
    }
    rows.sort_by_key(|(active, _)| !*active);
    let active = rows.iter().filter(|(a, _)| *a).count();
    let mut out = String::new();
    let _ = writeln!(out, "{} cameras, {active} active", rows.len());
    for (_, row) in rows {
        let _ = writeln!(out, "{row}");
    }
    out
}

fn screenshot(world: &mut World, dir: &Path, name: &str) {
    world.spawn(Screenshot::primary_window()).observe(save_to_disk(dir.join(name)));
}

/// Hold the window where the bench put it: off-screen, at its fixed size,
/// uncapped. The splash maximizes the window on the way into a project, a
/// saved layout may move it, and the project's window settings set vsync;
/// each is undone here. Every field is compared before it is written, so a
/// window that is already right is not marked changed (which would wake
/// everything that reacts to the window, every frame, in the frames being
/// measured).
fn keep_window_out_of_sight(mut windows: Query<&mut Window, With<PrimaryWindow>>) {
    let Ok(mut window) = windows.single_mut() else { return };
    let at = WindowPosition::At(IVec2::new(OFFSCREEN.0, OFFSCREEN.1));
    if window.position != at {
        window.position = at;
    }
    if window.mode != WindowMode::Windowed {
        window.mode = WindowMode::Windowed;
    }
    if (window.resolution.physical_width(), window.resolution.physical_height()) != SIZE {
        window.set_maximized(false);
        window.resolution.set_physical_resolution(SIZE.0, SIZE.1);
    }
    if window.present_mode != PresentMode::AutoNoVsync {
        window.present_mode = PresentMode::AutoNoVsync;
    }
    if !window.skip_taskbar {
        window.skip_taskbar = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scenario_reads_its_steps_and_their_changes() {
        let steps = parse_scenario(
            r#"
            settle = 2
            [[step]]
            name = "baseline"
            [[step]]
            name = "SSIL off!"
            seconds = 4
            set = [{ entity = "world_environment", component = "SsilSettings", field = "enabled", value = false },
                   { entity = "camera_3d", component = "Transform", field = "translation", value = [1, 2, 3.5] }]
            [[step]]
            despawn = ["world_environment"]
            "#,
            10.0,
        )
        .unwrap();
        assert_eq!(steps.len(), 3);
        assert_eq!((steps[0].settle, steps[0].seconds), (2.0, 10.0));
        assert_eq!(steps[1].seconds, 4.0);
        assert_eq!(steps[1].set[0].value, PropertyValue::Bool(false));
        assert_eq!(steps[1].set[1].value, PropertyValue::Vec3([1.0, 2.0, 3.5]));
        assert_eq!(steps[2].name, "step 3");
        assert_eq!(steps[2].despawn, vec!["world_environment".to_string()]);
        assert_eq!(slug(&steps[1].name), "ssil-off");
    }

    /// A step reaches into a nested section, as `ssao.enabled` does, of a
    /// component holding arrays (the fog colours), which Bevy cannot
    /// `reflect_clone`: the first real scenario's SSAO steps failed on it.
    #[test]
    fn a_step_sets_a_field_inside_a_section() {
        use renzora_world_api::WorldEnvironment;
        let mut app = App::new();
        app.register_type::<WorldEnvironment>();
        let entity = app.world_mut().spawn((Name::new("world_environment"), WorldEnvironment::default())).id();
        let step = Step {
            name: "ssao off".into(),
            set: vec![Set {
                entity: "world_environment".into(),
                component: "WorldEnvironment".into(),
                field: "ssao.enabled".into(),
                value: PropertyValue::Bool(false),
            }],
            despawn: Vec::new(),
            settle: 0.0,
            seconds: 0.0,
        };
        let missed = apply_changes(app.world_mut(), &step);
        assert!(missed.is_empty(), "{missed:?}");
        assert!(!app.world().get::<WorldEnvironment>(entity).unwrap().ssao.enabled);
    }

    #[test]
    fn a_scenario_without_steps_or_with_a_bad_set_is_refused() {
        assert!(parse_scenario("settle = 1", 5.0).is_err());
        assert!(parse_scenario("[[step]]\nset = [{ entity = \"a\" }]", 5.0).is_err());
    }
}
