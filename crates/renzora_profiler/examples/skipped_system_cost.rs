//! What a system skipped by its run condition still costs a schedule, on the
//! engine's own (patched) multithreaded executor.
//!
//! `cargo run --profile dist -p renzora_profiler --example skipped_system_cost`
//!
//! The editor's `Update` holds about 1,850 systems and runs about 340 of them
//! on an idle frame; the rest are skipped by a run condition. Moving a group of
//! skipped systems into a schedule of their own (as `PanelSchedule` does for
//! panels) only pays if a skipped system still costs the executor something.
//! A trial on 23 marketplace systems was lost in the noise of a whole-editor
//! profile, so this measures it on its own: a schedule shaped like the
//! editor's idle `Update` (cheap running systems over a handful of shared
//! resources), with 0, 500 and 1,500 skipped systems added, gated one by one
//! and in sets of 20 under a shared condition (how most of the editor's are
//! written: `(a, b, c).run_if(...)`).

use std::hint::black_box;
use std::time::Instant;

use bevy::ecs::prelude::*;
use bevy::ecs::schedule::ScheduleLabel;
use bevy::tasks::{ComputeTaskPool, TaskPool};

/// Systems that run every frame, as in the editor's idle `Update`.
const RUNNING: usize = 340;
/// How many sets the grouped variant splits its skipped systems into.
const PER_SET: usize = 20;
const WARMUP: usize = 300;
const RUNS: usize = 3000;

#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
struct Bench;

#[derive(SystemSet, Clone, Debug, PartialEq, Eq, Hash)]
struct Group(usize);

/// Eight shared resources, so systems conflict with some of their neighbours
/// the way real ones do.
#[derive(Resource, Default)]
struct Shared<const N: usize>(u64);

/// What the skipped systems' conditions read. Always false.
#[derive(Resource, Default)]
struct Flag(bool);

fn bump<const N: usize>(mut r: ResMut<Shared<N>>) {
    r.0 = black_box(r.0.wrapping_add(1));
}

fn look<const N: usize>(r: Res<Shared<N>>) {
    black_box(r.0);
}

fn flag_set(f: Res<Flag>) -> bool {
    f.0
}

/// A running system writing resource `i % 8`.
fn add_running(s: &mut Schedule, i: usize) {
    match i % 8 {
        0 => s.add_systems(bump::<0>),
        1 => s.add_systems(bump::<1>),
        2 => s.add_systems(bump::<2>),
        3 => s.add_systems(bump::<3>),
        4 => s.add_systems(bump::<4>),
        5 => s.add_systems(bump::<5>),
        6 => s.add_systems(bump::<6>),
        _ => s.add_systems(bump::<7>),
    };
}

/// A skipped system reading resource `i % 8`: either with a condition of its
/// own, or in `Group(i / PER_SET)`, whose condition is configured once.
fn add_skipped(s: &mut Schedule, i: usize, grouped: bool) {
    macro_rules! add {
        ($n:literal) => {
            if grouped {
                s.add_systems(look::<$n>.in_set(Group(i / PER_SET)))
            } else {
                s.add_systems(look::<$n>.run_if(flag_set))
            }
        };
    }
    match i % 8 {
        0 => add!(0),
        1 => add!(1),
        2 => add!(2),
        3 => add!(3),
        4 => add!(4),
        5 => add!(5),
        6 => add!(6),
        _ => add!(7),
    };
}

fn world() -> World {
    let mut w = World::new();
    w.init_resource::<Shared<0>>();
    w.init_resource::<Shared<1>>();
    w.init_resource::<Shared<2>>();
    w.init_resource::<Shared<3>>();
    w.init_resource::<Shared<4>>();
    w.init_resource::<Shared<5>>();
    w.init_resource::<Shared<6>>();
    w.init_resource::<Shared<7>>();
    w.init_resource::<Flag>();
    w
}

/// Median time of one schedule run, in microseconds.
fn measure(skipped: usize, grouped: bool) -> f64 {
    let mut w = world();
    let mut s = Schedule::new(Bench);
    // Interleave running and skipped systems, as registration order does in
    // the editor, rather than one block of each.
    let total = RUNNING + skipped;
    let (mut r, mut k) = (0, 0);
    for i in 0..total {
        if k < skipped && (r >= RUNNING || i * skipped / total >= k) {
            add_skipped(&mut s, k, grouped);
            k += 1;
        } else {
            add_running(&mut s, r);
            r += 1;
        }
    }
    if grouped {
        for g in 0..skipped.div_ceil(PER_SET) {
            s.configure_sets(Group(g).run_if(flag_set));
        }
    }
    for _ in 0..WARMUP {
        s.run(&mut w);
    }
    let mut times: Vec<f64> = (0..RUNS)
        .map(|_| {
            let t = Instant::now();
            s.run(&mut w);
            t.elapsed().as_secs_f64() * 1e6
        })
        .collect();
    times.sort_by(f64::total_cmp);
    times[RUNS / 2]
}

fn main() {
    ComputeTaskPool::get_or_init(TaskPool::default);
    println!(
        "{RUNNING} running systems; median of {RUNS} runs; skipped systems' conditions always false\n"
    );
    // Twice through, in alternating order, so a clock or scheduling drift
    // during the run shows up as disagreement rather than as a result.
    for pass in 0..2 {
        let base = measure(0, false);
        println!("pass {}: no skipped systems           {base:8.1} us", pass + 1);
        for &n in &[500usize, 1500] {
            for grouped in [false, true] {
                let t = measure(n, grouped);
                println!(
                    "pass {}: +{n:4} skipped, {:<20}{t:8.1} us  ({:+6.0} ns per skipped system)",
                    pass + 1,
                    if grouped { "in sets of 20" } else { "each its own condition" },
                    (t - base) / n as f64 * 1e3,
                );
            }
        }
        println!();
    }
}
