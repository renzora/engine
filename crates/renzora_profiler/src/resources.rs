//! The machine around the frame: CPU, memory and GPU memory, as counters.
//!
//! Spans say what the engine did with its time. They cannot say that another
//! program was using the CPU at the same time, that the process is growing,
//! or that the GPU is running out of memory, and each of those has looked
//! like a regression in a profile: two bench runs of one build differed by 15%
//! because something else on the machine was busy, and nothing in the capture
//! said so. These counters do.
//!
//! - `CPU: this process (cores)`: CPU time this process used per second of
//!   wall time, so 2.5 means two and a half cores busy on average.
//! - `CPU: other processes (cores)`: the same for everything else on the
//!   machine. Above about one core, a run's absolute times are suspect.
//! - `CPU: whole machine (%)`: how busy every core was, together.
//! - `RAM: working set (MB)`, `RAM: committed (MB)`: what the process holds in
//!   physical memory, and what it has committed (on Windows, private bytes).
//!   Committed rising steadily through a still scene is a leak.
//! - `RAM: page faults (per s)`.
//! - `GPU memory: allocated (MB)`, `GPU memory: reserved (MB)`: what wgpu's
//!   allocator has handed out, and the blocks it holds to hand it out from.
//!
//! The CPU figures are averaged over [`SAMPLE_EVERY_NS`], not measured per
//! frame: the OS counts process CPU time in clock ticks (15.6 ms on Windows),
//! so a single frame's figure would be mostly rounding.

use std::sync::{Mutex, OnceLock};

use renzora_diagnostics_api::profiling;

use crate::Counter;

/// How often the process and machine are sampled.
const SAMPLE_EVERY_NS: u64 = 250_000_000;

/// The sampler kept between frames by [`crate::collect_frame`].
#[derive(Default)]
pub struct Machine {
    last: Option<(u64, os::Times)>,
    sampled_ns: u64,
    counters: Vec<Counter>,
    /// Each recorded thread's CPU reader and its last reading, by OS id.
    threads: std::collections::HashMap<u64, (os::ThreadClock, os::ThreadTimes)>,
    /// When the threads were last read, and the clock they were read with.
    threads_at: Option<(u64, os::Calibration)>,
}

impl Machine {
    /// This frame's counters: the latest sample, resampled when it is due.
    pub fn counters(&mut self, now_ns: u64) -> &[Counter] {
        if self.sampled_ns == 0 || now_ns.saturating_sub(self.sampled_ns) >= SAMPLE_EVERY_NS {
            self.sampled_ns = now_ns.max(1);
            self.sample(now_ns);
        }
        &self.counters
    }

    fn sample(&mut self, now_ns: u64) {
        let mut values: Vec<(String, f64)> = Vec::new();
        if let Some(times) = os::times() {
            self.process(now_ns, times, &mut values);
        }
        self.thread_times(now_ns, &mut values);
        if let Some(gpu) = gpu_memory() {
            values.push(("GPU memory: allocated (MB)".into(), gpu.allocated as f64 / MB));
            values.push(("GPU memory: reserved (MB)".into(), gpu.reserved as f64 / MB));
            values.push(("GPU memory: allocations".into(), gpu.allocations as f64));
            for (label, bytes) in gpu.largest {
                values.push((format!("GPU memory by label (MB): {label}"), bytes as f64 / MB));
            }
            for (kind, count) in gpu.objects {
                values.push((format!("GPU objects: {kind}"), count as f64));
            }
        }
        self.counters = values
            .into_iter()
            .map(|(name, value)| Counter { name: profiling::intern(&name), value })
            .collect();
    }

