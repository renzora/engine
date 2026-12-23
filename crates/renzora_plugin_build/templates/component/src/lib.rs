//! My Plugin: a component you add to an entity in the Inspector, and the system
//! that acts on every entity that has it.

use bevy::prelude::*;
use renzora::serde::{Deserialize, Serialize};

/// Turns an entity around its vertical axis.
///
/// `Reflect` and the `serde` derives are what save it with the scene. A field
/// you add later needs `#[reflect(default)]`, or scenes saved before it existed
/// stop loading.
#[derive(Component, Clone, Debug, Reflect, Serialize, Deserialize)]
#[serde(crate = "renzora::serde")]
#[reflect(Component, Default, Serialize, Deserialize)]
pub struct Spin {
    /// Degrees per second.
    pub speed: f32,
}

impl Default for Spin {
    fn default() -> Self {
        Self { speed: 90.0 }
    }
}

fn spin(time: Res<Time>, mut spinning: Query<(&mut Transform, &Spin)>) {
    for (mut transform, spin) in &mut spinning {
        transform.rotate_y(spin.speed.to_radians() * time.delta_secs());
    }
}

#[derive(Default)]
pub struct MyPlugin;

impl Plugin for MyPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<Spin>()
            // Only while the game runs, so the entity holds still for editing.
            .add_systems(Update, spin.run_if(renzora::game_running));
    }
}

renzora::plugin!(MyPlugin, Runtime);
