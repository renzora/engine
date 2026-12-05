//! Exact context switches and hardware counters, from the Windows kernel.
//!
//! The sampler says, a thousand times a second, whether a thread ran and
//! where it waits. The kernel can say exactly when each of the process's
//! threads was put on a core and taken off, which core, and why it left:
//! preempted by another thread, waiting on an object, sleeping, a page fault.
//! It can also read the CPU's own counters (instructions retired, cycles,
//! cache misses, branch mispredictions) at every switch, which, summed per
//! thread, says whether a thread is slow because it does a lot or because
//! the CPU keeps stalling on memory.
//!
//! Both come from an event tracing session of the kernel's, which Windows
//! allows only to administrators (and members of "Performance Log Users").
//! Elsewhere the session fails to start, the profile simply has no switches
//! and no hardware counters, and the log says why once. Hardware counters
//! further need a CPU and a Windows that hand them to tracing; under some
//! virtualisation-based security setups they are refused, and switches are
//! recorded without them.
//!
//! The session runs only while a profile records: it sees every context
//! switch on the machine (tens of thousands a second) and keeps only this
//! process's.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Mutex, RwLock};

use renzora_companion_proto::frame::Switch;
use renzora_diagnostics_api::profiling;
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, ERROR_BAD_LENGTH, ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS};
use windows_sys::Win32::System::Diagnostics::Etw::{
    CloseTrace, ControlTraceW, OpenTraceW, ProcessTrace, StartTraceW, ThreadGuid, TraceQueryInformation,
    TraceSetInformation, CLASSIC_EVENT_ID, CONTROLTRACE_HANDLE, EVENT_HEADER_EXT_TYPE_PMC_COUNTERS, EVENT_RECORD,
    EVENT_TRACE_CONTROL_STOP, EVENT_TRACE_FLAG_CSWITCH, EVENT_TRACE_LOGFILEW, EVENT_TRACE_PROPERTIES,
    EVENT_TRACE_REAL_TIME_MODE, EVENT_TRACE_SYSTEM_LOGGER_MODE, PROCESSTRACE_HANDLE, PROCESS_TRACE_MODE_EVENT_RECORD,
    PROCESS_TRACE_MODE_RAW_TIMESTAMP, PROCESS_TRACE_MODE_REAL_TIME, PROFILE_SOURCE_INFO, TracePmcCounterListInfo,
    TracePmcEventListInfo, TraceProfileSourceListInfo, TraceSystemTraceEnableFlagsInfo, WNODE_FLAG_TRACED_GUID,
};
use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

/// The session's name. One per machine: a second engine profiling at the
/// same time stops the first one's session, which is the price of not
/// leaving a stale one behind after a crash.
const SESSION: &str = "Renzora Profiler";
/// Any fixed GUID; a system-logger session only needs one of its own.
const SESSION_GUID: GUID = GUID::from_u128(0x6a2c_1f6e_8f4b_4c1d_9a77_3b5e_0d4c_9e21);
/// `CSwitch`, the thread provider's context switch event.
const CSWITCH: u8 = 36;
/// Switches a recording may hold undrained.
const MAX_SWITCHES: usize = 1 << 21;

/// The hardware counters asked for, by the names Windows lists them under,
/// and the counter each becomes. Windows names vary by CPU vendor, hence the
/// alternatives.
const WANTED: [(&[&str], &str, f64); 4] = [
    (&["TotalCycles"], "cycles (M)", 1e6),
    (&["InstructionRetired"], "instructions (M)", 1e6),
    (&["LLCMisses", "CacheMisses", "DcacheMisses"], "cache misses (K)", 1e3),
    (&["BranchMispredictions"], "branch mispredicts (K)", 1e3),
];

/// 0 not tried, 1 running, 2 refused (the log has said why).
static STATE: AtomicU8 = AtomicU8::new(0);
static RUNNING: AtomicBool = AtomicBool::new(false);
static SWITCHES: Mutex<Vec<Switch>> = Mutex::new(Vec::new());
/// Operating-system thread id to recorder id, for this process's threads.
static THREADS: RwLock<Option<HashMap<u32, u32>>> = RwLock::new(None);
/// Per-core counter values at that core's last switch, and per-thread totals
/// since the last drain; touched only by the consumer thread and the drain.
static PMC: Mutex<Pmc> = Mutex::new(Pmc { names: Vec::new(), per_core: Vec::new(), totals: None });
/// The clock conversion: the recorder's nanoseconds and the performance
/// counter at one moment, and the counter's frequency.
static CLOCK: Mutex<(u64, i64, i64)> = Mutex::new((0, 0, 1));
static SESSION_HANDLE: Mutex<u64> = Mutex::new(0);

