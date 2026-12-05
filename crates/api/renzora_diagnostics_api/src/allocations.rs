//! Counting heap allocations per thread, so the profiler can say which systems
//! allocate, and keeping track of large allocations, so it can say what memory
//! is being held and who made it.
//!
//! [`CountingAllocator`] is the process's global allocator. It hands every
//! request to the system allocator and adds to per-thread counts of
//! allocations, frees and their bytes. The profiler stamps every span edge
//! with the counts (see `profiling::record`), so a span's allocations are the
//! difference between its exit and its enter, children included.
//!
//! While a profile records, every allocation of [`LARGE`] bytes or more is
//! also entered in a fixed table with its size, when it was made and (on
//! Windows) the call stack that made it, and taken out again when it is freed.
//! What is left in the table is what the scene is holding on to;
//! [`live_large`] reads it. Small allocations are not tracked one by one:
//! there are thousands a frame, and their counts per span already say who
//! makes them.
//!
//! # Why in this crate
//!
//! A Rust dylib links its own allocator when it is built, so an allocator
//! defined in the executable sees nothing allocated inside a dylib, and one
//! defined in a dylib sees that dylib and whatever is built after it against
//! it (measured: an allocator in the executable counted none of 1000
//! allocations made inside a dylib). This crate is embedded once in the
//! shared contract image (`renzora_dylib`), which everything Renzora builds
//! links against: the engine binary, the editor image and native plugins.
//!
//! What it cannot see is allocation inside Bevy's own image (`bevy_dylib`),
//! which is built before the contract: Bevy's non-generic internals. Generic
//! Bevy code (a `Vec` growing, `Commands` buffers, queries collected) is
//! compiled into the crate that uses it, so it is counted there. A lean
//! export links everything statically, and there the count is complete.
//!
//! The same split means memory can be allocated by one allocator and freed by
//! the other (both hand everything to the system heap, so that is safe). A
//! running total of live bytes would drift with every such free, which is why
//! there is none: per-span frees, and the large-allocation table, which only
//! ever removes an address it holds, cannot drift.
//!
//! # Cost
//!
//! Four additions to a thread-local per allocation or free, a nanosecond or
//! so beside the tens of nanoseconds the system allocator takes. Always on: a
//! global allocator cannot be swapped at runtime, and switching the counting
//! on and off would cost the same check it saves. Large allocations, only
//! while recording, add a stack capture of about a microsecond each; they are
//! rare (a few a frame at most) because they are large.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

/// The global allocator: the system's, counted. See the module docs.
pub struct CountingAllocator;

thread_local! {
    /// This thread's allocations, requested bytes, frees and freed bytes
    /// since it started. No destructor, so it is safe to touch from inside
    /// the allocator at any point of a thread's life, its teardown included.
    static COUNTS: Cell<[u64; 4]> = const { Cell::new([0; 4]) };
}

#[inline]
fn count_alloc(bytes: usize) {
    COUNTS.with(|c| {
        let mut n = c.get();
        n[0] = n[0].wrapping_add(1);
        n[1] = n[1].wrapping_add(bytes as u64);
        c.set(n);
    });
}

#[inline]
fn count_free(bytes: usize) {
    COUNTS.with(|c| {
        let mut n = c.get();
        n[2] = n[2].wrapping_add(1);
        n[3] = n[3].wrapping_add(bytes as u64);
        c.set(n);
    });
}

// SAFETY: every call is forwarded unchanged to `System`, which upholds the
// `GlobalAlloc` contract; counting and tracking neither allocate nor touch
// the memory.
unsafe impl GlobalAlloc for CountingAllocator {
    #[inline]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count_alloc(layout.size());
        // SAFETY: forwarded with the caller's guarantees.
        let ptr = unsafe { System.alloc(layout) };
        track(ptr, layout.size());
        ptr
    }

    #[inline]
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count_alloc(layout.size());
        // SAFETY: forwarded with the caller's guarantees.
        let ptr = unsafe { System.alloc_zeroed(layout) };
        track(ptr, layout.size());
        ptr
    }

    #[inline]
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        count_free(layout.size());
        untrack(ptr, layout.size());
        // SAFETY: forwarded with the caller's guarantees.
        unsafe { System.dealloc(ptr, layout) }
    }

    /// Counted as a free of the old size and an allocation of the new: a
    /// `Vec` growing is the commonest allocation in a frame, and most growth
    /// moves the buffer.
    #[inline]
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count_free(layout.size());
        count_alloc(new_size);
        untrack(ptr, layout.size());
        // SAFETY: forwarded with the caller's guarantees.
        let moved = unsafe { System.realloc(ptr, layout, new_size) };
        if moved.is_null() {
            // The old block is still the caller's; it is simply no longer
            // tracked, which loses one entry and is never wrong.
            return moved;
        }
        track(moved, new_size);
        moved
    }
}

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator;

/// This thread's running count of heap allocations, and of the bytes they
/// asked for. Only differences mean anything.
#[inline]
pub fn thread_allocations() -> (u64, u64) {
    let n = COUNTS.with(Cell::get);
    (n[0], n[1])
}

