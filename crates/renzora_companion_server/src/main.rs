//! `renzora-companion`: the editor's companion, with no engine in it.
//!
//! The editor hands slow work to its companion so its own frames stay smooth.
//! The first companion was a second copy of the engine (`renzora --companion`)
//! and held about a gigabyte of memory and a GPU device all the time, for work
//! that is almost all file, CPU and network. This one is a plain program: the
//! job queue, the project cache, the profiler and a small window, and nothing
//! else. See `docs/r1-alpha8/editor-dev/companion.md`.
//!
//! # Shape
//!
//! - **The link** ([`link`]) is the same protocol the engine's companion
//!   speaks (`renzora_companion_proto::protocol`), so the editor's side does
//!   not care which one it started. The hello lists the job kinds this one
//!   runs; the editor does every other kind itself.
//! - **One thread owns the state** ([`server`]): the editor's messages, the
//!   workers' reports, the watcher's changes, the games' beacons and streams,
//!   and the window's buttons all arrive on one channel and are handled in
//!   order, so nothing else ever writes to it.
//! - **Profiling** ([`games`], [`capture`], [`analysis`]): games announce
//!   themselves on the network; the one connected streams every frame's
//!   spans here, where they are kept, saved, and asked about by the editor's
//!   MCP tools.
//! - **Thumbnails that render** ([`render`]) go to a render worker: the
//!   engine, started headless when there is one to render and stopped when
//!   there are none left, so the engine's memory is held only while it works.
//! - **The window is a process of its own** ([`window`], [`ui`]): this same
//!   executable run with `--window`, started when the editor's spanner asks
//!   and gone when it is closed. A GL driver stays loaded until its process
//!   exits, so a window drawn in here left about 90 MB behind; drawn in a
//!   child, closing it gives all of that back.
//! - **Exits with the editor.** On Windows the editor's job object usually
//!   ends it first; everywhere, the link closing ends it, and the window
//!   follows when its pipe closes.

// No console window: the editor reads this process's output through pipes and
// shows it in its Console. The engine's own executable is built the same way.
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use std::sync::mpsc::channel;

mod analysis;
mod cache;
mod capture;
mod games;
mod jobs;
mod link;
mod log;
mod render;
mod sampling;
mod server;
mod symbols;
mod ui;
mod view;
mod window;
mod work;

fn main() {
    if std::env::args().any(|a| a == window::WINDOW_FLAG) {
        ui::main();
    }
    if let Some(code) = analyze_from_args() {
        std::process::exit(code);
    }
    let Some((port, token)) = link::args() else {
        log::error("started without --companion-port and --companion-token; exiting");
        std::process::exit(2);
    };
    // Thumbnails that render only when the render worker can be started:
    // otherwise the editor keeps rendering them itself.
    let renders: &[&str] = if render::RenderWorker::beside_this_executable().available() { render::KINDS } else { &[] };
    let kinds: Vec<String> =
        [work::KINDS, cache::KINDS, analysis::KINDS, renders].concat().into_iter().map(str::to_string).collect();
    let writer = match link::connect(port, &token, kinds) {
        Ok(stream) => stream,
        Err(e) => {
            log::error(format!("could not reach the editor on port {port}: {e}; exiting"));
            std::process::exit(3);
        }
    };
    let Ok(reader) = writer.try_clone() else {
        log::error("could not read from the editor; exiting");
        std::process::exit(4);
    };
    lower_priority();
    log::info(format!("connected to the editor on port {port}"));

    let (events, incoming) = channel();
    link::read_lines(reader, events.clone());
    games::listen(events.clone());
    server::run(incoming, events, writer, games::pairing_key());
}

/// `--analyze <capture> [--seconds <s>] [--limit <n>] [--out <file>]`: answer
/// about a saved capture as JSON, with no editor and no window, into `--out`
/// or else to stdout. `--compare <before.json> <after.json> [--out <file>]`
/// sets two such answers side by side. What `cargo renzora bench` runs.
/// `--out` is the dependable form: this is a GUI-subsystem program on Windows,
/// whose stdout exists only when its parent redirected it. `None` when not
/// asked, so the companion starts as usual; otherwise the exit code.
fn analyze_from_args() -> Option<i32> {
    let args: Vec<String> = std::env::args().collect();
    let value = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1));
    let write = |text: String| match value("--out") {
        Some(out) => match std::fs::write(out, text) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("cannot write {out}: {e}");
                1
            }
        },
        None => {
            print!("{text}");
            0
        }
    };
    // `--compare <before.json> <after.json>`: two `--analyze` answers, side
    // by side as text.
    if let Some(i) = args.iter().position(|a| a == "--compare") {
        let read = |path: Option<&String>| -> Result<serde_json::Value, String> {
            let path = path.ok_or("--compare needs two analysis files")?;
            let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))?;
            serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))
        };
        return Some(match (read(args.get(i + 1)), read(args.get(i + 2))) {
            (Ok(before), Ok(after)) => write(analysis::compare(&before, &after)),
            (Err(e), _) | (_, Err(e)) => {
                eprintln!("{e}");
                1
            }
        });
    }
    let path = value("--analyze")?;
    let seconds = value("--seconds").and_then(|v| v.parse().ok()).unwrap_or(0.0);
    let limit = value("--limit").and_then(|v| v.parse().ok()).unwrap_or(40);
    let capture = match capture::Capture::open(std::path::Path::new(path)) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("cannot read {path}: {e}");
            return Some(1);
        }
    };
    match analysis::offline(&capture, seconds, limit) {
        Ok(answer) => {
            // `--text <file>`: the few lines worth printing, beside the JSON.
            if let Some(text) = value("--text") {
                if let Err(e) = std::fs::write(text, analysis::headline(&answer)) {
                    eprintln!("cannot write {text}: {e}");
                }
            }
            Some(write(format!("{answer:#}\n")))
        }
        Err(e) => {
            eprintln!("{path}: {e}");
            Some(1)
        }
    }
}

/// Ask the OS to schedule the companion below the editor.
///
/// Moving work into another process does not give the machine more cores:
/// both processes share them. What it does buy is that the OS can be told
/// which one matters, so a heavy job here waits for the editor's frame rather
/// than competing with it. Best effort; failing leaves normal priority.
fn lower_priority() {
    #[cfg(target_os = "windows")]
    {
        const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentProcess() -> isize;
            fn SetPriorityClass(process: isize, class: u32) -> i32;
        }
        // SAFETY: the pseudo-handle for this process, and a documented class.
        let ok = unsafe { SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS) };
        if ok == 0 {
            log::warn("could not lower its priority");
        }
    }
    #[cfg(unix)]
    {
        unsafe extern "C" {
            fn setpriority(which: i32, who: u32, prio: i32) -> i32;
        }
        const PRIO_PROCESS: i32 = 0;
        // SAFETY: `who = 0` is this process; 10 is a plain "nice" step.
        unsafe { setpriority(PRIO_PROCESS, 0, 10) };
    }
}
