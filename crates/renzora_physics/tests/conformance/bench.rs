//! Timing scenes, run through the contract so every backend is measured on
//! exactly the same setup.
//!
//! The time is a whole `app.update()`: the engine's own physics sync and
//! read-back are inside it as well as the backend's step. That is deliberate.
//! It is what a game pays, and it means a backend cannot look fast by pushing
//! work into its sync systems. Each scene also reports a stability number,
//! because a solver that is fast and lets a pyramid slump has not won anything.
//!
//! The `physics_bench` example runs them; `main` takes an install function
//! like the conformance cases do, so a plugin engine can be timed on the same
//! scenes.
//!
//! The scenes follow the ones the industry compares engines on: Box2D's
//! benchmark pyramid, a mixed pile like its "many pyramids" and "tumbler", a
//! jointed chain for the joint solver, and a query storm for the read side.

use std::time::{Duration, Instant};

use bevy::prelude::*;
use renzora_physics::auto_fit::SkipAutoFit;
use renzora_physics::{CollisionShapeData, PhysicsBodyData};
use renzora_physics_api::physics::{
    Cast, CastBatch, Caps, JointKind, PhysicsBackends, PhysicsDim, PhysicsJoint, PhysicsStats,
};

use crate::{physics_app, supports, Install};

/// One benchmark scene.
pub struct Scene {
    pub name: &'static str,
    /// What the backend must claim for the scene to run.
    pub needs: Caps,
    /// Spawn the scene; returns how many bodies it made and an entity to
    /// watch for [`Self::stability`].
    pub build: fn(&mut App) -> (usize, Entity),
    /// Frames to run untimed first, so one-off setup (building trees, waking
    /// threads) is not counted as stepping.
    pub warmup: usize,
    pub frames: usize,
    /// Work a game would do every frame besides stepping, timed with it.
    pub per_frame: Option<fn(&mut App)>,
    /// A plain-words measure of whether the result was right, read at the end.
    pub stability: fn(&App, Entity, Vec3) -> String,
}

pub struct Report {
    pub scene: &'static str,
    pub bodies: usize,
    pub mean: Duration,
    pub worst: Duration,
    /// Of `mean`, the backend's own stepping, from `PhysicsStats::step_ms`
    /// (`None` for a backend that does not report it). The rest of the frame
    /// is the engine's sync, read-back and everything around them.
    pub step: Option<Duration>,
    pub stability: String,
}

/// Every scene, smallest first.
pub fn scenes() -> Vec<Scene> {
    vec![
        Scene {
            name: "pyramid (20 base, 210 boxes)",
            needs: Caps::default(),
            build: |app| pyramid(app, 20),
            warmup: 30,
            frames: 300,
            per_frame: None,
            stability: |app, top, start| {
                let moved = position(app, top).distance(start);
                format!("top box moved {moved:.3} m; {}", census(app))
            },
        },
        Scene {
            name: "pyramid (40 base, 820 boxes)",
            needs: Caps::default(),
            build: |app| pyramid(app, 40),
            warmup: 30,
            frames: 300,
            per_frame: None,
            stability: |app, top, start| {
                let moved = position(app, top).distance(start);
                format!("top box moved {moved:.3} m; {}", census(app))
            },
        },
        Scene {
            name: "pile (1000 spheres and boxes)",
            needs: Caps::default(),
            build: pile,
            warmup: 0,
            frames: 400,
            per_frame: None,
            stability: |app, watched, _| {
                let y = position(app, watched).y;
                format!("first body settled at y = {y:.2}")
            },
        },
        Scene {
            name: "chain (60 ball joints)",
            needs: Caps::JOINTS,
            build: chain,
            warmup: 0,
            frames: 300,
            per_frame: None,
            stability: |app, end, _| {
                // 60 links 0.5 m apart: the end can be at most 30 m from the
                // anchor whatever the chain is doing, so anything past that is
                // joint stretch. Still swinging after five seconds, so how far
                // down it hangs would say nothing.
                let reach = position(app, end).distance(Vec3::new(0.0, 20.0, 0.0));
                format!("end {reach:.2} m from the anchor (30.00 max if rigid)")
            },
        },
        Scene {
            name: "query storm (2000 rays a frame)",
            needs: Caps::default(),
            build: scattered_blocks,
            warmup: 5,
            frames: 200,
            per_frame: Some(ray_storm),
            stability: |_, _, _| "n/a".into(),
        },
    ]
}

