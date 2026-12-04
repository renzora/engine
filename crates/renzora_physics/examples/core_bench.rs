//! The core alone, without the engine around it: where a step's time goes.
//! `cargo run --profile dist -p renzora_physics --example core_bench`

use std::time::Instant;

use glam::Vec3;
use renzora_physics::engine::{BodyDesc, BodyKind, ColliderDesc, Iso, Shape, World, WorldSettings};

fn pyramid(base: u32) -> World {
    let mut w = World::new(WorldSettings { substeps: 6, ..Default::default() });
    w.add_collider(
        ColliderDesc { local: Iso::from_pos(Vec3::new(0.0, -0.5, 0.0)), ..ColliderDesc::new(Shape::cuboid(Vec3::new(100.0, 0.5, 100.0))) },
        None,
    );
    for row in 0..base {
        for i in 0..(base - row) {
            let x = (i as f32 - (base - 1 - row) as f32 * 0.5) * 1.05;
            let b = w.add_body(BodyDesc { iso: Iso::from_pos(Vec3::new(x, 0.5 + row as f32, 0.0)), mass: 1.0, ..Default::default() });
            w.add_collider(ColliderDesc::new(Shape::cuboid(Vec3::splat(0.5))), Some(b));
        }
    }
    w
}

/// Spheres and boxes dropped in a heap, `side` × `side` × `layers`. At 10 a
/// side and 10 layers it is laid out exactly as the shared bench's pile.
fn pile(side: u32, layers: u32) -> World {
    let mut w = World::new(WorldSettings { substeps: 6, ..Default::default() });
    w.add_collider(
        ColliderDesc { local: Iso::from_pos(Vec3::new(0.0, -0.5, 0.0)), ..ColliderDesc::new(Shape::cuboid(Vec3::new(100.0, 0.5, 100.0))) },
        None,
    );
    let off = (side - 1) as f32 * 1.3 * 0.5 + 0.15;
    for layer in 0..layers {
        for gx in 0..side {
            for gz in 0..side {
                let at = Vec3::new(gx as f32 * 1.3 - off, 1.0 + layer as f32 * 1.3, gz as f32 * 1.3 - off);
                let b = w.add_body(BodyDesc { iso: Iso::from_pos(at), mass: 1.0, angular_damping: 0.05, ..Default::default() });
                let shape = if (gx + gz + layer) % 2 == 0 { Shape::sphere(0.5) } else { Shape::cuboid(Vec3::splat(0.45)) };
                w.add_collider(ColliderDesc::new(shape), Some(b));
            }
        }
    }
    w
}

fn time(name: &str, mut w: World, frames: u32) {
    for _ in 0..30 {
        w.step(1.0 / 60.0);
    }
    // `--paced`: rest a frame's worth between steps, as a game or the editor
    // does. Back to back, the physics threads never get to sleep between
    // steps; paced, every step starts with them asleep, which is what a step
    // costs in a running game.
    let paced = std::env::args().any(|a| a == "--paced");
    let mut stepping = std::time::Duration::ZERO;
    let (mut c, mut s, mut o) = (0.0, 0.0, 0.0);
    let mut parts = [0.0f32; 6];
    let mut recycled = 0u64;
    for _ in 0..frames {
        if paced {
            std::thread::sleep(std::time::Duration::from_millis(12));
        }
        let start = Instant::now();
        w.step(1.0 / 60.0);
        stepping += start.elapsed();
        let t = w.timings();
        c += t.collide;
        s += t.solve;
        o += t.other;
        recycled += t.recycled as u64;
        for (sum, v) in parts.iter_mut().zip([t.broad, t.narrow, t.merge, t.solve_setup, t.solve_iterate, t.solve_store]) {
            *sum += v;
        }
    }
    let n = frames as f32;
    let p = parts.map(|v| v / n);
    println!(
        "   broad {:.3}, narrow {:.3}, merge {:.3} | solver setup {:.3}, substeps {:.3}, store {:.3}",
        p[0], p[1], p[2], p[3], p[4], p[5]
    );
    let ms = stepping.as_secs_f64() * 1000.0 / frames as f64;
    let asleep = w.bodies().filter(|(_, b)| b.is_sleeping()).count();
    let seps = w.pair_separations();
    let with_contacts = seps.iter().filter(|s| s.2.is_some()).count();
    println!(
        "   pairs {}, with contacts {with_contacts}, touching {}, recycled {} a step",
        seps.len(),
        w.contacts().count(),
        recycled / frames as u64
    );
    println!(
        "{name:<28} {:>6} bodies {ms:>8.3} ms/step  (collide {:.3}, solve {:.3}, other {:.3}; {asleep} asleep at the end)",
        w.body_count(),
        c / n,
        s / n,
        o / n
    );
}

