//! Turn each [`Shape2d`] into the mesh and material that draw it.

use bevy::image::{ImageLoaderSettings, ImageSampler, ImageSamplerDescriptor};
use bevy::asset::AssetEventSystems;
use bevy::ecs::change_detection::Tick;
use bevy::prelude::*;
use bevy::sprite_render::MeshMaterial2d;
use renzora_project_api::{CurrentProject, TextureFilter};
use renzora_scene_api::{PickBounds2d, PickOutline2d};

use bevy::ecs::system::SystemParam;

#[cfg(feature = "render_3d")]
use crate::material::ShapeMaterial3d;
use crate::material::{hardware_blend, ShapeMaterial, ShapeOutline, ShapeParams};
use crate::mesh::shape_mesh;
use crate::{
    Shape2d, ShapeBuildSet, ShapeClip, ShapeClipOutline, ShapeClipRadius, ShapeFilter, ShapeIn3d, ShapeBackdrop, ShapeLateBuildSet, ShapeOutlineOnly, ShapeTexture,
    ShapeTexturePremultiplied, ShapeTextureRegion,
};

/// The material assets of both kinds.
#[derive(SystemParam)]
struct Materials<'w> {
    flat: ResMut<'w, Assets<ShapeMaterial>>,
    #[cfg(feature = "render_3d")]
    scene: ResMut<'w, Assets<ShapeMaterial3d>>,
}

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
    material: MaterialHandle,
    /// When the shape, texture and clip it was built from last changed. The
    /// builder runs twice a frame (see [`ShapeLateBuildSet`]), and each run
    /// sees changes since its own last run, so a shape changed early in the
    /// frame looks changed to both; this is what keeps the second from
    /// building it again.
    built: BuiltFrom,
}

/// The material a shape owns, in the 2D scene or the 3D one ([`ShapeIn3d`]).
enum MaterialHandle {
    Flat(Handle<ShapeMaterial>),
    #[cfg(feature = "render_3d")]
    Scene(Handle<ShapeMaterial3d>),
}

/// The shape's, its texture's, its clip's, its texture region's, its
/// [`ShapeIn3d`]'s, its clip's rounding's, its mask's, its filter's and its
/// backdrop's.
type BuiltFrom = (
    Tick,
    Option<Tick>,
    Option<Tick>,
    Option<Tick>,
    Option<Tick>,
    Option<Tick>,
    Option<Tick>,
    Option<Tick>,
    Option<Tick>,
);

/// Everything a shape's mesh and material can be put on the entity as.
#[cfg(feature = "render_3d")]
type Drawn = (Mesh2d, MeshMaterial2d<ShapeMaterial>, Mesh3d, MeshMaterial3d<ShapeMaterial3d>);
#[cfg(not(feature = "render_3d"))]
type Drawn = (Mesh2d, MeshMaterial2d<ShapeMaterial>);

pub(crate) fn register(app: &mut App) {
    app.configure_sets(PostUpdate, ShapeBuildSet.before(TransformSystems::Propagate))
        // Before the asset events go out, or a mesh rewritten here reaches the
        // renderer a frame late, which is the delay this pass exists to remove.
        .configure_sets(PostUpdate, ShapeLateBuildSet.after(ShapeBuildSet).before(AssetEventSystems))
        .add_systems(PostUpdate, (build_shapes.in_set(ShapeBuildSet), build_shapes.in_set(ShapeLateBuildSet)))
        .add_observer(on_shape_removed)
        .add_observer(on_outline_only)
        .add_observer(on_left_3d);
}

type Unbuilt = (
    Or<(
        Changed<Shape2d>,
        Without<ShapeHandles>,
        Changed<ShapeTexture>,
        Changed<ShapeClip>,
        Changed<ShapeClipRadius>,
        Changed<ShapeClipOutline>,
        Changed<ShapeFilter>,
        Changed<ShapeBackdrop>,
        Changed<ShapeTextureRegion>,
        Changed<ShapeIn3d>,
    )>,
    // Its owner draws it (see `ShapeOutlineOnly`).
    Without<ShapeOutlineOnly>,
);

