//! `screen_shake { intensity, duration }`: shake the game's camera.
//!
//! The action was in the scripting vocabulary (`ScriptCommand::ScreenShake`
//! turns into it) long before anything answered it, so every script that sent
//! it ran without error and shook nothing.
//!
//! # Why the offset is taken off again every frame
//!
//! The obvious version adds a jitter to the camera's `Transform` and leaves it
//! there. That breaks the moment anything else drives the camera: a follow or
//! orbit script reads the camera, adds its own motion and writes it back, so
//! the jitter is fed into the next frame's starting point and the camera walks
//! off along the noise. A camera nothing drives keeps the last frame's jitter
//! as a permanent offset once the shake ends.
//!
//! So the shake is a pair: [`remove_shake`] in `PreUpdate` takes off exactly
//! what was added, and [`apply_shake`] in `PostUpdate`, before transforms
//! propagate, adds this frame's. Everything in between, every script included,
//! sees the steady camera, and the picture is shaken anyway.
//!
//! # Which cameras
//!
//! The scene's own active cameras: those with `SceneCamera` or `Camera2d`, and
//! never the editor's. A shake sent while simulating in the editor therefore
//! moves nothing the user is looking through, and cannot nudge the editor
//! camera's orbit state.

use bevy::prelude::*;
use renzora_scene_api::{EditorCamera, EditorCamera2d, SceneCamera};
use renzora_scripting_api::{ScriptAction, ScriptActionValue};

/// Metres of travel at intensity 1, on each of the camera's own X and Y.
///
/// Scripts pass intensities around 0.1 to 0.6, the range the shipped examples
/// use, so a hard landing moves the view by about 15 cm.
const TRAVEL_PER_INTENSITY: f32 = 0.25;
/// Degrees of roll at intensity 1. A little roll reads as impact far more than
/// travel alone, which on its own looks like the camera sliding.
const ROLL_PER_INTENSITY: f32 = 2.5;

/// The shake in progress. One for the whole game, because a screen shake is a
/// property of what the player sees, not of the camera entity that happens to
/// show it.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq)]
pub struct ScreenShake {
    /// Strength when the shake started.
    pub intensity: f32,
    /// Seconds the shake lasts in total.
    pub duration: f32,
    /// Seconds left.
    pub remaining: f32,
}

impl ScreenShake {
    /// Strength right now: falls off with the square of the time left, so a
    /// shake hits at full strength and settles rather than stopping dead.
    pub fn strength(&self) -> f32 {
        if self.remaining <= 0.0 || self.duration <= 0.0 {
            return 0.0;
        }
        let left = (self.remaining / self.duration).clamp(0.0, 1.0);
        self.intensity * left * left
    }

    /// Start a shake, or keep the one running if it is stronger now.
    ///
    /// Without the comparison, a weak shake sent every frame (rain, an engine
    /// rumble) would cut a big impact short the frame after it landed.
    pub fn start(&mut self, intensity: f32, duration: f32) {
        let incoming = ScreenShake { intensity, duration, remaining: duration };
        if incoming.strength() >= self.strength() {
            *self = incoming;
        }
    }
}

/// What [`apply_shake`] last added to a camera, so [`remove_shake`] can take
/// exactly that off again.
#[derive(Component, Default, Debug, Clone, Copy)]
pub struct AppliedShake {
    translation: Vec3,
    rotation: Quat,
}

/// Observer: `screen_shake { intensity, duration }`.
pub fn handle_screen_shake(trigger: On<ScriptAction>, mut shake: ResMut<ScreenShake>) {
    let action = trigger.event();
    if action.name != "screen_shake" {
        return;
    }
    let number = |key: &str| match action.args.get(key) {
        Some(ScriptActionValue::Float(v)) => Some(*v),
        Some(ScriptActionValue::Int(v)) => Some(*v as f32),
        _ => None,
    };
    let intensity = number("intensity").unwrap_or(0.3).max(0.0);
    let duration = number("duration").unwrap_or(0.3).max(0.0);
    if intensity > 0.0 && duration > 0.0 {
        shake.start(intensity, duration);
    }
}

/// Take last frame's shake off every camera that carries one.
pub fn remove_shake(mut commands: Commands, mut cameras: Query<(Entity, &mut Transform, &AppliedShake)>) {
    for (entity, mut transform, applied) in &mut cameras {
        transform.translation -= applied.translation;
        transform.rotation = applied.rotation.inverse() * transform.rotation;
        commands.entity(entity).remove::<AppliedShake>();
    }
}

