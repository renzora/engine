//! A gas in the mirrors of a camera Solari lights. Needs a GPU that can ray
//! trace (`RENZORA_GPU_TESTS=1`).

use bevy::asset::RenderAssetUsages;
use bevy::camera::{CameraMainTextureUsages, RenderTarget};
use bevy::prelude::*;
use bevy::render::render_resource::{TextureFormat, TextureUsages};
use bevy::solari::prelude::{RaytracingMesh3d, SolariLighting, SolariPlugins};
use renzora_render_api::ReflectsParticles;

use super::fluid_tests::Tank;
use super::gas_tests::preset;
use super::liquid_tests::Shot;
use crate::asset::{LightMode, VfxAsset};

/// A mesh as Solari wants it: with tangents, and 32-bit indices.
fn traced(world: &mut World, mut mesh: Mesh, material: StandardMaterial, at: Transform) -> Entity {
    mesh.asset_usage = RenderAssetUsages::default();
    mesh.generate_tangents().expect("it has UVs");
    if let Some(bevy::mesh::Indices::U16(narrow)) = mesh.indices() {
        let wide = narrow.iter().map(|&i| u32::from(i)).collect();
        mesh.insert_indices(bevy::mesh::Indices::U32(wide));
    }
    let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
    let material = world.resource_mut::<Assets<StandardMaterial>>().add(material);
    world.spawn((Mesh3d(mesh.clone()), RaytracingMesh3d(mesh), MeshMaterial3d(material), at)).id()
}

fn chrome(roughness: f32) -> StandardMaterial {
    StandardMaterial { base_color: Color::srgb(0.9, 0.9, 0.92), metallic: 1.0, perceptual_roughness: roughness, ..default() }
}

/// Where the chrome wall's face is, on the z axis.
pub(super) const MIRROR_FACE: f32 = -2.95;
/// Where the camera stands, and what it looks at.
pub(super) const EYE: Vec3 = Vec3::new(-0.6, 1.4, 1.5);
pub(super) const LOOKS_AT: Vec3 = Vec3::new(0.0, 1.2, -3.0);

/// A room seen from its middle: a chrome wall and a chrome ball ahead, and the
/// effect behind the camera, so that all of it in the picture is a reflection.
pub(super) struct Room {
    pub shot: Shot,
    pub wall: Entity,
    pub ball: Entity,
    /// Out of the way until it is wanted.
    pub screen: Entity,
}

