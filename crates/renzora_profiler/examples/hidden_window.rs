//! Does a hidden window still render at full speed, and can it be
//! screenshotted? The question a headless bench depends on: the bench runs
//! the editor with its window hidden, and a driver that throttles or skips an
//! invisible window would make every number it reports wrong.
//!
//! `cargo run --profile dist -p renzora_profiler --example hidden_window -- hidden`
//! `cargo run --profile dist -p renzora_profiler --example hidden_window -- visible`
//!
//! Renders a lit, spinning cube with vsync off for five seconds, prints the
//! frame rate, and saves a screenshot of the window to
//! `target/hidden_window_<mode>.png`.

use std::time::{Duration, Instant};

use bevy::prelude::*;
use bevy::render::view::screenshot::{save_to_disk, Screenshot};
use bevy::window::{PresentMode, WindowResolution};

const MEASURE: Duration = Duration::from_secs(5);
const WARMUP: Duration = Duration::from_secs(1);

#[derive(Resource)]
struct Run {
    mode: String,
    started: Instant,
    frames: u32,
    shot: bool,
}

#[derive(Component)]
struct Spin;

fn main() {
    let mode = std::env::args().nth(1).unwrap_or_else(|| "hidden".into());
    // `offscreen`: an ordinary visible window placed beyond every monitor and
    // kept out of the taskbar, so the compositor treats it as shown.
    let offscreen = mode == "offscreen";
    let visible = mode == "visible" || offscreen;

    // A window that never renders never reaches the exit below; say so
    // instead of hanging.
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(20));
        eprintln!("RESULT: no exit after 20 s, so the app stopped updating");
        std::process::exit(2);
    });

    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: format!("hidden_window ({mode})"),
                visible,
                present_mode: PresentMode::AutoNoVsync,
                resolution: WindowResolution::new(1280, 720),
                position: if offscreen {
                    bevy::window::WindowPosition::At(IVec2::new(-20_000, -20_000))
                } else {
                    bevy::window::WindowPosition::Automatic
                },
                skip_taskbar: offscreen,
                ..default()
            }),
            ..default()
        }))
        .insert_resource(Run { mode, started: Instant::now(), frames: 0, shot: false })
        .add_systems(Startup, setup)
        .add_systems(Update, (spin, measure))
        .run();
}

fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    commands.spawn((
        Camera3d::default(),
        Transform::from_xyz(2.5, 2.0, 3.5).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    commands.spawn((
        DirectionalLight { illuminance: 8000.0, ..default() },
        Transform::from_xyz(3.0, 6.0, 2.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    commands.spawn((
        Mesh3d(meshes.add(Cuboid::default())),
        MeshMaterial3d(materials.add(Color::srgb(0.9, 0.45, 0.2))),
        Spin,
    ));
}

fn spin(time: Res<Time>, mut q: Query<&mut Transform, With<Spin>>) {
    for mut t in &mut q {
        t.rotate_y(time.delta_secs());
    }
}

fn measure(mut run: ResMut<Run>, mut commands: Commands, mut exit: MessageWriter<AppExit>) {
    let elapsed = run.started.elapsed();
    if elapsed < WARMUP {
        return;
    }
    run.frames += 1;
    if elapsed >= WARMUP + MEASURE && !run.shot {
        run.shot = true;
        let secs = (elapsed - WARMUP).as_secs_f64();
        println!(
            "RESULT: {} window: {} frames in {secs:.2} s = {:.0} fps",
            run.mode,
            run.frames,
            run.frames as f64 / secs
        );
        let path = format!("target/hidden_window_{}.png", run.mode);
        println!("RESULT: screenshot requested to {path}");
        commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path));
    }
    // A few frames for the screenshot to be read back and written.
    if run.shot && elapsed >= WARMUP + MEASURE + Duration::from_millis(1500) {
        exit.write(AppExit::Success);
    }
}
