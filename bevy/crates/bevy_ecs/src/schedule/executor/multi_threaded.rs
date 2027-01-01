use alloc::{boxed::Box, vec::Vec};
use bevy_platform::cell::SyncUnsafeCell;
use bevy_platform::sync::Arc;
use bevy_platform::time::Instant;
use bevy_tasks::{ComputeTaskPool, Scope, TaskPool, ThreadExecutor};
use concurrent_queue::ConcurrentQueue;
use core::{any::Any, panic::AssertUnwindSafe};
use fixedbitset::FixedBitSet;
use std::sync::{Mutex, MutexGuard};

#[cfg(feature = "trace")]
use tracing::{info_span, Span};

use crate::{
    error::{BevyError, ErrorContext, ErrorHandler, Result},
    prelude::Resource,
    schedule::{
        is_apply_deferred, ConditionWithAccess, SystemExecutor, SystemSchedule, SystemWithAccess,
    },
    system::{BoxedSystem, RunSystemError, ScheduleSystem},
    world::{unsafe_world_cell::UnsafeWorldCell, World},
};
#[cfg(feature = "hotpatching")]
use crate::{prelude::DetectChanges, HotPatchChanges};

use super::__rust_begin_short_backtrace;

/// Borrowed data used by the [`MultiThreadedExecutor`].
struct Environment<'env, 'sys> {
    executor: &'env MultiThreadedExecutor,
    systems: &'sys [SyncUnsafeCell<SystemWithAccess>],
    conditions: SyncUnsafeCell<Conditions<'sys>>,
    world_cell: UnsafeWorldCell<'env>,
}

struct Conditions<'a> {
    system_conditions: &'a mut [Vec<ConditionWithAccess>],
    set_conditions: &'a mut [Vec<ConditionWithAccess>],
    sets_with_conditions_of_systems: &'a [FixedBitSet],
    systems_in_sets_with_conditions: &'a [FixedBitSet],
}

impl<'env, 'sys> Environment<'env, 'sys> {
    fn new(
        executor: &'env MultiThreadedExecutor,
        schedule: &'sys mut SystemSchedule,
        world: &'env mut World,
    ) -> Self {
        Environment {
            executor,
            systems: SyncUnsafeCell::from_mut(schedule.systems.as_mut_slice()).as_slice_of_cells(),
            conditions: SyncUnsafeCell::new(Conditions {
                system_conditions: &mut schedule.system_conditions,
                set_conditions: &mut schedule.set_conditions,
                sets_with_conditions_of_systems: &schedule.sets_with_conditions_of_systems,
                systems_in_sets_with_conditions: &schedule.systems_in_sets_with_conditions,
            }),
            world_cell: world.as_unsafe_world_cell(),
        }
    }
}

/// Per-system data used by the [`MultiThreadedExecutor`].
// Copied here because it can't be read from the system when it's running.
struct SystemTaskMetadata {
    /// The set of systems whose `component_access_set()` conflicts with this one.
    conflicting_systems: FixedBitSet,
    /// The set of systems whose `component_access_set()` conflicts with this system's conditions.
    /// Note that this is separate from `conflicting_systems` to handle the case where
    /// a system is skipped by an earlier system set condition or system stepping,
    /// and needs access to run its conditions but not for itself.
    condition_conflicting_systems: FixedBitSet,
    /// Indices of the systems that directly depend on the system.
    dependents: Vec<usize>,
    /// Is `true` if the system does not access `!Send` data.
    is_send: bool,
    /// Is `true` if the system is exclusive.
    is_exclusive: bool,
}

/// The result of running a system that is sent across a channel.
struct SystemResult {
    system_index: usize,
    /// How long the system itself took, for [`ExecutorState::system_cost_ns`].
    elapsed_ns: u32,
}

/// RENZORA PATCH (cheap-system-batches): everything here about cheap systems,
/// batches, `recheck` and `unblocks` is ours, from commit 2ca11a150.
///
/// The default for [`MultiThreadedExecutor`]'s inline threshold, in microseconds.
///
/// Starting a system as a task costs a few microseconds: queue it, wake a
/// pool thread, then a full executor pass when it reports back. Many systems
/// do less work than that, and for them the executor is the bottleneck. A
/// system whose recent runs all finished faster than this is called directly
/// in the executor pass instead. `BEVY_EXECUTOR_INLINE_US` overrides it; `0`
/// turns inlining off.
const DEFAULT_INLINE_BELOW_US: u32 = 10;

/// Not yet measured: never inlined.
const UNKNOWN_COST: u32 = u32::MAX;

/// The default for how much work, in microseconds, one batch of cheap systems
/// holds. Larger batches pay for fewer tasks and wake-ups; smaller ones
/// spread over more threads. `BEVY_EXECUTOR_BATCH_US` overrides it; a large
/// value runs every cheap system on the thread that found it.
const DEFAULT_BATCH_US: u64 = 40;

fn batch_budget_ns() -> u64 {
    static BUDGET: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *BUDGET.get_or_init(|| {
        std::env::var("BEVY_EXECUTOR_BATCH_US")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(DEFAULT_BATCH_US)
            .saturating_mul(1000)
    })
}

fn inline_below_ns() -> u32 {
    static THRESHOLD: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *THRESHOLD.get_or_init(|| {
        std::env::var("BEVY_EXECUTOR_INLINE_US")
            .ok()
            .and_then(|v| v.trim().parse::<u32>().ok())
            .unwrap_or(DEFAULT_INLINE_BELOW_US)
            .saturating_mul(1000)
    })
}

/// RENZORA PATCH (keep-last-system): whether the thread that starts systems
/// keeps the last one for itself. See [`ExecutorState::tick`].
/// `BEVY_EXECUTOR_KEEP=0` turns it off, to compare both ways on one build.
fn keep_last_system() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("BEVY_EXECUTOR_KEEP").map_or(true, |v| v.trim() != "0"))
}

/// RENZORA PATCH (keep-last-system):
/// Less batched work than this, in nanoseconds, is run before a kept system
/// is given up for it: waking a thread for that system would take longer.
const WAKE_COST_NS: u64 = 15_000;

fn elapsed_ns(start: Instant) -> u32 {
    u32::try_from(start.elapsed().as_nanos()).unwrap_or(u32::MAX - 1)
}