/// The load tests, run with `--stress`: how a backend holds up as the body
/// count grows, and whether it stays correct while it does. Every scene
/// reports bodies that fell through the floor, the failure a solver under
/// load shows first, and how many went to sleep, since a settled pile that
/// never sleeps is paying for every body forever.
pub fn stress_scenes() -> Vec<Scene> {
    vec![
        Scene {
            name: "tower (50 boxes)",
            needs: Caps::default(),
            build: tower,
            warmup: 0,
            frames: 600,
            per_frame: None,
            stability: |app, top, start| {
                let moved = position(app, top).distance(start);
                format!("top moved {moved:.3} m; {}", census(app))
            },
        },
        Scene {
            name: "pyramid (100 base, 5050 boxes)",
            needs: Caps::default(),
            build: |app| pyramid(app, 100),
            warmup: 30,
            frames: 300,
            per_frame: None,
            stability: |app, top, start| {
                let moved = position(app, top).distance(start);
                format!("top moved {moved:.3} m; {}", census(app))
            },
        },
        Scene {
            name: "pile (4000 bodies)",
            needs: Caps::default(),
            build: |app| pile_of(app, 20, 10),
            warmup: 0,
            frames: 400,
            per_frame: None,
            stability: |app, _, _| census(app),
        },
        Scene {
            name: "pile (10000 bodies)",
            needs: Caps::default(),
            build: |app| pile_of(app, 25, 16),
            warmup: 0,
            frames: 400,
            per_frame: None,
            stability: |app, _, _| census(app),
        },
        Scene {
            name: "pile (20000 bodies)",
            needs: Caps::default(),
            build: |app| pile_of(app, 40, 12),
            warmup: 0,
            frames: 400,
            per_frame: None,
            stability: |app, _, _| census(app),
        },
    ]
}

/// Out of every dynamic body: how many fell *through* the floor (below it
/// and still over it, the solver's failure), how many slid off its edge (a
/// big pile spreading, which is physics, not a bug), and how many are asleep.
fn census(app: &App) -> String {
    let world = app.world();
    let Some(mut bodies) = world.try_query::<(
        &Transform,
        &PhysicsBodyData,
        Option<&CollisionShapeData>,
        Has<renzora_physics_api::physics::BodyAsleep>,
    )>() else {
        return "n/a".into();
    };
    // The floor is the widest static box every scene builds.
    let floor = bodies
        .iter(world)
        .filter(|(_, d, _, _)| d.body_type == renzora_physics::PhysicsBodyType::StaticBody)
        .filter_map(|(_, _, s, _)| s.map(|s| s.half_extents.x))
        .fold(0.0f32, f32::max);
    let (mut total, mut through, mut off, mut asleep) = (0, 0, 0, 0);
    for (t, data, _, sleeping) in bodies.iter(world) {
        if data.body_type == renzora_physics::PhysicsBodyType::StaticBody {
            continue;
        }
        total += 1;
        asleep += usize::from(sleeping);
        if t.translation.y < -1.0 {
            if t.translation.x.abs() < floor && t.translation.z.abs() < floor {
                through += 1;
            } else {
                off += 1;
            }
        }
    }
    format!("{through} of {total} fell through, {off} slid off the edge, {asleep} asleep")
}

/// Unit boxes stacked straight up: a tall stack is the classic test of
/// whether a solver converges, since every box carries the whole weight above.
fn tower(app: &mut App) -> (usize, Entity) {
    ground(app, 20.0);
    let mut top = Entity::PLACEHOLDER;
    for i in 0..50 {
        top = body(app, CollisionShapeData::cuboid(Vec3::splat(0.5)), Vec3::new(0.0, 0.5 + i as f32, 0.0));
    }
    (50, top)
}