    /// Each recorded thread's share of a core over the last interval, as
    /// `Thread CPU (%): <thread>`, and on Linux the share it spent ready to
    /// run but waiting for a core, as `Thread waiting for a core (%): <thread>`.
    ///
    /// Set beside how much of the interval the thread spent inside spans,
    /// this separates work from waiting: a thread inside systems 80% of the
    /// time but on a core only 50% spent the difference blocked (a lock, the
    /// GPU, the disk) or pushed off its core by another thread or program,
    /// and no span says which systems were slow for that reason.
    fn thread_times(&mut self, now_ns: u64, values: &mut Vec<(String, f64)>) {
        let calibration = os::Calibration::now();
        let previous = self.threads_at.replace((now_ns, calibration));
        for (_, name, os_id) in profiling::os_threads() {
            if os_id == 0 {
                continue;
            }
            let entry = match self.threads.entry(os_id) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => {
                    let Some(clock) = os::ThreadClock::open(os_id) else { continue };
                    let Some(times) = clock.read() else { continue };
                    e.insert((clock, times));
                    continue;
                }
            };
            let Some(times) = entry.0.read() else { continue };
            let before = std::mem::replace(&mut entry.1, times);
            let Some((then_ns, then_calibration)) = &previous else { continue };
            let wall_s = now_ns.saturating_sub(*then_ns) as f64 / 1e9;
            if wall_s <= 0.0 {
                continue;
            }
            let Some(cpu_s) = os::cpu_seconds(&before, &times, then_calibration, &calibration, wall_s) else {
                continue;
            };
            values.push((format!("Thread CPU (%): {name}"), (cpu_s / wall_s * 100.0).clamp(0.0, 100.0)));
            if let Some(wait_s) = os::wait_seconds(&before, &times) {
                values.push((format!("Thread waiting for a core (%): {name}"), wait_s / wall_s * 100.0));
            }
        }
    }

    /// The process and machine figures: memory from this sample alone, rates
    /// from it and the one before.
    fn process(&mut self, now_ns: u64, times: os::Times, values: &mut Vec<(String, f64)>) {
        if let Some((then_ns, before)) = &self.last {
            let wall_s = now_ns.saturating_sub(*then_ns) as f64 / 1e9;
            let machine_s = times.machine_total_s - before.machine_total_s;
            if wall_s > 0.0 && machine_s > 0.0 {
                let process = (times.process_cpu_s - before.process_cpu_s) / wall_s;
                let busy = (times.machine_busy_s - before.machine_busy_s) / machine_s;
                let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
                values.push(("CPU: this process (cores)".into(), process));
                values.push(("CPU: other processes (cores)".into(), (busy * cores - process).max(0.0)));
                values.push(("CPU: whole machine (%)".into(), busy * 100.0));
                values.push(("RAM: page faults (per s)".into(), (times.page_faults - before.page_faults) / wall_s));
            }
        }
        values.push(("RAM: working set (MB)".into(), times.working_set_mb));
        values.push(("RAM: committed (MB)".into(), times.committed_mb));
        self.last = Some((now_ns, times));
    }
}

const MB: f64 = 1024.0 * 1024.0;

/// What wgpu's allocator held at the last report.
#[derive(Clone, Default)]
struct GpuMemory {
    allocated: u64,
    reserved: u64,
    allocations: usize,
    /// The labels holding the most memory, summed per label, largest first.
    largest: Vec<(String, u64)>,
    /// Live GPU objects by kind, from the device's internal counters.
    objects: Vec<(&'static str, usize)>,
}

/// How many labels [`GpuMemory::largest`] keeps. Enough to name what fills
/// the GPU; each is a counter in every frame, so not every label.
const LARGEST_LABELS: usize = 12;

/// Asks wgpu's allocator what it holds; set by [`watch_gpu_memory`].
type Report = Box<dyn Fn() -> Option<GpuMemory> + Send + Sync>;

static GPU_REPORT: Mutex<Option<Report>> = Mutex::new(None);
static GPU_MEMORY: Mutex<Option<GpuMemory>> = Mutex::new(None);

/// The latest GPU memory figures, once the reporting thread has one.
fn gpu_memory() -> Option<GpuMemory> {
    GPU_MEMORY.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The report boiled down: totals, and allocations summed by label. Bevy
/// leaves many resources unlabelled, and those sum under `(unlabelled)`.
fn summarise<'a>(allocated: u64, reserved: u64, allocations: impl Iterator<Item = (&'a str, u64)>) -> GpuMemory {
    let mut by_label: std::collections::HashMap<&str, u64> = std::collections::HashMap::new();
    let mut count = 0;
    for (name, size) in allocations {
        count += 1;
        let label = if name.is_empty() { "(unlabelled)" } else { name };
        *by_label.entry(label).or_default() += size;
    }
    let mut largest: Vec<(String, u64)> = by_label.into_iter().map(|(l, b)| (l.to_string(), b)).collect();
    largest.sort_by_key(|a| std::cmp::Reverse(a.1));
    largest.truncate(LARGEST_LABELS);
    GpuMemory { allocated, reserved, allocations: count, largest, objects: Vec::new() }
}