/// Runs the schedule using a thread pool. Non-conflicting systems can run in parallel.
pub struct MultiThreadedExecutor {
    /// The running state, protected by a mutex so that a reference to the executor can be shared across tasks.
    state: Mutex<ExecutorState>,
    /// Queue of system completion events.
    system_completion: ConcurrentQueue<SystemResult>,
    /// Setting when true applies deferred system buffers after all systems have run
    apply_final_deferred: bool,
    /// When set, tells the executor that a thread has panicked.
    panic_payload: Mutex<Option<Box<dyn Any + Send>>>,
    starting_systems: FixedBitSet,
    /// Systems whose recent cost is below this many nanoseconds run inline,
    /// in the executor pass, instead of as a task. `0` never inlines.
    inline_below_ns: u32,
    /// About how much work one batch of cheap systems holds, in nanoseconds.
    batch_budget_ns: u64,
    /// Cached tracing span
    #[cfg(feature = "trace")]
    executor_span: Span,
}

/// The state of the executor while running.
pub struct ExecutorState {
    /// Metadata for scheduling and running system tasks.
    system_task_metadata: Vec<SystemTaskMetadata>,
    /// The set of systems whose `component_access_set()` conflicts with this system set's conditions.
    set_condition_conflicting_systems: Vec<FixedBitSet>,
    /// Returns `true` if a system with non-`Send` access is running.
    local_thread_running: bool,
    /// Returns `true` if an exclusive system is running.
    exclusive_running: bool,
    /// The number of systems that are running.
    num_running_systems: usize,
    /// The number of dependencies each system has that have not been satisfied. A dependency
    /// is satisfied when the predecessor completes.
    num_dependencies_remaining: Vec<usize>,
    /// System sets whose conditions have been evaluated.
    evaluated_sets: FixedBitSet,
    /// Systems that have no remaining dependencies and are waiting to run.
    ready_systems: FixedBitSet,
    /// copy of `ready_systems`
    ready_systems_copy: FixedBitSet,
    /// Systems that are running.
    running_systems: FixedBitSet,
    /// Systems that got skipped.
    skipped_systems: FixedBitSet,
    /// Systems whose conditions have been evaluated and were run or skipped.
    completed_systems: FixedBitSet,
    /// Systems that have run but have not had their buffers applied.
    unapplied_systems: FixedBitSet,
    /// Each system's recent cost in nanoseconds: its last run, or a slowly
    /// decaying earlier peak if that was larger, so one slow run keeps a
    /// system out of the inline path for a while. [`UNKNOWN_COST`] until it
    /// has run once.
    system_cost_ns: Vec<u32>,
    /// Ready systems worth looking at in the next pass. A blocked system
    /// stays blocked until something it waits on changes, so instead of
    /// testing every ready system on every pass, a system is put back here
    /// only when it becomes ready, or when one of `unblocks` says a system
    /// that finished may have been what blocked it.
    recheck: FixedBitSet,
    /// Per system, the systems its finishing may unblock: those whose access,
    /// conditions or sets' conditions conflict with it.
    unblocks: Vec<FixedBitSet>,
    /// The open batch of cheap systems, in the order they run: filled during
    /// a pass, handed to a task when it holds enough work, and otherwise run
    /// by the thread holding the executor at the end of the pass.
    cheap_systems: Vec<usize>,
    /// The systems in `cheap_systems`, which may conflict with each other.
    open_batch: FixedBitSet,
    /// A copy of [`MultiThreadedExecutor::inline_below_ns`].
    inline_below_ns: u32,
}

/// References to data required by the executor.
/// This is copied to each system task so that can invoke the executor when they complete.
// These all need to outlive 'scope in order to be sent to new tasks,
// and keeping them all in a struct means we can use lifetime elision.
#[derive(Copy, Clone)]
struct Context<'scope, 'env, 'sys> {
    environment: &'env Environment<'env, 'sys>,
    scope: &'scope Scope<'scope, 'env, ()>,
    error_handler: ErrorHandler,
}

impl Default for MultiThreadedExecutor {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemExecutor for MultiThreadedExecutor {
    fn init(&mut self, schedule: &SystemSchedule) {
        let state = self.state.get_mut().unwrap();
        // pre-allocate space
        let sys_count = schedule.system_ids.len();
        let set_count = schedule.set_ids.len();

        self.system_completion = ConcurrentQueue::bounded(sys_count.max(1));
        self.starting_systems = FixedBitSet::with_capacity(sys_count);
        state.evaluated_sets = FixedBitSet::with_capacity(set_count);
        state.ready_systems = FixedBitSet::with_capacity(sys_count);
        state.ready_systems_copy = FixedBitSet::with_capacity(sys_count);
        state.running_systems = FixedBitSet::with_capacity(sys_count);
        state.completed_systems = FixedBitSet::with_capacity(sys_count);
        state.skipped_systems = FixedBitSet::with_capacity(sys_count);
        state.unapplied_systems = FixedBitSet::with_capacity(sys_count);
        state.system_cost_ns.clear();
        state.system_cost_ns.resize(sys_count, UNKNOWN_COST);

        state.system_task_metadata = Vec::with_capacity(sys_count);
        for index in 0..sys_count {
            state.system_task_metadata.push(SystemTaskMetadata {
                conflicting_systems: FixedBitSet::with_capacity(sys_count),
                condition_conflicting_systems: FixedBitSet::with_capacity(sys_count),
                dependents: schedule.system_dependents[index].clone(),
                is_send: schedule.systems[index].system.is_send(),
                is_exclusive: schedule.systems[index].access.is_exclusive(),
            });
            // A system with no dependencies is a starting system.
            if schedule.system_dependencies[index] == 0 {
                self.starting_systems.insert(index);
            }
        }

        {
            #[cfg(feature = "trace")]
            let _span = info_span!("calculate conflicting systems").entered();
            for index1 in 0..sys_count {
                let system1 = &schedule.systems[index1];
                for index2 in 0..index1 {
                    let system2 = &schedule.systems[index2];
                    if !system2.access.is_compatible(&system1.access) {
                        state.system_task_metadata[index1]
                            .conflicting_systems
                            .insert(index2);
                        state.system_task_metadata[index2]
                            .conflicting_systems
                            .insert(index1);
                    }
                }

                for index2 in 0..sys_count {
                    let system2 = &schedule.systems[index2];
                    if schedule.system_conditions[index1]
                        .iter()
                        .any(|condition| !system2.access.is_compatible(&condition.access))
                    {
                        state.system_task_metadata[index1]
                            .condition_conflicting_systems
                            .insert(index2);
                    }
                }
            }

            state.set_condition_conflicting_systems.clear();
            state.set_condition_conflicting_systems.reserve(set_count);
            for set_idx in 0..set_count {
                let mut conflicting_systems = FixedBitSet::with_capacity(sys_count);
                for sys_index in 0..sys_count {
                    let system = &schedule.systems[sys_index];
                    if schedule.set_conditions[set_idx]
                        .iter()
                        .any(|condition| !system.access.is_compatible(&condition.access))
                    {
                        conflicting_systems.insert(sys_index);
                    }
                }
                state
                    .set_condition_conflicting_systems
                    .push(conflicting_systems);
            }

            // `can_run` blocks a system on a running one in three ways, and
            // this inverts each, so a finishing system can name what it may
            // have blocked. Access conflicts are symmetric; condition
            // conflicts are not.
            state.unblocks = state
                .system_task_metadata
                .iter()
                .map(|meta| meta.conflicting_systems.clone())
                .collect();
            for index in 0..sys_count {
                for blocker in state.system_task_metadata[index]
                    .condition_conflicting_systems
                    .ones()
                {
                    state.unblocks[blocker].insert(index);
                }
            }
            for set_idx in 0..set_count {
                for blocker in state.set_condition_conflicting_systems[set_idx].ones() {
                    state.unblocks[blocker]
                        .union_with(&schedule.systems_in_sets_with_conditions[set_idx]);
                }
            }
        }
        state.recheck = FixedBitSet::with_capacity(sys_count);
        state.open_batch = FixedBitSet::with_capacity(sys_count);
        state.inline_below_ns = self.inline_below_ns;

        state.num_dependencies_remaining = Vec::with_capacity(sys_count);
    }

