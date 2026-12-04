//! Keeping the physics threads on processors that share a last-level cache.
//!
//! The solver's threads hand bodies to each other many times a step: a
//! body's velocity is written by whichever thread solves its contact in one
//! colour and read by another in the next, over a hundred colours a step on
//! a heap. Where those threads share an L3 cache a handover is a hit in it;
//! where they do not, it is a trip between dies. A Ryzen 9 5950X has two
//! dies of eight cores, each with its own L3, and the OS spread the pool over
//! both: seven threads on a 1000-body heap spent more than twice a single
//! thread's working time on the same contacts (not counting the barriers),
//! and the step took 2.1 to 2.5 ms. With every thread on one die it took
//! 1.57, and a 4000-body heap went from about 7.4 ms to 4.3. Spreading the
//! same threads over one logical processor per core on both dies (so no two
//! shared a core) did not help: it is the crossing between dies that costs.
//!
//! A machine with one L3 for every core (most Intel desktops, Apple silicon,
//! small Ryzens) has nothing to choose, and the threads are left alone.

/// A set of logical processors that share one last-level cache.
#[derive(Clone)]
pub(crate) struct CacheGroup {
    #[cfg(windows)]
    group: windows_sys::Win32::System::SystemInformation::GROUP_AFFINITY,
    #[cfg(target_os = "linux")]
    cpus: Vec<usize>,
    /// How many logical processors it has.
    pub size: usize,
}

/// The processors physics should keep to, or `None` to let the OS place its
/// threads (one cache for the whole machine, or no way to ask).
///
/// The largest group, and of equal ones the last: processor 0 is where the
/// OS tends to take interrupts and where the main thread most often starts.
/// A group of fewer than four is not worth giving up the other cores for.
pub(crate) fn choose() -> Option<CacheGroup> {
    let groups = groups();
    if groups.len() < 2 {
        return None;
    }
    let best = groups.iter().map(|g| g.size).max()?;
    groups.into_iter().rev().find(|g| g.size == best).filter(|g| g.size >= 4)
}

/// Keep the calling thread on `group`'s processors. Failing is harmless: the
/// thread runs where the OS puts it, as it did before.
pub(crate) fn pin(group: &CacheGroup) {
    #[cfg(windows)]
    // SAFETY: the affinity is a valid group mask the OS reported, and
    // `GetCurrentThread` is a pseudo-handle that needs no closing.
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadGroupAffinity};
        SetThreadGroupAffinity(GetCurrentThread(), &group.group, std::ptr::null_mut());
    }
    #[cfg(target_os = "linux")]
    // SAFETY: `set` is a zeroed `cpu_set_t` filled through libc's own macro,
    // and 0 means the calling thread.
    unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        // A processor number past what a `cpu_set_t` holds would index out
        // of it; such a machine keeps those processors out of the set.
        for &cpu in group.cpus.iter().filter(|&&cpu| cpu < libc::CPU_SETSIZE as usize) {
            libc::CPU_SET(cpu, &mut set);
        }
        libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &set);
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    let _ = group;
}

/// Every L3 cache's processors, as the OS reports them.
#[cfg(windows)]
fn groups() -> Vec<CacheGroup> {
    use windows_sys::Win32::System::SystemInformation::{
        GetLogicalProcessorInformationEx, RelationCache, SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
    };
    let mut len = 0u32;
    // SAFETY: a null buffer with length 0 only asks for the size needed.
    unsafe { GetLogicalProcessorInformationEx(RelationCache, std::ptr::null_mut(), &mut len) };
    if len == 0 {
        return Vec::new();
    }
    // Records are variable length and 8-byte aligned; a `u64` buffer keeps
    // them so.
    let mut buffer = vec![0u64; (len as usize).div_ceil(8)];
    let base = buffer.as_mut_ptr() as *mut u8;
    // SAFETY: the buffer holds `len` bytes.
    if unsafe { GetLogicalProcessorInformationEx(RelationCache, base.cast(), &mut len) } == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut at = 0usize;
    while at + std::mem::size_of::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>() <= len as usize {
        // SAFETY: `at` is the start of a record the OS wrote, each record
        // says its own size, and every one asked for is a cache.
        let record = unsafe { &*(base.add(at) as *const SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX) };
        if record.Size == 0 {
            break;
        }
        // SAFETY: as above.
        let cache = unsafe { &record.Anonymous.Cache };
        // A cache that spans processor groups (machines past 64 logical
        // processors) lists several masks; its first is enough to keep to.
        if cache.Level == 3 && cache.GroupCount <= 1 {
            // SAFETY: with one group the mask is the first union member.
            let group = unsafe { cache.Anonymous.GroupMask };
            out.push(CacheGroup { group, size: group.Mask.count_ones() as usize });
        }
        at += record.Size as usize;
    }
    out
}

/// Every L3 cache's processors, from sysfs.
#[cfg(target_os = "linux")]
fn groups() -> Vec<CacheGroup> {
    let mut seen: Vec<Vec<usize>> = Vec::new();
    for cpu in 0.. {
        let dir = format!("/sys/devices/system/cpu/cpu{cpu}/cache");
        if !std::path::Path::new(&dir).exists() {
            break;
        }
        for index in 0..8 {
            let read = |file: &str| std::fs::read_to_string(format!("{dir}/index{index}/{file}")).ok();
            let Some(level) = read("level") else { break };
            if level.trim() != "3" {
                continue;
            }
            if let Some(list) = read("shared_cpu_list").map(|l| cpu_list(l.trim())) {
                if !list.is_empty() && !seen.contains(&list) {
                    seen.push(list);
                }
            }
        }
    }
    seen.into_iter().map(|cpus| CacheGroup { size: cpus.len(), cpus }).collect()
}

/// `0-7,16-23` as the processors it names.
#[cfg(target_os = "linux")]
fn cpu_list(text: &str) -> Vec<usize> {
    let mut out = Vec::new();
    for part in text.split(',').filter(|p| !p.is_empty()) {
        match part.split_once('-') {
            Some((a, b)) => {
                if let (Ok(a), Ok(b)) = (a.parse::<usize>(), b.parse::<usize>()) {
                    out.extend(a..=b);
                }
            }
            None => out.extend(part.parse::<usize>().ok()),
        }
    }
    out
}

#[cfg(not(any(windows, target_os = "linux")))]
fn groups() -> Vec<CacheGroup> {
    Vec::new()
}
