//! The sampler on Windows (x86-64). See the module docs in `mod.rs`.

use std::collections::HashMap;
use std::sync::{Mutex, Once};
use std::time::{Duration, Instant};

use renzora_companion_proto::frame::{LiveAllocations, Sample, NO_STACK};
use renzora_companion_proto::wire::Module;
use renzora_diagnostics_api::{allocations, profiling};
use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HMODULE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::Debug::{
    GetThreadContext, RtlLookupFunctionEntry, RtlVirtualUnwind, CONTEXT, CONTEXT_CONTROL_AMD64, CONTEXT_INTEGER_AMD64,
    IMAGE_RUNTIME_FUNCTION_ENTRY, UNW_FLAG_NHANDLER,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
};
use windows_sys::Win32::System::Memory::{VirtualQuery, MEMORY_BASIC_INFORMATION};
use windows_sys::Win32::System::ProcessStatus::{
    K32EnumProcessModules, K32GetModuleFileNameExW, K32GetModuleInformation, MODULEINFO,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId, GetThreadDescription, OpenThread, ResumeThread,
    SuspendThread, THREAD_GET_CONTEXT, THREAD_QUERY_LIMITED_INFORMATION, THREAD_SUSPEND_RESUME,
};
use windows_sys::Win32::System::WindowsProgramming::QueryThreadCycleTime;

/// How much of a thread's stack is copied, from its stack pointer up. The
/// editor's deepest thread (main, inside a schedule inside a system inside
/// UI layout) uses well under this; a deeper one is cut, and its outermost
/// frames are lost.
const COPY_MAX: usize = 256 * 1024;
/// Zeros after the copy. Unwinding a frame reads a little past its stack
/// pointer; a frame near the end of the copy reads into these, finds a zero
/// return address and stops, instead of reading past the buffer.
const PAD: usize = 64 * 1024;
/// Frames unwound at most.
const MAX_FRAMES: usize = 160;
/// How often the process's threads and modules are listed again.
const REFRESH: Duration = Duration::from_secs(1);
/// How often large live allocations are measured.
const LIVE_EVERY: Duration = Duration::from_secs(1);
/// Large live allocation groups kept, the biggest.
const LIVE_GROUPS: usize = 200;

/// The process's code modules and a count of the times the list changed, so
/// a stream sends it again only when it did.
static MODULES: Mutex<(u64, Vec<Module>)> = Mutex::new((0, Vec::new()));

pub(super) fn ensure_started() {
    static START: Once = Once::new();
    START.call_once(|| {
        let Some(interval) = super::interval() else { return };
        let _ = std::thread::Builder::new().name("renzora sampler".into()).spawn(move || {
            // Registered, so its share of a core is in every profile: the
            // profiler's own cost belongs in the profile it distorts.
            profiling::register_thread(profiling::os_thread_id(), "renzora sampler".into());
            sample_forever(interval)
        });
    });
}

/// The process's modules, with the count of changes; see [`MODULES`].
pub(super) fn modules() -> (u64, Vec<Module>) {
    let modules = MODULES.lock().unwrap_or_else(|e| e.into_inner());
    (modules.0, modules.1.clone())
}

// ── Sampling ────────────────────────────────────────────────────────────────

/// One thread of the process, as the sampler follows it.
struct Watched {
    /// The recorder's id for it.
    id: u32,
    handle: HANDLE,
    cycles: u64,
    /// The last stack read and where the thread was, reused while it does
    /// not run.
    last: Option<(u32, u64)>,
    /// Looks in a row that found it had not run.
    idle: u32,
    /// The tick of its next look.
    next_tick: u64,
    /// The top of its stack (stacks grow down), once found.
    stack_top: usize,
}

impl Drop for Watched {
    fn drop(&mut self) {
        // SAFETY: a handle this value opened.
        unsafe { CloseHandle(self.handle) };
    }
}

/// Ticks between looks at a thread that has been idle `idle` looks in a row.
/// A thread waiting for long is still looked at often enough to say what it
/// waits on, but a hundred idle threads cost a few looks a tick between them.
fn period(idle: u32) -> u64 {
    match idle {
        0..20 => 1,
        20..200 => 10,
        _ => 50,
    }
}