    fn run(
        &mut self,
        schedule: &mut SystemSchedule,
        world: &mut World,
        _skip_systems: Option<&FixedBitSet>,
        error_handler: ErrorHandler,
    ) {
        let state = self.state.get_mut().unwrap();
        // reset counts
        if schedule.systems.is_empty() {
            return;
        }
        state.num_running_systems = 0;
        state
            .num_dependencies_remaining
            .clone_from(&schedule.system_dependencies);
        state.ready_systems.clone_from(&self.starting_systems);
        state.recheck.insert_range(..);

        // If stepping is enabled, make sure we skip those systems that should
        // not be run.
        #[cfg(feature = "bevy_debug_stepping")]
        if let Some(skipped_systems) = _skip_systems {
            debug_assert_eq!(skipped_systems.len(), state.completed_systems.len());
            // mark skipped systems as completed
            state.completed_systems |= skipped_systems;

            // signal the dependencies for each of the skipped systems, as
            // though they had run
            for system_index in skipped_systems.ones() {
                state.signal_dependents(system_index);
                state.ready_systems.remove(system_index);
            }
        }

        let thread_executor = world
            .get_resource::<MainThreadExecutor>()
            .map(|e| e.0.clone());
        let thread_executor = thread_executor.as_deref();

        let environment = &Environment::new(self, schedule, world);

        ComputeTaskPool::get_or_init(TaskPool::default).scope_with_executor(
            false,
            thread_executor,
            |scope| {
                let context = Context {
                    environment,
                    scope,
                    error_handler,
                };

                // The first tick won't need to process finished systems, but we still need to run the loop in
                // tick_executor() in case a system completes while the first tick still holds the mutex.
                context.tick_executor();
            },
        );

        // End the borrows of self and world in environment by copying out the reference to systems.
        let systems = environment.systems;

        let state = self.state.get_mut().unwrap();
        if self.apply_final_deferred {
            // Do one final apply buffers after all systems have completed
            // Commands should be applied while on the scope's thread, not the executor's thread
            let res = apply_deferred(&state.unapplied_systems, systems, world, error_handler);
            if let Err(payload) = res {
                let panic_payload = self.panic_payload.get_mut().unwrap();
                *panic_payload = Some(payload);
            }
            state.unapplied_systems.clear();
        }

        // check to see if there was a panic
        let payload = self.panic_payload.get_mut().unwrap();
        if let Some(payload) = payload.take() {
            std::panic::resume_unwind(payload);
        }

        debug_assert!(state.ready_systems.is_clear());
        debug_assert!(state.running_systems.is_clear());
        state.evaluated_sets.clear();
        state.skipped_systems.clear();
        state.completed_systems.clear();
    }

    fn set_apply_final_deferred(&mut self, value: bool) {
        self.apply_final_deferred = value;
    }
}

impl<'scope, 'env: 'scope, 'sys> Context<'scope, 'env, 'sys> {
    fn system_completed(
        &self,
        system_index: usize,
        elapsed_ns: u32,
        res: Result<(), Box<dyn Any + Send>>,
    ) {
        // tell the executor that the system finished
        self.environment
            .executor
            .system_completion
            .push(SystemResult {
                system_index,
                elapsed_ns,
            })
            .unwrap_or_else(|error| unreachable!("{}", error));
        if let Err(payload) = res {
            // set the payload to propagate the error
            let mut panic_payload = self.environment.executor.panic_payload.lock().unwrap();
            *panic_payload = Some(payload);
        }
        self.tick_executor();
    }

    fn batch_completed(&self, results: Vec<SystemResult>, panic: Option<Box<dyn Any + Send>>) {
        for result in results {
            self.environment
                .executor
                .system_completion
                .push(result)
                .unwrap_or_else(|error| unreachable!("{}", error));
        }
        if let Some(payload) = panic {
            *self.environment.executor.panic_payload.lock().unwrap() = Some(payload);
        }
        self.tick_executor();
    }

    #[expect(
        clippy::mut_from_ref,
        reason = "Field is only accessed here and is guarded by lock with a documented safety comment"
    )]
    fn try_lock<'a>(&'a self) -> Option<(&'a mut Conditions<'sys>, MutexGuard<'a, ExecutorState>)> {
        let guard = self.environment.executor.state.try_lock().ok()?;
        // SAFETY: This is an exclusive access as no other location fetches conditions mutably, and
        // is synchronized by the lock on the executor state.
        let conditions = unsafe { &mut *self.environment.conditions.get() };
        Some((conditions, guard))
    }

    fn tick_executor(&self) {
        // Ensure that the executor handles any events pushed to the system_completion queue by this thread.
        // If this thread acquires the lock, the executor runs after the push() and they are processed.
        // If this thread does not acquire the lock, then the is_empty() check on the other thread runs
        // after the lock is released, which is after try_lock() failed, which is after the push()
        // on this thread, so the is_empty() check will see the new events and loop.
        loop {
            let Some((conditions, mut guard)) = self.try_lock() else {
                return;
            };
            // RENZORA PATCH (keep-last-system): `tick` returned nothing before.
            let kept = guard.tick(self, conditions);
            // Make sure we drop the guard before checking system_completion.is_empty(), or we could lose events.
            drop(guard);
            // RENZORA PATCH (keep-last-system): run it here, with the lock
            // released so that others can finish and start meanwhile, and
            // report it the way a task would.
            if let Some(system_index) = kept {
                // SAFETY: `tick` returns a system that passed `can_run`, is
                // marked running, is not exclusive and was not handed out.
                let (elapsed_ns, res) = unsafe { run_system_here(self, system_index) };
                self.environment
                    .executor
                    .system_completion
                    .push(SystemResult {
                        system_index,
                        elapsed_ns,
                    })
                    .unwrap_or_else(|error| unreachable!("{}", error));
                if let Err(payload) = res {
                    *self.environment.executor.panic_payload.lock().unwrap() = Some(payload);
                }
                continue;
            }
            if self.environment.executor.system_completion.is_empty() {
                return;
            }
        }
    }
}

