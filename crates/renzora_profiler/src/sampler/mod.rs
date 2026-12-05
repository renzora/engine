//! The sampling profiler: where every thread is, 250 times a second, while a
//! profile records.
//!
//! Spans time systems; they cannot say which function inside a slow system
//! took the time, or what a thread does between systems (the executor, run
//! conditions, the window's event loop, presenting), and in the editor that
//! in-between was over a third of the main thread's CPU with nothing to show
//! for it. Samples fill both gaps. A thread that has not run since its last
//! sample is marked as waiting, and its stack is then the thing it is waiting
//! on: a lock, the GPU, the disk, a task pool with no work. That is what the
//! companion turns into "time inside this system spent waiting on that lock".
//!
//! # How (Windows)
//!
//! A thread of its own, `renzora sampler`, walks every thread of the process
//! each tick:
//!
//! - It reads the thread's CPU cycle count first. Unchanged since the last
//!   look means the thread has not run, so it is still blocked where it was:
//!   the previous stack is reused and the thread is not touched at all.
//!   Threads idle for long are looked at less often (see `windows::period`),
//!   so a process with a hundred mostly idle driver and pool threads costs
//!   little.
//! - A thread that ran is suspended just long enough to read its registers
//!   and copy its stack, then resumed, and the stack is unwound afterwards
//!   from the copy. Unwinding a stopped thread in place would need the
//!   process's function tables, whose lock the stopped thread may hold while
//!   it loads a library, and that would stop both threads for good. A copy
//!   needs nothing but memory.
//! - Nothing is named here. A sample is the address the thread was at plus
//!   an interned stack of return addresses (`profiling::intern_stack`), and
//!   a stream sends those with the process's module list, refreshed once a
//!   second. The companion loads the PDBs and names them (its
//!   `symbols.rs`). Naming in the game took most of a core for the first
//!   seconds of every session and grew the process by half a gigabyte, all
//!   of it in the profile it was meant to explain.
//!
//! The stacks of large live allocations (see
//! `renzora_diagnostics_api::allocations`) are grouped and interned the same
//! way, once a second.
//!
//! Elsewhere the sampler does not run yet: there is no cheap, safe way to
//! stop a thread and read its stack on Linux or macOS without signal
//! handlers, which are their own project.
//!
//! # Cost
//!
//! Set the rate with `RENZORA_SAMPLE_HZ` (default 250; 0 turns sampling
//! off). Only threads that ran are stopped, for a few microseconds each.
//!
//! On the bistro scene (2026-12-05) 250 Hz took the frame rate from 118 to
//! about 112 fps over a 30 s run, the sampler thread using a quarter of a
//! core, with naming still done in the game then (a second thread, most of
//! a core while it named functions for the first time). 1000 Hz took it
//! from 101 to 85 fps: every busy pool
//! thread is stopped once a tick, and with sixteen of them running that is
//! sixteen thousand stops a second, plus the sampler keeping a core busy
//! copying and unwinding their stacks. A 6 second run at 250 Hz still holds
//! about fifteen hundred samples of every busy thread, which is plenty to rank
//! functions inside a system costing a tenth of a millisecond.

use std::sync::Mutex;

use renzora_companion_proto::frame::{LiveAllocations, Sample};

#[cfg(all(windows, target_arch = "x86_64"))]
mod windows;

/// The process's code modules for naming sampled addresses, with a count
/// that moves whenever the list changes, so a stream resends it only then.
/// Empty where there is no sampler.
pub fn modules() -> (u64, Vec<renzora_companion_proto::wire::Module>) {
    #[cfg(all(windows, target_arch = "x86_64"))]
    return windows::modules();
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    (0, Vec::new())
}

/// Where the game was told its symbols are (`RENZORA_SYMBOL_PATH`), passed
/// on to the companion, which names the addresses.
pub fn symbol_path() -> String {
    std::env::var("RENZORA_SYMBOL_PATH").unwrap_or_default()
}

/// Samples waiting for the next frame.
static SAMPLES: Mutex<Vec<Sample>> = Mutex::new(Vec::new());
/// The newest grouping of large live allocations, waiting for the next frame.
static LIVE: Mutex<Option<Vec<LiveAllocations>>> = Mutex::new(None);

/// Samples a frame may hold back for the next one. Past it, the oldest are
/// dropped: a recording no frame collects (a stalled main thread) must not
/// grow without end.
const MAX_WAITING: usize = 1 << 20;

/// Start the sampler's threads if this platform has a sampler. They idle
/// while nothing records.
pub fn ensure_started() {
    #[cfg(all(windows, target_arch = "x86_64"))]
    windows::ensure_started();
}

/// Every sample taken since the last call.
pub fn drain_samples() -> Vec<Sample> {
    std::mem::take(&mut *SAMPLES.lock().unwrap_or_else(|e| e.into_inner()))
}

/// The newest large live allocations, if they were measured since the last
/// call.
pub fn take_live() -> Option<Vec<LiveAllocations>> {
    LIVE.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// Hand samples to the next frame.
#[cfg_attr(not(all(windows, target_arch = "x86_64")), allow(dead_code))]
fn publish(samples: &mut Vec<Sample>) {
    let mut all = SAMPLES.lock().unwrap_or_else(|e| e.into_inner());
    if all.len() + samples.len() > MAX_WAITING {
        let over = (all.len() + samples.len() - MAX_WAITING).min(all.len());
        all.drain(..over);
    }
    all.append(samples);
}

#[cfg_attr(not(all(windows, target_arch = "x86_64")), allow(dead_code))]
fn publish_live(live: Vec<LiveAllocations>) {
    *LIVE.lock().unwrap_or_else(|e| e.into_inner()) = Some(live);
}

/// The sampling interval, from `RENZORA_SAMPLE_HZ`; `None` turns sampling off.
#[cfg_attr(not(all(windows, target_arch = "x86_64")), allow(dead_code))]
fn interval() -> Option<std::time::Duration> {
    let hz = std::env::var("RENZORA_SAMPLE_HZ").ok().and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or(250);
    (hz > 0).then(|| std::time::Duration::from_secs_f64(1.0 / f64::from(hz.min(10_000))))
}