/// Render-world system: hands the render device to the GPU memory thread
/// whenever the device is new (first frame, or recreated after a device loss).
///
/// The report is made on a thread of its own, not here: wgpu builds it by
/// listing every live allocation with its label, thousands of them in a big
/// scene, and on the render thread that would be a hitch in the very profile
/// it is part of. Off it, a frame pays only the allocator's lock while the
/// list is copied, once a second, and only while recording.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn watch_gpu_memory(device: bevy::prelude::Res<bevy::render::renderer::RenderDevice>) {
    use bevy::ecs::change_detection::DetectChanges;
    if !device.is_changed() {
        return;
    }
    let device = device.wgpu_device().clone();
    let report: Report = Box::new(move || {
        device.generate_allocator_report().map(|r| {
            let mut gpu = summarise(
                r.total_allocated_bytes,
                r.total_reserved_bytes,
                r.allocations.iter().map(|a| (a.name.as_str(), a.size)),
            );
            // Live objects, because wgpu sizes every pass's and every
            // submit's resource tracker to the device's whole range of
            // texture and buffer indices, not to what the pass uses: each
            // live texture and buffer costs every pass a little CPU on the
            // render thread, and the editor holds thousands. wgpu 31 dropped
            // the instance's registry report; the device's counters (its
            // `counters` feature, turned on in this crate's manifest) count
            // the same objects as the backend holds them.
            let hal: wgpu::InternalCounters = device.get_internal_counters();
            let hal = hal.hal;
            gpu.objects = [
                ("textures", hal.textures.read()),
                ("texture views", hal.texture_views.read()),
                ("buffers", hal.buffers.read()),
                ("bind groups", hal.bind_groups.read()),
                ("samplers", hal.samplers.read()),
                ("render pipelines", hal.render_pipelines.read()),
            ]
            .into_iter()
            .map(|(kind, count)| (kind, count.max(0) as usize))
            .collect();
            gpu
        })
    });
    *GPU_REPORT.lock().unwrap_or_else(|e| e.into_inner()) = Some(report);

    static THREAD: OnceLock<()> = OnceLock::new();
    THREAD.get_or_init(|| {
        let spawned = std::thread::Builder::new()
            .name("renzora gpu memory".into())
            .spawn(|| loop {
                std::thread::sleep(std::time::Duration::from_secs(1));
                if !profiling::is_recording() {
                    continue;
                }
                let figures = GPU_REPORT
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_ref()
                    .and_then(|report| report());
                if figures.is_some() {
                    *GPU_MEMORY.lock().unwrap_or_else(|e| e.into_inner()) = figures;
                }
            });
        if let Err(e) = spawned {
            bevy::log::warn!("profiler: no GPU memory figures, the thread did not start: {e}");
        }
    });
}