impl MultiThreadedExecutor {
    /// Creates a new `multi_threaded` executor for use with a [`Schedule`].
    ///
    /// [`Schedule`]: crate::schedule::Schedule
    pub fn new() -> Self {
        Self {
            state: Mutex::new(ExecutorState::new()),
            system_completion: ConcurrentQueue::unbounded(),
            starting_systems: FixedBitSet::new(),
            apply_final_deferred: true,
            panic_payload: Mutex::new(None),
            inline_below_ns: inline_below_ns(),
            batch_budget_ns: batch_budget_ns(),
            #[cfg(feature = "trace")]
            executor_span: info_span!("multithreaded executor"),
        }
    }
}

impl ExecutorState {
    fn new() -> Self {
        Self {
            system_task_metadata: Vec::new(),
            set_condition_conflicting_systems: Vec::new(),
            num_running_systems: 0,
            num_dependencies_remaining: Vec::new(),
            local_thread_running: false,
            exclusive_running: false,
            evaluated_sets: FixedBitSet::new(),
            ready_systems: FixedBitSet::new(),
            ready_systems_copy: FixedBitSet::new(),
            running_systems: FixedBitSet::new(),
            skipped_systems: FixedBitSet::new(),
            completed_systems: FixedBitSet::new(),
            unapplied_systems: FixedBitSet::new(),
            system_cost_ns: Vec::new(),
            recheck: FixedBitSet::new(),
            unblocks: Vec::new(),
            cheap_systems: Vec::new(),
            open_batch: FixedBitSet::new(),
            inline_below_ns: 0,
        }
    }

    /// RENZORA PATCH (keep-last-system): returns a system for the caller to run
    /// on this thread once it has released the lock.
    ///
    /// Every system used to go to the pool, the only one that could run
    /// included. This thread then went idle, a sleeping one was woken for it
    /// (about 10 us) and this one was woken again when it was done (as much
    /// again), so in a stretch of systems that wait for each other the waking
    /// took longer than the systems.
    fn tick(&mut self, context: &Context, conditions: &mut Conditions) -> Option<usize> {
        #[cfg(feature = "trace")]
        let _span = context.environment.executor.executor_span.enter();

        for result in context.environment.executor.system_completion.try_iter() {
            self.finish_system_and_handle_dependents(result);
        }

        // SAFETY:
        // - `finish_system_and_handle_dependents` has updated the currently running systems.
        // - `rebuild_active_access` locks access for all currently running systems.
        // RENZORA PATCH (keep-last-system): hands on the system it kept.
        unsafe { self.spawn_system_tasks(context, conditions) }
    }