/// Rebuild the mesh and material of every shape that changed or has none yet.
fn build_shapes(
    mut shapes: Query<
        (
            Entity,
            Ref<Shape2d>,
            Option<&mut ShapeHandles>,
            Option<&PickBounds2d>,
            Option<Ref<ShapeTexture>>,
            Option<Ref<ShapeClip>>,
            Option<Ref<ShapeTextureRegion>>,
            Option<Ref<ShapeIn3d>>,
            Has<ShapeTexturePremultiplied>,
            Option<Ref<ShapeClipRadius>>,
            Option<Ref<ShapeClipOutline>>,
            Option<Ref<ShapeFilter>>,
            Option<Ref<ShapeBackdrop>>,
        ),
        Unbuilt,
    >,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: Materials,
    asset_server: Res<AssetServer>,
    project: Option<Res<CurrentProject>>,
    mut commands: Commands,
) {
    if shapes.is_empty() {
        return;
    }
    let filter = project.map(|p| p.config.rendering_2d.image_filter).unwrap_or_default();
    for (
        entity,
        shape,
        handles,
        bounds,
        texture,
        clip,
        region,
        in_3d,
        premultiplied,
        rounding,
        mask,
        colour_filter,
        glass,
    ) in &mut shapes
    {
        let built: BuiltFrom = (
            shape.last_changed(),
            texture.as_ref().map(|t| t.last_changed()),
            clip.as_ref().map(|c| c.last_changed()),
            region.as_ref().map(|r| r.last_changed()),
            in_3d.as_ref().map(|s| s.last_changed()),
            rounding.as_ref().map(|r| r.last_changed()),
            mask.as_ref().map(|m| m.last_changed()),
            colour_filter.as_ref().map(|f| f.last_changed()),
            glass.as_ref().map(|g| g.last_changed()),
        );
        if handles.as_ref().is_some_and(|h| h.built == built) {
            continue;
        }
        // Without 3D rendering a 3D shape is not drawn at all, rather than
        // drawn flat into the 2D scene where it does not belong.
        let in_3d = in_3d.map(|s| *s);
        if in_3d.is_some() && !cfg!(feature = "render_3d") {
            continue;
        }
        let shape = &*shape;
        let outline = shape.outline();
        #[cfg_attr(not(feature = "render_3d"), allow(unused_mut))]
        let mut mesh = shape_mesh(shape, &outline);
        if let Some(s) = in_3d {
            renzora_ui_api::shape::centre_mesh_on(&mut mesh, s.sort_point);
        }
        let mut params = ShapeParams::of(shape);
        let has_clip = clip.is_some();
        if let Some(clip) = clip {
            params.clip = Vec4::new(clip.0.min.x, clip.0.min.y, clip.0.max.x, clip.0.max.y);
            // No larger than the rectangle allows, or the shader's rounded
            // rectangle turns inside out.
            let most = clip.0.half_size().min_element().max(0.0);
            params.clip_round.x = rounding.map_or(0.0, |r| r.0.clamp(0.0, most));
        }
        if let Some(region) = region {
            params.set_region(&region, shape.texture_size);
        }
        if let Some(f) = colour_filter.filter(|f| !f.is_identity()) {
            params.colour_filter = Vec4::new(f.saturation.max(0.0), f.brightness.max(0.0), 1.0, 0.0);
        }
        // `w` is free: 1 when the texture's colours are premultiplied.
        params.settings.w = if premultiplied && texture.is_some() { 1.0 } else { 0.0 };
        let texture = match texture {
            Some(t) => Some(t.0.clone()),
            None => (!shape.texture.is_empty()).then(|| load_texture(&asset_server, &shape.texture, filter)),
        };
        // A mask only means something inside a clip rectangle.
        let clip_outline = match (&mask, has_clip) {
            (Some(m), true) if m.0.len() >= 3 => ShapeOutline::of(&m.0),
            _ => ShapeOutline::default(),
        };
        let backdrop = glass.map(|g| {
            params.backdrop = Vec4::new(1.0, g.blur.max(0.0), g.filter.saturation.max(0.0), g.filter.brightness.max(0.0));
            g.image.clone()
        });
        let blend = hardware_blend(shape.blend, backdrop.is_some());
        params.blend = Vec4::new(blend.index() as f32, shape.blend.index() as f32, 0.0, 0.0);
        let material =
            ShapeMaterial { params, outline: ShapeOutline::of(&outline), clip_outline, texture, backdrop, blend };

        let mut ec = commands.entity(entity);
        // Handles of the other kind (the shape moved between 2D and 3D) are
        // dropped and made afresh.
        let reuse = handles.filter(|h| matches!(h.material, MaterialHandle::Flat(_)) == in_3d.is_none());
        match reuse {
            Some(mut h) => {
                h.built = built;
                if let Some(mut m) = meshes.get_mut(&h.mesh) {
                    *m = mesh;
                }
                // Inserted again in case something replaced them (a copy's
                // stale handles, a script). This only runs on a frame the
                // shape changed, so it costs nothing while it sits still.
                match &h.material {
                    MaterialHandle::Flat(handle) => {
                        if let Some(mut m) = materials.flat.get_mut(handle) {
                            *m = material;
                        }
                        ec.insert((Mesh2d(h.mesh.clone()), MeshMaterial2d(handle.clone())));
                    }
                    #[cfg(feature = "render_3d")]
                    MaterialHandle::Scene(handle) => {
                        let s = in_3d.unwrap_or_default();
                        if let Some(mut m) = materials.scene.get_mut(handle) {
                            *m = ShapeMaterial3d::new(material, s.sort_bias, s.lit);
                        }
                        ec.insert((Mesh3d(h.mesh.clone()), MeshMaterial3d(handle.clone())));
                    }
                }
            }
            None => {
                ec.remove::<Drawn>();
                let mesh = meshes.add(mesh);
                let material = match in_3d {
                    #[cfg(feature = "render_3d")]
                    Some(s) => {
                        let handle = materials.scene.add(ShapeMaterial3d::new(material, s.sort_bias, s.lit));
                        ec.insert((Mesh3d(mesh.clone()), MeshMaterial3d(handle.clone())));
                        MaterialHandle::Scene(handle)
                    }
                    _ => {
                        let handle = materials.flat.add(material);
                        ec.insert((Mesh2d(mesh.clone()), MeshMaterial2d(handle.clone())));
                        MaterialHandle::Flat(handle)
                    }
                };
                ec.insert(ShapeHandles { mesh, material, built });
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
        ec.try_remove::<(Drawn, ShapeHandles, PickOutline2d, PickBounds2d)>();
    }
}

/// Take away a mesh built before the entity's owner said it draws the shape
/// itself: a scene can bring the shape in a frame ahead of the marker. The
/// picking outline goes too, or the 2D picker would select the entity by a
/// shape it never shows.
fn on_outline_only(trigger: On<Add<ShapeOutlineOnly>>, mut commands: Commands) {
    if let Ok(mut ec) = commands.get_entity(trigger.entity) {
        ec.try_remove::<(Drawn, ShapeHandles, PickOutline2d, PickBounds2d)>();
    }
}

/// A shape taken out of the 3D scene is built again for the 2D one. Removing
/// a component is not a change the builder's filter sees, so the handles go,
/// and a shape without them is always built.
fn on_left_3d(trigger: On<Remove<ShapeIn3d>>, mut commands: Commands) {
    if let Ok(mut ec) = commands.get_entity(trigger.entity) {
        ec.try_remove::<(Drawn, ShapeHandles)>();
    }
}