#[cfg(windows)]
mod os {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes, GetSystemTimes};

    /// Running totals; [`super::Machine`] turns two of them into rates.
    pub(super) struct Times {
        pub process_cpu_s: f64,
        pub machine_busy_s: f64,
        pub machine_total_s: f64,
        pub page_faults: f64,
        pub working_set_mb: f64,
        pub committed_mb: f64,
    }

    /// A FILETIME is a count of 100 ns intervals.
    fn seconds(t: FILETIME) -> f64 {
        ((u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)) as f64 / 1e7
    }

    /// A handle to read another thread's CPU time through.
    pub(super) struct ThreadClock(usize);

    /// A thread's CPU cycles so far.
    #[derive(Clone, Copy)]
    pub(super) struct ThreadTimes {
        cycles: u64,
    }

    /// The timestamp counter when the threads were read. Windows counts a
    /// thread's CPU time in timestamp-counter cycles (`QueryThreadCycleTime`),
    /// precise where `GetThreadTimes` moves in 15.6 ms ticks, so a thread's
    /// share of a core is its cycles over the counter's own advance.
    #[derive(Clone, Copy)]
    pub(super) struct Calibration {
        tsc: u64,
    }

    impl Calibration {
        pub(super) fn now() -> Self {
            #[cfg(target_arch = "x86_64")]
            // SAFETY: reading the timestamp counter has no preconditions.
            let tsc = unsafe { core::arch::x86_64::_rdtsc() };
            #[cfg(not(target_arch = "x86_64"))]
            let tsc = 0;
            Self { tsc }
        }
    }

    impl ThreadClock {
        pub(super) fn open(os_id: u64) -> Option<Self> {
            use windows_sys::Win32::System::Threading::{OpenThread, THREAD_QUERY_LIMITED_INFORMATION};
            // SAFETY: a plain call; a null result is checked.
            let handle = unsafe { OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, u32::try_from(os_id).ok()?) };
            (!handle.is_null()).then_some(Self(handle as usize))
        }

        pub(super) fn read(&self) -> Option<ThreadTimes> {
            use windows_sys::Win32::System::WindowsProgramming::QueryThreadCycleTime;
            let mut cycles = 0u64;
            // SAFETY: the handle is open for query access until `drop`.
            let ok = unsafe { QueryThreadCycleTime(self.0 as windows_sys::Win32::Foundation::HANDLE, &mut cycles) };
            (ok != 0).then_some(ThreadTimes { cycles })
        }
    }

    impl Drop for ThreadClock {
        fn drop(&mut self) {
            // SAFETY: the handle came from `OpenThread` and is closed once.
            unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0 as windows_sys::Win32::Foundation::HANDLE) };
        }
    }

    /// CPU seconds between two readings; `None` without a timestamp counter.
    pub(super) fn cpu_seconds(
        before: &ThreadTimes,
        after: &ThreadTimes,
        then: &Calibration,
        now: &Calibration,
        wall_s: f64,
    ) -> Option<f64> {
        let tsc = now.tsc.checked_sub(then.tsc).filter(|t| *t > 0)?;
        Some(after.cycles.saturating_sub(before.cycles) as f64 / tsc as f64 * wall_s)
    }

    /// Windows keeps no per-thread count of time spent waiting for a core.
    pub(super) fn wait_seconds(_: &ThreadTimes, _: &ThreadTimes) -> Option<f64> {
        None
    }

    pub(super) fn times() -> Option<Times> {
        let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
        let (mut idle, mut machine_kernel, mut machine_user) = (zero, zero, zero);
        let mut memory = PROCESS_MEMORY_COUNTERS_EX {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            ..Default::default()
        };
        // SAFETY: every pointer is to a local of the type the call expects,
        // and the memory counters' `cb` holds the size of the larger struct
        // passed through the smaller one's pointer, as the API documents.
        let ok = unsafe {
            let process = GetCurrentProcess();
            GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) != 0
                && GetSystemTimes(&mut idle, &mut machine_kernel, &mut machine_user) != 0
                && GetProcessMemoryInfo(
                    process,
                    (&raw mut memory).cast::<PROCESS_MEMORY_COUNTERS>(),
                    memory.cb,
                ) != 0
        };
        if !ok {
            return None;
        }
        // The machine's kernel time includes its idle time.
        let total = seconds(machine_kernel) + seconds(machine_user);
        Some(Times {
            process_cpu_s: seconds(kernel) + seconds(user),
            machine_busy_s: total - seconds(idle),
            machine_total_s: total,
            page_faults: f64::from(memory.PageFaultCount),
            working_set_mb: memory.WorkingSetSize as f64 / super::MB,
            committed_mb: memory.PrivateUsage as f64 / super::MB,
        })
    }
}

#[cfg(target_os = "linux")]
mod os {
    /// Running totals; [`super::Machine`] turns two of them into rates.
    pub(super) struct Times {
        pub process_cpu_s: f64,
        pub machine_busy_s: f64,
        pub machine_total_s: f64,
        pub page_faults: f64,
        pub working_set_mb: f64,
        pub committed_mb: f64,
    }