    /// # Safety
    /// - Caller must ensure that `self.ready_systems` does not contain any systems that
    ///   have been mutably borrowed (such as the systems currently running).
    /// - `world_cell` must have permission to access all world data (not counting
    ///   any world data that is claimed by systems currently running on this executor).
    ///
    /// RENZORA PATCH (keep-last-system): returns the system it kept for the
    /// calling thread, if any. It returned nothing before.
    unsafe fn spawn_system_tasks(
        &mut self,
        context: &Context,
        conditions: &mut Conditions,
    ) -> Option<usize> {
        if self.exclusive_running {
            return None;
        }
        // RENZORA PATCH (keep-last-system): the last system found that is worth
        // a task: started as one only when another turns up.
        let keep = keep_last_system();
        let mut kept: Option<usize> = None;

        #[cfg(feature = "hotpatching")]
        #[expect(
            clippy::undocumented_unsafe_blocks,
            reason = "This actually could result in UB if a system tries to mutate
            `HotPatchChanges`. We allow this as the resource only exists with the `hotpatching` feature.
            and `hotpatching` should never be enabled in release."
        )]
        #[cfg(feature = "hotpatching")]
        let hotpatch_tick = unsafe {
            context
                .environment
                .world_cell
                .get_resource_ref::<HotPatchChanges>()
        }
        .map(|r| r.last_changed())
        .unwrap_or_default();

        // can't borrow since loop mutably borrows `self`
        let mut ready_systems = core::mem::take(&mut self.ready_systems_copy);
        let mut cheap = core::mem::take(&mut self.cheap_systems);
        cheap.clear();
        let mut open_budget = 0u64;

        // Skipping systems may cause their dependents to become ready immediately.
        // If that happens, we need to run again immediately or we may fail to spawn those dependents.
        let mut check_for_new_ready_systems = true;
        while check_for_new_ready_systems {
            check_for_new_ready_systems = false;

            // Only the ready systems whose situation may have changed since
            // they were last found blocked: see `recheck`.
            ready_systems.clone_from(&self.ready_systems);
            ready_systems.intersect_with(&self.recheck);

            for system_index in ready_systems.ones() {
                debug_assert!(!self.running_systems.contains(system_index));
                // Blocked or not, it has been looked at. If it is blocked,
                // whatever blocks it puts it back when that changes.
                self.recheck.remove(system_index);
                // SAFETY: Caller assured that these systems are not running.
                // Therefore, no other reference to this system exists and there is no aliasing.
                let system =
                    &mut unsafe { &mut *context.environment.systems[system_index].get() }.system;

                #[cfg(feature = "hotpatching")]
                if hotpatch_tick.is_newer_than(
                    system.get_last_run(),
                    context.environment.world_cell.change_tick(),
                ) {
                    system.refresh_hotpatch();
                }

                if !self.can_run(system_index, conditions) {
                    // NOTE: exclusive systems with ambiguities are susceptible to
                    // being significantly displaced here (compared to single-threaded order)
                    // if systems after them in topological order can run
                    // if that becomes an issue, `break;` if exclusive system
                    continue;
                }

                self.ready_systems.remove(system_index);

                // SAFETY: `can_run` returned true, which means that:
                // - There can be no systems running whose accesses would conflict with any conditions.
                if unsafe {
                    !self.should_run(
                        system_index,
                        system,
                        conditions,
                        context.environment.world_cell,
                        context.error_handler,
                    )
                } {
                    self.skip_system_and_signal_dependents(system_index);
                    // signal_dependents may have set more systems to ready.
                    check_for_new_ready_systems = true;
                    continue;
                }

                self.running_systems.insert(system_index);
                self.num_running_systems += 1;

                if self.system_task_metadata[system_index].is_exclusive {
                    // SAFETY: `can_run` returned true for this system,
                    // which means no systems are currently borrowed.
                    unsafe {
                        self.spawn_exclusive_system_task(context, system_index);
                    }
                    check_for_new_ready_systems = false;
                    break;
                }

                // A cheap `Send` system is not worth a task of its own: it
                // joins the open batch, whose systems run one after another
                // on one thread. It counts as running from here, so nothing
                // outside the batch that conflicts with it starts meanwhile.
                // A full batch becomes a task; the rest runs at the end of
                // the pass, here.
                if self.is_cheap(system_index) {
                    cheap.push(system_index);
                    self.open_batch.insert(system_index);
                    open_budget += u64::from(self.system_cost_ns[system_index]);
                    if open_budget >= context.environment.executor.batch_budget_ns {
                        // Handed off, its systems are running elsewhere, so
                        // later systems must not conflict with them.
                        self.open_batch.clear();
                        open_budget = 0;
                        let batch = core::mem::take(&mut cheap);
                        // SAFETY: every system in the batch passed `can_run`
                        // against everything running outside the batch, is
                        // marked running and is not exclusive; the batch runs
                        // them one at a time.
                        unsafe { spawn_batch_task(context, batch) };
                    }
                    continue;
                }

                // RENZORA PATCH (keep-last-system): keep this one and start the
                // one kept before it, where every system was started at once.
                // Not a system tied to the main thread: this may not be it.
                let start = if keep && self.system_task_metadata[system_index].is_send {
                    kept.replace(system_index)
                } else {
                    Some(system_index)
                };
                if let Some(system_index) = start {
                    // SAFETY:
                    // - Caller ensured no other reference to this system exists.
                    // - `system_task_metadata[system_index].is_exclusive` is `false`,
                    //   so `System::is_exclusive` returned `false` when we called it.
                    // - `can_run` returned true, so no systems with conflicting world access are running.
                    unsafe {
                        self.spawn_system_task(context, system_index);
                    }
                }
            }

            if !cheap.is_empty() {
                // RENZORA PATCH (keep-last-system): this thread is busy with the
                // batch first, so unless that is over in no time, a kept system
                // is better off elsewhere.
                if open_budget >= WAKE_COST_NS
                    && let Some(system_index) = kept.take()
                {
                    // SAFETY: as where it was kept, above.
                    unsafe {
                        self.spawn_system_task(context, system_index);
                    }
                }
                // SAFETY: as for a batch handed to a task, above.
                unsafe {
                    self.run_open_batch(context, &mut cheap);
                }
                open_budget = 0;
                // The batch run here has finished, so its dependents may be
                // ready, and what it blocked may run.
                check_for_new_ready_systems = true;
            }

            // A safety net for `recheck`: with nothing running, nothing will
            // finish to wake a blocked system, so look at all of them again.
            // Nothing can be blocked with nothing running, so this always
            // makes progress.
            if !check_for_new_ready_systems
                && self.num_running_systems == 0
                && !self.ready_systems.is_clear()
            {
                self.recheck.insert_range(..);
                check_for_new_ready_systems = true;
            }
        }

        // give back
        self.ready_systems_copy = ready_systems;
        self.cheap_systems = cheap;
        // RENZORA PATCH (keep-last-system): for `tick` to return.
        kept
    }

    /// Run what is left of the open batch on this thread, finishing each
    /// system as it goes. Batches exist because a system costing a
    /// microsecond spends several times that being started as a task of its
    /// own; full ones (about [`DEFAULT_BATCH_US`] of work) go to the pool so
    /// that cheap systems do not all end up on whichever thread holds the
    /// executor.
    ///
    /// # Safety
    /// Every system in `cheap` must have passed `can_run` in this pass, be
    /// marked running, and not be exclusive.
    unsafe fn run_open_batch(&mut self, context: &Context, cheap: &mut Vec<usize>) {
        // Its systems are about to finish one by one; none of them should
        // count as batch members for `can_run` any more.
        self.open_batch.clear();
        for &system_index in cheap.iter() {
            let (elapsed_ns, res) =
                // SAFETY: the caller's promise covers every system here, and
                // they run one at a time.
                unsafe { run_system_here(context, system_index) };
            if let Err(payload) = res {
                *context.environment.executor.panic_payload.lock().unwrap() = Some(payload);
            }
            self.finish_system_and_handle_dependents(SystemResult {
                system_index,
                elapsed_ns,
            });
        }
        cheap.clear();
    }

    fn can_run(&mut self, system_index: usize, conditions: &mut Conditions) -> bool {
        let system_meta = &self.system_task_metadata[system_index];
        if system_meta.is_exclusive && self.num_running_systems > 0 {
            return false;
        }

        if !system_meta.is_send && self.local_thread_running {
            return false;
        }

        // TODO: an earlier out if world's archetypes did not change
        for set_idx in conditions.sets_with_conditions_of_systems[system_index]
            .difference(&self.evaluated_sets)
        {
            if !self.set_condition_conflicting_systems[set_idx].is_disjoint(&self.running_systems) {
                return false;
            }
        }

        if !system_meta
            .condition_conflicting_systems
            .is_disjoint(&self.running_systems)
        {
            return false;
        }

        if !self.skipped_systems.contains(system_index) {
            // A cheap system joins the open batch, which runs one system
            // after another on one thread, so it may conflict with the
            // systems already in that batch; only the rest must be clear.
            // Conditions above check the batch too: they are evaluated now,
            // and a conflicting member would run between condition and system.
            let blocked = if self.is_cheap(system_index) {
                system_meta
                    .conflicting_systems
                    .intersection(&self.running_systems)
                    .any(|other| !self.open_batch.contains(other))
            } else {
                !system_meta
                    .conflicting_systems
                    .is_disjoint(&self.running_systems)
            };
            if blocked {
                return false;
            }
        }

        true
    }

    /// Whether a system goes into a batch of cheap systems rather than a task
    /// of its own: see `run_open_batch`.
    fn is_cheap(&self, system_index: usize) -> bool {
        let meta = &self.system_task_metadata[system_index];
        !meta.is_exclusive && meta.is_send && self.system_cost_ns[system_index] < self.inline_below_ns
    }

    /// # Safety
    /// * `world` must have permission to read any world data required by
    ///   the system's conditions: this includes conditions for the system
    ///   itself, and conditions for any of the system's sets.
    unsafe fn should_run(
        &mut self,
        system_index: usize,
        system: &mut ScheduleSystem,
        conditions: &mut Conditions,
        world: UnsafeWorldCell,
        error_handler: ErrorHandler,
    ) -> bool {
        let mut should_run = !self.skipped_systems.contains(system_index);

        for set_idx in conditions.sets_with_conditions_of_systems[system_index].ones() {
            if self.evaluated_sets.contains(set_idx) {
                continue;
            }

            // Evaluate the system set's conditions.
            // SAFETY:
            // - The caller ensures that `world` has permission to read any data
            //   required by the conditions.
            let set_conditions_met = unsafe {
                evaluate_and_fold_conditions(
                    &mut conditions.set_conditions[set_idx],
                    world,
                    error_handler,
                    system,
                    true,
                )
            };

            if !set_conditions_met {
                self.skipped_systems
                    .union_with(&conditions.systems_in_sets_with_conditions[set_idx]);
            }

            should_run &= set_conditions_met;
            self.evaluated_sets.insert(set_idx);
            // `can_run` no longer waits on this set's conditions for any of
            // its systems, and a skip lifts their own conflict check.
            self.recheck
                .union_with(&conditions.systems_in_sets_with_conditions[set_idx]);
        }

        // Evaluate the system's conditions.
        // SAFETY:
        // - The caller ensures that `world` has permission to read any data
        //   required by the conditions.
        let system_conditions_met = unsafe {
            evaluate_and_fold_conditions(
                &mut conditions.system_conditions[system_index],
                world,
                error_handler,
                system,
                false,
            )
        };

        if !system_conditions_met {
            self.skipped_systems.insert(system_index);
        }

        should_run &= system_conditions_met;

        should_run
    }

    /// # Safety
    /// - Caller must not alias systems that are running.
    /// - `is_exclusive` must have returned `false` for the specified system.
    /// - `world` must have permission to access the world data
    ///   used by the specified system.
    unsafe fn spawn_system_task(&mut self, context: &Context, system_index: usize) {
        let system = &context.environment.systems[system_index];
        // Move the full context object into the new future.
        let context = *context;

        let system_meta = &self.system_task_metadata[system_index];

        let task = async move {
            let start = Instant::now();
            let res = handle_errors(
                |system| {
                    // SAFETY:
                    // - The caller ensures that we have permission to
                    // access the world data used by the system.
                    // - `is_exclusive` returned false
                    unsafe {
                        __rust_begin_short_backtrace::run_unsafe(
                            system,
                            context.environment.world_cell,
                        )
                    }
                },
                // SAFETY: this system is not running, no other reference exists
                unsafe { &mut (*system.get()).system },
                context.error_handler,
                "System panicked",
            );
            context.system_completed(system_index, elapsed_ns(start), res);
        };

        if system_meta.is_send {
            context.scope.spawn(task);
        } else {
            self.local_thread_running = true;
            context.scope.spawn_on_external(task);
        }
    }

    /// # Safety
    /// Caller must ensure no systems are currently borrowed.
    unsafe fn spawn_exclusive_system_task(&mut self, context: &Context, system_index: usize) {
        let system = &context.environment.systems[system_index];
        // Move the full context object into the new future.
        let context = *context;

        // SAFETY: this system is not running, no other reference exists
        if is_apply_deferred(unsafe { &*(*system.get()).system }) {
            // TODO: avoid allocation
            let unapplied_systems = self.unapplied_systems.clone();
            self.unapplied_systems.clear();
            let task = async move {
                // SAFETY: `can_run` returned true for this system, which means
                // that no other systems currently have access to the world.
                let world = unsafe { context.environment.world_cell.world_mut() };
                let res = apply_deferred(
                    &unapplied_systems,
                    context.environment.systems,
                    world,
                    context.error_handler,
                );
                // Exclusive systems are never inlined, so their cost is not kept.
                context.system_completed(system_index, UNKNOWN_COST, res);
            };

            context.scope.spawn_on_scope(task);
        } else {
            let task = async move {
                // SAFETY: `can_run` returned true for this system, which means
                // that no other systems currently have access to the world.
                let world = unsafe { context.environment.world_cell.world_mut() };
                let res = handle_errors(
                    |system| __rust_begin_short_backtrace::run(system, world),
                    // SAFETY: this system is not running, no other reference exists
                    unsafe { &mut (*system.get()).system },
                    context.error_handler,
                    "Exclusive system panicked",
                );
                context.system_completed(system_index, UNKNOWN_COST, res);
            };

            context.scope.spawn_on_scope(task);
        }

        self.exclusive_running = true;
        self.local_thread_running = true;
    }

    fn finish_system_and_handle_dependents(&mut self, result: SystemResult) {
        let SystemResult {
            system_index,
            elapsed_ns,
        } = result;

        // The last run, unless an earlier peak (decaying by an eighth per
        // run) is still larger: a system that is usually cheap but sometimes
        // slow stays a task until it has been cheap for a while.
        let cost = &mut self.system_cost_ns[system_index];
        *cost = if *cost == UNKNOWN_COST {
            elapsed_ns
        } else {
            elapsed_ns.max(*cost - *cost / 8)
        };

        if self.system_task_metadata[system_index].is_exclusive {
            self.exclusive_running = false;
        }

        if self.system_task_metadata[system_index].is_exclusive
            || !self.system_task_metadata[system_index].is_send
        {
            self.local_thread_running = false;
        }

        debug_assert!(self.num_running_systems >= 1);
        self.num_running_systems -= 1;
        self.running_systems.remove(system_index);

        // What this system may have been blocking can be looked at again. A
        // freed main thread or an empty executor (an exclusive system waits
        // for one) can unblock anything, so everything is.
        let meta = &self.system_task_metadata[system_index];
        if meta.is_exclusive || !meta.is_send || self.num_running_systems == 0 {
            self.recheck.insert_range(..);
        } else {
            self.recheck.union_with(&self.unblocks[system_index]);
        }
        self.completed_systems.insert(system_index);
        self.unapplied_systems.insert(system_index);

        self.signal_dependents(system_index);
    }

    fn skip_system_and_signal_dependents(&mut self, system_index: usize) {
        self.completed_systems.insert(system_index);
        self.signal_dependents(system_index);
    }

    /// Called when `system_index` completes, satisfying one dependency for each of its
    /// dependents and marking any that become ready to run.
    fn signal_dependents(&mut self, system_index: usize) {
        for &dep_idx in &self.system_task_metadata[system_index].dependents {
            let remaining = &mut self.num_dependencies_remaining[dep_idx];
            debug_assert!(*remaining >= 1);
            *remaining -= 1;
            if *remaining == 0 && !self.completed_systems.contains(dep_idx) {
                self.ready_systems.insert(dep_idx);
                self.recheck.insert(dep_idx);
            }
        }
    }
}

