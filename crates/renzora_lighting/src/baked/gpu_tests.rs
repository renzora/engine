//! End to end on a real GPU: the same street of posts, lit with and without
//! baked shadows, must come out the same picture.
//!
//! Opt-in like the rest of the engine's GPU tests: set `RENZORA_GPU_TESTS=1`.
//! `RENZORA_GPU_TEST_OUT=<folder>` also writes the pictures there.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use bevy::camera::visibility::NoCpuCulling;
use bevy::camera::RenderTarget;
use bevy::light::{CascadeShadowConfigBuilder, DirectionalLightShadowMap};
use bevy::prelude::*;
use bevy::render::gpu_readback::{Readback, ReadbackComplete};
use bevy::render::render_resource::{TextureFormat, TextureUsages};
use bevy::pbr::{prepare_lights, ExtractedDirectionalLight};
use bevy::render::{Render, RenderApp, RenderSystems};
use bevy::time::TimeUpdateStrategy;
use bevy::window::{ExitCondition, WindowPlugin};

use crate::Sun;

const SIZE: u32 = 256;

/// One renderer at a time, or they mostly measure contention.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

#[derive(Component)]
struct Mover;

#[derive(Component, Clone, Copy)]
struct Post(usize);

/// Stands in for Solari's switch, which this crate cannot depend on.
#[derive(Resource)]
struct Traced(bool);

fn suppress_shadow_maps(traced: Res<Traced>, mut suns: Query<&mut ExtractedDirectionalLight>) {
    if traced.0 {
        suns.iter_mut().for_each(|mut s| s.shadow_maps_enabled = false);
    }
}

/// On its way out. See `replace_post`.
#[derive(Component)]
struct Doomed;

struct Street {
    app: App,
    target: Handle<Image>,
}

fn fail_on_gpu_error(
    error: &bevy::render::error_handler::RenderError,
    _main_world: &mut World,
    _render_world: &mut World,
) -> bevy::render::error_handler::RenderErrorPolicy {
    panic!("GPU error ({:?}): {}", error.ty, error.description);
}

/// Posts on a floor, out past every cascade but the last. Half are culled on
/// the GPU, as the engine's still meshes are, and half on the CPU, as virtual
/// geometry's stand-ins are.
fn street(baked: bool) -> Street {
    street_with(baked, super::CasterCulling(true))
}

/// As Bevy draws it, with none of this crate's lists.
fn bevys_street() -> Street {
    street_with(false, super::CasterCulling(false))
}

fn street_with(baked: bool, culling: super::CasterCulling) -> Street {
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .build()
            .disable::<bevy::winit::WinitPlugin>()
            // Keeps the render world in this app, so the test can look at it.
            .disable::<bevy::render::pipelined_rendering::PipelinedRenderingPlugin>()
            .set(WindowPlugin { primary_window: None, exit_condition: ExitCondition::DontExit, ..default() }),
    )
    .insert_resource(bevy::render::error_handler::RenderErrorHandler(fail_on_gpu_error))
    // Steady steps, so "still for three seconds" is a number of frames.
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(50)))
    .insert_resource(DirectionalLightShadowMap { size: 2048 })
    .add_plugins(crate::LightingPlugin)
    .insert_resource(culling);
    app.finish();
    app.cleanup();
    app.sub_app_mut(RenderApp)
        .insert_resource(Traced(false))
        .add_systems(Render, suppress_shadow_maps.in_set(RenderSystems::CreateViews).before(prepare_lights));

    let world = app.world_mut();
    let mut target = Image::new_target_texture(SIZE, SIZE, TextureFormat::Rgba8UnormSrgb, None);
    target.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    let target = world.resource_mut::<Assets<Image>>().add(target);
    let floor = world.resource_mut::<Assets<Mesh>>().add(Plane3d::default().mesh().size(400.0, 400.0));
    let post = world.resource_mut::<Assets<Mesh>>().add(Cuboid::new(1.0, 4.0, 1.0));
    let paint = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
        base_color: Color::WHITE,
        perceptual_roughness: 1.0,
        reflectance: 0.0,
        ..default()
    });
    world.spawn((Mesh3d(floor), MeshMaterial3d(paint.clone())));
    for i in 0..60 {
        let at = Vec3::new((i % 6) as f32 * 5.0 - 12.5, 2.0, -4.0 - (i / 6) as f32 * 8.0);
        let mut e = world.spawn((
            Mesh3d(post.clone()),
            MeshMaterial3d(paint.clone()),
            Transform::from_translation(at),
            Post(i),
        ));
        if i % 2 == 0 {
            e.insert(NoCpuCulling);
        }
        if i == 14 {
            e.insert(Mover);
        }
    }
    world.spawn((
        Sun { azimuth: 60.0, elevation: 45.0, illuminance: 8_000.0, baked_shadows: baked, ..default() },
        DirectionalLight::default(),
        CascadeShadowConfigBuilder { maximum_distance: 120.0, first_cascade_far_bound: 8.0, ..default() }.build(),
        Transform::default(),
    ));
    world.spawn((
        Camera3d::default(),
        RenderTarget::Image(target.clone().into()),
        Msaa::Off,
        view_from(0.0),
    ));
    Street { app, target }
}

