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
//! A canvas still drawn by bevy_ui has no 2D layer, so its effects are not
//! shown; nor are any without the particle runtime in the build.

use bevy::camera::visibility::RenderLayers;
use bevy::ecs::entity::EntityHashSet;
use bevy::math::Affine2;
use bevy::prelude::*;
use bevy::ui::{CalculatedClip, ComputedNode, ComputedStackIndex, UiGlobalTransform};

use renzora_particles_api::{DrawFlat, FlatUnitScale, ParticleSystem};
use renzora_scene_api::HideInHierarchy;

use super::paint::{world_clip, world_transform, STACK_STEP};
use super::{DrawnAs2d, GameUiDrawSet};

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

pub(crate) fn register(app: &mut App) {
    app.add_systems(
        PostUpdate,
        sync_particles
            .in_set(GameUiDrawSet)
            .run_if(any_with_component::<UiParticles>.or_eager(any_with_component::<UiParticleEmitters>)),
    );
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

/// Bring every element's emitter up to date, and take emitters away from
/// elements no longer drawn as 2D or no longer carrying an effect.
#[allow(clippy::too_many_arguments)]
fn sync_particles(
    mut commands: Commands,
    canvases: Query<(Entity, &DrawnAs2d)>,
    children: Query<&Children>,
    elements: Query<ElementState>,
    mut emitters: Query<EmitterState, With<UiParticleEmitterOf>>,
    // The emitter's own draw entities, which the particle runtime parents to
    // it. Placed here too, so they draw where the element is this frame.
    mut parts: Query<(&Transform, &mut GlobalTransform), Without<UiParticleEmitterOf>>,
    holders: Query<(Entity, &UiParticleEmitters)>,
    mut visited: Local<EntityHashSet>,
    mut stack: Local<Vec<Entity>>,
) {
    visited.clear();
    for (canvas, drawn_as) in &canvases {
        let layers = drawn_as.render_layers();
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
    fn an_emitter_is_flattened_in_depth_but_not_across() {
        let t = sized(Transform::from_xyz(10.0, -20.0, 0.5), 3.0);
        assert_eq!(t.scale, Vec3::new(3.0, 3.0, DEPTH_SQUASH));
        assert_eq!(t.translation, Vec3::new(10.0, -20.0, 0.5));
        // The deepest spread a 3D effect is likely to have stays inside the
        // element's gap in the stacking order.
        assert!(1000.0 * DEPTH_SQUASH < STACK_STEP - PARTICLE_DEPTH);
    }
}