    /// `/proc` counts CPU time in clock ticks, which are 100 a second on every
    /// Linux this runs on.
    const TICKS: f64 = 100.0;

    /// Reads a thread's scheduler statistics.
    pub(super) struct ThreadClock(u64);

    /// From `/proc/self/task/<tid>/schedstat`: nanoseconds on a core, and
    /// nanoseconds ready to run but waiting for one.
    #[derive(Clone, Copy)]
    pub(super) struct ThreadTimes {
        cpu_ns: u64,
        wait_ns: u64,
    }

    /// The scheduler's figures are in nanoseconds already.
    #[derive(Clone, Copy)]
    pub(super) struct Calibration;

    impl Calibration {
        pub(super) fn now() -> Self {
            Self
        }
    }

    impl ThreadClock {
        pub(super) fn open(os_id: u64) -> Option<Self> {
            Some(Self(os_id))
        }

        pub(super) fn read(&self) -> Option<ThreadTimes> {
            let text = std::fs::read_to_string(format!("/proc/self/task/{}/schedstat", self.0)).ok()?;
            let mut fields = text.split_whitespace().map(|f| f.parse::<u64>().ok());
            Some(ThreadTimes { cpu_ns: fields.next()??, wait_ns: fields.next()?? })
        }
    }

    pub(super) fn cpu_seconds(
        before: &ThreadTimes,
        after: &ThreadTimes,
        _: &Calibration,
        _: &Calibration,
        _: f64,
    ) -> Option<f64> {
        Some(after.cpu_ns.saturating_sub(before.cpu_ns) as f64 / 1e9)
    }

    pub(super) fn wait_seconds(before: &ThreadTimes, after: &ThreadTimes) -> Option<f64> {
        Some(after.wait_ns.saturating_sub(before.wait_ns) as f64 / 1e9)
    }

    pub(super) fn times() -> Option<Times> {
        let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
        // The command name is in brackets and may hold spaces, so fields are
        // counted from after its closing bracket: field 3 is the first there.
        let fields: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
        let field = |n: usize| fields.get(n - 3).and_then(|f| f.parse::<f64>().ok());
        let process_cpu_s = (field(14)? + field(15)?) / TICKS;
        let page_faults = field(10)? + field(12)?;

        let machine = std::fs::read_to_string("/proc/stat").ok()?;
        let cpu: Vec<f64> = machine
            .lines()
            .next()?
            .split_whitespace()
            .skip(1)
            .filter_map(|v| v.parse().ok())
            .collect();
        let total: f64 = cpu.iter().take(8).sum::<f64>() / TICKS;
        // idle and iowait.
        let idle = (cpu.get(3)? + cpu.get(4).copied().unwrap_or(0.0)) / TICKS;

        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        let kib = |key: &str| {
            status
                .lines()
                .find_map(|l| l.strip_prefix(key))
                .and_then(|v| v.split_whitespace().next()?.parse::<f64>().ok())
                .unwrap_or(0.0)
        };
        Some(Times {
            process_cpu_s,
            machine_busy_s: total - idle,
            machine_total_s: total,
            page_faults,
            working_set_mb: kib("VmRSS:") / 1024.0,
            committed_mb: (kib("RssAnon:") + kib("VmSwap:")) / 1024.0,
        })
    }
}

/// Elsewhere (macOS, mobile, the web) there are no process figures yet; the
/// GPU memory ones still come through where wgpu has them.
#[cfg(not(any(windows, target_os = "linux")))]
mod os {
    pub(super) struct Times {
        pub process_cpu_s: f64,
        pub machine_busy_s: f64,
        pub machine_total_s: f64,
        pub page_faults: f64,
        pub working_set_mb: f64,
        pub committed_mb: f64,
    }

    pub(super) fn times() -> Option<Times> {
        None
    }

    pub(super) struct ThreadClock;
    #[derive(Clone, Copy)]
    pub(super) struct ThreadTimes;
    #[derive(Clone, Copy)]
    pub(super) struct Calibration;

