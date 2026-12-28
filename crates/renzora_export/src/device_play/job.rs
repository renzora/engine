//! One run of the project on a device, start to finish, on a thread of its own:
//! build, install, copy the project across, start it, and follow its log until
//! it closes.

use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use renzora_log_api::{console_error, console_info, console_log, console_success, console_warn, LogLevel};
use renzora_native_plugin::InstalledNativePlugin;
use sha2::{Digest, Sha256};

use super::adb::Device;
use super::{app, Msg, Step, CATEGORY, STOPPED};

/// The app Play installs, and the activity in it (see `templates/android`, the
/// `play` flavour).
const PACKAGE: &str = "com.renzora.runtime.play";
const ACTIVITY: &str = "com.renzora.runtime.play/com.renzora.runtime.MainActivity";
/// Where a file is left on the device for the app's own user to pick up.
const DROP: &str = "/data/local/tmp/renzora-play.rpak";

/// What to run, read from the editor when Play was pressed.
pub struct Job {
    pub device_id: String,
    pub device_name: String,
    pub project: renzora_project_api::CurrentProject,
    pub plugins: Vec<InstalledNativePlugin>,
}

/// Run `job`, reporting to `tx`. The caller sends the final message.
pub fn run(job: &Job, tx: &mpsc::Sender<Msg>, cancel: &Arc<AtomicBool>) -> Result<(), String> {
    let mut status = |text: String| {
        let _ = tx.send(Msg::Status(text));
    };
    let step = |step: Step| {
        let _ = tx.send(Msg::Step(step));
    };
    let device = Device::open(&job.device_id, cancel)?;

    // Everything the device can refuse over, before minutes of compiling.
    let abi = device.shell("getprop ro.product.cpu.abi")?;
    let arch = app::arch_for(abi.trim())
        .ok_or_else(|| format!("{} has a 32-bit processor ({}), which games are not built for", job.device_name, abi.trim()))?;
    let api = device.shell("getprop ro.build.version.sdk")?;
    if api.trim().parse::<u32>().is_ok_and(|v| v < app::MIN_API) {
        return Err(format!("{} runs a version of Android before 11, the oldest a game runs on", job.device_name));
    }

    let engine_dir = crate::build::resolve_engine_source().ok_or(
        "A game for a phone is compiled from the engine's source, and there is none here. Download it \
         in Export, under Packaging, then try again.",
    )?;
    let work = engine_dir.join("target").join("android-play");
    std::fs::create_dir_all(&work).map_err(|e| format!("create {}: {e}", work.display()))?;

    step(Step::Build);
    let shell = app::shell(&engine_dir, cancel, &mut status)?;
    let contents = app::Contents {
        engine_dir,
        project_dir: job.project.path.clone(),
        plugins: job.plugins.iter().map(|p| p.id.clone()).collect(),
    };
    let lib = app::compile(&contents, arch, cancel, &mut status, &mut |n| console_warn(CATEGORY, n))?;

    step(Step::Pack);
    status("Packing the project".into());
    let project = pack(job, arch)?;
    let project_stamp = super::hex(&Sha256::digest(&project));
    let app_stamp = app::stamp(&shell, &lib)?;
    stop_if(cancel)?;

    // The old game first: Android does not mind its files being replaced under
    // it, but it would be reading half of each.
    step(Step::Install);
    device.force_stop(PACKAGE);
    if read_stamp(&device, "app") != app_stamp {
        status(format!("Installing on {}", job.device_name));
        let apk = work.join("play.apk");
        app::package(&shell, &lib, arch, &apk)?;
        stop_if(cancel)?;
        let installed = device.transfer(&["install", "-r", "-t", &apk.to_string_lossy()]);
        // The size of the engine, and on the phone now.
        let _ = std::fs::remove_file(&apk);
        installed.map_err(|e| install_problem(&e, &job.device_name))?;
        write_stamp(&device, "app", &app_stamp)?;
    }
    if read_stamp(&device, "project") != project_stamp {
        status(format!("Copying the project to {}", job.device_name));
        send_project(&device, &work, &project, &project_stamp)?;
    }
    drop(project);

    step(Step::Start);
    status(format!("Starting on {}", job.device_name));
    let _ = device.shell("input keyevent KEYCODE_WAKEUP");
    let locked = device
        .shell("dumpsys window")
        .is_ok_and(|s| s.contains("isKeyguardShowing=true") || s.contains("mDreamingLockscreen=true"));
    if locked {
        let _ = tx.send(Msg::Notice(format!("Unlock {} to see the game", job.device_name)));
        // Shows the PIN prompt, or opens a phone that has none.
        let _ = device.shell("wm dismiss-keyguard");
    }
    let started = device.shell(&format!("am start -n {ACTIVITY}"))?;
    if started.contains("Error") {
        return Err(format!("{} would not start the game: {}", job.device_name, started.trim()));
    }
    let pid = wait_for_start(&device, &job.device_name)?;
    console_success(CATEGORY, format!("Playing on {}", job.device_name));
    step(Step::Playing);
    status(format!("Playing on {}", job.device_name));

    let followed = follow(&device, &pid);
    if cancel.load(Ordering::Relaxed) {
        return Err(STOPPED.into());
    }
    followed?;
    if let Some(report) = crash_report(&device, &pid) {
        console_error(CATEGORY, report);
        return Err(format!("The game crashed on {}", job.device_name));
    }
    console_info(CATEGORY, format!("The game closed on {}", job.device_name));
    Ok(())
}