/// `--settle`: run a heap for half a minute and say, second by second, how
/// much of it is asleep and how fast what is awake moves, so it shows whether
/// a heap that never sleeps is still settling or something keeps it awake.
fn settle() {
    let mut w = pile(20, 10);
    // `--jitter`: every body nudged off the grid by up to a quarter metre, so
    // it falls as a heap rather than standing up as a block.
    if std::env::args().any(|a| a == "--jitter") {
        let handles: Vec<_> = w.bodies().map(|(h, _)| h).collect();
        for (n, h) in handles.into_iter().enumerate() {
            let j = |k: u64| (((n as u64) * 2654435761 + k * 40503) % 1000) as f32 / 1000.0 - 0.5;
            if let Some(b) = w.body(h) {
                if b.kind != BodyKind::Dynamic {
                    continue;
                }
                let mut iso = b.iso();
                iso.pos += Vec3::new(j(1) * 0.5, 0.0, j(2) * 0.5);
                w.set_body_iso(h, iso);
            }
        }
    }
    // `--rolling 0.02`: the same heap with that rolling resistance on everything.
    let args: Vec<String> = std::env::args().collect();
    if let Some(r) = args.iter().position(|a| a == "--rolling").and_then(|i| args.get(i + 1)?.parse::<f32>().ok()) {
        let handles: Vec<_> = w.colliders().map(|(h, _)| h).collect();
        for h in handles {
            w.edit_collider(h, |c| c.rolling_resistance = r);
        }
    }
    // `--no-recycle`: build every pair's contact points every step.
    if args.iter().any(|a| a == "--no-recycle") {
        w.settings.recycle_contacts = false;
    }
    let seconds = std::env::args()
        .position(|a| a == "--seconds")
        .and_then(|i| std::env::args().nth(i + 1)?.parse::<u32>().ok())
        .unwrap_or(30);
    for second in 1..=seconds {
        for _ in 0..60 {
            w.step(1.0 / 60.0);
        }
        if second % 3 != 0 {
            continue;
        }
        let (mut asleep, mut slow, mut rolling, mut moving) = (0, 0, 0, 0);
        let mut fastest: f32 = 0.0;
        for (_, b) in w.bodies().filter(|(_, b)| b.kind == BodyKind::Dynamic) {
            let (v, s) = (b.linvel().length(), b.angvel().length());
            if b.is_sleeping() {
                asleep += 1;
            } else if v < 0.1 && s < 0.1 {
                slow += 1;
            } else if v < 1.0 && s * 0.5 > v * 0.5 {
                rolling += 1;
            } else {
                moving += 1;
            }
            if !b.is_sleeping() {
                fastest = fastest.max(v);
            }
        }
        let top = w.bodies().filter(|(_, b)| b.kind == BodyKind::Dynamic).map(|(_, b)| b.iso().pos.y).fold(f32::MIN, f32::max);
        // Of the awake bodies turning faster than 0.1 rad/s: how many turn
        // mostly about the vertical (twisting where they touch the floor),
        // and their typical speeds.
        let (mut spinning, mut twisting, mut sum_w, mut sum_v) = (0, 0, 0.0f32, 0.0f32);
        for (_, b) in w.bodies().filter(|(_, b)| b.kind == BodyKind::Dynamic && !b.is_sleeping()) {
            let s = b.angvel().length();
            if s > 0.1 {
                spinning += 1;
                sum_w += s;
                sum_v += b.linvel().length();
                if b.angvel().y.abs() > 0.7 * s {
                    twisting += 1;
                }
            }
        }
        if second % 15 == 0 {
            // The heap's own restless bodies: near the middle, still turning.
            let mut restless: Vec<_> = w
                .bodies()
                .filter(|(_, b)| b.kind == BodyKind::Dynamic && !b.is_sleeping())
                .filter(|(_, b)| Vec3::new(b.iso().pos.x, 0.0, b.iso().pos.z).length() < 15.0)
                .filter(|(_, b)| b.angvel().length() > 0.1 || b.linvel().length() > 0.1)
                .map(|(h, b)| (h, b.iso().pos, b.linvel(), b.angvel()))
                .collect();
            restless.sort_by(|a, b| b.3.length().total_cmp(&a.3.length()));
            println!("       {} restless within 15 m of the middle:", restless.len());
            for (h, pos, v, s) in restless.iter().take(8) {
                let ball = w
                    .colliders()
                    .find(|(_, c)| c.body() == Some(*h))
                    .is_some_and(|(_, c)| matches!(c.shape, renzora_physics::engine::Shape::Sphere { .. }));
                let touching = w.contacts().filter(|c| {
                    [c.a, c.b].iter().any(|x| w.collider(*x).and_then(|cc| cc.body()) == Some(*h))
                }).count();
                println!(
                    "         {} at ({:.1}, {:.2}, {:.1}) v {:.3} m/s, spin {:.3} rad/s (axis {:.2},{:.2},{:.2}), {touching} contacts",
                    if ball { "ball" } else { "box " },
                    pos.x, pos.y, pos.z, v.length(), s.length(),
                    s.normalize_or_zero().x, s.normalize_or_zero().y, s.normalize_or_zero().z
                );
            }
        }
        if spinning > 0 {
            println!(
                "       {spinning} turning > 0.1 rad/s, {twisting} of them about the vertical; mean spin {:.2} rad/s, mean speed {:.2} m/s",
                sum_w / spinning as f32,
                sum_v / spinning as f32
            );
        }
        let t = w.timings();
        println!(
            "{second:>3} s  highest y {top:.2}, {asleep:>5} asleep, {slow:>5} still but awake, {rolling:>5} rolling slowly, {moving:>5} moving (fastest {fastest:.2} m/s), {:.2} ms/step",
            t.collide + t.solve + t.other
        );
        println!(
            "       broad {:.3}, narrow {:.3}, merge {:.3} | solver setup {:.3}, substeps {:.3}, store {:.3} | other {:.3} | islands {:.3}",
            t.broad, t.narrow, t.merge, t.solve_setup, t.solve_iterate, t.solve_store, t.other, t.islands
        );
    }
}

