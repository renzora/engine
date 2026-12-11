//! A UI element's particle effect (`particles="effects/sparks.vfx"`), played
//! on its canvas's 2D layer and pinned to the element.
//!
//! The effect is a hidden emitter: a root entity carrying a `ParticleSystem`,
//! on the layer the canvas's draw camera shows, placed from the element's
//! [`UiGlobalTransform`] every frame exactly as `paint` places a box's shapes.
//! It is not a child of the element for the same reason those are not: a
//! bevy_ui node has no `Transform` to inherit, and giving it one put the 2D
//! view's selection frame at the world's origin.
//!
//! Its depth sits in the element's gap in the stacking order, after the
//! element's own text, so sparks on a button draw over the button and under
//! anything stacked above it. The emitter's transform is squashed flat in
//! depth so neither the effect's own depth nor its emitters' draw order can
//! reach past that gap.
//!
//! It is marked [`DrawFlat`], so an effect made for 3D plays too, through the
//! 2D renderer, and it is sized by the runtime's [`FlatUnitScale`], the
//! element's own scale and `particle_scale`, so an effect made for either kind
//! of scene comes out a sensible size and grows with the UI.
//!
//! A world canvas in mesh mode has no 2D layer of its own: its shapes lie in
//! the 3D scene. Its effects still play exactly as above, flat and placed in
//! the canvas's pixels, on a layer of their own (one per canvas, from
//! [`SIGN_PARTICLE_LAYER_BASE`]) that a camera draws into a picture the size
//! of the canvas ([`SignParticleView`]). `paint` lays that picture over the
//! whole sign as one more shape, placed and sorted like the rest of it, so
//! the effects stay on the sign from any angle, lit when the sign is. They
//! draw over everything on the sign, not just the box they belong to: one
//! picture has one place in the stacking order.
//!
//! A canvas still drawn by bevy_ui has no 2D layer, so its effects are not
//! shown; nor are any without the particle runtime in the build.

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::RenderLayers;
use bevy::camera::{ImageRenderTarget, MsaaWriteback, RenderTarget};
use bevy::core_pipeline::tonemapping::{DebandDither, Tonemapping};
use bevy::ecs::entity::EntityHashSet;
use bevy::math::Affine2;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages};
use bevy::render::view::Msaa;
use bevy::ui::{CalculatedClip, ComputedNode, ComputedStackIndex, UiGlobalTransform};

use renzora_particles_api::{DrawFlat, FlatUnitScale, ParticleSystem};
use renzora_scene_api::{HideInHierarchy, IsolatedCamera};
use renzora_viewport_api::{SIGN_PARTICLE_LAYER_BASE, SIGN_PARTICLE_LAYER_COUNT};

use super::paint::{world_clip, world_transform, STACK_STEP};
use super::{DrawnAs2d, DrawnIn3d, GameUiDrawSet};

/// On the UI root of a world canvas in mesh mode while any of its elements
/// plays an effect: the camera drawing the effects, flat, into `image`, which
/// `paint` lays over the sign. Taken down with its camera when the last
/// effect goes or the canvas leaves mesh mode.
#[derive(Component, Clone, Debug)]
pub(crate) struct SignParticleView {
    pub image: Handle<Image>,
    camera: Entity,
    layer: usize,
}

impl SignParticleView {
    fn layers(&self) -> RenderLayers {
        RenderLayers::layer(SIGN_PARTICLE_LAYER_BASE + self.layer)
    }
}

/// Where an element's effect sits in its gap in the stacking order: after
/// everything the element draws itself (its text is at half the gap).
const PARTICLE_DEPTH: f32 = 0.7 * STACK_STEP;

/// How much of an effect's own depth survives. Particles spread in depth (a 3D
/// effect's do, and an emitter's draw order is a depth too), and the element's
/// whole gap is a hundredth of a unit, so the emitter is flattened until a
/// spread of a thousand units fits inside what is left of it.
const DEPTH_SQUASH: f32 = 1e-6;

/// On a UI element with a particle effect: the effect's project-relative path
/// and how much larger than its natural size it plays. Built from the
/// `particles` and `particle_scale` attributes.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct UiParticles {
    pub path: String,
    pub scale: f32,
}