impl Room {
    pub(super) fn new(effect: VfxAsset) -> Option<Self> {
        let app = renzora_test_harness::gpu_app_with_features(SolariPlugins::required_wgpu_features(), |app| {
            app.add_plugins((SolariPlugins, crate::ParticlesPlugin, bevy::render::diagnostic::RenderDiagnosticsPlugin));
        })?;
        let mut tank = Tank::with(app, effect);
        tank.place(Transform::from_xyz(0.0, 0.0, 4.0));

        let world = tank.app.world_mut();
        let mut image = Image::new_target_texture(1280, 720, TextureFormat::Rgba8UnormSrgb, None);
        image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
        let target = world.resource_mut::<Assets<Image>>().add(image);
        let grey = || StandardMaterial { base_color: Color::srgb(0.5, 0.5, 0.5), perceptual_roughness: 0.9, ..default() };
        traced(world, Cuboid::new(16.0, 0.1, 16.0).into(), grey(), Transform::from_xyz(0.0, -0.06, 0.0));
        let middle = Transform::from_xyz(0.0, 1.5, MIRROR_FACE - 0.05);
        let wall = traced(world, Cuboid::new(5.0, 3.0, 0.1).into(), chrome(0.05), middle);
        let ball = traced(world, Sphere::new(0.5).mesh().uv(64, 32), chrome(0.05), Transform::from_xyz(1.3, 0.5, -1.2));
        let screen = traced(world, Cuboid::new(9.0, 6.0, 0.1).into(), grey(), Transform::from_xyz(0.0, -20.0, 0.0));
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
                CameraMainTextureUsages::default().with(TextureUsages::STORAGE_BINDING),
                SolariLighting::default(),
                ReflectsParticles,
                Transform::from_translation(EYE).looking_at(LOOKS_AT, Vec3::Y),
            ))
            .id();
        Some(Self { shot: Shot { tank, target, camera }, wall, ball, screen })
    }

    /// Run until `stage` has been timed, which is once its pipelines are there.
    pub(super) fn wait_for(&mut self, stage: &str) {
        let begun = std::time::Instant::now();
        while self.shot.stage_ms(stage).is_none() {
            assert!(begun.elapsed().as_secs() < 60, "{stage} never drew: {}", self.shot.broken_pipelines());
            self.shot.tank.run(1);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    pub(super) fn finish_wall(&mut self, roughness: f32) {
        let world = self.shot.tank.app.world_mut();
        let id = world.get::<MeshMaterial3d<StandardMaterial>>(self.wall).unwrap().0.clone();
        *world.resource_mut::<Assets<StandardMaterial>>().get_mut(&id).unwrap() = chrome(roughness);
        self.shot.tank.run(60);
    }

    pub(super) fn put(&mut self, what: Entity, at: Vec3) {
        self.shot.tank.app.world_mut().get_mut::<Transform>(what).unwrap().translation = at;
    }

    /// Switch the reflections as `SolariGi::particle_reflections` does it.
    pub(super) fn reflecting(&mut self, on: bool) {
        let mut camera = self.shot.tank.app.world_mut().entity_mut(self.shot.camera);
        if on {
            camera.insert(ReflectsParticles);
        } else {
            camera.remove::<ReflectsParticles>();
        }
        self.shot.tank.run(30);
    }
}

/// How much of the picture is the colour of fire.
fn warm(picture: &[[u8; 4]]) -> f32 {
    picture.iter().filter(|p| p[0] > 150 && p[0] > p[2].saturating_add(50)).count() as f32 / picture.len() as f32
}

#[test]
fn a_mirror_shows_the_fire_behind_the_camera() {
    let mut fire = preset("Gas Fire");
    // Solari draws the highlight of the fire's own light itself, in the same
    // colour as the flames.
    for e in &mut fire.emitters {
        e.light.mode = LightMode::Off;
    }
    let Some(mut room) = Room::new(fire) else { return };
    room.wait_for("gas_reflect");
    room.shot.tank.run(240);
    let clear = warm(&room.shot.picture("gas_reflect"));
    room.shot.print_times("reflection", &["gas_solve", "gas_reflect"]);

    room.reflecting(false);
    let off = warm(&room.shot.picture("gas_reflect_off"));
    assert!(off < 0.1 * clear, "switched off, no fire: {off} against {clear}");
    room.reflecting(true);

    room.finish_wall(0.2);
    let satin = warm(&room.shot.picture("gas_reflect_satin"));
    room.finish_wall(0.9);
    let dull = warm(&room.shot.picture("gas_reflect_dull"));
    room.shot.print_times("dull wall", &["gas_reflect"]);
    room.finish_wall(0.05);

    // Between the fire and everything the camera sees, itself out of sight.
    room.put(room.screen, Vec3::new(0.0, 3.0, 2.2));
    room.shot.tank.run(60);
    let blocked = warm(&room.shot.picture("gas_reflect_blocked"));

    println!("fire coloured: {clear} in the mirror, {satin} satin, {dull} dull, {blocked} behind a screen");
    assert!(clear > 0.003, "the mirror shows the fire: {clear}");
    assert!(satin > 0.002, "and one not quite polished does: {satin}");
    assert!(dull < 0.25 * clear, "only the ball does beside a dull wall: {dull} against {clear}");
    assert!(blocked < 0.1 * clear, "and not through a wall: {blocked} against {clear}");
}