/// x86-64 `CONTEXT` must be 16-byte aligned for `GetThreadContext`; the
/// binding's struct does not say so itself.
#[repr(C, align(16))]
struct AlignedContext(CONTEXT);

fn sample_forever(interval: Duration) {
    // SAFETY: no arguments.
    let me = unsafe { GetCurrentThreadId() };
    let mut watched: HashMap<u32, Watched> = HashMap::new();
    let mut listed: Option<Instant> = None;
    let mut measured: Option<Instant> = None;
    let mut tick = 0u64;
    let mut copy = vec![0u8; COPY_MAX + PAD];
    let mut frames: Vec<u64> = Vec::with_capacity(MAX_FRAMES);
    let mut ready: Vec<Sample> = Vec::new();
    loop {
        if !profiling::is_recording() {
            // Let go of the threads between recordings, so a closed thread's
            // handle is not held open for nothing.
            watched.clear();
            listed = None;
            measured = None;
            std::thread::sleep(Duration::from_millis(20));
            continue;
        }
        if listed.is_none_or(|t| t.elapsed() >= REFRESH) {
            listed = Some(Instant::now());
            list_modules();
            list_threads(&mut watched, me);
        }
        tick += 1;
        let mut gone = Vec::new();
        for (os_id, thread) in watched.iter_mut() {
            if tick < thread.next_tick {
                continue;
            }
            let mut cycles = 0u64;
            // SAFETY: a handle opened with query rights.
            if unsafe { QueryThreadCycleTime(thread.handle, &mut cycles) } == 0 {
                gone.push(*os_id);
                continue;
            }
            let ran = cycles != thread.cycles;
            thread.cycles = cycles;
            let at = if !ran && thread.last.is_some() {
                thread.last
            } else {
                // The thread was at the first address; the rest are the
                // return addresses of the calls it is inside, which is the
                // part that repeats. See `profiling::intern_stack`.
                let at = read_stack(thread, &mut copy, &mut frames)
                    .then(|| (profiling::intern_stack(&frames[1..]), frames[0]));
                thread.last = at;
                at
            };
            thread.idle = if ran { 0 } else { thread.idle.saturating_add(1) };
            thread.next_tick = tick + period(thread.idle);
            let (stack, pc) = at.unwrap_or((NO_STACK, 0));
            ready.push(Sample { thread: thread.id, at_ns: profiling::now_ns(), stack, pc, running: ran });
        }
        for os_id in gone {
            watched.remove(&os_id);
        }
        super::publish(&mut ready);
        if measured.is_none_or(|t| t.elapsed() >= LIVE_EVERY) {
            measured = Some(Instant::now());
            super::publish_live(live_groups());
        }
        std::thread::sleep(interval);
    }
}

