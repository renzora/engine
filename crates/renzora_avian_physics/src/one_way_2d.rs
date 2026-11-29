//! One-way 2D colliders: platforms you jump up through and land on.
//!
//! A collider whose `CollisionShapeData::one_way` is set gets [`OneWay2d`] and
//! asks avian for its contact hook. The hook keeps a contact only when the
//! other body meets the platform from above, that is when the contact normal
//! points along the platform's up. Anything else is let through, and the body
//! is remembered as passing until it no longer overlaps the platform, so a
//! character jumping up through it is not caught by its top face half way.
//!
//! The same approach as avian's own one-way platform example. Avian allows one
//! set of hooks per world, and this is the 2D world's.

use avian2d::prelude::*;
use bevy::ecs::system::lifetimeless::Read;
use bevy::ecs::system::SystemParam;
use bevy::platform::collections::HashSet;
use bevy::prelude::*;
use renzora_physics_api::physics::{CollisionShapeData, ResolvedCollider, RuntimePhysics, RuntimePhysics2d};

/// A one-way collider, and the bodies passing through it right now.
#[derive(Component, Default)]
pub struct OneWay2d(HashSet<Entity>);

/// The 2D world's collision hooks.
#[derive(SystemParam)]
pub struct OneWayHooks<'w, 's> {
    platforms: Query<'w, 's, (Read<OneWay2d>, Read<GlobalTransform>)>,
}

impl CollisionHooks for OneWayHooks<'_, '_> {
    fn modify_contacts(&self, contacts: &mut ContactPair, commands: &mut Commands) -> bool {
        // Which side is the platform. A normal points from collider 1 to
        // collider 2, so seen from the platform it is flipped when the
        // platform is collider 2.
        let (platform, other, flip) = if self.platforms.contains(contacts.collider1) {
            (contacts.collider1, contacts.collider2, false)
        } else if self.platforms.contains(contacts.collider2) {
            (contacts.collider2, contacts.collider1, true)
        } else {
            return true;
        };
        // A one-way platform against another one: plain collision.
        if self.platforms.contains(other) {
            return true;
        }
        let Ok((one_way, transform)) = self.platforms.get(platform) else { return true };

        if one_way.0.contains(&other) {
            let overlapping =
                contacts.manifolds.iter().any(|m| m.points.iter().any(|p| p.penetration > 0.0));
            if overlapping {
                return false;
            }
            commands.queue(move |w: &mut World| {
                if let Some(mut p) = w.get_mut::<OneWay2d>(platform) {
                    p.0.remove(&other);
                }
            });
        }

        let up = transform.up().truncate();
        let from_above = contacts.manifolds.iter().all(|m| {
            let n = if flip { -m.normal } else { m.normal };
            n.length() > f32::EPSILON && n.dot(up) >= 0.5
        });
        if from_above {
            return true;
        }
        commands.queue(move |w: &mut World| {
            if let Some(mut p) = w.get_mut::<OneWay2d>(platform) {
                p.0.insert(other);
            }
        });
        false
    }
}

/// Keep [`OneWay2d`] in step with the collider's data.
#[allow(clippy::type_complexity)]
pub(crate) fn sync_one_way(
    mut commands: Commands,
    colliders: Query<
        (Entity, &CollisionShapeData, Has<OneWay2d>),
        (
            With<RuntimePhysics>,
            With<RuntimePhysics2d>,
            // The resolved collider is what `sync_colliders` keys on: it
            // changes once the collider is wired into the 2D world, which is
            // later than the data and the runtime marker are added.
            Or<(Changed<CollisionShapeData>, Changed<ResolvedCollider>)>,
        ),
    >,
) {
    for (entity, shape, has) in &colliders {
        // The hook flag itself is on every 2D collider (`sync_colliders`).
        match (shape.one_way, has) {
            (true, false) => {
                commands.entity(entity).try_insert(OneWay2d::default());
            }
            (false, true) => {
                commands.entity(entity).try_remove::<OneWay2d>();
            }
            _ => {}
        }
    }
}
