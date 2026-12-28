//! Play the open project on a connected Android device.
//!
//! The Play menu asks through [`PlayDevices`]; this answers. It looks for devices
//! while the menu is open, and runs a request as a background job ([`job`]):
//! compile the game with the project's scripts and plugins in it ([`app`]),
//! install it, copy the project across, start it, and send its log to the
//! Console until it closes or Stop is pressed.
//!
//! A phone cannot do what Play does on this computer, load each script and
//! plugin from a library beside the game, so they are compiled into the game the
//! way a lean export does it. That is why this lives with the exporter.
//!
//! Nothing here runs `adb` or a compiler on the main thread: either can take
//! seconds to minutes to answer.

mod adb;
mod app;
mod job;
mod progress;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use bevy::prelude::*;
use renzora_project_api::{CurrentProject, PlayDevice, PlayDevices};
use renzora_shell_api::{RenzoraShellExt, ShellStatusAlign, ShellStatusBar, ShellStatusItem, ShellStatusSegment, Toasts};

/// The Console category of everything the device and its build have to say.
const CATEGORY: &str = "Android";
/// The error a stopped job ends with, so it is not reported as a failure.
const STOPPED: &str = "stopped";
/// How often to look again while the menu is open, so a phone plugged in with
/// the menu on screen appears in it.
const LOOK_EVERY: Duration = Duration::from_secs(2);

pub(crate) fn register(app: &mut App) {
    app.init_resource::<PlayDevices>()
        .init_resource::<DevicePlay>()
        .add_systems(Update, drive.run_if(has_work))
        .add_systems(
            Update,
            progress::buttons.run_if(|state: Res<DevicePlay>| state.dialog.is_some()),
        );
    app.register_shell_status_item(ShellStatusItem {
        id: "device-play",
        align: ShellStatusAlign::Ready,
        order: 1,
        render: status_segments,
    });
}

/// How far a job has come, in the order it goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Step {
    Check,
    Build,
    Pack,
    Install,
    Start,
    Playing,
}

/// What a running job tells the editor.
enum Msg {
    /// It has come to this step.
    Step(Step),
    /// What it is doing now, in words.
    Status(String),
    /// Something the user has to do.
    Notice(String),
    Finished(Result<(), String>),
}

struct Running {
    rx: Mutex<mpsc::Receiver<Msg>>,
    cancel: Arc<AtomicBool>,
    status: String,
    step: Step,
    started: Instant,
}

type Found = Result<Vec<PlayDevice>, String>;

#[derive(Resource, Default)]
struct DevicePlay {
    running: Option<Running>,
    looking: Option<Mutex<mpsc::Receiver<Found>>>,
    looked_at: Option<Instant>,
    /// The dialog showing the build (see [`progress`]). Still set after the user
    /// has hidden it, so ask whether the entity is there.
    dialog: Option<Entity>,
}

fn has_work(devices: Res<PlayDevices>, state: Res<DevicePlay>) -> bool {
    devices.watching
        || devices.request.is_some()
        || devices.request_stop
        || state.running.is_some()
        || state.looking.is_some()
}

fn drive(world: &mut World) {
    look_for_devices(world);
    if world.resource::<PlayDevices>().request_stop {
        world.resource_mut::<PlayDevices>().request_stop = false;
        if let Some(running) = &mut world.resource_mut::<DevicePlay>().running {
            running.cancel.store(true, Ordering::Relaxed);
            running.status = "Stopping".into();
        }
    }
    hear_from_job(world);
    if world.resource::<PlayDevices>().request.is_some() {
        if let Some(id) = world.resource_mut::<PlayDevices>().request.take() {
            start(world, id);
        }
    }
}

fn look_for_devices(world: &mut World) {
    let mut state = world.resource_mut::<DevicePlay>();
    let answer = state.looking.as_ref().and_then(|rx| rx.lock().ok().map(|rx| rx.try_recv()));
    match answer {
        Some(Ok(found)) => {
            state.looking = None;
            state.looked_at = Some(Instant::now());
            let mut devices = world.resource_mut::<PlayDevices>();
            let (list, problem) = match found {
                Ok(list) => (list, None),
                Err(problem) => (Vec::new(), Some(problem)),
            };
            // Only on a change: the menu redraws its rows when this does.
            if !devices.checked || devices.devices != list || devices.setup_problem != problem {
                devices.checked = true;
                devices.devices = list;
                devices.setup_problem = problem;
            }
        }
        // The thread died without answering. Dropped, so the next look starts
        // afresh instead of waiting for it for ever.
        Some(Err(mpsc::TryRecvError::Disconnected)) => state.looking = None,
        _ => {}
    }

    let watching = world.resource::<PlayDevices>().watching;
    let mut state = world.resource_mut::<DevicePlay>();
    let due = state.looking.is_none() && state.looked_at.is_none_or(|at| at.elapsed() > LOOK_EVERY);
    if watching && due {
        let (tx, rx) = mpsc::channel();
        state.looking = Some(Mutex::new(rx));
        std::thread::spawn(move || {
            let _ = tx.send(adb::devices());
        });
    }
}