/// End the game after a Stop.
pub fn stop_game(device_id: &str) {
    if let Ok(device) = Device::open(device_id, &AtomicBool::new(false)) {
        device.force_stop(PACKAGE);
    }
}

fn stop_if(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        return Err(STOPPED.into());
    }
    Ok(())
}

/// The project as one archive, the way an export packs it.
fn pack(job: &Job, arch: &app::Arch) -> Result<Vec<u8>, String> {
    let root = &job.project.path;
    let (tx, rx) = mpsc::channel();
    if job.project.config.rendering.virtual_geometry {
        crate::overlay::ensure_virtual_geometry(root, &tx);
    }
    let mut packer = renzora_rpak::pack_project_with_progress(root, None, |_| {})
        .map_err(|e| format!("could not pack the project: {e}"))?;
    packer.strip_for_runtime();

    let (files, notes) =
        crate::overlay::stage_plugins(&job.plugins, root, arch.platform, true, &Default::default())?;
    for note in notes {
        console_info(CATEGORY, note);
    }
    let (archived, loose): (Vec<_>, Vec<_>) = files.into_iter().partition(|(_, f)| f.in_archive);
    for (id, file) in loose {
        // An app has no folder beside it to put them in.
        console_warn(CATEGORY, format!("{id} ships {} beside the game, which a phone has no place for", file.path));
    }
    crate::overlay::pack_plugin_files(&mut packer, &archived, &tx);
    crate::overlay::textures_for_phones(&mut packer, &tx);
    drop(tx);
    for message in rx {
        if let crate::overlay::ExportMsg::Progress(text) = message {
            if let Some(warning) = text.strip_prefix("WARN: ") {
                console_warn(CATEGORY, warning);
            }
        }
    }
    // The fastest compression: it crosses a cable once, and Play is waiting.
    packer.finish(1).map_err(|e| format!("could not pack the project: {e}"))
}

/// Put the project in the app's own folder, where the game looks for it first.
///
/// By way of a public folder, since only the app's user may write to its own;
/// `run-as` becomes that user, and works because the shell is a debug build.
fn send_project(device: &Device, work: &Path, project: &[u8], stamp: &str) -> Result<(), String> {
    let local = work.join("project.rpak");
    std::fs::write(&local, project).map_err(|e| format!("write {}: {e}", local.display()))?;
    // Before the copy, so one cut short is not taken for a finished one later.
    write_stamp(device, "project", "")?;
    let sent = device
        .transfer(&["push", &local.to_string_lossy(), DROP])
        .and_then(|_| device.transfer(&["shell", &format!("run-as {PACKAGE} cp {DROP} files/game.rpak")]));
    let _ = std::fs::remove_file(&local);
    let _ = device.shell(&format!("rm -f {DROP}"));
    sent.map_err(|e| format!("could not copy the project to the device: {e}"))?;
    write_stamp(device, "project", stamp)
}