/// Follow every thread of the process not yet followed, and give each a
/// recorder id so its samples have a lane.
fn list_threads(watched: &mut HashMap<u32, Watched>, me: u32) {
    // SAFETY: plain Win32 calls; the snapshot handle is closed below.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return;
        }
        let pid = GetCurrentProcessId();
        let mut entry: THREADENTRY32 = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
        let mut more = Thread32First(snapshot, &mut entry) != 0;
        while more {
            let tid = entry.th32ThreadID;
            if entry.th32OwnerProcessID == pid && tid != me && !watched.contains_key(&tid) {
                let handle =
                    OpenThread(THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_LIMITED_INFORMATION, 0, tid);
                if !handle.is_null() {
                    let name = thread_description(handle).unwrap_or_else(|| format!("thread {tid}"));
                    let id = profiling::register_thread(u64::from(tid), name);
                    watched.insert(tid, Watched { id, handle, cycles: 0, last: None, idle: 0, next_tick: 0, stack_top: 0 });
                }
            }
            more = Thread32Next(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
}

/// List the process's modules into [`MODULES`], counting a change.
///
/// A module loaded after one listing and sampled before the next is named
/// by the companion as a bare address; at once a second that is a plugin
/// loading mid-recording, and nothing else.
fn list_modules() {
    let mut handles: Vec<HMODULE> = vec![std::ptr::null_mut(); 1024];
    let mut needed = 0u32;
    // SAFETY: the pseudo-handle for this process, and a buffer of
    // `handles.len()` handles with its size in bytes given.
    let process = unsafe { GetCurrentProcess() };
    let listed = unsafe {
        K32EnumProcessModules(process, handles.as_mut_ptr(), (handles.len() * std::mem::size_of::<HMODULE>()) as u32, &mut needed)
    } != 0;
    if !listed {
        return;
    }
    let count = (needed as usize / std::mem::size_of::<HMODULE>()).min(handles.len());
    let mut name = vec![0u16; 1024];
    let mut modules = Vec::with_capacity(count);
    for module in &handles[..count] {
        // SAFETY: a module handle of this process, and buffers of their size.
        unsafe {
            let mut info: MODULEINFO = std::mem::zeroed();
            if K32GetModuleInformation(process, *module, &mut info, std::mem::size_of::<MODULEINFO>() as u32) == 0 {
                continue;
            }
            let len = K32GetModuleFileNameExW(process, *module, name.as_mut_ptr(), name.len() as u32) as usize;
            modules.push(Module {
                base: info.lpBaseOfDll as u64,
                size: u64::from(info.SizeOfImage),
                path: String::from_utf16_lossy(&name[..len]),
            });
        }
    }
    modules.sort_by_key(|m| m.base);
    let mut current = MODULES.lock().unwrap_or_else(|e| e.into_inner());
    if current.1 != modules {
        current.0 += 1;
        current.1 = modules;
    }
}

/// The name a thread was given, if any.
unsafe fn thread_description(handle: HANDLE) -> Option<String> {
    let mut text: *mut u16 = std::ptr::null_mut();
    // SAFETY: a valid handle and out-pointer; the string is freed below.
    unsafe {
        if GetThreadDescription(handle, &mut text) < 0 || text.is_null() {
            return None;
        }
        let mut len = 0;
        while *text.add(len) != 0 {
            len += 1;
        }
        let name = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast());
        (!name.is_empty()).then_some(name)
    }
}

/// Stop the thread, copy its registers and stack, let it go, and unwind the
/// copy into `frames`. False if the thread could not be read.
///
/// Nothing between the suspend and the resume may take a lock the stopped
/// thread could hold: no allocation (the heap lock), no logging, no symbol or
/// unwind-table lookup (the loader's lock). Reading registers, asking the
/// kernel where the stack's memory ends and copying it take none.
fn read_stack(thread: &mut Watched, copy: &mut [u8], frames: &mut Vec<u64>) -> bool {
    // SAFETY: the handle was opened with suspend, context and query rights.
    // The copy reads only committed stack memory between the stack pointer
    // and the region's end, which `VirtualQuery` found.
    let (mut context, rsp, len) = unsafe {
        if SuspendThread(thread.handle) == u32::MAX {
            return false;
        }
        let mut context: AlignedContext = std::mem::zeroed();
        context.0.ContextFlags = CONTEXT_CONTROL_AMD64 | CONTEXT_INTEGER_AMD64;
        // Also waits for the suspension to take effect.
        if GetThreadContext(thread.handle, &mut context.0) == 0 {
            ResumeThread(thread.handle);
            return false;
        }
        let rsp = context.0.Rsp as usize;
        if rsp == 0 || rsp >= thread.stack_top || thread.stack_top - rsp > 64 * 1024 * 1024 {
            let mut region: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
            if VirtualQuery(rsp as *const _, &mut region, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) == 0 {
                ResumeThread(thread.handle);
                return false;
            }
            thread.stack_top = region.BaseAddress as usize + region.RegionSize;
        }
        let len = (thread.stack_top - rsp).min(COPY_MAX);
        std::ptr::copy_nonoverlapping(rsp as *const u8, copy.as_mut_ptr(), len);
        ResumeThread(thread.handle);
        (context, rsp as u64, len)
    };
    copy[len..len + PAD].fill(0);
    unwind(&mut context.0, rsp, len, copy, frames);
    !frames.is_empty()
}

/// What unwinding one frame reads of the stack, from the function's unwind
/// table.
#[derive(Debug, PartialEq)]
struct FrameLayout {
    /// The register the frame is found by, and how far above the frame's base
    /// it points; `None` when that is the stack pointer.
    register: Option<(u8, u64)>,
    /// Bytes from the frame's base that may be read, at most.
    reach: u64,
}