fn view_from(x: f32) -> Transform {
    Transform::from_xyz(x, 9.0, 8.0).looking_at(Vec3::new(x, 0.0, -18.0), Vec3::Y)
}

impl Street {
    fn run(&mut self, frames: usize) {
        for _ in 0..frames {
            self.app.update();
        }
    }

    /// Run until every baked cascade has its map. Shaders compile on their own
    /// time, so this counts frames only to give up.
    fn run_until_baked(&mut self) {
        for _ in 0..2000 {
            self.app.update();
            if self.state().0 >= 3 && self.live().iter().skip(1).all(|n| *n <= 1) {
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("never baked: {:?}", self.state());
    }

    fn state(&self) -> (usize, Vec<usize>) {
        super::render::state_for_tests(self.app.sub_app(RenderApp).world())
    }

    fn live(&self) -> Vec<usize> {
        self.state().1
    }

    fn picture(&mut self, name: &str) -> Vec<u8> {
        let got: Arc<Mutex<Option<Vec<u8>>>> = default();
        let sink = got.clone();
        let reader = self
            .app
            .world_mut()
            .spawn(Readback::texture(self.target.clone()))
            .observe(move |e: On<ReadbackComplete>| *sink.lock().unwrap() = Some(e.data.clone()))
            .id();
        // The first one back can be of a frame drawn before this call.
        for _ in 0..4 {
            self.app.update();
        }
        got.lock().unwrap().take();
        for _ in 0..200 {
            self.app.update();
            if got.lock().unwrap().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        self.app.world_mut().despawn(reader);
        let data = got.lock().unwrap().take().expect("the picture came back");
        if let Ok(dir) = std::env::var("RENZORA_GPU_TEST_OUT") {
            let mut ppm = format!("P6 {SIZE} {SIZE} 255\n").into_bytes();
            ppm.extend(data.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
            std::fs::write(std::path::Path::new(&dir).join(format!("{name}.ppm")), ppm).unwrap();
        }
        data
    }

    fn move_the_mover(&mut self, to: Vec3) {
        let world = self.app.world_mut();
        let mut q = world.query_filtered::<&mut Transform, With<Mover>>();
        q.single_mut(world).unwrap().translation = to;
    }

    fn move_the_camera(&mut self, to: Transform) {
        let world = self.app.world_mut();
        let mut q = world.query_filtered::<&mut Transform, With<Camera3d>>();
        *q.single_mut(world).unwrap() = to;
    }

    fn turn_camera(&mut self, on: bool) {
        let world = self.app.world_mut();
        let mut q = world.query::<&mut Camera>();
        q.single_mut(world).unwrap().is_active = on;
    }

    /// As ray tracing does when it takes the shadows over: in the render world
    /// only, so the plan goes on with no view to draw it.
    fn trace_shadows(&mut self, on: bool) {
        self.app.sub_app_mut(RenderApp).insert_resource(Traced(on));
        if !on {
            let world = self.app.world_mut();
            let mut q = world.query::<&mut DirectionalLight>();
            q.single_mut(world).unwrap().set_changed();
        }
    }

    fn allow_shadow_maps(&mut self, on: bool) {
        let world = self.app.world_mut();
        let mut q = world.query::<&mut DirectionalLight>();
        q.single_mut(world).unwrap().shadow_maps_enabled = on;
    }

    fn switch(&mut self, on: bool) {
        let world = self.app.world_mut();
        let mut q = world.query::<&mut Sun>();
        q.single_mut(world).unwrap().baked_shadows = on;
    }

    fn show_posts(&mut self, shown: impl Fn(usize) -> bool) {
        let world = self.app.world_mut();
        let mut q = world.query::<(&Post, &mut Visibility)>();
        for (post, mut v) in q.iter_mut(world) {
            v.set_if_neq(if shown(post.0) { Visibility::Inherited } else { Visibility::Hidden });
        }
    }

    fn change_post(&mut self, which: usize, change: impl FnOnce(&mut EntityWorldMut)) {
        let world = self.app.world_mut();
        let mut q = world.query::<(Entity, &Post)>();
        let found = q.iter(world).find(|(_, p)| p.0 == which).map(|(e, _)| e);
        change(&mut world.entity_mut(found.expect("every post is there")));
    }

    /// Gone, and another in its place the same frame.
    fn replace_post(&mut self, which: usize) {
        let mut parts = None;
        self.change_post(which, |e| {
            parts = Some((
                e.get::<Mesh3d>().unwrap().clone(),
                e.get::<MeshMaterial3d<StandardMaterial>>().unwrap().clone(),
                *e.get::<Transform>().unwrap(),
                Post(which),
                e.contains::<Mover>(),
            ));
            // Emptied rather than despawned here, which needs the entity whole.
            e.remove::<(Post, Mover)>().insert(Doomed);
        });
        let world = self.app.world_mut();
        let mut q = world.query_filtered::<Entity, With<Doomed>>();
        let old = q.single(world).unwrap();
        world.despawn(old);
        let (mesh, paint, at, post, mover) = parts.unwrap();
        let mut e = world.spawn((mesh, paint, at, post));
        if mover {
            e.insert(Mover);
        }
    }

    /// A material of its own, so its pipeline and bind group are looked up anew.
    fn repaint_post(&mut self, which: usize) {
        let mut paint = StandardMaterial { perceptual_roughness: 1.0, reflectance: 0.0, ..default() };
        // Never cuts anything away, but takes the masked pipeline.
        paint.alpha_mode = AlphaMode::Mask(0.5);
        let paint = self.app.world_mut().resource_mut::<Assets<StandardMaterial>>().add(paint);
        self.change_post(which, |e| {
            e.insert(MeshMaterial3d(paint));
        });
    }
}

/// The share of pixels that clearly differ. Shadow edges fall a texel or so
/// apart, since a baked cascade is wider than a fitted one; a missing or
/// misplaced shadow is hundreds of pixels.
fn difference(a: &[u8], b: &[u8]) -> f32 {
    let differ = a.chunks_exact(4).zip(b.chunks_exact(4)).filter(|(a, b)| a[1].abs_diff(b[1]) > 60).count();
    differ as f32 / (a.len() / 4) as f32
}

fn dark(a: &[u8]) -> f32 {
    let brightest = a.chunks_exact(4).map(|p| p[1]).max().unwrap();
    a.chunks_exact(4).filter(|p| p[1] < brightest / 3).count() as f32 / (a.len() / 4) as f32
}

#[test]
fn baked_shadows_look_like_live_ones() {
    if std::env::var("RENZORA_GPU_TESTS").unwrap_or_default() != "1" {
        return;
    }
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut live = bevys_street();
    let mut baked = street(true);
    live.run(80);
    baked.run_until_baked();
    let mut report = Vec::new();
    let mut compare = |name: &str, live: &mut Street, baked: &mut Street| {
        let (a, b) = (live.picture(&format!("{name}_live")), baked.picture(&format!("{name}_baked")));
        report.push((name.to_string(), difference(&a, &b), dark(&a), baked.state()));
    };

    compare("still", &mut live, &mut baked);
    // One post walks off: its shadow must follow, and not stay behind.
    let to = Vec3::new(-10.0, 2.0, -16.0);
    for s in [&mut live, &mut baked] {
        s.move_the_mover(to);
        s.run(2);
    }
    let while_moving = baked.live();
    baked.run(20);
    compare("moved", &mut live, &mut baked);
    // Further than the room in any box: live at once, then baked again.
    for s in [&mut live, &mut baked] {
        s.move_the_camera(view_from(40.0));
        s.run(1);
    }
    compare("jumped", &mut live, &mut baked);
    for s in [&mut live, &mut baked] {
        s.move_the_camera(view_from(3.0));
        s.run(1);
    }
    baked.run_until_baked();
    compare("back", &mut live, &mut baked);
    println!("while moving, live casters: {while_moving:?}\n{report:#?}");

    // Not in every cascade: one whose slice of the view its shadow cannot
    // reach leaves it out. The pictures below show whether that was right.
    let boxed = &while_moving[1..];
    assert!(boxed.iter().all(|n| *n <= 1) && boxed.contains(&1), "only the mover is drawn: {while_moving:?}");
    for (name, differ, dark, _) in &report {
        assert!(*differ < 0.01, "{name}: {:.2}% of the picture differs", differ * 100.0);
        assert!(name == "jumped" || *dark > 0.02, "{name}: there are shadows to compare");
    }
}

/// Switching the feature on and off hands the cascades between our lists of
/// casters and Bevy's. Bevy's stand idle meanwhile, and what was left in them
/// used to come back: a post hidden while baked and shown again was binned
/// twice, which panics, and one that had never been in them had no shadow.
#[test]
fn shadows_survive_being_switched() {
    if std::env::var("RENZORA_GPU_TESTS").unwrap_or_default() != "1" {
        return;
    }
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut live = bevys_street();
    let mut baked = street(true);
    live.run(80);
    baked.run_until_baked();
    baked.switch(false);
    baked.run(3);
    let same = |name: &str, live: &mut Street, baked: &mut Street| {
        let (a, b) = (live.picture(&format!("{name}_live")), baked.picture(&format!("{name}_baked")));
        let differ = difference(&a, &b);
        assert!(differ < 0.01, "{name}: {:.2}% of the picture differs", differ * 100.0);
        assert!(dark(&a) > 0.02, "{name}: there are shadows to compare");
    };
    same("switched_off", &mut live, &mut baked);

    baked.switch(true);
    baked.run_until_baked();
    baked.show_posts(|_| false);
    baked.run(3);
    baked.switch(false);
    baked.run(3);
    baked.show_posts(|_| true);
    baked.run(3);
    same("shown_again", &mut live, &mut baked);
}

/// Everything a scene can do to its casters, in no order anyone chose. Any
/// disagreement between a list and what has been binned from it panics.
#[test]
fn shadows_survive_random_changes() {
    if std::env::var("RENZORA_GPU_TESTS").unwrap_or_default() != "1" {
        return;
    }
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut live = bevys_street();
    let mut baked = street(true);
    live.run(80);
    baked.run_until_baked();
    let mut seed = 0x2545_f491_u32;
    let mut roll = |n: u32| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed % n
    };
    let mut on = true;
    for _ in 0..600 {
        let (what, which, far) = (roll(11), roll(60) as usize, roll(80) as f32);
        for s in [&mut live, &mut baked] {
            match what {
                0 => s.show_posts(|i| i % 7 != which % 7),
                1 => s.show_posts(|_| true),
                2 => s.move_the_camera(view_from(far)),
                3 => s.move_the_mover(Vec3::new(-far / 4.0, 2.0, -16.0)),
                4 => s.change_post(which, |e| {
                    if e.contains::<NoCpuCulling>() {
                        e.remove::<NoCpuCulling>();
                    } else {
                        e.insert(NoCpuCulling);
                    }
                }),
                5 => s.replace_post(which),
                6 => s.repaint_post(which),
                7 => s.turn_camera(which % 3 != 0),
                9 => s.allow_shadow_maps(which % 3 != 0),
                10 => s.trace_shadows(which % 3 == 0),
                _ => {}
            }
        }
        if what == 8 {
            on = !on;
            baked.switch(on);
        }
        // Long enough, sometimes, for things to settle and be baked.
        let frames = if roll(12) == 0 { 90 } else { 1 + roll(4) as usize };
        baked.run(frames);
    }
    for s in [&mut live, &mut baked] {
        s.turn_camera(true);
        s.allow_shadow_maps(true);
        s.trace_shadows(false);
        s.show_posts(|_| true);
        s.move_the_camera(view_from(3.0));
        s.run(100);
    }
    let (a, b) = (live.picture("random_live"), baked.picture("random_baked"));
    let differ = difference(&a, &b);
    assert!(differ < 0.01, "{:.2}% of the picture differs", differ * 100.0);
    assert!(dark(&a) > 0.02, "there are shadows to compare");
}

/// Leaving out casters must not change one pixel: the cascades are the same,
/// and only shadows that fall outside the picture may go.
#[test]
fn shadows_are_the_same_without_the_unseen_casters() {
    if std::env::var("RENZORA_GPU_TESTS").unwrap_or_default() != "1" {
        return;
    }
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = bevys_street();
    let mut culled = street(false);
    for s in [&mut all, &mut culled] {
        s.run(80);
    }
    let sideways = |x: f32, turn: f32| {
        Transform::from_xyz(x, 3.0, -30.0).looking_to(Vec3::new(turn.sin(), -0.2, turn.cos()), Vec3::Y)
    };
    let mut fewest = usize::MAX;
    for (n, view) in [view_from(0.0), sideways(0.0, 0.6), sideways(4.0, 2.2), sideways(-6.0, 3.9), sideways(20.0, 5.0)]
        .into_iter()
        .enumerate()
    {
        for s in [&mut all, &mut culled] {
            s.move_the_camera(view);
            s.run(3);
        }
        let (a, b) = (all.picture(&format!("unseen_{n}_all")), culled.picture(&format!("unseen_{n}_culled")));
        let differ = a.chunks_exact(4).zip(b.chunks_exact(4)).filter(|(a, b)| a != b).count();
        assert_eq!(differ, 0, "view {n}: pixels differ");
        assert!(culled.state().0 == 0, "nothing is baked");
        fewest = fewest.min(culled.live().iter().sum());
        println!("view {n}: casters {:?}, dark {:.3}", culled.live(), dark(&a));
    }
    // Sixty posts and the floor, in four cascades.
    assert!(fewest > 0 && fewest < 100, "some are left out: {fewest}");
}
