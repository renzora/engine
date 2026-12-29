//! Runtime registration for the graph material.
//!
//! The actual asset type lives in `surface_ext.rs` as
//! `GraphMaterial = ExtendedMaterial<StandardMaterial, SurfaceGraphExt>`.
//! This module only owns the plugin that registers it and the fallback-texture
//! resource used for unused texture slots.

use bevy::pbr::{DefaultOpaqueRendererMethod, MaterialPlugin as BevyMaterialPlugin};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

pub use super::surface_ext::{new_graph_material, GraphMaterial};
use super::surface_ext::{DEFAULT_EXT_FRAG_SRC, SURFACE_GRAPH_EXT_DEFAULT_FRAG};

// ── Fallback texture resource ───────────────────────────────────────────────

/// 1x1 white image handle, always valid. Points at every texture slot on a
/// graph material that the user hasn't bound explicitly — so the pipeline
/// layout is always complete even when a material only uses, say, texture_0.
#[derive(Resource, Clone)]
pub struct FallbackTexture(pub Handle<Image>);

// ── Shader state (kept for API compatibility with the resolver) ─────────────

/// Tracks the last compiled WGSL's hash per shader handle. Used to avoid
/// redundant `Shader::from_wgsl` allocations when nothing changed.
#[derive(Resource, Default)]
pub struct GraphMaterialShaderState {
    pub last_wgsl_hash: Option<u64>,
}

// ── Plugin ──────────────────────────────────────────────────────────────────

pub struct GraphMaterialPlugin;

impl Plugin for GraphMaterialPlugin {
    fn build(&self, app: &mut App) {
        info!(
            "[runtime] GraphMaterialPlugin (ExtendedMaterial<StandardMaterial, SurfaceGraphExt>)"
        );

        // Create the fallback image up-front so it's available before any
        // material is created. 1x1 white is benign in a multiply chain and
        // makes alpha=1.0 fill naturally.
        let fallback_image = Image::new(
            Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            vec![255, 255, 255, 255],
            TextureFormat::Rgba8UnormSrgb,
            default(),
        );
        let fallback_handle = app
            .world_mut()
            .resource_mut::<Assets<Image>>()
            .add(fallback_image);
        app.insert_resource(FallbackTexture(fallback_handle));

        app.add_plugins(BevyMaterialPlugin::<GraphMaterial>::default())
            .init_resource::<GraphMaterialShaderState>()
            .add_systems(PostStartup, setup_default_shader)
            // Acts only on a change to the default render method.
            .add_systems(
                PostUpdate,
                follow_render_method.run_if(resource_exists_and_changed::<DefaultOpaqueRendererMethod>),
            );
    }
}

/// Re-prepare every node-graph material when the default render method
/// changes.
///
/// Bevy settles a material's forward or deferred choice once, when it is first
/// prepared, and never looks at the default again. Turning Solari on flips the
/// default to deferred, but every graph material already on screen stayed
/// forward: out of the G-buffer Solari lights from, so it lost its colour and
/// all its bounced light until the scene was loaded again. Solari refreshes
/// `StandardMaterial`s itself; it cannot see this type.
fn follow_render_method(
    method: Res<DefaultOpaqueRendererMethod>,
    mut materials: ResMut<Assets<GraphMaterial>>,
) {
    if !method.is_added() {
        for _ in materials.iter_mut() {}
    }
}

/// Register the default extension-hook fragment shader at its well-known handle.
/// Materials that haven't been compiled yet fall back to this, which just runs
/// StandardMaterial unchanged.
fn setup_default_shader(mut shaders: ResMut<Assets<Shader>>) {
    let shader = renzora_shader_api::shader_source::shader(DEFAULT_EXT_FRAG_SRC, "graph_material/default_ext.wesl");
    let _ = shaders.insert(&SURFACE_GRAPH_EXT_DEFAULT_FRAG, shader);
}