fn apply_deferred(
    unapplied_systems: &FixedBitSet,
    systems: &[SyncUnsafeCell<SystemWithAccess>],
    world: &mut World,
    error_handler: ErrorHandler,
) -> Result<(), Box<dyn Any + Send>> {
    #[cfg(feature = "trace")]
    let _span = info_span!("apply_deferred").entered();

    for system_index in unapplied_systems.ones() {
        // SAFETY: none of these systems are running, no other references exist
        let system = &mut unsafe { &mut *systems[system_index].get() }.system;
        handle_errors(
            |system| {
                system.apply_deferred(world);
                Ok(())
            },
            system,
            error_handler,
            "Encountered a panic while applying system buffers",
        )?;
    }
    Ok(())
}

/// # Safety
/// - `world` must have permission to read any world data
///   required by `conditions`.
unsafe fn evaluate_and_fold_conditions(
    conditions: &mut [ConditionWithAccess],
    world: UnsafeWorldCell,
    error_handler: ErrorHandler,
    for_system: &ScheduleSystem,
    on_set: bool,
) -> bool {
    #[expect(
        clippy::unnecessary_fold,
        reason = "Short-circuiting here would prevent conditions from mutating their own state as needed."
    )]
    conditions
        .iter_mut()
        .map(|ConditionWithAccess { condition, .. }| {
            let potential_unwind = std::panic::catch_unwind(AssertUnwindSafe(||
                // SAFETY:
                // - The caller ensures that `world` has permission to read any data
                //   required by the condition.
                unsafe {__rust_begin_short_backtrace::readonly_run_unsafe(&mut **condition, world)}
            ));
            match potential_unwind {
                // Let the error handler handle the panic
                Err(payload) => {
                    __rust_begin_short_backtrace::error_handler(
                        error_handler,
                        BevyError::panic(
                            "Encountered panic",
                            payload,
                        ),
                        ErrorContext::RunCondition {
                            name: condition.name(),
                            last_run: condition.get_last_run(),
                            system: for_system.name(),
                            on_set,
                        },
                    ); false},
                // Condition returned an error, let the error handler handle it
                Ok(Err(RunSystemError::Failed(err))) => {
                    __rust_begin_short_backtrace::error_handler(
                        error_handler,
                        err,
                        ErrorContext::RunCondition {
                            name: condition.name(),
                            last_run: condition.get_last_run(),
                            system: for_system.name(),
                            on_set,
                        },
                    ); false
                },
                Ok(Err(RunSystemError::Skipped(_))) => false,
                Ok(Ok(result)) => result,
            }
        })
        .fold(true, |acc, res| acc && res)
}