/// This thread's running counts: allocations, their bytes, frees, their
/// bytes. Only differences mean anything.
#[inline]
pub fn thread_counts() -> [u64; 4] {
    COUNTS.with(Cell::get)
}

// ── Large allocations ───────────────────────────────────────────────────────

/// The size from which an allocation is tracked one by one while recording.
/// Large enough that a frame makes few (the stack capture is the cost), small
/// enough to catch textures, mesh buffers, arenas and grown collections.
pub const LARGE: usize = 64 * 1024;

/// Room in the table. Past it, a large allocation goes untracked and is
/// counted in [`untracked_large`]; a scene holding more than this many large
/// blocks made while recording is rare, and the count says so when it is not.
const SLOTS: usize = 8192;
/// Probes before giving up on finding a slot or an address.
const PROBES: usize = 32;
/// Frames of call stack kept per allocation.
pub const STACK_DEPTH: usize = 28;
/// A slot claimed by a writer still filling it in.
const BUSY: usize = 1;

struct Slot {
    /// 0 when free, [`BUSY`] while being written, else the block's address.
    ptr: AtomicUsize,
    size: AtomicUsize,
    at_ns: AtomicU64,
    depth: AtomicUsize,
    frames: [AtomicUsize; STACK_DEPTH],
}

impl Slot {
    const fn new() -> Self {
        Self {
            ptr: AtomicUsize::new(0),
            size: AtomicUsize::new(0),
            at_ns: AtomicU64::new(0),
            depth: AtomicUsize::new(0),
            frames: [const { AtomicUsize::new(0) }; STACK_DEPTH],
        }
    }
}

/// A fixed table, so tracking never allocates (it runs inside the allocator).
/// About 2.3 MB, zeroed, in the shared image; untouched pages cost nothing.
static TABLE: [Slot; SLOTS] = [const { Slot::new() }; SLOTS];
static TRACKING: AtomicBool = AtomicBool::new(false);
static UNTRACKED: AtomicU64 = AtomicU64::new(0);

fn home(ptr: usize) -> usize {
    // Addresses share their low bits (alignment) and cluster; Fibonacci
    // hashing spreads them.
    ptr.wrapping_mul(0x9E37_79B9_7F4A_7C15_u64 as usize) >> (usize::BITS - SLOTS.trailing_zeros())
}

#[inline]
fn track(ptr: *mut u8, size: usize) {
    if size < LARGE || ptr.is_null() || !TRACKING.load(Ordering::Relaxed) {
        return;
    }
    let ptr = ptr as usize;
    let start = home(ptr);
    for i in 0..PROBES {
        let slot = &TABLE[(start + i) & (SLOTS - 1)];
        if slot.ptr.compare_exchange(0, BUSY, Ordering::Acquire, Ordering::Relaxed).is_err() {
            continue;
        }
        slot.size.store(size, Ordering::Relaxed);
        slot.at_ns.store(crate::profiling::now_ns(), Ordering::Relaxed);
        let mut frames = [0usize; STACK_DEPTH];
        let depth = capture_stack(&mut frames);
        for (to, from) in slot.frames.iter().zip(&frames[..depth]) {
            to.store(*from, Ordering::Relaxed);
        }
        slot.depth.store(depth, Ordering::Relaxed);
        // Release: a reader that sees the address sees the rest with it.
        slot.ptr.store(ptr, Ordering::Release);
        return;
    }
    UNTRACKED.fetch_add(1, Ordering::Relaxed);
}

#[inline]
fn untrack(ptr: *mut u8, size: usize) {
    if size < LARGE {
        return;
    }
    // Not gated on recording: a block tracked while recording and freed just
    // after must still leave the table, or the next recording reports it.
    let ptr = ptr as usize;
    let start = home(ptr);
    for i in 0..PROBES {
        let slot = &TABLE[(start + i) & (SLOTS - 1)];
        if slot.ptr.load(Ordering::Relaxed) == ptr {
            slot.ptr.store(0, Ordering::Release);
            return;
        }
    }
}

/// The calling thread's return addresses, innermost first, skipping the
/// allocator's own frames. Does not allocate.
#[cfg(windows)]
#[inline]
fn capture_stack(frames: &mut [usize; STACK_DEPTH]) -> usize {
    // SAFETY: the buffer holds STACK_DEPTH pointers and the hash is optional.
    // Skipping 3: this function, `track` and the allocator method (when not
    // inlined; when it is, one caller frame is lost, which costs nothing).
    let n = unsafe {
        windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace(
            3,
            STACK_DEPTH as u32,
            frames.as_mut_ptr().cast(),
            std::ptr::null_mut(),
        )
    };
    n as usize
}

/// No cheap, allocation-free stack capture here: sizes and times only.
#[cfg(not(windows))]
#[inline]
fn capture_stack(_frames: &mut [usize; STACK_DEPTH]) -> usize {
    0
}