    impl Calibration {
        pub(super) fn now() -> Self {
            Self
        }
    }

    impl ThreadClock {
        pub(super) fn open(_: u64) -> Option<Self> {
            None
        }

        pub(super) fn read(&self) -> Option<ThreadTimes> {
            None
        }
    }

    pub(super) fn cpu_seconds(_: &ThreadTimes, _: &ThreadTimes, _: &Calibration, _: &Calibration, _: f64) -> Option<f64> {
        None
    }

    pub(super) fn wait_seconds(_: &ThreadTimes, _: &ThreadTimes) -> Option<f64> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first sample gives memory only; the next, a quarter second on,
    /// adds the rates, and burning CPU in between shows as this process's.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn a_second_sample_adds_cpu_rates() {
        let name = |n: &str| profiling::intern(n);
        let mut machine = Machine::default();
        let start = profiling::now_ns();
        let first: Vec<u32> = machine.counters(start).iter().map(|c| c.name).collect();
        assert!(first.contains(&name("RAM: working set (MB)")));
        assert!(!first.contains(&name("CPU: this process (cores)")));

        let until = std::time::Instant::now() + std::time::Duration::from_millis(300);
        let mut spin = 0u64;
        while std::time::Instant::now() < until {
            spin = std::hint::black_box(spin.wrapping_add(1));
        }
        let second = machine.counters(profiling::now_ns()).to_vec();
        let value = |n: &str| second.iter().find(|c| c.name == name(n)).map(|c| c.value);
        let process = value("CPU: this process (cores)").expect("a CPU figure");
        assert!(process > 0.3, "a spinning thread is most of a core, got {process}");
        assert!(value("RAM: working set (MB)").is_some_and(|mb| mb > 1.0));
    }

    /// Allocations sum by label, unnamed ones together, largest first.
    #[test]
    fn gpu_memory_sums_by_label() {
        let gpu = summarise(
            600,
            1000,
            [("shadow map", 300), ("", 100), ("mesh", 50), ("", 150)].into_iter(),
        );
        assert_eq!(gpu.allocations, 4);
        assert_eq!(
            gpu.largest,
            vec![("shadow map".to_string(), 300), ("(unlabelled)".to_string(), 250), ("mesh".to_string(), 50)]
        );
    }

    /// A thread that records a span is found by its OS id, and a thread
    /// spinning between two samples shows most of a core.
    #[cfg(any(all(windows, target_arch = "x86_64"), target_os = "linux"))]
    #[test]
    fn a_recorded_thread_reports_its_share_of_a_core() {
        // It switches the process-wide recorder, as the profiler's own tests do.
        let _serial = crate::tests::SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let worker = std::thread::Builder::new()
            .name("spinner under test".into())
            .spawn(move || {
                use bevy::log::tracing_subscriber::prelude::*;
                // The recorder registers a thread on its first span event,
                // which takes its layer on this thread.
                let subscriber = bevy::log::tracing_subscriber::Registry::default().with(profiling::ProfileLayer);
                bevy::log::tracing::subscriber::with_default(subscriber, || {
                    profiling::set_recording(true);
                    drop(bevy::log::info_span!("spin").entered());
                });
                let mut spin = 0u64;
                while rx.try_recv().is_err() {
                    spin = std::hint::black_box(spin.wrapping_add(1));
                }
            })
            .unwrap();
        let registered = || profiling::os_threads().iter().any(|(_, n, id)| n == "spinner under test" && *id != 0);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !registered() && std::time::Instant::now() < until {
            std::thread::yield_now();
        }
        assert!(registered(), "the thread registered with its OS id");
        let mut machine = Machine::default();
        machine.counters(profiling::now_ns());
        std::thread::sleep(std::time::Duration::from_millis(300));
        let counters = machine.counters(profiling::now_ns()).to_vec();
        tx.send(()).ok();
        worker.join().ok();
        profiling::set_recording(false);
        let name = profiling::intern("Thread CPU (%): spinner under test");
        let share = counters.iter().find(|c| c.name == name).map(|c| c.value).expect("the thread's figure");
        assert!(share > 50.0, "a spinning thread is most of a core, got {share}%");
    }
}