impl UiParticles {
    /// From an element's attributes: `None` without a `particles` path.
    pub fn from_attrs(path: Option<&str>, scale: Option<&str>) -> Option<Self> {
        let path = path.map(str::trim).filter(|p| !p.is_empty())?;
        let scale = scale
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|s| s.is_finite() && *s > 0.0)
            .unwrap_or(1.0);
        Some(Self { path: path.replace('\\', "/"), scale })
    }
}

/// On a hidden emitter: the element whose effect it plays.
#[derive(Component, Clone, Copy, Debug)]
#[relationship(relationship_target = UiParticleEmitters)]
pub(crate) struct UiParticleEmitterOf(pub Entity);

/// On an element with an effect: its emitter. Despawned with the element.
#[derive(Component, Debug, Default)]
#[relationship_target(relationship = UiParticleEmitterOf, linked_spawn)]
pub(crate) struct UiParticleEmitters(Vec<Entity>);

/// On a sign's particle camera: the layout root it draws the effects of.
#[derive(Component, Clone, Copy, Debug)]
#[relationship(relationship_target = SignParticleCameras)]
pub(crate) struct SignParticleCameraOf(pub Entity);

/// On a sign's layout root: its particle camera. Despawned with the root,
/// which is rebuilt whenever the canvas changes how it is drawn; the
/// `SignParticleView` naming the camera goes with the root, and nothing
/// else would take the camera down.
#[derive(Component, Debug, Default)]
#[relationship_target(relationship = SignParticleCameraOf, linked_spawn)]
pub(crate) struct SignParticleCameras(Vec<Entity>);

pub(crate) fn register(app: &mut App) {
    app.add_systems(
        PostUpdate,
        sync_particles.in_set(GameUiDrawSet).run_if(
            any_with_component::<UiParticles>
                .or_eager(any_with_component::<UiParticleEmitters>)
                .or_eager(any_with_component::<SignParticleView>),
        ),
    );
}

/// The picture a sign's effects are drawn into, `size` physical pixels.
///
/// Kept in the main world as well: its size is read there to tell when the
/// sign was resized, and a render-world-only image leaves the main world
/// after its first upload, which would read as a resize every frame.
fn sign_image(size: UVec2) -> Image {
    let size = size.max(UVec2::ONE);
    let mut image = Image::new_uninit(
        Extent3d { width: size.x, height: size.y, depth_or_array_layers: 1 },
        TextureDimension::D2,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.texture_descriptor.usage =
        TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST;
    image
}

/// A camera drawing `layer`'s effects into a picture of `size` pixels, its
/// top-left corner at the origin as the effects are placed (see
/// [`world_transform`]).
fn spawn_sign_view(
    commands: &mut Commands,
    images: &mut Assets<Image>,
    root: Entity,
    size: UVec2,
    layer: usize,
) -> SignParticleView {
    let image = images.add(sign_image(size));
    let view = SignParticleView { image: image.clone(), camera: Entity::PLACEHOLDER, layer };
    let camera = commands
        .spawn((
            Camera2d,
            Camera {
                // Before the cameras whose pictures the sign is seen in.
                order: -20,
                clear_color: ClearColorConfig::Custom(Color::NONE),
                msaa_writeback: MsaaWriteback::Off,
                ..default()
            },
            RenderTarget::Image(ImageRenderTarget { handle: image, scale_factor: 1.0 }),
            Projection::Orthographic(OrthographicProjection {
                viewport_origin: Vec2::new(0.0, 1.0),
                ..OrthographicProjection::default_2d()
            }),
            view.layers(),
            // The effects' own colours, as on a screen canvas.
            Tonemapping::None,
            DebandDither::Disabled,
            Msaa::Off,
            IsolatedCamera,
            HideInHierarchy,
            Name::new("Sign Particle Camera"),
            SignParticleCameraOf(root),
        ))
        .id();
    SignParticleView { camera, ..view }
}

/// Whether any element under `root` plays an effect.
fn plays_effects(root: Entity, children: &Query<&Children>, with: &Query<(), With<UiParticles>>, stack: &mut Vec<Entity>) -> bool {
    stack.clear();
    stack.push(root);
    while let Some(node) = stack.pop() {
        if with.contains(node) {
            return true;
        }
        if let Ok(kids) = children.get(node) {
            stack.extend(kids.iter());
        }
    }
    false
}

type ElementState<'a> = (
    &'a UiParticles,
    &'a ComputedNode,
    &'a UiGlobalTransform,
    &'a ComputedStackIndex,
    &'a InheritedVisibility,
    Option<&'a CalculatedClip>,
    Option<&'a UiParticleEmitters>,
);