struct Pmc {
    /// What each counter in an event is, in order: counter name and scale.
    names: Vec<(&'static str, f64)>,
    per_core: Vec<Vec<u64>>,
    totals: Option<HashMap<u32, Vec<u64>>>,
}

/// Follow recording: start the session when a profile starts, stop it when
/// it stops. Called once a frame; cheap when nothing changes.
pub(crate) fn follow_recording() {
    let recording = profiling::is_recording();
    if recording == RUNNING.load(Ordering::Relaxed) {
        if recording {
            refresh_threads();
        }
        return;
    }
    if recording {
        if STATE.load(Ordering::Relaxed) == 2 {
            return;
        }
        refresh_threads();
        match start() {
            Ok(counters) => {
                STATE.store(1, Ordering::Relaxed);
                RUNNING.store(true, Ordering::Relaxed);
                bevy::log::info!(
                    "[profiler] recording exact context switches{}",
                    if counters.is_empty() { String::new() } else { format!(" and {}", counters.join(", ")) }
                );
            }
            Err(why) => {
                STATE.store(2, Ordering::Relaxed);
                bevy::log::info!("[profiler] no exact context switches or hardware counters: {why}");
            }
        }
    } else {
        stop();
        RUNNING.store(false, Ordering::Relaxed);
    }
}

/// Every switch recorded since the last call.
pub(crate) fn drain_switches() -> Vec<Switch> {
    std::mem::take(&mut *SWITCHES.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Each thread's hardware counter totals since the last call, as counters
/// named `Thread <what>: <thread>`, the busiest threads first. Empty where
/// hardware counters are not recorded.
pub(crate) fn drain_hardware_counters(limit: usize) -> Vec<(String, f64)> {
    let mut pmc = PMC.lock().unwrap_or_else(|e| e.into_inner());
    let Some(totals) = pmc.totals.as_mut().map(std::mem::take) else { return Vec::new() };
    let mut threads: Vec<(u32, Vec<u64>)> = totals.into_iter().collect();
    threads.sort_by_key(|(_, v)| std::cmp::Reverse(v.first().copied().unwrap_or(0)));
    let mut out = Vec::new();
    for (thread, values) in threads.into_iter().take(limit) {
        let name = profiling::thread_name(thread).unwrap_or_else(|| format!("thread {thread}"));
        for ((what, scale), value) in pmc.names.iter().zip(&values) {
            out.push((format!("Thread {what}: {name}"), *value as f64 / scale));
        }
        // Instructions per cycle: under about 1 on a modern core, the thread
        // spends much of its time stalled, usually on memory.
        let at = |label: &str| pmc.names.iter().position(|(n, _)| *n == label).and_then(|i| values.get(i));
        if let (Some(&cycles), Some(&instructions)) = (at("cycles (M)"), at("instructions (M)")) {
            if cycles > 0 {
                out.push((format!("Thread IPC: {name}"), instructions as f64 / cycles as f64));
            }
        }
    }
    out
}

/// This process's threads, for the consumer's filter.
fn refresh_threads() {
    let map: HashMap<u32, u32> =
        profiling::os_threads().into_iter().filter(|t| t.2 != 0).map(|(id, _, os)| (os as u32, id)).collect();
    let mut threads = THREADS.write().unwrap_or_else(|e| e.into_inner());
    if threads.as_ref().is_none_or(|t| t.len() != map.len()) {
        *threads = Some(map);
    }
}

/// The session's properties, with room after them for its name, as the API
/// wants them laid out.
fn properties(name: &[u16]) -> Vec<u64> {
    let size = std::mem::size_of::<EVENT_TRACE_PROPERTIES>() + name.len() * 2 + 64;
    let mut buffer = vec![0u64; size.div_ceil(8)];
    // SAFETY: the buffer is at least as large as, and aligned for, the struct.
    let props = unsafe { &mut *(buffer.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES) };
    props.Wnode.BufferSize = size as u32;
    props.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
    // Raw performance-counter timestamps, the clock `Instant` reads.
    props.Wnode.ClientContext = 1;
    props.Wnode.Guid = SESSION_GUID;
    props.LogFileMode = EVENT_TRACE_REAL_TIME_MODE | EVENT_TRACE_SYSTEM_LOGGER_MODE;
    props.BufferSize = 1024;
    props.MinimumBuffers = 32;
    props.MaximumBuffers = 256;
    props.FlushTimer = 1;
    props.LoggerNameOffset = std::mem::size_of::<EVENT_TRACE_PROPERTIES>() as u32;
    buffer
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Start the session and its consumer thread. Returns the hardware counters
/// it records, which may be none.
fn start() -> Result<Vec<&'static str>, String> {
    let name = wide(SESSION);
    let mut props = properties(&name);
    let mut handle = CONTROLTRACE_HANDLE { Value: 0 };
    // SAFETY: a correctly sized properties block and a NUL-terminated name.
    let mut status = unsafe { StartTraceW(&mut handle, name.as_ptr(), props.as_mut_ptr().cast()) };
    if status == ERROR_ALREADY_EXISTS {
        // Left behind by an engine that crashed while recording, or held by
        // another engine profiling now.
        let mut stale = properties(&name);
        // SAFETY: as above.
        unsafe {
            ControlTraceW(CONTROLTRACE_HANDLE { Value: 0 }, name.as_ptr(), stale.as_mut_ptr().cast(), EVENT_TRACE_CONTROL_STOP);
        }
        props = properties(&name);
        // SAFETY: as above.
        status = unsafe { StartTraceW(&mut handle, name.as_ptr(), props.as_mut_ptr().cast()) };
    }
    if status != ERROR_SUCCESS {
        return Err(match status {
            5 => "tracing the kernel needs the engine run as administrator".into(),
            other => format!("the kernel trace session did not start (error {other})"),
        });
    }
    *SESSION_HANDLE.lock().unwrap_or_else(|e| e.into_inner()) = handle.Value;

    // Hardware counters are attached to the switch event before the event is
    // switched on; a CPU or Windows that refuses them leaves switches alone.
    let counters = configure_hardware_counters(handle);
    let mut flags = [0u32; 8];
    flags[0] = EVENT_TRACE_FLAG_CSWITCH;
    // SAFETY: eight group masks, the layout this class takes.
    let status = unsafe {
        TraceSetInformation(handle, TraceSystemTraceEnableFlagsInfo, flags.as_ptr().cast(), std::mem::size_of_val(&flags) as u32)
    };
    if status != ERROR_SUCCESS {
        stop();
        return Err(format!("the kernel refused context switch events (error {status})"));
    }

    calibrate_clock();
    let name_for_thread = name.clone();
    let spawned = std::thread::Builder::new().name("renzora kernel trace".into()).spawn(move || {
        let mut logfile: EVENT_TRACE_LOGFILEW = unsafe { std::mem::zeroed() };
        let mut name = name_for_thread;
        logfile.LoggerName = name.as_mut_ptr();
        logfile.Anonymous1.ProcessTraceMode =
            PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD | PROCESS_TRACE_MODE_RAW_TIMESTAMP;
        logfile.Anonymous2.EventRecordCallback = Some(on_event);
        // SAFETY: a filled-in logfile description naming a live session.
        let consumer = unsafe { OpenTraceW(&mut logfile) };
        if consumer.Value == u64::MAX {
            bevy::log::warn!("[profiler] could not read the kernel trace session");
            return;
        }
        // Blocks until the session stops.
        // SAFETY: one valid handle, no time bounds.
        unsafe {
            ProcessTrace(&consumer, 1, std::ptr::null(), std::ptr::null());
            CloseTrace(PROCESSTRACE_HANDLE { Value: consumer.Value });
        }
    });
    if spawned.is_err() {
        stop();
        return Err("could not start the trace reader".into());
    }
    Ok(counters)
}

fn stop() {
    let name = wide(SESSION);
    let mut props = properties(&name);
    let mut handle = SESSION_HANDLE.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: stopping by handle (or by name, if the handle is gone).
    unsafe {
        ControlTraceW(CONTROLTRACE_HANDLE { Value: *handle }, name.as_ptr(), props.as_mut_ptr().cast(), EVENT_TRACE_CONTROL_STOP);
    }
    *handle = 0;
}

/// Ask for the counters in [`WANTED`] that this machine offers. Returns
/// their labels; empty if none could be had.
fn configure_hardware_counters(session: CONTROLTRACE_HANDLE) -> Vec<&'static str> {
    let sources = profile_sources();
    let mut chosen: Vec<(u32, &'static str, f64)> = Vec::new();
    for (names, label, scale) in WANTED {
        if let Some((id, _)) = sources.iter().find(|(_, n)| names.iter().any(|w| w.eq_ignore_ascii_case(n))) {
            chosen.push((*id, label, scale));
        }
    }
    if chosen.is_empty() {
        return Vec::new();
    }
    let ids: Vec<u32> = chosen.iter().map(|c| c.0).collect();
    let event = CLASSIC_EVENT_ID { EventGuid: ThreadGuid, Type: CSWITCH, Reserved: [0; 7] };
    // SAFETY: arrays of the element types these classes take.
    let ok = unsafe {
        TraceSetInformation(session, TracePmcCounterListInfo, ids.as_ptr().cast(), (ids.len() * 4) as u32) == ERROR_SUCCESS
            && TraceSetInformation(
                session,
                TracePmcEventListInfo,
                (&event as *const CLASSIC_EVENT_ID).cast(),
                std::mem::size_of::<CLASSIC_EVENT_ID>() as u32,
            ) == ERROR_SUCCESS
    };
    if !ok {
        return Vec::new();
    }
    let mut pmc = PMC.lock().unwrap_or_else(|e| e.into_inner());
    pmc.names = chosen.iter().map(|c| (c.1, c.2)).collect();
    pmc.per_core.clear();
    pmc.totals = Some(HashMap::new());
    chosen.iter().map(|c| c.1).collect()
}

/// The hardware counters this machine offers tracing, by id and name.
fn profile_sources() -> Vec<(u32, String)> {
    let mut needed = 0u32;
    let empty = CONTROLTRACE_HANDLE { Value: 0 };
    // SAFETY: a size query, then a read into a buffer of that size.
    unsafe {
        let status = TraceQueryInformation(empty, TraceProfileSourceListInfo, std::ptr::null_mut(), 0, &mut needed);
        if (status != ERROR_BAD_LENGTH && status != ERROR_INSUFFICIENT_BUFFER && status != ERROR_SUCCESS) || needed == 0 {
            return Vec::new();
        }
        let mut buffer = vec![0u64; (needed as usize).div_ceil(8)];
        if TraceQueryInformation(empty, TraceProfileSourceListInfo, buffer.as_mut_ptr().cast(), needed, &mut needed)
            != ERROR_SUCCESS
        {
            return Vec::new();
        }
        let base = buffer.as_ptr() as *const u8;
        let mut offset = 0usize;
        let mut out = Vec::new();
        loop {
            let info = &*(base.add(offset) as *const PROFILE_SOURCE_INFO);
            let text = info.Description.as_ptr();
            let mut len = 0;
            while *text.add(len) != 0 {
                len += 1;
            }
            out.push((info.Source, String::from_utf16_lossy(std::slice::from_raw_parts(text, len))));
            if info.NextEntryOffset == 0 {
                break;
            }
            offset += info.NextEntryOffset as usize;
        }
        out
    }
}

fn calibrate_clock() {
    let (mut counter, mut frequency) = (0i64, 0i64);
    // SAFETY: valid out-pointers.
    unsafe {
        QueryPerformanceFrequency(&mut frequency);
        QueryPerformanceCounter(&mut counter);
    }
    let now = profiling::now_ns();
    *CLOCK.lock().unwrap_or_else(|e| e.into_inner()) = (now, counter, frequency.max(1));
}

/// A raw performance-counter time as the recorder's nanoseconds.
fn to_ns(counter: i64, clock: (u64, i64, i64)) -> u64 {
    let (base_ns, base, frequency) = clock;
    let delta = (i128::from(counter) - i128::from(base)) * 1_000_000_000 / i128::from(frequency);
    (i128::from(base_ns) + delta).max(0) as u64
}

/// The consumer's callback, once per event, on the trace reader thread.
unsafe extern "system" fn on_event(record: *mut EVENT_RECORD) {
    // SAFETY: the system hands a valid record for the length of the call.
    let record = unsafe { &*record };
    let header = &record.EventHeader;
    if !same_guid(&header.ProviderId, &ThreadGuid) || header.EventDescriptor.Opcode != CSWITCH || record.UserDataLength < 24
    {
        return;
    }
    // SAFETY: at least 24 bytes of CSwitch data, checked above.
    let data = unsafe { std::slice::from_raw_parts(record.UserData as *const u8, record.UserDataLength as usize) };
    let new_tid = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
    let old_tid = u32::from_le_bytes([data[4], data[5], data[6], data[7]]);
    let wait_reason = data[12];
    let old_state = data[14];
    // SAFETY: the union's 16-bit view is always valid.
    let cpu = unsafe { record.BufferContext.Anonymous.ProcessorIndex };

    let threads = THREADS.read().unwrap_or_else(|e| e.into_inner());
    let Some(threads) = threads.as_ref() else { return };
    let old = threads.get(&old_tid).copied();
    let new = threads.get(&new_tid).copied();

    if let Some(values) = pmc_values(record) {
        let mut pmc = PMC.lock().unwrap_or_else(|e| e.into_inner());
        let core = cpu as usize;
        if pmc.per_core.len() <= core {
            pmc.per_core.resize(core + 1, Vec::new());
        }
        let previous = std::mem::replace(&mut pmc.per_core[core], values.to_vec());
        // The core's counters since its last switch belong to the thread that
        // was running on it, which is the one leaving now.
        if let (Some(thread), false) = (old, previous.is_empty()) {
            if let Some(totals) = pmc.totals.as_mut() {
                let entry = totals.entry(thread).or_insert_with(|| vec![0; values.len()]);
                for ((t, now), before) in entry.iter_mut().zip(values).zip(&previous) {
                    *t += now.wrapping_sub(*before);
                }
            }
        }
    }

    if old.is_none() && new.is_none() {
        return;
    }
    let at_ns = to_ns(header.TimeStamp, *CLOCK.lock().unwrap_or_else(|e| e.into_inner()));
    let mut switches = SWITCHES.lock().unwrap_or_else(|e| e.into_inner());
    if switches.len() + 2 > MAX_SWITCHES {
        return;
    }
    if let Some(thread) = old {
        switches.push(Switch { thread, at_ns, on: false, cpu, reason: wait_reason, state: old_state });
    }
    if let Some(thread) = new {
        switches.push(Switch { thread, at_ns, on: true, cpu, reason: 0, state: 0 });
    }
}

/// The binding's `GUID` has no `PartialEq`.
fn same_guid(a: &GUID, b: &GUID) -> bool {
    (a.data1, a.data2, a.data3, a.data4) == (b.data1, b.data2, b.data3, b.data4)
}

/// The hardware counter values an event carries, if any.
fn pmc_values(record: &EVENT_RECORD) -> Option<&[u64]> {
    if record.ExtendedDataCount == 0 || record.ExtendedData.is_null() {
        return None;
    }
    // SAFETY: the system hands `ExtendedDataCount` items.
    let items = unsafe { std::slice::from_raw_parts(record.ExtendedData, record.ExtendedDataCount as usize) };
    let item = items.iter().find(|i| u32::from(i.ExtType) == EVENT_HEADER_EXT_TYPE_PMC_COUNTERS)?;
    // SAFETY: a PMC item is an array of 64-bit counter values.
    Some(unsafe { std::slice::from_raw_parts(item.DataPtr as *const u64, item.DataSize as usize / 8) })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run as administrator, a sleeping thread of this process is seen
    /// leaving its core and coming back; otherwise the session is refused
    /// with a reason, and nothing else happens.
    #[test]
    fn a_sleeping_thread_is_switched_out_and_back_or_the_reason_is_given() {
        let _serial = crate::tests::SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let me = profiling::register_thread(profiling::os_thread_id(), "etw test".into());
        refresh_threads();
        match start() {
            Err(why) => assert!(!why.is_empty()),
            Ok(_) => {
                // The session takes a moment to deliver its first buffer.
                for _ in 0..50 {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                std::thread::sleep(std::time::Duration::from_millis(1500));
                stop();
                let mine: Vec<Switch> = drain_switches().into_iter().filter(|s| s.thread == me).collect();
                assert!(mine.iter().any(|s| !s.on && s.reason == 4), "a sleep: {mine:?}");
                assert!(mine.iter().any(|s| s.on), "and back: {mine:?}");
            }
        }
    }

    #[test]
    fn performance_counter_times_become_recorder_time() {
        // 10 MHz: one tick is 100 ns.
        let clock = (5_000, 1_000, 10_000_000);
        assert_eq!(to_ns(1_000, clock), 5_000);
        assert_eq!(to_ns(1_010, clock), 6_000);
        assert_eq!(to_ns(990, clock), 4_000);
    }
}
