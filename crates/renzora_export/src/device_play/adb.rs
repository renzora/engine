//! Talking to connected Android devices through `adb`, and finding the Android
//! tools on this machine.

use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use renzora_project_api::PlayDevice;

use super::STOPPED;

/// The Android SDK folder: where the environment says, else where Android Studio
/// puts it.
pub fn sdk_root() -> Option<PathBuf> {
    let named = ["ANDROID_HOME", "ANDROID_SDK_ROOT"].into_iter().filter_map(std::env::var_os).map(PathBuf::from);
    let usual = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Android").join("Sdk"))
    } else {
        std::env::var_os("HOME").map(|h| {
            let home = PathBuf::from(h);
            if cfg!(target_os = "macos") {
                home.join("Library/Android/sdk")
            } else {
                home.join("Android/Sdk")
            }
        })
    };
    named.chain(usual).find(|d| d.is_dir())
}

/// The `adb` to use. The one on `PATH` first: adb restarts its background server
/// when asked by a different version, which would cut off whatever other tool
/// the user has talking to the phone.
fn find() -> Option<PathBuf> {
    let exe = if cfg!(windows) { "adb.exe" } else { "adb" };
    let on_path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&on_path)
        .map(|d| d.join(exe))
        .chain(sdk_root().map(|d| d.join("platform-tools").join(exe)))
        .find(|p| p.is_file())
}

/// Look for connected devices. `Err` is what to tell the user when there is
/// nothing to look with.
pub fn devices() -> Result<Vec<PlayDevice>, String> {
    let adb = find().ok_or(
        "Playing on a phone needs Google's adb tool. Install the Android SDK Platform-Tools \
         (Android Studio includes them), then try again.",
    )?;
    let mut cmd = Command::new(adb);
    cmd.args(["devices", "-l"]);
    // The first call also starts adb's server, which takes a few seconds.
    let out = run(cmd, Duration::from_secs(20), &AtomicBool::new(false))?;
    Ok(parse_devices(&out))
}

/// Read `adb devices -l`: one `<serial> <state> key:value...` line per device,
/// under a heading and, when the server was not running yet, lines about it
/// starting (each beginning with `*`).
fn parse_devices(text: &str) -> Vec<PlayDevice> {
    text.lines()
        .filter(|l| !l.starts_with('*') && !l.starts_with("List of devices"))
        .filter_map(|line| {
            let (id, rest) = line.split_once(char::is_whitespace)?;
            let rest = rest.trim();
            let state = rest.split_whitespace().next()?;
            let name = rest
                .split_whitespace()
                .find_map(|w| w.strip_prefix("model:"))
                .map(|m| m.replace('_', " "))
                // An unauthorized phone does not say what it is.
                .unwrap_or_else(|| "Android device".to_string());
            let problem = match state {
                "device" => None,
                "unauthorized" => Some(
                    "This device has not allowed USB debugging from this computer. Unlock it, \
                     accept the prompt on its screen, then try again."
                        .to_string(),
                ),
                "offline" | "connecting" | "authorizing" => {
                    Some("This device is not answering yet. Unplug it, plug it back in, then try again.".to_string())
                }
                // "no permissions (missing udev rules? ...); see [url]"
                "no" => Some(format!("This computer is not allowed to use the device: {rest}")),
                other => Some(format!("This device can't run a game right now (it is in \"{other}\" mode).")),
            };
            Some(PlayDevice { id: id.to_string(), name, problem })
        })
        .collect()
}

/// One device, for the length of a job.
pub struct Device<'a> {
    adb: PathBuf,
    id: String,
    cancel: &'a AtomicBool,
}

impl<'a> Device<'a> {
    pub fn open(id: &str, cancel: &'a AtomicBool) -> Result<Self, String> {
        let adb = find().ok_or("adb was not found")?;
        Ok(Self { adb, id: id.to_string(), cancel })
    }