type EmitterState<'a> = (
    &'a mut ParticleSystem,
    &'a mut Transform,
    &'a mut GlobalTransform,
    &'a mut Visibility,
    &'a RenderLayers,
    Option<&'a FlatUnitScale>,
    Option<&'a Children>,
);

type Canvases<'w, 's> = Query<
    'w,
    's,
    (Entity, Option<&'static DrawnAs2d>, Option<&'static SignParticleView>, Option<&'static ComputedNode>),
    Or<(With<DrawnAs2d>, With<DrawnIn3d>)>,
>;

/// Bring every element's emitter up to date, and take emitters away from
/// elements no longer drawn as 2D or no longer carrying an effect.
#[allow(clippy::too_many_arguments)]
fn sync_particles(
    mut commands: Commands,
    canvases: Canvases,
    children: Query<&Children>,
    elements: Query<ElementState>,
    with_effects: Query<(), With<UiParticles>>,
    mut emitters: Query<EmitterState, With<UiParticleEmitterOf>>,
    // The emitter's own draw entities, which the particle runtime parents to
    // it. Placed here too, so they draw where the element is this frame.
    mut parts: Query<(&Transform, &mut GlobalTransform), Without<UiParticleEmitterOf>>,
    holders: Query<(Entity, &UiParticleEmitters)>,
    views: Query<(Entity, &SignParticleView, Has<DrawnIn3d>)>,
    mut images: ResMut<Assets<Image>>,
    mut visited: Local<EntityHashSet>,
    mut stack: Local<Vec<Entity>>,
) {
    visited.clear();
    let mut taken: Vec<usize> = views.iter().map(|(_, v, _)| v.layer).collect();
    for (canvas, drawn_as, view, computed) in &canvases {
        let layers = match (drawn_as, view) {
            (Some(drawn_as), _) => drawn_as.render_layers(),
            (None, view) => {
                // A sign. Its picture is the size of its layout, in the same
                // physical pixels its effects are placed in.
                // A root not laid out yet has no size: a picture made then is
                // 1x1 and replaced a frame later (see below), so wait for it.
                let size = computed.map_or(UVec2::ZERO, |c| c.size().round().as_uvec2());
                if size.min_element() == 0 {
                    continue;
                }
                let plays = plays_effects(canvas, &children, &with_effects, &mut stack);
                match (view, plays) {
                    (Some(view), true) => {
                        // A new picture rather than the old one rewritten: the
                        // sign's material keeps the texture it was bound to
                        // until the material itself changes, so a picture
                        // resized in place is drawn into but never shown. A
                        // new handle changes the overlay's `ShapeTexture`,
                        // which rebuilds its material.
                        if images.get(&view.image).is_none_or(|i| i.size() != size) {
                            let image = images.add(sign_image(size));
                            commands
                                .entity(view.camera)
                                .try_insert(RenderTarget::Image(ImageRenderTarget { handle: image.clone(), scale_factor: 1.0 }));
                            commands.entity(canvas).insert(SignParticleView { image, ..view.clone() });
                        }
                        view.layers()
                    }
                    (Some(view), false) => {
                        drop_view(&mut commands, canvas, view);
                        continue;
                    }
                    (None, true) => {
                        let Some(layer) = (0..SIGN_PARTICLE_LAYER_COUNT).find(|i| !taken.contains(i)) else {
                            continue;
                        };
                        taken.push(layer);
                        let view = spawn_sign_view(&mut commands, &mut images, canvas, size, layer);
                        let layers = view.layers();
                        commands.entity(canvas).insert(view);
                        layers
                    }
                    (None, false) => continue,
                }
            }
        };
        stack.clear();
        stack.push(canvas);
        while let Some(node) = stack.pop() {
            if let Ok(kids) = children.get(node) {
                stack.extend(kids.iter());
            }
            let Ok((particles, computed, ui_transform, order, visibility, clip, existing)) = elements.get(node) else {
                continue;
            };
            visited.insert(node);

            let shown = visibility.get()
                && !computed.is_empty()
                && order.get().is_some()
                && clip.is_none_or(|c| world_clip(c).is_some());
            let depth = order.get().unwrap_or(0) as f32 * STACK_STEP + PARTICLE_DEPTH;
            let placed = world_transform(Affine2::from(*ui_transform), Vec2::ZERO, depth);
            // Logical pixels to the layer's physical ones, as the element's
            // own size is.
            let ui_scale = 1.0 / computed.inverse_scale_factor().max(f32::EPSILON);

            let current = existing.and_then(|e| e.0.first().copied());
            let reusable = current.filter(|e| emitters.get(*e).is_ok_and(|s| *s.4 == layers));
            // An emitter on another layer (the canvas moved to another
            // camera) is replaced rather than moved: the particle runtime
            // gives its draw entities the layers it had when it was built.
            if let Some(stale) = current.filter(|e| Some(*e) != reusable) {
                commands.entity(stale).try_despawn();
            }
            match reusable {
                Some(emitter) => {
                    let Ok((mut system, mut transform, mut global, mut vis, _, unit, kids)) = emitters.get_mut(emitter)
                    else {
                        continue;
                    };
                    if system.path != particles.path {
                        system.path = particles.path.clone();
                    }
                    let unit = unit.map_or(1.0, |u| u.0);
                    let wanted = sized(placed, unit * particles.scale * ui_scale);
                    if *transform != wanted {
                        *transform = wanted;
                    }
                    // Propagation has run for this frame already (see
                    // `GameUiDrawSet`), so the emitter and its draw entities
                    // are placed here or they draw a frame behind.
                    let emitter_global = GlobalTransform::from(wanted);
                    if *global != emitter_global {
                        *global = emitter_global;
                    }
                    for kid in kids.into_iter().flatten() {
                        if let Ok((local, mut part)) = parts.get_mut(*kid) {
                            let wanted = emitter_global.mul_transform(*local);
                            if *part != wanted {
                                *part = wanted;
                            }
                        }
                    }
                    vis.set_if_neq(if shown { Visibility::Inherited } else { Visibility::Hidden });
                }
                None => {
                    let transform = sized(placed, particles.scale * ui_scale);
                    commands.spawn((
                        ParticleSystem::from_path(particles.path.clone()),
                        DrawFlat,
                        UiParticleEmitterOf(node),
                        transform,
                        GlobalTransform::from(transform),
                        if shown { Visibility::Inherited } else { Visibility::Hidden },
                        layers.clone(),
                        // Not scene content: kept out of the hierarchy, the
                        // scene file and the 2D picker, and spared by the
                        // shipped game's unnamed-entity guard.
                        HideInHierarchy,
                    ));
                }
            }
        }
    }

    // Elements no longer on a canvas drawn as 2D, or whose effect was taken
    // off: their emitters go.
    for (node, list) in &holders {
        if visited.contains(&node) {
            continue;
        }
        for &emitter in &list.0 {
            commands.entity(emitter).try_despawn();
        }
    }

    // Canvases no longer in mesh mode: their pictures go.
    for (root, view, on_sign) in &views {
        if !on_sign {
            drop_view(&mut commands, root, view);
        }
    }
}

/// Take a sign's particle picture down, camera and all.
fn drop_view(commands: &mut Commands, root: Entity, view: &SignParticleView) {
    commands.entity(view.camera).try_despawn();
    if let Ok(mut ec) = commands.get_entity(root) {
        ec.try_remove::<SignParticleView>();
    }
}

/// `placed`, grown by `scale` across and up, and flattened in depth.
fn sized(mut placed: Transform, scale: f32) -> Transform {
    placed.scale *= Vec3::new(scale, scale, DEPTH_SQUASH);
    placed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attributes_give_a_path_and_a_positive_scale() {
        assert_eq!(UiParticles::from_attrs(None, Some("2")), None);
        assert_eq!(UiParticles::from_attrs(Some("  "), None), None);
        let p = UiParticles::from_attrs(Some(" vfx\\sparks.vfx "), Some("1.5")).unwrap();
        assert_eq!(p, UiParticles { path: "vfx/sparks.vfx".into(), scale: 1.5 });
        // A scale that would hide or mirror the effect is ignored.
        assert_eq!(UiParticles::from_attrs(Some("a.vfx"), Some("-2")).unwrap().scale, 1.0);
        assert_eq!(UiParticles::from_attrs(Some("a.vfx"), Some("zero")).unwrap().scale, 1.0);
    }

    #[test]
    fn a_sign_has_a_particle_picture_while_an_element_on_it_plays_an_effect() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        world.init_resource::<Assets<Image>>();
        let sign = world.spawn((DrawnIn3d { panel: Entity::PLACEHOLDER }, ComputedNode::default())).id();
        let effect = UiParticles { path: "vfx/sparks.vfx".into(), scale: 1.0 };
        let button = world.spawn((effect, ChildOf(sign))).id();

        // Not laid out yet: no picture, rather than a 1x1 one.
        world.run_system_once(sync_particles).expect("runs");
        assert!(world.get::<SignParticleView>(sign).is_none());

        let laid_out = |w: f32, h: f32| ComputedNode { size: Vec2::new(w, h), ..default() };
        world.entity_mut(sign).insert(laid_out(320.0, 180.0));
        world.run_system_once(sync_particles).expect("runs");
        let view = world.get::<SignParticleView>(sign).expect("a picture for the sign").clone();
        let camera = view.camera;
        assert_eq!(view.layer, 0);
        assert!(world.get::<Camera2d>(camera).is_some());
        let image_size = |w: &World, h: &Handle<Image>| w.resource::<Assets<Image>>().get(h).map(|i| i.size());
        assert_eq!(image_size(&world, &view.image), Some(UVec2::new(320, 180)));

        // Resized: a new picture, which the camera draws into, so the sign's
        // material is rebuilt for it.
        world.entity_mut(sign).insert(laid_out(640.0, 360.0));
        world.run_system_once(sync_particles).expect("runs");
        let resized = world.get::<SignParticleView>(sign).expect("still a picture").clone();
        assert_ne!(resized.image, view.image);
        assert_eq!(image_size(&world, &resized.image), Some(UVec2::new(640, 360)));
        assert_eq!(resized.camera, camera);
        let target = world.get::<RenderTarget>(camera).and_then(|t| t.as_image()).cloned();
        assert_eq!(target, Some(resized.image.clone()));

        // Its last effect taken off: the picture and its camera go.
        world.entity_mut(button).remove::<UiParticles>();
        world.run_system_once(sync_particles).expect("runs");
        assert!(world.get::<SignParticleView>(sign).is_none());
        assert!(world.get_entity(camera).is_err());

        // A root rebuilt (the canvas drawn another way) takes its camera too.
        world.entity_mut(button).insert(UiParticles { path: "vfx/sparks.vfx".into(), scale: 1.0 });
        world.run_system_once(sync_particles).expect("runs");
        let camera = world.get::<SignParticleView>(sign).expect("a picture again").camera;
        world.entity_mut(sign).despawn();
        assert!(world.get_entity(camera).is_err());
    }

    #[test]
    fn an_emitter_is_flattened_in_depth_but_not_across() {
        let t = sized(Transform::from_xyz(10.0, -20.0, 0.5), 3.0);
        assert_eq!(t.scale, Vec3::new(3.0, 3.0, DEPTH_SQUASH));
        assert_eq!(t.translation, Vec3::new(10.0, -20.0, 0.5));
        // The deepest spread a 3D effect is likely to have stays inside the
        // element's gap in the stacking order.
        assert!(1000.0 * DEPTH_SQUASH < STACK_STEP - PARTICLE_DEPTH);
    }
}