/// What the device last recorded for `what` ("app" or "project"). Empty when the
/// app is not installed: its files go with it, which is what makes this
/// trustworthy.
fn read_stamp(device: &Device, what: &str) -> String {
    device
        .shell(&format!("run-as {PACKAGE} cat files/{what}.stamp"))
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

fn write_stamp(device: &Device, what: &str, stamp: &str) -> Result<(), String> {
    device
        .shell(&format!("run-as {PACKAGE} sh -c 'mkdir -p files && echo {stamp} > files/{what}.stamp'"))
        .map(drop)
        .map_err(|e| format!("could not write to the app's folder on the device: {e}"))
}

/// adb's answer to a refused install, in words someone can act on.
fn install_problem(error: &str, device: &str) -> String {
    let known = [
        (
            "INSTALL_FAILED_UPDATE_INCOMPATIBLE",
            "Renzora Play was put on it by another computer. Uninstall Renzora Play from the device, then try again",
        ),
        ("INSTALL_FAILED_INSUFFICIENT_STORAGE", "it is out of storage"),
        ("INSTALL_FAILED_USER_RESTRICTED", "the install was turned down on its screen"),
    ];
    let why = known.iter().find(|(code, _)| error.contains(code)).map_or(error.trim(), |(_, why)| why);
    format!("Could not install the game on {device}: {why}")
}

/// Wait for the game's process and return its id.
fn wait_for_start(device: &Device, name: &str) -> Result<String, String> {
    for _ in 0..40 {
        if let Some(pid) = process_id(device)? {
            return Ok(pid);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Err(format!("The game did not start on {name}"))
}

/// The game's process id, `None` when it is not running. `Err` when the device
/// is gone, which `pidof` failing would otherwise look the same as.
fn process_id(device: &Device) -> Result<Option<String>, String> {
    let out = device.shell(&format!("pidof {PACKAGE} || true"))?;
    Ok(out.split_whitespace().next().map(str::to_string))
}

/// Copy the game's log to the Console until the game closes.
fn follow(device: &Device, pid: &str) -> Result<(), String> {
    // `--pid` replays what the process logged before this attached, so nothing
    // from the first moments is missed.
    let mut cmd = device.command(&["logcat", "-v", "brief", &format!("--pid={pid}")]);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    renzora_native_build::hide_console(&mut cmd);
    let mut logcat = cmd.spawn().map_err(|e| format!("could not run adb: {e}"))?;
    renzora_platform_api::child_process::tie_to_editor(&logcat, "the phone's log");
    if let Some(stdout) = logcat.stdout.take() {
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::BufReader::new(stdout).split(b'\n') {
                let Ok(bytes) = line else { break };
                if let Some((level, category, message)) = read_log_line(&String::from_utf8_lossy(&bytes)) {
                    console_log(level, &category, message);
                }
            }
        });
    }
    let ended = loop {
        std::thread::sleep(Duration::from_millis(1000));
        match process_id(device) {
            Ok(Some(now)) if now == pid => {}
            Ok(_) => break Ok(()),
            Err(e) if e == STOPPED => break Err(e),
            Err(e) => break Err(format!("Lost the device: {e}")),
        }
    };
    // The game's last lines, a panic among them, are still on their way.
    std::thread::sleep(Duration::from_millis(500));
    let _ = logcat.kill();
    let _ = logcat.wait();
    ended
}

/// One `logcat -v brief` line (`I/tag( 1234): message`) as a Console line, or
/// `None` when it is not the game speaking: a phone's graphics driver and
/// Android's own libraries log into the same process, by the hundred.
fn read_log_line(line: &str) -> Option<(LogLevel, String, String)> {
    let (head, message) = line.split_once("): ")?;
    let (_, tag) = head.split_once('/')?;
    // The process id is after the last bracket; a tag may hold one of its own.
    match tag.rsplit_once('(')?.0.trim() {
        // What the game prints. The engine's log is in there too, and also under
        // tags naming the place that wrote each line, which are left out: one
        // copy is enough, and this one reads like the log of a game run here.
        "RustStdoutStderr" => renzora_platform_api::child_process::read_game_line(message, CATEGORY),
        // A crash in the app's Java half.
        "AndroidRuntime" => Some((LogLevel::Error, CATEGORY.to_string(), message.trim_end().to_string())),
        _ => None,
    }
}

/// Android's own report of the process crashing, if it did.
fn crash_report(device: &Device, pid: &str) -> Option<String> {
    let log = device.shell("logcat -b crash -d -v raw -t 200").ok()?;
    crash_of(&log, pid)
}

/// The part of the crash log about process `pid`, cut to its first lines.
fn crash_of(log: &str, pid: &str) -> Option<String> {
    let lines: Vec<&str> = log.lines().collect();
    let at = lines.iter().rposition(|l| {
        l.contains(&format!("pid: {pid},")) || l.trim_end().ends_with(&format!("PID: {pid}"))
    })?;
    let report: Vec<&str> = lines[at..].iter().take(30).map(|l| l.trim_end()).collect();
    Some(report.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_games_lines_are_kept_and_the_phones_are_not() {
        let printed = "I/RustStdoutStderr(12345): 2026-12-27T23:13:07.8Z  WARN renzora_audio: no ears\r";
        assert_eq!(read_log_line(printed), Some((LogLevel::Warning, CATEGORY.into(), "renzora_audio: no ears".into())));
        // The same line again, as Android's own log has it.
        assert_eq!(read_log_line("W/event crates/renzora_audio/src/lib.rs:12(12345): no ears"), None);
        assert_eq!(read_log_line("I/mali_gralloc(12345): allocated"), None);
        assert_eq!(read_log_line("--------- beginning of main"), None);
    }

    #[test]
    fn textures_are_packed_in_a_format_phones_read() {
        let params = renzora_rmip::bake::BakeParams::default();
        let desktop = renzora_rmip::bake::bake_rgba8(&[200u8; 64 * 64 * 4], 64, 64, params).unwrap();
        let mut packer = renzora_rpak::RpakPacker::new();
        packer.add_file("wall.rmip", desktop);
        packer.add_file("cut.rmip", b"RMIP".to_vec());
        let (tx, rx) = mpsc::channel();
        crate::overlay::textures_for_phones(&mut packer, &tx);
        let code = u32::from_le_bytes(packer.get("wall.rmip").unwrap()[20..24].try_into().unwrap());
        assert_eq!(renzora_rmip::RmipFormat::from_code(code), Some(renzora_rmip::RmipFormat::Astc4x4RgbaUnormSrgb));
        // A damaged file is reported and left alone, and does not stop the rest.
        assert_eq!(packer.get("cut.rmip"), Some(b"RMIP".as_slice()));
        assert_eq!(rx.try_iter().count(), 1);
    }

    #[test]
    fn a_scripts_console_line_keeps_its_category_and_level() {
        let echoed = renzora_log_api::encode_echo(LogLevel::Warning, "Shop", "sold out");
        let line = format!("I/RustStdoutStderr( 1234): {echoed}");
        assert_eq!(read_log_line(&line), Some((LogLevel::Warning, "Shop".into(), "sold out".into())));
    }

    #[test]
    fn a_panic_is_an_error() {
        let line = "I/RustStdoutStderr( 1234): thread 'main' (5) panicked at src/lib.rs:1:1:";
        assert_eq!(read_log_line(line).map(|l| l.0), Some(LogLevel::Error));
    }

    #[test]
    fn a_crash_report_is_the_right_processs_newest() {
        let log = "pid: 7, tid: 8, name: old\nsignal 6\npid: 42, tid: 50, name: main\nsignal 11 (SIGSEGV)\n";
        assert_eq!(crash_of(log, "42").as_deref(), Some("pid: 42, tid: 50, name: main\nsignal 11 (SIGSEGV)"));
        assert_eq!(crash_of(log, "4"), None);
    }

    /// The whole job against a real phone, stopped a while after the game is up:
    ///
    /// ```text
    /// RENZORA_TEST_DEVICE=<serial> RENZORA_TEST_PROJECT=<folder> \
    ///   cargo test --profile dist -p renzora_export --lib -- --ignored --nocapture plays_on_a_device
    /// ```
    #[test]
    #[ignore = "needs a connected Android device"]
    fn plays_on_a_device() {
        let device_id = std::env::var("RENZORA_TEST_DEVICE").expect("RENZORA_TEST_DEVICE");
        let path = std::path::PathBuf::from(std::env::var("RENZORA_TEST_PROJECT").expect("RENZORA_TEST_PROJECT"));
        let config = std::fs::read_to_string(path.join("project.toml")).expect("project.toml");
        let project = renzora_project_api::CurrentProject { path, config: toml::from_str(&config).expect("project.toml") };
        renzora_log_api::enable_console_echo();
        // Ids of plugins to link in, whose folders are in `plugins/` beside this
        // test's executable.
        let plugins = std::env::var("RENZORA_TEST_PLUGINS").unwrap_or_default();
        let plugins = plugins
            .split(',')
            .filter(|id| !id.is_empty())
            .map(|id| InstalledNativePlugin {
                id: id.to_string(),
                scope: renzora_platform_api::NativePluginScope::Runtime,
                lib: Default::default(),
            })
            .collect();
        let job = Job { device_id: device_id.clone(), device_name: "the device".into(), project, plugins };
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let clock = std::time::Instant::now();
        let watcher = std::thread::spawn(move || {
            for message in rx {
                match message {
                    Msg::Status(text) => println!("[{:>5.1}s] {text}", clock.elapsed().as_secs_f32()),
                    Msg::Step(step) => {
                        if step == Step::Playing {
                            let stop = stop.clone();
                            std::thread::spawn(move || {
                                std::thread::sleep(Duration::from_secs(25));
                                stop.store(true, Ordering::Relaxed);
                            });
                        }
                    }
                    Msg::Notice(text) => println!("[notice] {text}"),
                    Msg::Finished(_) => {}
                }
            }
        });
        let result = run(&job, &tx, &cancel);
        stop_game(&device_id);
        drop(tx);
        let _ = watcher.join();
        assert_eq!(result, Err(STOPPED.to_string()));
    }

    #[test]
    fn a_refused_install_says_what_to_do() {
        let text = install_problem("Failure [INSTALL_FAILED_UPDATE_INCOMPATIBLE: x]", "Pixel 7a");
        assert!(text.contains("Uninstall Renzora Play"));
        assert!(install_problem("Failure [OTHER]", "Pixel 7a").contains("OTHER"));
    }
}
