use bevy::core_pipeline::prepass::DepthPrepass;
use bevy::pbr::decal::{ForwardDecal, ForwardDecalMaterial, ForwardDecalMaterialExt};
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// Wrapper settings for a forward decal entity.
#[derive(Component, Clone, Debug, Reflect, Serialize, Deserialize)]
#[reflect(Component, Serialize, Deserialize)]
pub struct DecalSettings {
    pub base_color: Color,
    pub depth_fade_factor: f32,
    pub enabled: bool,
}

impl Default for DecalSettings {
    fn default() -> Self {
        Self {
            base_color: Color::WHITE,
            depth_fade_factor: 8.0,
            enabled: true,
        }
    }
}

/// Marker to track whether we've already created the decal components.
///
/// `pub` for the editor companion crate, whose inspector "remove" action strips
/// it alongside the settings.
#[derive(Component)]
pub struct DecalMaterialHandle(Handle<ForwardDecalMaterial<StandardMaterial>>);

fn sync_decals(
    mut commands: Commands,
    query: Query<(Entity, &DecalSettings), Changed<DecalSettings>>,
    handles: Query<&DecalMaterialHandle>,
    mut materials: ResMut<Assets<ForwardDecalMaterial<StandardMaterial>>>,
) {
    for (entity, settings) in &query {
        if settings.enabled {
            if let Ok(handle) = handles.get(entity) {
                // Update existing material
                if let Some(mut mat) = materials.get_mut(&handle.0) {
                    mat.base.base_color = settings.base_color;
                    mat.extension.depth_fade_factor = settings.depth_fade_factor;
                }
            } else {
                // Create new material and insert decal components
                let mat_handle = materials.add(ForwardDecalMaterial {
                    base: StandardMaterial {
                        base_color: settings.base_color,
                        alpha_mode: AlphaMode::Blend,
                        ..default()
                    },
                    extension: ForwardDecalMaterialExt {
                        depth_fade_factor: settings.depth_fade_factor,
                    },
                });
                commands.entity(entity).insert((
                    ForwardDecal,
                    MeshMaterial3d(mat_handle.clone()),
                    DecalMaterialHandle(mat_handle),
                ));
            }
        } else {
            // Remove decal components but keep settings
            commands.entity(entity).remove::<(
                ForwardDecal,
                MeshMaterial3d<ForwardDecalMaterial<StandardMaterial>>,
                DecalMaterialHandle,
            )>();
        }
    }
}

fn cleanup_decals(mut commands: Commands, mut removed: RemovedComponents<DecalSettings>) {
    for entity in removed.read() {
        if let Ok(mut ec) = commands.get_entity(entity) {
            ec.remove::<(
                ForwardDecal,
                MeshMaterial3d<ForwardDecalMaterial<StandardMaterial>>,
                DecalMaterialHandle,
            )>();
        }
    }
}

/// Ensures all routed camera targets have DepthPrepass (required for forward decals).
fn ensure_depth_prepass(
    mut commands: Commands,
    cameras: Query<Entity, (With<Camera3d>, Without<DepthPrepass>)>,
    decals: Query<(), With<DecalSettings>>,
    routing: Res<renzora_scene_api::EffectRouting>,
) {
    if decals.is_empty() {
        return;
    }
    if routing.routes.is_empty() {
        for cam in &cameras {
            commands.entity(cam).try_insert(DepthPrepass);
        }
    } else {
        for (target, _) in routing.iter() {
            commands.entity(*target).insert(DepthPrepass);
        }
    }
}

#[derive(Default)]
pub struct DecalPlugin;

impl Plugin for DecalPlugin {
    fn build(&self, app: &mut App) {
        info!("[runtime] DecalPlugin");
        app.register_type::<DecalSettings>();
        // All three have work only while a decal exists, or (cleanup) on a
        // removal its gate sees the same frame, so its reader never falls behind.
        app.add_systems(
            Update,
            (
                (sync_decals, ensure_depth_prepass).run_if(any_with_component::<DecalSettings>),
                cleanup_decals.run_if(any_component_removed::<DecalSettings>),
            ),
        );
    }
}