/// Count the shake down and put this frame's offset on the scene cameras.
#[allow(clippy::type_complexity)]
pub fn apply_shake(
    mut commands: Commands,
    time: Res<Time>,
    mut shake: ResMut<ScreenShake>,
    mut cameras: Query<
        (Entity, &Camera, &mut Transform),
        (Or<(With<SceneCamera>, With<Camera2d>)>, Without<EditorCamera>, Without<EditorCamera2d>),
    >,
) {
    let strength = shake.strength();
    shake.remaining = (shake.remaining - time.delta_secs()).max(0.0);
    if strength <= 0.0 {
        return;
    }
    let offset = jitter(time.elapsed_secs());
    for (entity, camera, mut transform) in &mut cameras {
        if !camera.is_active {
            continue;
        }
        // In the camera's own frame, so the view moves across the screen
        // whichever way the camera faces.
        let translation = transform.rotation * Vec3::new(offset.x, offset.y, 0.0) * (strength * TRAVEL_PER_INTENSITY);
        let rotation = Quat::from_rotation_z((offset.z * strength * ROLL_PER_INTENSITY).to_radians());
        transform.translation += translation;
        transform.rotation = rotation * transform.rotation;
        commands.entity(entity).insert(AppliedShake { translation, rotation });
    }
}

/// Smooth noise in -1..1 on three axes, from time alone.
///
/// Sums of sines at unrelated frequencies rather than a random number each
/// frame: per-frame randomness looks like the image is vibrating at the frame
/// rate, which changes with the machine, where this shakes at the same speed
/// everywhere. No random-number dependency is needed either.
fn jitter(t: f32) -> Vec3 {
    let wave = |a: f32, b: f32, phase: f32| ((t * a + phase).sin() * 0.6 + (t * b + phase * 1.7).sin() * 0.4).clamp(-1.0, 1.0);
    Vec3::new(wave(47.0, 73.0, 0.0), wave(53.0, 89.0, 1.3), wave(41.0, 67.0, 2.9))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shake_fades_to_nothing() {
        let mut shake = ScreenShake::default();
        shake.start(0.5, 1.0);
        assert_eq!(shake.strength(), 0.5);
        shake.remaining = 0.5;
        assert!((shake.strength() - 0.125).abs() < 1e-6);
        shake.remaining = 0.0;
        assert_eq!(shake.strength(), 0.0);
    }

    /// A weak shake sent every frame must not cut a stronger one short.
    #[test]
    fn a_weaker_shake_does_not_replace_a_stronger_one() {
        let mut shake = ScreenShake::default();
        shake.start(0.6, 0.5);
        shake.start(0.1, 2.0);
        assert_eq!(shake.intensity, 0.6);
        shake.remaining = 0.05;
        shake.start(0.1, 2.0);
        assert_eq!(shake.intensity, 0.1, "once the big one has nearly faded, the new one takes over");
    }

    /// The camera is back exactly where it was once the offset is removed, so
    /// a camera nothing drives does not drift, and a follow script reads the
    /// steady pose.
    #[test]
    fn removing_the_shake_restores_the_camera_exactly() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<ScreenShake>()
            .add_systems(PreUpdate, remove_shake)
            .add_systems(PostUpdate, apply_shake);
        let start = Transform::from_xyz(1.0, 2.0, 3.0).looking_at(Vec3::ZERO, Vec3::Y);
        let camera = app.world_mut().spawn((Camera::default(), SceneCamera, start)).id();
        app.world_mut().resource_mut::<ScreenShake>().start(1.0, 10.0);

        for _ in 0..5 {
            app.update();
        }
        assert!(app.world().get::<AppliedShake>(camera).is_some(), "the shake is on during the frame");

        app.world_mut().resource_mut::<ScreenShake>().remaining = 0.0;
        app.update();
        let now = app.world().get::<Transform>(camera).unwrap();
        assert!(now.translation.distance(start.translation) < 1e-4, "{:?}", now.translation);
        // Not `angle_between`: it goes through an arc cosine, which turns the
        // last bit of rounding into 7e-4 radians, so a check against less than
        // that passed or failed with the clock.
        assert!(now.rotation.abs_diff_eq(start.rotation, 1e-5), "{:?}", now.rotation);
    }

    #[test]
    fn the_editor_camera_never_shakes() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<ScreenShake>()
            .add_systems(PostUpdate, apply_shake);
        let editor = app.world_mut().spawn((Camera::default(), SceneCamera, EditorCamera, Transform::default())).id();
        app.world_mut().resource_mut::<ScreenShake>().start(1.0, 10.0);
        app.update();
        app.update();
        assert_eq!(*app.world().get::<Transform>(editor).unwrap(), Transform::default());
    }
}
