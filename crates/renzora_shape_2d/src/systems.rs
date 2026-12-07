//! Turn each [`Shape2d`] into the mesh and material that draw it.

use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageLoaderSettings, ImageSampler, ImageSamplerDescriptor};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::sprite_render::MeshMaterial2d;
use renzora_project_api::{CurrentProject, TextureFilter};
use renzora_scene_api::{PickBounds2d, PickOutline2d};

use crate::material::{ShapeMaterial, ShapeParams};
use crate::outline::triangulate;
use crate::Shape2d;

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
    app.add_systems(PostUpdate, build_shapes.before(TransformSystems::Propagate))
        .add_observer(on_shape_removed);
}

type Unbuilt = Or<(Changed<Shape2d>, Without<ShapeHandles>)>;

/// Rebuild the mesh and material of every shape that changed or has none yet.
fn build_shapes(
    shapes: Query<(Entity, &Shape2d, Option<&ShapeHandles>, Option<&PickBounds2d>), Unbuilt>,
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
    for (entity, shape, handles, bounds) in &shapes {
        let outline = shape.outline();
        let mesh = shape_mesh(shape, &outline);
        let material = ShapeMaterial {
            params: ShapeParams { color: Color::srgba(shape.color[0], shape.color[1], shape.color[2], shape.color[3]).to_linear().to_vec4() },
            texture: (!shape.texture.is_empty()).then(|| load_texture(&asset_server, &shape.texture, filter)),
        };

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

/// The triangle mesh for `shape`'s `outline`: flat in XY, facing +Z, with UVs
/// that count copies of the texture in world units.
fn shape_mesh(shape: &Shape2d, outline: &[Vec2]) -> Mesh {
    let tile = shape.texture_size.abs().max(Vec2::splat(0.001));
    let positions: Vec<[f32; 3]> = outline.iter().map(|p| [p.x, p.y, 0.0]).collect();
    // Image rows run down and world Y runs up, so V is negated: the texture
    // shows the right way up.
    let uvs: Vec<[f32; 2]> = outline
        .iter()
        .map(|p| {
            let at = *p + shape.texture_offset;
            [at.x / tile.x, -at.y / tile.y]
        })
        .collect();
    let normals = vec![[0.0, 0.0, 1.0]; outline.len()];
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
        .with_inserted_indices(Indices::U32(triangulate(outline)))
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