/// Start or stop tracking large allocations. Starting empties the table, so a
/// recording reports only what was allocated during it.
pub fn set_tracking(on: bool) {
    if on && !TRACKING.load(Ordering::Relaxed) {
        for slot in &TABLE {
            // A slot mid-write (BUSY) belongs to a writer that will finish it;
            // it reports one allocation from just before the start.
            let _ = slot.ptr.try_update(Ordering::AcqRel, Ordering::Relaxed, |p| (p > BUSY).then_some(0));
        }
        UNTRACKED.store(0, Ordering::Relaxed);
    }
    TRACKING.store(on, Ordering::Relaxed);
}

/// Large allocations that found no room in the table since tracking started.
pub fn untracked_large() -> u64 {
    UNTRACKED.load(Ordering::Relaxed)
}

/// One large allocation still alive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LargeAllocation {
    pub size: usize,
    /// `profiling::now_ns` when it was made.
    pub at_ns: u64,
    /// Return addresses, innermost first; empty where stacks are not captured.
    pub frames: Vec<usize>,
}

/// Every large allocation made since tracking started and not yet freed.
pub fn live_large() -> Vec<LargeAllocation> {
    let mut out = Vec::new();
    for slot in &TABLE {
        let ptr = slot.ptr.load(Ordering::Acquire);
        if ptr <= BUSY {
            continue;
        }
        let depth = slot.depth.load(Ordering::Relaxed).min(STACK_DEPTH);
        let entry = LargeAllocation {
            size: slot.size.load(Ordering::Relaxed),
            at_ns: slot.at_ns.load(Ordering::Relaxed),
            frames: slot.frames[..depth].iter().map(|f| f.load(Ordering::Relaxed)).collect(),
        };
        // Freed and reused while it was read: skip it, the next read is a
        // second away.
        if slot.ptr.load(Ordering::Acquire) == ptr {
            out.push(entry);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // The tests below call `GLOBAL` directly rather than allocating through
    // `vec!`. Whether ordinary allocations reach this allocator is a question
    // of how the test binary is linked, not of the counting: in CI's Linux
    // build, with the standard library linked dynamically (Bevy's
    // `dynamic_linking`), the test binary's `vec!` calls went to the
    // standard library's own allocator hook and this one counted nothing, so
    // tests written against `vec!` failed there while the counting itself was
    // fine. Going through `GLOBAL` tests the counting on every platform;
    // `vec_allocations_reach_the_counter` checks the hookup where it holds.

    /// Allocate `size` bytes through the counting allocator itself.
    fn alloc(size: usize) -> (*mut u8, Layout) {
        let layout = Layout::from_size_align(size, 8).unwrap();
        // SAFETY: a non-zero size with a valid alignment.
        let ptr = unsafe { GLOBAL.alloc(layout) };
        assert!(!ptr.is_null());
        (ptr, layout)
    }

    fn free((ptr, layout): (*mut u8, Layout)) {
        // SAFETY: allocated by `alloc` above with this same layout.
        unsafe { GLOBAL.dealloc(ptr, layout) }
    }

    #[test]
    fn allocations_and_frees_on_this_thread_are_counted() {
        let before = thread_counts();
        let blocks: [_; 10] = std::array::from_fn(|i| alloc(100 + i));
        let middle = thread_counts();
        assert!(middle[0] - before[0] >= 10, "ten blocks, got {}", middle[0] - before[0]);
        assert!(middle[1] - before[1] >= 1045);
        blocks.into_iter().for_each(free);
        let after = thread_counts();
        assert!(after[2] - middle[2] >= 10, "all of them freed");
        assert!(after[3] - middle[3] >= 1045);
    }

    /// Where the allocator is the one ordinary code uses (Windows here, and
    /// every shipped build), a plain `Vec` is counted.
    #[cfg(windows)]
    #[test]
    fn vec_allocations_reach_the_counter() {
        let before = thread_counts();
        let v: Vec<Vec<u8>> = (0..10).map(|i| vec![0u8; 100 + i]).collect();
        std::hint::black_box(&v);
        let middle = thread_counts();
        assert!(middle[0] - before[0] >= 11, "ten vectors and the outer one, got {}", middle[0] - before[0]);
    }

    /// A large block made while tracking is listed until it is freed, with
    /// its size and (on Windows) where it came from; one made before tracking
    /// started is not.
    #[test]
    fn a_large_allocation_is_live_until_freed() {
        // Recording switches tracking too, so take turns with its tests.
        let _serial = crate::profiling::tests::SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let before = alloc(LARGE * 3);
        set_tracking(true);
        let size = LARGE * 2 + 17;
        let block = alloc(size);
        let mine = |list: Vec<LargeAllocation>| list.into_iter().filter(|a| a.size == size).count();
        assert_eq!(mine(live_large()), 1);
        if cfg!(windows) {
            let entry = live_large().into_iter().find(|a| a.size == size).unwrap();
            assert!(entry.frames.len() > 2, "a stack was captured: {:?}", entry.frames);
        }
        assert!(live_large().iter().all(|a| a.size != LARGE * 3), "made before tracking");
        free(block);
        assert_eq!(mine(live_large()), 0, "gone once freed");
        set_tracking(false);
        free(before);
    }
}
