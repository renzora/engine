//! My Plugin: a full-screen effect, run by the shader in `effect.wesl`.
//!
//! Add the "My Plugin" component to the World Environment, or to one camera.
//! An effect that is only a shader does not need a plugin: a `.wesl` file dropped
//! on a Post Process component does the same. A plugin is for one that also needs
//! code, such as values worked out from the scene each frame.

use std::sync::OnceLock;

use bevy::core_pipeline::fullscreen_material::{FullscreenMaterial, FullscreenMaterialPlugin};
use bevy::prelude::*;
use bevy::render::extract_component::ExtractComponent;
use bevy::render::render_resource::ShaderType;
use bevy::render::RenderApp;
use bevy::shader::ShaderRef;
use renzora::serde::{Deserialize, Serialize};
use renzora::EffectRouting;

/// What you set in the Inspector. It is saved with the scene.
#[derive(Component, Clone, Debug, Reflect, Serialize, Deserialize)]
#[serde(crate = "renzora::serde")]
#[reflect(Component, Default, Serialize, Deserialize)]
pub struct EffectSettings {
    pub enabled: bool,
    pub strength: f32,
}

impl Default for EffectSettings {
    fn default() -> Self {
        Self { enabled: true, strength: 0.5 }
    }
}

/// What the shader gets, on each camera the effect applies to. The fields have to
/// match `Settings` in `effect.wesl`.
#[derive(Component, ExtractComponent, ShaderType, Clone, Copy, Default)]
#[extract_app(RenderApp)]
struct Effect {
    strength: f32,
    time: f32,
}

/// The compiled-in shader, so the plugin does not depend on a file in the project.
static SHADER: OnceLock<Handle<Shader>> = OnceLock::new();

impl FullscreenMaterial for Effect {
    fn fragment_shader() -> ShaderRef {
        SHADER.get().cloned().map_or(ShaderRef::Default, ShaderRef::Handle)
    }
}

/// Puts the settings on the cameras they apply to: the camera they are on, or
/// every camera for those on the World Environment. `EffectRouting` knows which.
fn apply(
    mut commands: Commands,
    settings: Query<&EffectSettings>,
    routing: Res<EffectRouting>,
    time: Res<Time>,
) {
    for (camera, sources) in routing.iter() {
        let Ok(mut camera) = commands.get_entity(*camera) else { continue };
        match sources.iter().find_map(|source| settings.get(*source).ok()) {
            Some(s) if s.enabled => {
                camera.insert(Effect { strength: s.strength, time: time.elapsed_secs_wrapped() });
            }
            _ => {
                camera.remove::<Effect>();
            }
        }
    }
}

#[derive(Default)]
pub struct MyPlugin;

impl Plugin for MyPlugin {
    fn build(&self, app: &mut App) {
        let shader = renzora::shader_source::shader(include_str!("effect.wesl"), "my_plugin/effect.wesl");
        let handle = app.world_mut().resource_mut::<Assets<Shader>>().add(shader);
        let _ = SHADER.set(handle);

        app.register_type::<EffectSettings>()
            .add_plugins(FullscreenMaterialPlugin::<Effect>::default())
            .add_systems(Update, apply);
    }
}

renzora::plugin!(MyPlugin, Runtime);