impl FrameLayout {
    /// Whether everything the step reads is in the copy or the zeros after it.
    ///
    /// `RtlVirtualUnwind` reads wherever the registers say and checks nothing.
    /// A thread stopped before its function has set the frame register, or
    /// whose outer registers a wrong step has already spoiled, has some other
    /// value there, and a frame larger than [`PAD`] at the end of a cut copy
    /// reads past the buffer. Either ended the game while it was profiled.
    fn lies_within(&self, context: &CONTEXT, copy_lo: u64, copy_hi: u64) -> bool {
        let within = |base: u64| {
            base >= copy_lo && base <= copy_hi && self.reach <= copy_hi + PAD as u64 - base
        };
        // The stack pointer is what is used until the frame register is set.
        within(context.Rsp)
            && self.register.is_none_or(|(register, above)| {
                let value = match register {
                    3 => context.Rbx,
                    5 => context.Rbp,
                    6 => context.Rsi,
                    7 => context.Rdi,
                    12 => context.R12,
                    13 => context.R13,
                    14 => context.R14,
                    15 => context.R15,
                    // Not kept across calls, so no compiler uses it for this.
                    _ => return false,
                };
                value.checked_sub(above).is_some_and(within)
            })
    }
}

/// The [`FrameLayout`] of the function `entry` describes; `None` if its table
/// is of a kind this does not know. The format is Microsoft's x64 `UNWIND_INFO`.
///
/// # Safety
///
/// `entry` must be from the unwind table of the image loaded at `image_base`.
unsafe fn frame_layout(image_base: u64, entry: *const IMAGE_RUNTIME_FUNCTION_ENTRY) -> Option<FrameLayout> {
    // SAFETY: the caller's promise; a table's own offsets stay in its image.
    let mut info = unsafe { image_base + u64::from((*entry).Anonymous.UnwindInfoAddress) } as *const u8;
    let mut register = None;
    // The return address, and a hardware frame's registers if there is one.
    let mut pushed = 8 + 48;
    let mut saved = 0u64;
    // A function split in parts chains to its first; a longer chain than this
    // is not a real one.
    for _ in 0..32 {
        // SAFETY: as above: a four byte header, then `count` two byte codes.
        let (head, codes) = unsafe {
            let head = info.cast::<[u8; 4]>().read_unaligned();
            (head, std::slice::from_raw_parts(info.add(4).cast::<[u8; 2]>(), usize::from(head[2])))
        };
        if !matches!(head[0] & 7, 1 | 2) {
            return None;
        }
        if head[3] & 15 != 0 {
            register = Some((head[3] & 15, u64::from(head[3] >> 4) * 16));
        }
        let mut i = 0;
        while i < codes.len() {
            let (op, arg) = (codes[i][1] & 15, codes[i][1] >> 4);
            let near = || codes.get(i + 1).map(|c| u64::from(u16::from_le_bytes(*c)));
            let far = || Some(near()? | codes.get(i + 2).map(|c| u64::from(u16::from_le_bytes(*c)))? << 16);
            i += match op {
                0 => {
                    pushed += 8;
                    1
                }
                1 if arg == 0 => {
                    pushed += near()? * 8;
                    2
                }
                1 => {
                    pushed += far()?;
                    3
                }
                2 => {
                    pushed += u64::from(arg) * 8 + 8;
                    1
                }
                // Setting the frame register, an epilogue's place and a
                // hardware frame: counted above, or nothing read.
                3 | 6 | 10 => 1,
                4 => {
                    saved = saved.max(near()? * 8 + 8);
                    2
                }
                5 => {
                    saved = saved.max(far()? + 8);
                    3
                }
                8 => {
                    saved = saved.max(near()? * 16 + 16);
                    2
                }
                9 => {
                    saved = saved.max(far()? + 16);
                    3
                }
                _ => return None,
            };
        }
        // Flag 4: another entry follows the codes, padded to an even count.
        if head[0] >> 3 & 4 == 0 {
            return Some(FrameLayout { register, reach: pushed + saved });
        }
        // SAFETY: as above.
        info = unsafe {
            let next = info.add(4 + codes.len().next_multiple_of(2) * 2).cast::<IMAGE_RUNTIME_FUNCTION_ENTRY>();
            image_base + u64::from(next.read_unaligned().Anonymous.UnwindInfoAddress)
        } as *const u8;
    }
    None
}

