//! Turn each [`Shape2d`] into the mesh and material that draw it.

use bevy::image::{ImageLoaderSettings, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::sprite_render::MeshMaterial2d;
use renzora_project_api::{CurrentProject, TextureFilter};
use renzora_scene_api::{PickBounds2d, PickOutline2d};

use crate::material::{ShapeMaterial, ShapeOutline, ShapeParams};
use crate::mesh::shape_mesh;
use crate::{Shape2d, ShapeBuildSet, ShapeClip, ShapeTexture};

/// The mesh and material this entity's shape owns.
///
/// Held here rather than read back from `Mesh2d` because a duplicated entity
/// can arrive carrying the original's `Mesh2d` handle: editing the copy would
/// then rewrite the original's mesh too. This component is not reflected, so
/// it never travels with a copy, and a shape without one always gets assets of
/// its own.
#[derive(Component)]
pub(crate) struct ShapeHandles {
    mesh: Handle<Mesh>,
    material: Handle<ShapeMaterial>,
}

pub(crate) fn register(app: &mut App) {
    app.configure_sets(PostUpdate, ShapeBuildSet.before(TransformSystems::Propagate))
        .add_systems(PostUpdate, build_shapes.in_set(ShapeBuildSet))
        .add_observer(on_shape_removed);
}

type Unbuilt = Or<(
    Changed<Shape2d>,
    Without<ShapeHandles>,
    Changed<ShapeTexture>,
    Changed<ShapeClip>,
)>;

/// Rebuild the mesh and material of every shape that changed or has none yet.
fn build_shapes(
    shapes: Query<
        (
            Entity,
            &Shape2d,
            Option<&ShapeHandles>,
            Option<&PickBounds2d>,
            Option<&ShapeTexture>,
            Option<&ShapeClip>,
        ),
        Unbuilt,
    >,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ShapeMaterial>>,
    asset_server: Res<AssetServer>,
    project: Option<Res<CurrentProject>>,
    mut commands: Commands,
) {
    if shapes.is_empty() {
        return;
    }
    let filter = project.map(|p| p.config.rendering_2d.image_filter).unwrap_or_default();
    for (entity, shape, handles, bounds, texture, clip) in &shapes {
        let outline = shape.outline();
        let mesh = shape_mesh(shape, &outline);
        let mut params = ShapeParams::of(shape);
        if let Some(clip) = clip {
            params.clip = Vec4::new(clip.0.min.x, clip.0.min.y, clip.0.max.x, clip.0.max.y);
        }
        let texture = match texture {
            Some(t) => Some(t.0.clone()),
            None => (!shape.texture.is_empty()).then(|| load_texture(&asset_server, &shape.texture, filter)),
        };
        let material = ShapeMaterial { params, outline: ShapeOutline::of(&outline), texture };

        let mut ec = commands.entity(entity);
        match handles {
            Some(h) => {
                if let Some(mut m) = meshes.get_mut(&h.mesh) {
                    *m = mesh;
                }
                if let Some(mut m) = materials.get_mut(&h.material) {
                    *m = material;
                }
                // Inserted again in case something replaced them (a copy's
                // stale handles, a script). This only runs on a frame the
                // shape changed, so it costs nothing while it sits still.
                ec.insert((Mesh2d(h.mesh.clone()), MeshMaterial2d(h.material.clone())));
            }
            None => {
                let mesh = meshes.add(mesh);
                let material = materials.add(material);
                ec.insert((
                    Mesh2d(mesh.clone()),
                    MeshMaterial2d(material.clone()),
                    ShapeHandles { mesh, material },
                ));
            }
        }

        let (lo, hi) = shape.bounds().unwrap_or_default();
        let new_bounds = PickBounds2d { half_extents: ((hi - lo) * 0.5).max(Vec2::splat(1.0)), offset: (lo + hi) * 0.5 };
        if bounds.is_none_or(|b| b.half_extents != new_bounds.half_extents || b.offset != new_bounds.offset) {
            ec.insert(new_bounds);
        }
        ec.insert(PickOutline2d(outline));
    }
}

/// Load a shape's texture with the project's 2D filter, the way a sprite's is
/// loaded (`renzora_engine::scene_io::sprites`): the asset server hands both
/// the one image, so loading it with other settings would change how the
/// sprites that share it look, depending on which loaded first.
fn load_texture(asset_server: &AssetServer, path: &str, filter: TextureFilter) -> Handle<Image> {
    let descriptor = match filter {
        TextureFilter::Nearest => ImageSamplerDescriptor::nearest(),
        TextureFilter::Linear => ImageSamplerDescriptor::linear(),
    };
    asset_server
        .load_builder()
        .with_settings(move |settings: &mut ImageLoaderSettings| {
            settings.sampler = ImageSampler::Descriptor(descriptor.clone());
        })
        .load::<Image>(path.to_owned())
}

/// Take away what the shape put on the entity when the shape goes, so a
/// removed Shape 2D card does not leave its last mesh drawn.
fn on_shape_removed(trigger: On<Remove<Shape2d>>, mut commands: Commands) {
    if let Ok(mut ec) = commands.get_entity(trigger.entity) {
        ec.try_remove::<(Mesh2d, MeshMaterial2d<ShapeMaterial>, ShapeHandles, PickOutline2d, PickBounds2d)>();
    }
}