    pub fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(&self.adb);
        cmd.arg("-s").arg(&self.id).args(args);
        cmd
    }

    /// Run a command on the device's shell. `Err` when it fails there, or when
    /// the device is gone.
    pub fn shell(&self, command: &str) -> Result<String, String> {
        run(self.command(&["shell", command]), Duration::from_secs(60), self.cancel)
    }

    /// Run an adb command that moves a whole game across, which can take
    /// minutes on a slow cable.
    pub fn transfer(&self, args: &[&str]) -> Result<String, String> {
        run(self.command(args), Duration::from_secs(20 * 60), self.cancel)
    }

    /// End the app, even after the job was cancelled, which is when it is
    /// usually asked for.
    pub fn force_stop(&self, package: &str) {
        let cmd = self.command(&["shell", "am", "force-stop", package]);
        let _ = run(cmd, Duration::from_secs(10), &AtomicBool::new(false));
    }
}

/// Run `cmd` to its end, or kill it when `cancel` is set or `limit` passes.
/// Returns its output; on failure, what it printed, which is where adb says why.
fn run(mut cmd: Command, limit: Duration, cancel: &AtomicBool) -> Result<String, String> {
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    renzora_native_build::hide_console(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| format!("could not run adb: {e}"))?;

    // Read on threads of their own: a full pipe blocks the child, and the wait
    // below has to keep looking at `cancel`. Sent rather than joined, because
    // the first adb call leaves a server running that inherits these pipes, and
    // a read of one would then never reach its end.
    let (tx, rx) = std::sync::mpsc::channel::<(bool, Vec<u8>)>();
    let pump = |is_err: bool, stream: Option<Box<dyn Read + Send>>| {
        let tx = tx.clone();
        let Some(mut stream) = stream else { return };
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = stream.read(&mut buf) {
                if n == 0 || tx.send((is_err, buf[..n].to_vec())).is_err() {
                    break;
                }
            }
        });
    };
    pump(false, child.stdout.take().map(|s| Box::new(s) as _));
    pump(true, child.stderr.take().map(|s| Box::new(s) as _));
    drop(tx);

    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(e) => return Err(format!("could not wait for adb: {e}")),
        }
        let stopped = cancel.load(Ordering::Relaxed);
        if stopped || started.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            return Err(if stopped { STOPPED.to_string() } else { "the device stopped answering".to_string() });
        }
        std::thread::sleep(Duration::from_millis(30));
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    while let Ok((is_err, bytes)) = rx.recv_timeout(Duration::from_millis(300)) {
        if is_err { &mut err } else { &mut out }.extend(bytes);
    }
    let out = String::from_utf8_lossy(&out).into_owned();
    if status.success() {
        return Ok(out);
    }
    let err = String::from_utf8_lossy(&err);
    Err(format!("{}\n{}", err.trim(), out.trim()).trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_device_list() {
        let text = "* daemon not running; starting now at tcp:5037\n\
                    * daemon started successfully\n\
                    List of devices attached\n\
                    35051JEHN10129         device product:lynx model:Pixel_7a device:lynx transport_id:2\n\
                    R58M123                unauthorized transport_id:3\n\
                    emulator-5554          offline transport_id:4\n\
                    \n";
        let found = parse_devices(text);
        assert_eq!(found.len(), 3);
        assert_eq!((found[0].id.as_str(), found[0].name.as_str()), ("35051JEHN10129", "Pixel 7a"));
        assert_eq!(found[0].problem, None);
        assert_eq!(found[1].name, "Android device");
        assert!(found[1].problem.as_ref().is_some_and(|p| p.contains("USB debugging")));
        assert!(found[2].problem.is_some());
    }

    #[test]
    fn no_devices_is_an_empty_list() {
        assert!(parse_devices("List of devices attached\r\n\r\n").is_empty());
    }

    #[test]
    fn a_device_linux_may_not_open_says_so() {
        let found = parse_devices("0123456789 no permissions (missing udev rules?); see [http://x] usb:1-2\n");
        assert!(found[0].problem.as_ref().is_some_and(|p| p.contains("udev")));
    }
}