/// Walk the copied stack with the image's unwind tables, as an exception
/// would walk the live one.
///
/// The registers still point into the real stack; anything that does (the
/// stack pointer, a frame pointer, a saved register holding one) is moved
/// into the copy before each step, so every read lands in memory nobody is
/// changing.
fn unwind(context: &mut CONTEXT, orig_lo: u64, len: usize, copy: &[u8], frames: &mut Vec<u64>) {
    frames.clear();
    let base = copy.as_ptr() as u64;
    let orig_hi = orig_lo + len as u64;
    let (copy_lo, copy_hi) = (base, base + len as u64);
    let into_copy = |v: &mut u64| {
        if *v >= orig_lo && *v < orig_hi {
            *v = *v - orig_lo + base;
        }
    };
    let rebase = |c: &mut CONTEXT| {
        for r in [&mut c.Rsp, &mut c.Rbp, &mut c.Rbx, &mut c.Rsi, &mut c.Rdi, &mut c.R12, &mut c.R13, &mut c.R14, &mut c.R15] {
            into_copy(r);
        }
    };
    rebase(context);
    frames.push(context.Rip);
    while frames.len() < MAX_FRAMES {
        let pc = context.Rip;
        if pc == 0 || context.Rsp < copy_lo || context.Rsp + 8 > copy_hi {
            break;
        }
        let mut image_base = 0u64;
        // SAFETY: a lookup of a code address in the loaded images' tables;
        // done with no thread stopped.
        let entry = unsafe { RtlLookupFunctionEntry(pc, &mut image_base, std::ptr::null_mut()) };
        if entry.is_null() {
            // A leaf function: no frame of its own, its return address on top.
            // SAFETY: Rsp is inside the copy, checked above.
            context.Rip = unsafe { (context.Rsp as *const u64).read_unaligned() };
            context.Rsp += 8;
        } else {
            // SAFETY: a non-null entry points into its image's unwind table.
            let layout = unsafe { frame_layout(image_base, entry) };
            if !layout.is_some_and(|l| l.lies_within(context, copy_lo, copy_hi)) {
                break;
            }
            let mut handler_data = std::ptr::null_mut();
            let mut establisher = 0u64;
            // SAFETY: the context's stack reads land in the copy (or its zero
            // padding); `entry` came from the lookup for `pc`.
            unsafe {
                RtlVirtualUnwind(
                    UNW_FLAG_NHANDLER,
                    image_base,
                    pc,
                    entry,
                    context,
                    &mut handler_data,
                    &mut establisher,
                    std::ptr::null_mut(),
                );
            }
        }
        rebase(context);
        if context.Rip == 0 {
            break;
        }
        frames.push(context.Rip);
    }
}

