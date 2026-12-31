//! The liquid surface. What a camera is given to draw is tested on any
//! machine; the picture needs a GPU (`RENZORA_GPU_TESTS=1`). To look at what
//! those tests drew, set `RENZORA_LIQUID_PICTURES` to a folder.

use std::sync::{Arc, Mutex};

use bevy::camera::primitives::Aabb;
use bevy::camera::{CameraProjection, RenderTarget};
use bevy::core_pipeline::prepass::{DeferredPrepass, DepthPrepass};
use bevy::diagnostic::DiagnosticsStore;
use bevy::prelude::*;
use bevy::render::gpu_readback::{Readback, ReadbackComplete};
use bevy::render::render_resource::{TextureFormat, TextureUsages};

use super::fluid_tests::{dam, step, Tank};
use super::liquid::*;
use super::runtime::GpuEmitterLink;
use crate::asset::*;
use crate::fluid::*;

fn camera_at(eye: Vec3, target: Vec3) -> (Mat4, Mat4) {
    let projection = PerspectiveProjection { aspect_ratio: 16.0 / 9.0, ..default() }.get_clip_from_view();
    (projection, Transform::from_translation(eye).looking_at(target, Vec3::Y).to_matrix().inverse())
}

#[test]
fn a_liquid_out_of_view_is_not_drawn() {
    let bounds = Aabb::from_min_max(Vec3::splat(-1.0), Vec3::splat(1.0));
    let seen = |eye: Vec3, target: Vec3| {
        let (projection, view) = camera_at(eye, target);
        !out_of_view(&(projection * view), &bounds)
    };
    assert!(seen(Vec3::new(0.0, 0.0, 5.0), Vec3::ZERO), "straight ahead");
    assert!(seen(Vec3::ZERO, Vec3::X), "from inside it");
    assert!(seen(Vec3::new(0.0, 0.0, 5000.0), Vec3::ZERO), "far away");
    assert!(!seen(Vec3::new(0.0, 0.0, 5.0), Vec3::new(0.0, 0.0, 10.0)), "behind");
    assert!(!seen(Vec3::new(0.0, 0.0, 5.0), Vec3::new(20.0, 0.0, 4.0)), "to the side");
}

#[test]
fn the_uniform_follows_the_fluid_and_the_camera() {
    let fluid = Fluid { enabled: true, radius: 0.1, ..default() };
    let (projection, _) = camera_at(Vec3::Z, Vec3::ZERO);
    let rect = Vec4::new(0.0, 0.0, 1920.0, 1080.0);
    let plain = LiquidUniform::new(&fluid, Mat4::IDENTITY, rect, &projection, true);
    // Neighbours two radii apart overlap, diagonal ones too.
    assert!(plain.size.x > 0.1 * std::f32::consts::SQRT_2);
    assert_eq!((plain.camera.y, plain.camera.z), (0.0, 1.0));
    let doubled = LiquidUniform::new(&fluid, Mat4::from_scale(Vec3::splat(2.0)), rect, &projection, true);
    assert!((doubled.size - plain.size * 2.0).abs().max_element() < 1e-5, "{doubled:?}");
    let ortho = OrthographicProjection::default_3d().get_clip_from_view();
    assert_eq!(LiquidUniform::new(&fluid, Mat4::IDENTITY, rect, &ortho, false).camera.y, 1.0);
    let flat = LiquidUniform::new(&fluid, Mat4::from_scale(Vec3::splat(f32::NAN)), rect, &projection, true);
    assert!(flat.size.is_finite());
}

#[test]
fn the_smoothing_kernels_validate() {
    renzora_shader_api::wgsl::check(smooth_source()).unwrap_or_else(|e| panic!("WGSL does not validate:\n{e}"));
}

// ── The picture, on a GPU ───────────────────────────────────────────────

pub(super) struct Shot {
    pub(super) tank: Tank,
    pub(super) target: Handle<Image>,
    pub(super) camera: Entity,
}

impl Shot {
    /// A settled metre-wide pool half a metre deep, with posts standing in and
    /// behind it on a pale floor.
    fn new(count: u32, size: UVec2, surface: LiquidSurface) -> Option<Self> {
        let mut asset = dam(count, true);
        let e = &mut asset.emitters[0];
        e.fluid.surface = surface;
        if let Some(out) = e.graph.nodes.iter_mut().find(|n| n.id == 1) {
            out.input_values.insert("color".into(), PinValue::Color([0.05, 0.35, 0.75, 1.0]));
        }
        Self::of(asset, size, Vec3::new(0.5, 1.0, 1.5), Vec3::new(0.0, 0.2, 0.0))
    }

