//! The bench run: the engine profiling itself with nobody watching.
//!
//! `renzora --project <dir> --bench <out>` boots the editor (or, without the
//! editor image, the game) as usual, waits for the project to load and settle,
//! records a profile for a fixed time, writes it and a screenshot at either
//! end into `<out>`, and exits. `cargo renzora bench` drives it and reads the
//! result; see `docs/r1-alpha8/editor-dev/bench.md`.
//!
//! Here, in the contract, because two crates act on it that do not depend on
//! each other: `renzora_runtime` creates the window, which has to be placed
//! out of sight before it first appears, and `renzora_profiler` does the
//! recording.
//!
//! # Why the window is off-screen and not hidden
//!
//! A window created with `visible: false` still renders and can still be
//! screenshotted, but on Windows it measured about a quarter slower than a
//! shown one (445 to 455 fps against 590 on a trivial scene): presenting to a
//! window the compositor is not showing costs about half a millisecond more a
//! frame. A bench that reports frame times has to present the way a real
//! window does, so the bench window is an ordinary shown window placed beyond
//! every monitor ([`OFFSCREEN`]) and left out of the taskbar, which rendered at
//! full speed. Measured with `renzora_profiler`'s `hidden_window` example.

use std::path::PathBuf;
use std::sync::OnceLock;

/// Where the bench window sits: far beyond any monitor arrangement.
pub const OFFSCREEN: (i32, i32) = (-20_000, -20_000);

/// The bench window's size in physical pixels, fixed so that runs on one
/// machine compare whatever the monitor or a saved layout would choose.
pub const SIZE: (u32, u32) = (1920, 1080);

/// What a bench run was asked to do, from the command line.
#[derive(Clone, Debug, PartialEq)]
pub struct BenchArgs {
    /// Where the capture, the screenshots and the run's notes are written.
    pub out: PathBuf,
    /// How long to record, once settled.
    pub seconds: f32,
    /// How long to wait after the project has loaded before recording, so
    /// shader compilation, asset streaming and first-frame layout are over.
    pub settle: f32,
    /// Steps to work through, each changing the scene and recording on its
    /// own (`--bench-scenario <file.toml>`). See `renzora_profiler::bench`.
    pub scenario: Option<PathBuf>,
}

impl BenchArgs {
    /// The bench run this process was started for, if any. Read once.
    ///
    /// `--bench <out>` turns it on; `--bench-seconds <s>` (default 10),
    /// `--bench-settle <s>` (default 5) and `--bench-scenario <file>` tune it.
    pub fn get() -> Option<&'static BenchArgs> {
        static ARGS: OnceLock<Option<BenchArgs>> = OnceLock::new();
        ARGS.get_or_init(|| Self::parse(&std::env::args().collect::<Vec<_>>())).as_ref()
    }

    /// Whether this process is a bench run.
    pub fn active() -> bool {
        Self::get().is_some()
    }

    fn parse(args: &[String]) -> Option<BenchArgs> {
        let value = |flag: &str| {
            args.iter()
                .position(|a| a == flag)
                .and_then(|i| args.get(i + 1))
                .filter(|v| !v.starts_with("--"))
        };
        let number = |flag: &str, default: f32| {
            value(flag).and_then(|v| v.parse::<f32>().ok()).filter(|v| *v > 0.0).unwrap_or(default)
        };
        Some(BenchArgs {
            out: PathBuf::from(value("--bench")?),
            seconds: number("--bench-seconds", 10.0),
            settle: number("--bench-settle", 5.0),
            scenario: value("--bench-scenario").map(PathBuf::from),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn off_without_the_flag_or_its_folder() {
        assert_eq!(BenchArgs::parse(&args(&["renzora", "--project", "x"])), None);
        assert_eq!(BenchArgs::parse(&args(&["renzora", "--bench"])), None);
        assert_eq!(BenchArgs::parse(&args(&["renzora", "--bench", "--project", "x"])), None);
    }

    #[test]
    fn reads_the_folder_and_the_timings() {
        let a = BenchArgs::parse(&args(&["renzora", "--bench", "out", "--bench-seconds", "3", "--bench-settle", "1.5"]))
            .unwrap();
        assert_eq!((a.out, a.seconds, a.settle), (PathBuf::from("out"), 3.0, 1.5));
        let a = BenchArgs::parse(&args(&["renzora", "--bench", "out", "--bench-seconds", "nope"])).unwrap();
        assert_eq!((a.seconds, a.settle), (10.0, 5.0));
    }
}