/// Handle a potential panic or failed system by invoking the error handler
/// and/or returning a panic payload with which to resume unwinding.
/// Run one system on this thread, timing it.
///
/// # Safety
/// The system must have passed `can_run`, be marked running, and not be
/// exclusive; nothing else may hold a reference to it.
unsafe fn run_system_here(
    context: &Context,
    system_index: usize,
) -> (u32, Result<(), Box<dyn Any + Send>>) {
    let system = &context.environment.systems[system_index];
    let start = Instant::now();
    let res = handle_errors(
        |system| {
            // SAFETY: the caller ensures no system with conflicting access is
            // running and that this one is not exclusive.
            unsafe {
                __rust_begin_short_backtrace::run_unsafe(system, context.environment.world_cell)
            }
        },
        // SAFETY: the caller ensures no other reference exists.
        unsafe { &mut (*system.get()).system },
        context.error_handler,
        "System panicked",
    );
    (elapsed_ns(start), res)
}

/// Run a batch of cheap systems as one task, reporting them all when the
/// last one ends: one wake-up and one executor pass for the whole batch.
///
/// # Safety
/// As [`run_system_here`], for every system in `batch`.
unsafe fn spawn_batch_task(context: &Context, batch: Vec<usize>) {
    let context = *context;
    context.scope.spawn(async move {
        let mut results = Vec::with_capacity(batch.len());
        let mut panic = None;
        for system_index in batch {
            // SAFETY: the caller's promise covers every system in the batch.
            let (elapsed_ns, res) = unsafe { run_system_here(&context, system_index) };
            if let Err(payload) = res {
                panic = Some(payload);
            }
            results.push(SystemResult {
                system_index,
                elapsed_ns,
            });
        }
        context.batch_completed(results, panic);
    });
}

fn handle_errors(
    f: impl FnOnce(&mut BoxedSystem) -> Result<(), RunSystemError>,
    system: &mut BoxedSystem,
    error_handler: ErrorHandler,
    error_message: &str,
) -> Result<(), Box<dyn Any + Send>> {
    let potential_unwind = std::panic::catch_unwind(AssertUnwindSafe(|| f(system)));
    match potential_unwind {
        // Let the error handler handle the panic, passing on any panic it throws
        Err(payload) => std::panic::catch_unwind(AssertUnwindSafe(|| {
            __rust_begin_short_backtrace::error_handler(
                error_handler,
                BevyError::panic(error_message, payload),
                ErrorContext::System {
                    name: system.name(),
                    last_run: system.get_last_run(),
                },
            );
        })),
        // System returned an error, let the error handler handle it, passing on any panic it throws
        Ok(Err(RunSystemError::Failed(err))) => std::panic::catch_unwind(AssertUnwindSafe(|| {
            __rust_begin_short_backtrace::error_handler(
                error_handler,
                err,
                ErrorContext::System {
                    name: system.name(),
                    last_run: system.get_last_run(),
                },
            );
        })),
        // Success (or skipped system)
        _ => Ok(()),
    }
}