/// The large allocations alive now, grouped by the stack that made them,
/// biggest first. The stacks are return addresses, interned like a sample's.
fn live_groups() -> Vec<LiveAllocations> {
    let mut groups: HashMap<Vec<usize>, (u32, u64, u64)> = HashMap::new();
    for allocation in allocations::live_large() {
        let group = groups.entry(allocation.frames).or_insert((0, 0, u64::MAX));
        group.0 += 1;
        group.1 += allocation.size as u64;
        group.2 = group.2.min(allocation.at_ns);
    }
    let mut sorted: Vec<_> = groups.into_iter().collect();
    sorted.sort_by_key(|(_, (_, bytes, _))| std::cmp::Reverse(*bytes));
    sorted.truncate(LIVE_GROUPS);
    sorted
        .into_iter()
        .map(|(frames, (count, bytes, oldest_ns))| {
            let stack = if frames.is_empty() {
                NO_STACK
            } else {
                let frames: Vec<u64> = frames.into_iter().map(|a| a as u64).collect();
                profiling::intern_stack(&frames)
            };
            LiveAllocations { stack, count, bytes, oldest_ns }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::channel;
    use std::sync::Arc;

    #[inline(never)]
    fn spin_in_a_named_function(stop: &AtomicBool) -> u64 {
        let mut n = 0u64;
        while !stop.load(Ordering::Relaxed) {
            n = std::hint::black_box(n.wrapping_mul(31).wrapping_add(7));
        }
        n
    }

    /// Where the function holding `address` starts, from the unwind table.
    fn function_start(address: u64) -> Option<u64> {
        let mut image_base = 0u64;
        // SAFETY: a lookup in the loaded images' tables; no thread stopped.
        let entry = unsafe { RtlLookupFunctionEntry(address, &mut image_base, std::ptr::null_mut()) };
        // SAFETY: a non-null entry points into the image's unwind table.
        (!entry.is_null()).then(|| image_base + u64::from(unsafe { (*entry).BeginAddress }))
    }

    /// Every function of this program and the libraries it loaded, unwound
    /// with registers that point nowhere and a stack pointer at the very end
    /// of the copy. Before the check, the first with a frame register or a
    /// large frame ended the process.
    #[test]
    fn registers_that_point_nowhere_end_the_walk() {
        list_modules();
        let (_, modules) = modules();
        let copy = vec![0u8; COPY_MAX + PAD];
        let base = copy.as_ptr() as u64;
        let mut frames = Vec::new();
        let (mut by_register, mut large) = (0, 0);
        for module in &modules {
            let mut pc = module.base;
            while pc < module.base + module.size {
                let mut image_base = 0u64;
                // SAFETY: a lookup in the loaded images' tables.
                let entry = unsafe { RtlLookupFunctionEntry(pc, &mut image_base, std::ptr::null_mut()) };
                if entry.is_null() {
                    pc += 16;
                    continue;
                }
                // SAFETY: a non-null entry points into the image's table.
                let (end, layout) = unsafe { (image_base + u64::from((*entry).EndAddress), frame_layout(image_base, entry)) };
                if let Some(layout) = layout {
                    by_register += usize::from(layout.register.is_some());
                    large += usize::from(layout.reach > PAD as u64);
                }
                for rsp in [base, base + COPY_MAX as u64 - 8] {
                    // SAFETY: plain data.
                    let mut context: AlignedContext = unsafe { std::mem::zeroed() };
                    context.0.Rip = end - 1;
                    context.0.Rsp = rsp;
                    context.0.Rbp = 0x10;
                    context.0.Rbx = u64::MAX;
                    unwind(&mut context.0, base, COPY_MAX, &copy, &mut frames);
                    assert_eq!(frames[0], end - 1);
                }
                pc = end.max(pc + 1);
            }
        }
        assert!(by_register > 0 && large > 0, "nothing here tests it: {by_register} by register, {large} large");
    }

    /// A busy thread's stack, read from outside it, runs through the
    /// function it is busy in and on out to the thread's start, and every
    /// address is in a module the module list has.
    #[test]
    fn a_busy_thread_is_caught_in_its_function() {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let (tx, rx) = channel();
        let worker = std::thread::spawn(move || {
            // SAFETY: no arguments.
            tx.send(unsafe { GetCurrentThreadId() }).unwrap();
            spin_in_a_named_function(&flag)
        });
        let tid = rx.recv().unwrap();
        std::thread::sleep(Duration::from_millis(20));
        // SAFETY: a thread of this process, alive until `stop`.
        let handle =
            unsafe { OpenThread(THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_LIMITED_INFORMATION, 0, tid) };
        assert!(!handle.is_null());
        let mut thread = Watched { id: 0, handle, cycles: 0, last: None, idle: 0, next_tick: 0, stack_top: 0 };
        let mut copy = vec![0u8; COPY_MAX + PAD];
        let mut frames = Vec::new();
        assert!(read_stack(&mut thread, &mut copy, &mut frames));
        stop.store(true, Ordering::Relaxed);
        worker.join().unwrap();
        assert!(frames.len() >= 3, "unwound to the thread's start: {frames:x?}");
        let spin = spin_in_a_named_function as fn(&AtomicBool) -> u64 as usize as u64;
        // The thread is in the function, or (inlined into its caller there)
        // the function's own start is the caller's.
        assert!(
            frames.iter().any(|f| function_start(*f) == Some(spin) || function_start(f.saturating_sub(1)) == Some(spin)),
            "{frames:x?}"
        );
        list_modules();
        let (_, modules) = modules();
        for f in &frames {
            assert!(modules.iter().any(|m| *f >= m.base && *f < m.base + m.size), "{f:x} in no module: {modules:#?}");
        }
    }
}