    /// `asset` seen from `eye`, in the same surroundings.
    fn of(asset: VfxAsset, size: UVec2, eye: Vec3, looking_at: Vec3) -> Option<Self> {
        let mut tank = Tank::new(asset)?;
        let world = tank.app.world_mut();
        let mut image = Image::new_target_texture(size.x, size.y, TextureFormat::Rgba8UnormSrgb, None);
        image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
        let target = world.resource_mut::<Assets<Image>>().add(image);
        let mut solid = |size: Vec3, at: Vec3, color: Color| {
            let mesh = world.resource_mut::<Assets<Mesh>>().add(Cuboid::from_size(size));
            let material = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::from(color));
            world.spawn((Mesh3d(mesh), MeshMaterial3d(material), Transform::from_translation(at)));
        };
        solid(Vec3::new(8.0, 0.1, 8.0), Vec3::new(0.0, -0.06, 0.0), Color::srgb(0.8, 0.78, 0.7));
        for x in [-0.35, 0.0, 0.35] {
            solid(Vec3::new(0.06, 0.9, 0.06), Vec3::new(x, 0.4, -0.2), Color::srgb(0.85, 0.15, 0.1));
        }
        world.spawn((
            DirectionalLight { illuminance: 8000.0, shadow_maps_enabled: true, ..default() },
            Transform::from_xyz(2.0, 4.0, 1.0).looking_at(Vec3::ZERO, Vec3::Y),
        ));
        let camera = world
            .spawn((
                Camera3d::default(),
                Camera { clear_color: ClearColorConfig::Custom(Color::srgb(0.45, 0.65, 0.9)), ..default() },
                RenderTarget::Image(target.clone().into()),
                Msaa::Off,
                Transform::from_translation(eye).looking_at(looking_at, Vec3::Y),
            ))
            .id();
        Some(Self { tank, target, camera })
    }

    /// The target's pixels, once the GPU has caught up.
    pub(super) fn picture(&mut self, name: &str) -> Vec<[u8; 4]> {
        let got: Arc<Mutex<Option<Vec<u8>>>> = default();
        let sink = got.clone();
        let app = &mut self.tank.app;
        let reader = app
            .world_mut()
            .spawn(Readback::texture(self.target.clone()))
            .observe(move |e: On<ReadbackComplete>| *sink.lock().unwrap() = Some(e.data.clone()))
            .id();
        let begun = std::time::Instant::now();
        while got.lock().unwrap().is_none() && begun.elapsed().as_secs() < 20 {
            step(app);
        }
        app.world_mut().despawn(reader);
        let data = got.lock().unwrap().take().expect("the picture came back");
        if let Ok(folder) = std::env::var("RENZORA_LIQUID_PICTURES") {
            let mut image = app.world().resource::<Assets<Image>>().get(&self.target).unwrap().clone();
            image.data = Some(data.clone());
            image.try_into_dynamic().unwrap().save(format!("{folder}/{name}.png")).unwrap();
        }
        data.as_chunks::<4>().0.to_vec()
    }

    /// Run until the pipelines have compiled, which shows as the liquid having
    /// been timed, then long enough for the pool to settle.
    fn settle(&mut self) {
        let begun = std::time::Instant::now();
        while self.gpu_ms().is_none() {
            assert!(begun.elapsed().as_secs() < 15, "the liquid never drew: {}", self.broken_pipelines());
            step(&mut self.tank.app);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        for _ in 0..400 {
            step(&mut self.tank.app);
        }
    }

    /// Why there is nothing to see: the harness has no log to read it in.
    pub(super) fn broken_pipelines(&self) -> String {
        self.tank.app.world().resource::<super::gas::GasProbe>().0.lock().unwrap().broken.clone()
    }

    fn gpu_ms(&self) -> Option<f64> {
        self.stage_ms("liquid_surface")
    }

    pub(super) fn stage_ms(&self, stage: &str) -> Option<f64> {
        let store = self.tank.app.world().resource::<DiagnosticsStore>();
        let path = format!("{stage}/elapsed_gpu");
        store.iter().find(|d| d.path().as_str().ends_with(&path)).and_then(|d| d.value())
    }

    /// The same view without the liquid.
    fn dry(&mut self) -> Vec<[u8; 4]> {
        let world = self.tank.app.world_mut();
        let liquid = world.query_filtered::<Entity, With<GpuEmitterLink>>().single(world).unwrap();
        world.entity_mut(liquid).insert(Visibility::Hidden);
        self.tank.run(4);
        self.picture("dry")
    }
}