/// Take in everything the job has said since the last frame.
fn hear_from_job(world: &mut World) {
    loop {
        let Some(running) = &world.resource::<DevicePlay>().running else { return };
        let message = running.rx.lock().ok().map(|rx| rx.try_recv());
        let result = match message {
            Some(Ok(Msg::Step(step))) => {
                if let Some(running) = &mut world.resource_mut::<DevicePlay>().running {
                    running.step = step;
                }
                // The game is up: nothing left to wait for.
                if step == Step::Playing {
                    close_dialog(world);
                }
                continue;
            }
            Some(Ok(Msg::Status(text))) => {
                if let Some(running) = &mut world.resource_mut::<DevicePlay>().running {
                    // "Stopping" stays up while the job winds down.
                    if !running.cancel.load(Ordering::Relaxed) {
                        running.status = text;
                    }
                }
                continue;
            }
            Some(Ok(Msg::Notice(text))) => {
                toast(world, |t| t.info(text));
                continue;
            }
            Some(Ok(Msg::Finished(result))) => result,
            Some(Err(mpsc::TryRecvError::Empty)) => return,
            _ => Err("The job playing on the device ended unexpectedly".to_string()),
        };
        close_dialog(world);
        world.resource_mut::<DevicePlay>().running = None;
        world.resource_mut::<PlayDevices>().active = None;
        if let Err(problem) = result.or_else(|e| if e == STOPPED { Ok(()) } else { Err(e) }) {
            // The whole of it in the Console (a failed build ends in the
            // compiler's own errors), and its first line where it is seen.
            renzora_log_api::console_error(CATEGORY, problem.clone());
            let short = problem.lines().next().unwrap_or_default().trim_end_matches(':').to_string();
            let more = if problem.lines().count() > 1 { ". The Console has the details" } else { "" };
            toast(world, |t| t.error(format!("{short}{more}")));
        }
        return;
    }
}

fn start(world: &mut World, id: String) {
    if world.resource::<DevicePlay>().running.is_some() {
        return;
    }
    let Some(device) = world.resource::<PlayDevices>().devices.iter().find(|d| d.id == id).cloned() else {
        toast(world, |t| t.error("That device is no longer connected"));
        return;
    };
    if let Some(problem) = device.problem {
        toast(world, |t| t.warning(problem));
        return;
    }
    let Some(project) = world.get_resource::<CurrentProject>().cloned() else {
        toast(world, |t| t.error("Open a project first"));
        return;
    };
    // The game is packed from what is on disk, as Play's is.
    world.trigger(renzora_shell_api::SaveCurrentScene);

    let plugins = plugins_of(&project);
    let job = job::Job { device_id: device.id, device_name: device.name.clone(), project, plugins };
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    world.resource_mut::<DevicePlay>().running = Some(Running {
        rx: Mutex::new(rx),
        cancel: cancel.clone(),
        status: format!("Getting ready to play on {}", device.name),
        step: Step::Check,
        started: Instant::now(),
    });
    let dialog = progress::open(world, &device.name);
    world.resource_mut::<DevicePlay>().dialog = dialog;
    world.resource_mut::<PlayDevices>().active = Some(device.name);
    std::thread::spawn(move || {
        let result = job::run(&job, &tx, &cancel);
        if cancel.load(Ordering::Relaxed) {
            job::stop_game(&job.device_id);
        }
        let _ = tx.send(Msg::Finished(result));
    });
}

/// The runtime plugins this project's game needs: those its files mention, as an
/// export picks them, and all of its own, which Play here loads too even when
/// they add nothing a scene would name.
fn plugins_of(project: &CurrentProject) -> Vec<renzora_native_plugin::InstalledNativePlugin> {
    use crate::dialog::lifecycle::{needed_plugins, plugin_needle, runtime_plugins};
    let installed = runtime_plugins(Some(project), std::env::consts::DLL_EXTENSION);
    let needles: Vec<String> = installed.iter().map(|p| plugin_needle(&p.id)).collect();
    let scan = crate::capabilities::scan_project(&project.path, &needles);
    let needed = needed_plugins(&installed, scan.saw_scene.then_some(&scan));
    let own = renzora_platform_api::project_plugins_dir(&project.path);
    installed.into_iter().filter(|p| needed.contains(&p.id) || own.join(&p.id).is_dir()).collect()
}

fn toast(world: &mut World, say: impl FnOnce(&mut Toasts)) {
    if let Some(mut toasts) = world.get_resource_mut::<Toasts>() {
        say(&mut toasts);
    }
}

fn close_dialog(world: &mut World) {
    if let Some(dialog) = world.resource_mut::<DevicePlay>().dialog.take() {
        // Gone already when the user hid it.
        let _ = world.try_despawn(dialog);
    }
}

fn status_segments(world: &World) -> Vec<ShellStatusSegment> {
    let Some(state) = world.get_resource::<DevicePlay>() else { return Vec::new() };
    let Some(running) = &state.running else { return Vec::new() };
    // The dialog says the same and more while it is up.
    if state.dialog.is_some_and(|e| world.get_entity(e).is_ok()) {
        return Vec::new();
    }
    /// Amber while it is something to wait for, green once the game runs: the
    /// colours the script builds and Play use.
    const WORKING: [u8; 3] = [230, 170, 60];
    const PLAYING: [u8; 3] = [110, 200, 120];
    let playing = running.step == Step::Playing && !running.cancel.load(Ordering::Relaxed);
    let segment =
        ShellStatusSegment::new("device-mobile", running.status.clone(), if playing { PLAYING } else { WORKING });
    vec![if playing { segment } else { segment.bar(ShellStatusBar::Busy) }]
}

/// Bytes as lowercase hex.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
