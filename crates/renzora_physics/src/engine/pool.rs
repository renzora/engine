//! The physics worker threads.
//!
//! Every parallel stage of a step used to start its own threads with
//! `std::thread::scope` and join them at the end. Starting an OS thread costs
//! tens of microseconds on Windows, so the narrow phase, which shares out a
//! millisecond of work, spent most of its gain starting threads (with every
//! core on a 1000-body pile it was slower than one thread), and the solver
//! paid the same each step. These threads are started once and wait between
//! steps.
//!
//! A pool of its own rather than rayon's global one: the solver's threads
//! meet at spin barriers (see `solver::SpinBarrier`), so every participant
//! has to be running at the same moment. On a pool other code also uses (the
//! importer, the asset packer), one participant could sit queued behind a
//! long job while the others spin waiting for it. The same reason makes
//! [`Pool::exclusive`] a lock: two worlds stepping at once (tests do) would
//! otherwise interleave their solver jobs on the same threads and each wait
//! on a thread the other holds.

use std::sync::{Mutex, MutexGuard, OnceLock};

/// The most threads physics uses. Past about eight, a dense step's share per
/// thread is so small that meeting at the barriers costs more than it saves.
pub(crate) const MAX_THREADS: usize = 8;

pub(crate) struct Pool {
    pool: rayon::ThreadPool,
    lock: Mutex<()>,
    /// Its threads are kept to one L3 cache (see `affinity`).
    pinned: bool,
}

impl Pool {
    /// Whether its threads are kept to one L3 cache.
    pub fn pinned(&self) -> bool {
        self.pinned
    }

    /// Run `f` on one of the pool's threads and wait for it, holding the
    /// pool (see [`Pool::exclusive`]) the whole time. Work `f` hands the pool
    /// from there runs on the pool as usual, the calling thread taking part.
    ///
    /// The lock is taken here, on the caller's thread, and not again inside:
    /// a pool thread must never block on it. If it could, two worlds stepping
    /// at once would deadlock, one's step blocked on the lock on a pool
    /// thread while the other's solver waited at a barrier for that same
    /// thread to join it.
    pub fn run<R: Send>(&self, f: impl FnOnce() -> R + Send) -> R {
        let _held = self.exclusive();
        self.pool.install(|| {
            // Cleared on the way out even if `f` panics, so the thread does
            // not go on believing it holds the pool.
            struct Running;
            impl Drop for Running {
                fn drop(&mut self) {
                    IN_RUN.set(false);
                }
            }
            IN_RUN.set(true);
            let _running = Running;
            f()
        })
    }

    /// How many threads it has.
    pub fn threads(&self) -> usize {
        self.pool.current_num_threads()
    }

    /// Run `f` on every thread of the pool at once, each told its index, and
    /// wait for all of them. A thread whose index has no work returns at once.
    pub fn broadcast(&self, f: impl Fn(usize) + Sync) {
        self.pool.broadcast(|ctx| f(ctx.index()));
    }

    /// Run `f` on every item of `items` in place across the pool, each thread
    /// with working state of its own from `init` (reused for every item it
    /// takes, so nothing is allocated per item). At least 64 items a task:
    /// fewer and the scheduling shows, more and a dense corner of the world
    /// leaves threads idle at the end.
    pub fn for_each_mut<T: Send, S>(
        &self,
        items: &mut [T],
        init: impl Fn() -> S + Sync + Send,
        f: impl Fn(&mut S, &mut T) + Sync + Send,
    ) {
        use rayon::prelude::*;
        self.pool.install(|| items.par_iter_mut().with_min_len(64).for_each_init(init, |s, item| f(s, item)));
    }

    /// Run `f` for every index below `n` across the pool, at least 64 a
    /// task, for a pass that writes each index's own place in an array.
    pub fn for_each_index(&self, n: usize, f: impl Fn(usize) + Sync + Send) {
        use rayon::prelude::*;
        self.pool.install(|| (0..n).into_par_iter().with_min_len(64).for_each(f));
    }

    /// Run `f` for every index below `n` across the pool, each task pushing
    /// what it finds into a list of its own, and return them all in index
    /// order (rayon joins the lists in order, so the result is the same
    /// however the work was shared out). At least 16 indices a task.
    pub fn collect<T: Send>(&self, n: usize, f: impl Fn(usize, &mut Vec<T>) + Sync + Send) -> Vec<T> {
        use rayon::prelude::*;
        self.pool.install(|| {
            (0..n)
                .into_par_iter()
                .with_min_len(16)
                .fold(Vec::new, |mut out, i| {
                    f(i, &mut out);
                    out
                })
                .reduce(Vec::new, |mut a, mut b| {
                    a.append(&mut b);
                    a
                })
        })
    }

    /// Run `a` and `b` at once on the pool, `a` on one thread while `b`
    /// shares out its own work on the rest, and wait for both.
    pub fn join<A: Send, B: Send>(&self, a: impl FnOnce() -> A + Send, b: impl FnOnce() -> B + Send) -> (A, B) {
        self.pool.install(|| rayon::join(a, b))
    }

    /// Hold the pool for one stage that needs every thread at once. Inside a
    /// [`Pool::run`] it is held already, and this takes nothing.
    pub fn exclusive(&self) -> Option<MutexGuard<'_, ()>> {
        if IN_RUN.get() {
            return None;
        }
        Some(self.lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()))
    }
}

thread_local! {
    /// This thread is the one running a [`Pool::run`].
    static IN_RUN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The pool, started on first use. `None` where threads cannot be started
/// (the web), in which case every stage runs on the calling thread.
pub(crate) fn get() -> Option<&'static Pool> {
    static POOL: OnceLock<Option<Pool>> = OnceLock::new();
    POOL.get_or_init(|| {
        // On a machine with several L3 caches, every thread on one of them;
        // see `affinity` for what spreading over two cost.
        let keep_to = super::affinity::choose();
        let pinned = keep_to.is_some();
        let cores = match &keep_to {
            Some(group) => group.size,
            None => std::thread::available_parallelism().map_or(1, |n| n.get()),
        };
        let threads = cores.clamp(1, MAX_THREADS);
        if threads < 2 {
            return None;
        }
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(|i| format!("renzora-physics-{i}"))
            .start_handler(move |_| {
                if let Some(group) = &keep_to {
                    super::affinity::pin(group);
                }
            })
            .build()
            .ok()
            .map(|pool| Pool { pool, lock: Mutex::new(()), pinned })
    })
    .as_ref()
}