/// Run one scene against `install`. `None` when the backend does not claim
/// what the scene needs.
pub fn run(install: Install, scene: &Scene) -> Option<Report> {
    let mut app = physics_app(install);
    if !supports(&app, PhysicsDim::D3, scene.needs) {
        return None;
    }
    let (bodies, watched) = (scene.build)(&mut app);
    // Two frames so the engine wires every entity up before anything is read.
    app.update();
    app.update();
    let start = position(&app, watched);
    for _ in 0..scene.warmup {
        app.update();
    }
    let mut total = Duration::ZERO;
    let mut worst = Duration::ZERO;
    let mut stepping = 0.0f64;
    let mut reported = false;
    for _ in 0..scene.frames {
        let t = Instant::now();
        if let Some(work) = scene.per_frame {
            work(&mut app);
        }
        app.update();
        let took = t.elapsed();
        total += took;
        worst = worst.max(took);
        let step_ms = app.world().get_resource::<PhysicsStats>().and_then(|s| s.world(PhysicsDim::D3).step_ms);
        if let Some(ms) = step_ms {
            stepping += ms as f64;
            reported = true;
        }
    }
    let frames = scene.frames.max(1);
    Some(Report {
        scene: scene.name,
        bodies,
        mean: total / frames as u32,
        worst,
        step: reported.then(|| Duration::from_secs_f64(stepping / frames as f64 / 1e3)),
        stability: (scene.stability)(&app, watched, start),
    })
}

/// Run every scene and print a table. What a backend's bench example calls;
/// `--stress` runs [`stress_scenes`] instead.
pub fn main(backend: &str, install: Install) {
    let stress = std::env::args().any(|a| a == "--stress");
    println!("physics bench: {backend} (whole app.update(), 1/60 s steps)\n");
    println!("{:<34} {:>7} {:>10} {:>10} {:>10}  stability", "scene", "bodies", "mean ms", "step ms", "worst ms");
    for scene in if stress { stress_scenes() } else { scenes() } {
        match run(install, &scene) {
            Some(r) => println!(
                "{:<34} {:>7} {:>10.3} {:>10} {:>10.3}  {}",
                r.scene,
                r.bodies,
                r.mean.as_secs_f64() * 1e3,
                r.step.map_or("n/a".to_string(), |s| format!("{:.3}", s.as_secs_f64() * 1e3)),
                r.worst.as_secs_f64() * 1e3,
                r.stability
            ),
            None => println!("{:<34} skipped: backend does not claim {:?}", scene.name, scene.needs),
        }
    }
}

// ── Scenes ───────────────────────────────────────────────────────────────

fn position(app: &App, entity: Entity) -> Vec3 {
    app.world().get::<Transform>(entity).map_or(Vec3::ZERO, |t| t.translation)
}

fn ground(app: &mut App, half: f32) {
    app.world_mut().spawn((
        SkipAutoFit,
        PhysicsBodyData::static_body(),
        CollisionShapeData::cuboid(Vec3::new(half, 0.5, half)),
        Transform::from_xyz(0.0, -0.5, 0.0),
    ));
}

fn body(app: &mut App, shape: CollisionShapeData, at: Vec3) -> Entity {
    app.world_mut()
        .spawn((SkipAutoFit, PhysicsBodyData::default(), shape, Transform::from_translation(at)))
        .id()
}

/// Box2D's benchmark pyramid: unit boxes in rows shrinking by one. The
/// hardest everyday test of a contact solver, since every box rests on two
/// others and any drift shows at the top.
fn pyramid(app: &mut App, base: usize) -> (usize, Entity) {
    ground(app, base as f32);
    let mut count = 0;
    let mut top = Entity::PLACEHOLDER;
    for row in 0..base {
        let n = base - row;
        for i in 0..n {
            let x = (i as f32 - (n - 1) as f32 * 0.5) * 1.02;
            top = body(app, CollisionShapeData::cuboid(Vec3::splat(0.5)), Vec3::new(x, 0.5 + row as f32, 0.0));
            count += 1;
        }
    }
    (count, top)
}