fn main() {
    if std::env::args().any(|a| a == "--settle") {
        settle();
        return;
    }
    time("pyramid 20", pyramid(20), 200);
    time("pyramid 40", pyramid(40), 100);
    let mut serial = pyramid(40);
    serial.settings.parallel_threshold = 0;
    time("pyramid 40, one thread", serial, 100);
    // Mid-sized heaps: around where the solver starts sharing a step's
    // contacts between threads, and either side of the size at which a step
    // moves onto a physics thread.
    time("pile of 125", pile(5, 5), 150);
    time("pile of 245", pile(7, 5), 150);
    time("pile of 500", pile(10, 5), 150);
    time("pile of 1000", pile(10, 10), 150);
    let mut serial = pile(10, 10);
    serial.settings.parallel_threshold = 0;
    time("pile of 1000, one thread", serial, 150);
    // Recycling off first and on last, then off again: the first heavy run
    // in a process pays for warming the thread pool and caches.
    let mut fresh = pile(20, 10);
    fresh.settings.recycle_contacts = false;
    time("pile of 4000, no recycling", fresh, 150);
    time("pile of 4000", pile(20, 10), 150);
    let mut fresh = pile(20, 10);
    fresh.settings.recycle_contacts = false;
    time("pile of 4000, no recycling", fresh, 150);
    let mut serial = pile(20, 10);
    serial.settings.parallel_threshold = 0;
    time("pile of 4000, one thread", serial, 150);
    let mut rays = pyramid(20);
    for _ in 0..30 {
        rays.step(1.0 / 60.0);
    }
    let start = Instant::now();
    let mut hits = 0;
    for i in 0..2000 {
        let x = (i % 40) as f32 * 0.5 - 10.0;
        if rays.cast_ray(Vec3::new(x, 30.0, 0.0), Vec3::NEG_Y, 100.0, false, |_, _| true).is_some() {
            hits += 1;
        }
    }
    println!("2000 rays                    {hits:>6} hits   {:>8.3} ms", start.elapsed().as_secs_f64() * 1000.0);
}