/// How many pixels differ by more than noise.
fn changed(a: &[[u8; 4]], b: &[[u8; 4]]) -> f32 {
    let far = |(a, b): &(&[u8; 4], &[u8; 4])| (0..3).any(|i| a[i].abs_diff(b[i]) > 8);
    a.iter().zip(b).filter(far).count() as f32 / a.len() as f32
}

#[test]
fn a_pool_is_drawn_as_one_smooth_tinted_surface() {
    let size = UVec2::new(960, 540);
    let Some(mut shot) = Shot::new(4000, size, default()) else { return };
    shot.settle();
    let wet = shot.picture("forward");

    // The same pool through the other ways a camera is set up.
    let camera = shot.camera;
    let mut with = |name: &str, change: &dyn Fn(&mut EntityWorldMut)| {
        change(&mut shot.tank.app.world_mut().entity_mut(camera));
        // Its pipelines compile in the background.
        let begun = std::time::Instant::now();
        while begun.elapsed().as_secs() < 4 {
            shot.tank.run(1);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let share = changed(&wet, &shot.picture(name));
        println!("{name}: {:.1}% of pixels differ from forward", share * 100.0);
        assert!(share < 0.1, "{name} draws another picture");
    };
    with("prepass", &|c| {
        c.insert(DepthPrepass);
    });
    with("deferred", &|c| {
        c.insert(DeferredPrepass);
    });
    with("msaa", &|c| {
        c.remove::<(DepthPrepass, DeferredPrepass)>().insert(Msaa::Sample4);
    });
    shot.tank.app.world_mut().entity_mut(camera).insert(Msaa::Off);
    shot.tank.run(4);

    let dry = shot.dry();
    let share = changed(&wet, &dry);
    println!("the liquid covers {:.1}% of the picture", share * 100.0);
    assert!((0.05..0.6).contains(&share), "the pool covers its own part of the picture");

    // The front of the pool, looking down through it at the floor: bluer than
    // the dry floor, and without the particles showing as a pattern.
    let at = |p: &[[u8; 4]], x: u32, y: u32| p[(y * size.x + x) as usize].map(f32::from);
    let (x, y) = (size.x / 2, size.y * 6 / 10);
    let (w, d) = (at(&wet, x, y), at(&dry, x, y));
    assert!(w[2] / w[0].max(1.0) > 1.3 * d[2] / d[0].max(1.0), "tinted: {w:?} from {d:?}");
}

/// The preset, mid-pour: a jet, splashes and a filling tank.
#[test]
fn the_water_preset_draws_as_a_liquid() {
    let asset = parse_vfx(include_str!("../presets/water.vfx")).unwrap();
    assert!(asset.emitters[0].fluid.draws_surface());
    let Some(mut shot) = Shot::of(asset, UVec2::new(1280, 720), Vec3::new(1.6, 2.2, 3.6), Vec3::new(0.0, 0.8, 0.0)) else {
        return;
    };
    shot.settle();
    let wet = shot.picture("preset");
    // And close to the splashes, where the balls would show first.
    let camera = shot.camera;
    let close = Transform::from_xyz(0.9, 1.5, 1.7).looking_at(Vec3::new(0.0, 0.9, 0.0), Vec3::Y);
    let far = std::mem::replace(&mut *shot.tank.app.world_mut().get_mut::<Transform>(camera).unwrap(), close);
    shot.tank.run(2);
    shot.picture("preset_close");
    *shot.tank.app.world_mut().get_mut::<Transform>(camera).unwrap() = far;
    shot.tank.run(2);
    let share = changed(&wet, &shot.dry());
    assert!((0.05..0.7).contains(&share), "{share}");
}

/// Water spread one particle deep is a bed of bumps, each a mirror for the sun
/// once over: a wet street in low light was covered in white specks.
#[test]
fn a_film_facing_a_low_sun_is_not_covered_in_specks() {
    let asset = parse_vfx(include_str!("../presets/water_pour.vfx")).unwrap();
    let Some(mut shot) = Shot::of(asset, UVec2::new(1280, 720), Vec3::new(3.4, 0.9, 2.2), Vec3::new(1.4, 0.0, 0.0)) else {
        return;
    };
    let world = shot.tank.app.world_mut();
    let effect = world.query_filtered::<Entity, With<crate::component::ParticlePlayback>>().single(world).unwrap();
    world.entity_mut(effect).insert(crate::scene::FlatGround);
    let sun = world.query_filtered::<Entity, With<DirectionalLight>>().single(world).unwrap();
    world.entity_mut(sun).insert(Transform::from_xyz(-3.0, 1.8, -2.0).looking_at(Vec3::ZERO, Vec3::Y));
    shot.settle();
    let wet = shot.picture("film");
    let white = |p: &[[u8; 4]]| p.iter().filter(|p| p[..3].iter().all(|c| *c > 245)).count() as f32 / p.len() as f32;
    let (specks, dry) = (white(&wet), white(&shot.dry()));
    println!("film: {specks} white, {dry} dry");
    assert!(specks < dry + 0.001, "{specks} of the picture is white, {dry} without the water");
}

/// Prints the GPU time of the surface at 1080p with the pool filling most of
/// the screen; asserts nothing, as `fluid_frame_times`.
#[test]
fn liquid_frame_times() {
    for count in [20_000, 100_000] {
        let Some(mut shot) = Shot::new(count, UVec2::new(1920, 1080), default()) else { return };
        shot.settle();
        shot.picture(&format!("large_{count}"));
        let stages = ["liquid_surface", "liquid_balls", "liquid_thickness", "liquid_smooth", "liquid_shade"];
        let mut ms = stages.map(|_| Vec::new());
        for _ in 0..60 {
            step(&mut shot.tank.app);
            for (stage, ms) in stages.iter().zip(&mut ms) {
                ms.extend(shot.stage_ms(stage));
            }
        }
        for (stage, ms) in stages.iter().zip(&mut ms) {
            ms.sort_by(f64::total_cmp);
            println!("{count} particles, {stage}: median {:.2?} ms of GPU a frame", ms.get(ms.len() / 2));
        }
    }
}

// ── Gas, which shares the camera and its surroundings ───────────────────

impl Shot {
    /// A gas in the same surroundings, `frames` after it began.
    fn gas(asset: VfxAsset, eye: Vec3, looking_at: Vec3, frames: usize) -> Option<Self> {
        let mut shot = Self::of(asset, UVec2::new(1280, 720), eye, looking_at)?;
        shot.tank.app.world_mut().entity_mut(shot.camera).insert(DepthPrepass);
        let begun = std::time::Instant::now();
        while shot.stage_ms("gas_draw").is_none() {
            assert!(begun.elapsed().as_secs() < 30, "the gas never drew: {}", shot.broken_pipelines());
            shot.tank.run(1);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        shot.tank.run(frames);
        Some(shot)
    }

    fn print_gas_times(&mut self, name: &str) {
        self.print_times(name, &["gas_solve", "gas_draw"]);
    }

    pub(super) fn print_times(&mut self, name: &str, stages: &[&str]) {
        for stage in stages {
            let mut ms = Vec::new();
            for _ in 0..60 {
                step(&mut self.tank.app);
                ms.extend(self.stage_ms(stage));
            }
            ms.sort_by(f64::total_cmp);
            println!("{name}, {stage}: median {:.2?} ms of GPU a frame", ms.get(ms.len() / 2));
        }
    }
}

#[test]
fn a_gas_fire_glows() {
    let asset = parse_vfx(include_str!("../presets/gas_fire.vfx")).unwrap();
    let Some(mut shot) = Shot::gas(asset, Vec3::new(0.0, 1.4, 5.0), Vec3::new(0.0, 1.3, 0.0), 240) else { return };
    shot.picture("gas_fire_early");
    shot.tank.run(45);
    let lit = shot.picture("gas_fire");
    shot.print_gas_times("fire");
    let warm = |p: &[u8; 4]| p[0] > 200 && p[2] < 150 && p[0] > p[2] + 70;
    // Pixel by pixel: the posts are as red, and a fire that hides one would
    // have its own share cut by what it hid.
    let fire = lit.iter().zip(&shot.dry()).filter(|(lit, dry)| warm(lit) && !warm(dry)).count() as f32 / lit.len() as f32;
    println!("fire coloured: {fire} of the picture");
    assert!((0.005..0.4).contains(&fire), "the flames show: {fire}");
}

/// Bevy draws the atmosphere over everything without depth, which a flame is.
#[test]
fn the_sky_stays_behind_a_gas_flame() {
    use bevy::light::Atmosphere;
    use bevy::pbr::AtmosphereSettings;
    let asset = parse_vfx(include_str!("../presets/gas_fire.vfx")).unwrap();
    // From low down, so that there is nothing but sky behind the flames.
    let Some(mut shot) = Shot::gas(asset, Vec3::new(0.0, 0.3, 4.0), Vec3::new(0.0, 1.9, 0.0), 60) else { return };
    let world = shot.tank.app.world_mut();
    let medium = world.resource_mut::<Assets<bevy::light::atmosphere::ScatteringMedium>>().add(bevy::light::atmosphere::ScatteringMedium::default());
    world.spawn(Atmosphere::earth(medium));
    world.entity_mut(shot.camera).insert(AtmosphereSettings::default());
    // The sky changes the camera's pipelines, which compile in the background:
    // ninety frames went by before the flame's had, on a machine new to it.
    let begun = std::time::Instant::now();
    while begun.elapsed().as_secs() < 4 {
        shot.tank.run(1);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let lit = shot.picture("gas_fire_sky");
    let share = changed(&lit, &shot.dry());
    println!("against the sky, the fire covers {:.1}% of the picture", share * 100.0);
    assert!(share > 0.02, "{share}");
}

#[test]
fn gas_smoke_is_seen_and_shaded() {
    let asset = parse_vfx(include_str!("../presets/gas_smoke.vfx")).unwrap();
    let Some(mut shot) = Shot::gas(asset, Vec3::new(0.0, 2.5, 9.0), Vec3::new(0.0, 3.2, 0.0), 420) else { return };
    let smoke = shot.picture("gas_smoke");
    shot.print_gas_times("smoke");
    let share = changed(&smoke, &shot.dry());
    println!("the smoke covers {:.1}% of the picture", share * 100.0);
    assert!((0.03..0.6).contains(&share), "{share}");
}

/// Smoke takes the sun's shadows from what stands around it.
#[test]
fn a_roof_darkens_the_smoke_under_it() {
    let asset = parse_vfx(include_str!("../presets/gas_smoke.vfx")).unwrap();
    let Some(mut shot) = Shot::gas(asset, Vec3::new(0.0, 2.5, 9.0), Vec3::new(0.0, 3.2, 0.0), 300) else { return };
    let sunny = shot.picture("gas_smoke_sun");
    // Between the smoke and the sun, and above what the camera sees.
    let world = shot.tank.app.world_mut();
    let mesh = world.resource_mut::<Assets<Mesh>>().add(Cuboid::new(16.0, 0.2, 16.0));
    let material = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::from(Color::BLACK));
    world.spawn((Mesh3d(mesh), MeshMaterial3d(material), Transform::from_xyz(5.0, 13.0, 2.5)));
    shot.tank.run(5);
    let shaded = shot.picture("gas_smoke_roof");
    let dry = shot.dry();
    let light = |p: &[[u8; 4]]| {
        let on_smoke = p.iter().zip(&dry).filter(|(a, b)| (0..3).any(|i| a[i].abs_diff(b[i]) > 24));
        let (n, sum) = on_smoke.fold((0u32, 0u64), |(n, s), (a, _)| (n + 1, s + u64::from(a[1])));
        sum as f32 / n.max(1) as f32
    };
    println!("the smoke's brightness: {:.1} in the sun, {:.1} under a roof", light(&sunny), light(&shaded));
    assert!(light(&shaded) < light(&sunny) * 0.9);
}

#[test]
fn a_sphere_through_a_gas_fire() {
    let asset = parse_vfx(include_str!("../presets/gas_fire.vfx")).unwrap();
    let Some(mut shot) = Shot::gas(asset, Vec3::new(0.0, 1.4, 5.0), Vec3::new(0.0, 1.3, 0.0), 240) else { return };
    let whole = shot.picture("gas_pusher_before");
    let world = shot.tank.app.world_mut();
    let mesh = world.resource_mut::<Assets<Mesh>>().add(Sphere::new(0.4));
    let material = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::from(Color::srgb(0.6, 0.6, 0.6)));
    let ball = world
        .spawn((Mesh3d(mesh), MeshMaterial3d(material), crate::component::ParticlePusher { radius: 0.45, ..default() }, Transform::from_xyz(-2.0, 0.8, 0.0)))
        .id();
    let mut middle = Vec::new();
    for i in 0..=40 {
        shot.tank.app.world_mut().entity_mut(ball).insert(Transform::from_xyz(-2.0 + i as f32 * 0.07, 0.8, 0.0));
        shot.tank.run(1);
        if i == 30 {
            middle = shot.picture("gas_pusher_middle");
        }
    }
    shot.picture("gas_pusher_after");
    assert!(changed(&whole, &middle) > 0.01);
}