/// A thousand mixed bodies dropped in columns onto the ground: broad phase,
/// many new contacts at once, then a large island going to sleep.
fn pile(app: &mut App) -> (usize, Entity) {
    pile_of(app, 10, 10)
}

/// `side`×`side` columns of `layers` mixed bodies, centred on the origin.
fn pile_of(app: &mut App, side: usize, layers: usize) -> (usize, Entity) {
    let half = side as f32 * 1.3 * 0.5;
    ground(app, (half + 10.0).max(40.0));
    let mut first = Entity::PLACEHOLDER;
    let mut count = 0;
    for layer in 0..layers {
        for gx in 0..side {
            for gz in 0..side {
                let at = Vec3::new(gx as f32 * 1.3 - half, 1.0 + layer as f32 * 1.3, gz as f32 * 1.3 - half);
                let shape = if (gx + gz + layer) % 2 == 0 {
                    CollisionShapeData::sphere(0.5)
                } else {
                    CollisionShapeData::cuboid(Vec3::splat(0.45))
                };
                let e = body(app, shape, at);
                if count == 0 {
                    first = e;
                }
                count += 1;
            }
        }
    }
    (count, first)
}

/// A horizontal chain of ball joints released from a static anchor: a long
/// joint chain is where a solver's mass ratio and convergence show.
fn chain(app: &mut App) -> (usize, Entity) {
    let anchor = app
        .world_mut()
        .spawn((
            SkipAutoFit,
            PhysicsBodyData::static_body(),
            CollisionShapeData::sphere(0.1),
            Transform::from_xyz(0.0, 20.0, 0.0),
        ))
        .id();
    let mut prev = anchor;
    for i in 0..60 {
        let link = body(app, CollisionShapeData::sphere(0.2), Vec3::new(0.5 * (i + 1) as f32, 20.0, 0.0));
        app.world_mut().spawn(
            PhysicsJoint::new(prev, link, JointKind::Spherical { twist_axis: Vec3::X, swing_limit: None, twist_limit: None })
                .with_anchors(if prev == anchor { Vec3::ZERO } else { Vec3::new(0.25, 0.0, 0.0) }, Vec3::new(-0.25, 0.0, 0.0))
                .with_collide_connected(false),
        );
        prev = link;
    }
    (60, prev)
}

/// Ground with 200 static blocks for the rays to land on.
fn scattered_blocks(app: &mut App) -> (usize, Entity) {
    ground(app, 50.0);
    let mut seed: u32 = 12345;
    let mut next = move || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1u32 << 24) as f32
    };
    for _ in 0..200 {
        let at = Vec3::new(next() * 90.0 - 45.0, next() * 3.0 + 0.5, next() * 90.0 - 45.0);
        app.world_mut().spawn((
            SkipAutoFit,
            PhysicsBodyData::static_body(),
            CollisionShapeData::cuboid(Vec3::new(1.0 + next() * 2.0, 0.5 + next(), 1.0 + next() * 2.0)),
            Transform::from_translation(at),
        ));
    }
    (201, Entity::PLACEHOLDER)
}

/// 2000 downward rays on a grid over the blocks, in one batch, the way the
/// particle system and character probes ask.
fn ray_storm(app: &mut App) {
    let mut batch = CastBatch::default();
    for i in 0..2000 {
        let (x, z) = ((i % 50) as f32 * 1.8 - 45.0, (i / 50) as f32 * 2.25 - 45.0);
        batch.casts.push(Cast::ray(PhysicsDim::D3, Vec3::new(x, 20.0, z), Vec3::NEG_Y, 40.0));
    }
    PhysicsBackends::cast(app.world(), &mut batch);
    std::hint::black_box(&batch.hits);
}