/// New-typed [`ThreadExecutor`] [`Resource`] that is used to run systems on the main thread
#[derive(Resource, Clone)]
pub struct MainThreadExecutor(pub Arc<ThreadExecutor<'static>>);

impl Default for MainThreadExecutor {
    fn default() -> Self {
        Self::new()
    }
}

impl MainThreadExecutor {
    /// Creates a new executor that can be used to run systems on the main thread.
    pub fn new() -> Self {
        MainThreadExecutor(TaskPool::get_thread_executor())
    }
}

#[cfg(test)]
mod tests {
    use alloc::string::String;
    use core::{
        panic::AssertUnwindSafe,
        sync::atomic::{AtomicBool, Ordering::Relaxed},
    };
    use std::panic::catch_unwind;

    use crate::{
        change_detection::Tick,
        error::{BevyError, ErrorContext, FallbackErrorHandler},
        prelude::Resource,
        schedule::{IntoScheduleConfigs, MultiThreadedExecutor, Schedule},
        system::{
            Commands, NonSendMut, SystemAccess, SystemMeta, SystemParam, SystemParamAccessConflict,
            SystemParamValidationError,
        },
        world::{unsafe_world_cell::UnsafeWorldCell, World},
    };

    #[derive(Resource)]
    struct R;

    struct ExclusiveMarker;

    // SAFETY: No world data is accessed.
    unsafe impl SystemParam for ExclusiveMarker {
        type State = ();
        type Item<'world, 'state> = ExclusiveMarker;

        fn init_state(_world: &mut World) -> Self::State {}

        fn init_access(
            _state: &Self::State,
            _system_meta: &mut SystemMeta,
            system_access: &mut SystemAccess,
        ) -> Result<(), SystemParamAccessConflict> {
            system_access
                .try_extend_exclusive()
                .map_err(SystemParamAccessConflict::new::<Self>)
        }

        unsafe fn get_param<'world, 'state>(
            _state: &'state mut Self::State,
            _system_meta: &SystemMeta,
            _world: UnsafeWorldCell<'world>,
            _change_tick: Tick,
        ) -> Result<Self::Item<'world, 'state>, SystemParamValidationError> {
            Ok(ExclusiveMarker)
        }
    }

    #[test]
    fn skipped_systems_notify_dependents() {
        let mut world = World::new();
        let mut schedule = Schedule::default();
        schedule.set_executor(MultiThreadedExecutor::new());
        schedule.add_systems(
            (
                (|| {}).run_if(|| false),
                // This system depends on a system that is always skipped.
                |mut commands: Commands| {
                    commands.insert_resource(R);
                },
            )
                .chain(),
        );
        schedule.run(&mut world);
        assert!(world.get_resource::<R>().is_some());
    }

    /// Regression test for case where exclusive system left local thread state as not
    /// cleared and prevented subsequent non-send system runs
    #[test]
    fn exclusive_system_reporting_send_releases_the_local_thread() {
        #[derive(Default)]
        struct NonSendMarker(bool);

        let mut world = World::new();
        world.insert_non_send(NonSendMarker::default());

        let mut schedule = Schedule::default();
        schedule.set_executor(MultiThreadedExecutor::new());
        schedule.add_systems(
            (
                |_: ExclusiveMarker| {},
                |mut marker: NonSendMut<NonSendMarker>| {
                    marker.0 = true;
                },
            )
                .chain(),
        );

        schedule.run(&mut world);
        assert!(world.non_send::<NonSendMarker>().0);
    }

    /// Regression test for a weird bug flagged by MIRI in
    /// `spawn_exclusive_system_task`, related to a `&mut World` being captured
    /// inside an `async` block and somehow remaining alive even after its last use.
    #[test]
    fn check_spawn_exclusive_system_task_miri() {
        let mut world = World::new();
        let mut schedule = Schedule::default();
        schedule.set_executor(MultiThreadedExecutor::new());
        schedule.add_systems(((|_: Commands| {}), |_: Commands| {}).chain());
        schedule.run(&mut world);
    }

    #[test]
    fn panic_to_error() {
        let mut world = World::new();

        let mut schedule_error = Schedule::default();
        schedule_error.set_executor(MultiThreadedExecutor::new());
        schedule_error.add_systems(|| Err(BevyError::ignore("")));

        let mut schedule_panic = Schedule::default();
        schedule_panic.set_executor(MultiThreadedExecutor::new());
        schedule_panic.add_systems(|| {
            panic!("System's panic payload");
        });

        static HANDLER_CALLED: AtomicBool = AtomicBool::new(false);
        fn handle(_: BevyError, ctx: ErrorContext) {
            assert!(matches!(ctx, ErrorContext::System { .. }));
            HANDLER_CALLED.store(true, Relaxed);
        }
        world.insert_resource(FallbackErrorHandler(handle));

        // System error
        schedule_error.run(&mut world);
        assert!(HANDLER_CALLED.load(Relaxed));

        // System panic
        HANDLER_CALLED.store(false, Relaxed);
        schedule_panic.run(&mut world);
        assert!(HANDLER_CALLED.load(Relaxed));

        const PANIC_PAYLOAD: &str = "UwU";
        fn panic(_: BevyError, ctx: ErrorContext) {
            assert!(matches!(ctx, ErrorContext::System { .. }));
            panic!("{}", PANIC_PAYLOAD);
        }
        world.insert_resource(FallbackErrorHandler(panic));

        // System error, handler panic
        let result = catch_unwind(AssertUnwindSafe(|| schedule_error.run(&mut world)));
        let payload = result.unwrap_err();
        assert_eq!(
            payload
                .downcast_ref::<String>()
                .map(String::as_str)
                .unwrap_or_else(|| payload.downcast_ref::<&str>().unwrap()),
            PANIC_PAYLOAD
        );

        // System panic, handler panic
        let result = catch_unwind(AssertUnwindSafe(|| schedule_panic.run(&mut world)));
        let payload = result.unwrap_err();
        assert_eq!(
            payload
                .downcast_ref::<String>()
                .map(String::as_str)
                .unwrap_or_else(|| payload.downcast_ref::<&str>().unwrap()),
            PANIC_PAYLOAD
        );

        static SYSTEM_RAN: AtomicBool = AtomicBool::new(false);
        let system = || {
            SYSTEM_RAN.store(true, Relaxed);
        };
        let mut schedule_condition_error = Schedule::default();
        schedule_condition_error.set_executor(MultiThreadedExecutor::new());
        schedule_condition_error.add_systems(system.run_if(|| Err(BevyError::ignore(""))));

        let mut schedule_condition_panic = Schedule::default();
        schedule_condition_panic.set_executor(MultiThreadedExecutor::new());
        schedule_condition_panic.add_systems(system.run_if(|| {
            panic!("Condition's panic payload");
        }));

        world.insert_resource(FallbackErrorHandler(handle));

        // Condition error
        schedule_error.run(&mut world);
        assert!(HANDLER_CALLED.load(Relaxed));
        assert!(!SYSTEM_RAN.load(Relaxed));

        // Condition panic
        HANDLER_CALLED.store(false, Relaxed);
        schedule_panic.run(&mut world);
        assert!(HANDLER_CALLED.load(Relaxed));
        assert!(!SYSTEM_RAN.load(Relaxed));

        world.insert_resource(FallbackErrorHandler(panic));

        // Condition error, handler panic
        let result = catch_unwind(AssertUnwindSafe(|| schedule_error.run(&mut world)));
        let payload = result.unwrap_err();
        assert_eq!(
            payload
                .downcast_ref::<String>()
                .map(String::as_str)
                .unwrap_or_else(|| payload.downcast_ref::<&str>().unwrap()),
            PANIC_PAYLOAD
        );
        assert!(!SYSTEM_RAN.load(Relaxed));

        // Condition panic, handler panic
        let result = catch_unwind(AssertUnwindSafe(|| schedule_panic.run(&mut world)));
        let payload = result.unwrap_err();
        assert_eq!(
            payload
                .downcast_ref::<String>()
                .map(String::as_str)
                .unwrap_or_else(|| payload.downcast_ref::<&str>().unwrap()),
            PANIC_PAYLOAD
        );
        assert!(!SYSTEM_RAN.load(Relaxed));
    }
}
