//! The 2D shapes the Shape Library offers, and the drag that places one.
//!
//! The library lists these and the 2D view drops them, and neither knows what a
//! 2D shape is: the crate that owns the shape registers each entry with a spawn
//! function. That keeps the library and the viewport off the shape crate, as
//! the 3D shapes keep them off the engine's mesh generators through
//! `ShapeRegistry`.

use bevy::prelude::*;

/// One 2D shape in the library.
#[derive(Clone)]
pub struct Shape2dEntry {
    /// Stable id, as the drag carries it.
    pub id: &'static str,
    pub name: &'static str,
    /// Phosphor icon name for the tile.
    pub icon: &'static str,
    /// Spawn the shape at the origin, named, and return it. The caller moves it
    /// to where it was dropped and records the undo step.
    pub spawn: fn(&mut World) -> Entity,
}

/// Every 2D shape the library offers, in the order registered.
#[derive(Resource, Default)]
pub struct Shape2dCatalogue {
    pub entries: Vec<Shape2dEntry>,
}

impl Shape2dCatalogue {
    pub fn get(&self, id: &str) -> Option<&Shape2dEntry> {
        self.entries.iter().find(|e| e.id == id)
    }
}

/// A 2D shape dragged from the library. Set by the library when a drag starts;
/// the viewport places it on release over the view, and clears it either way.
#[derive(Resource, Default)]
pub struct Shape2dDrag {
    pub dragging: Option<&'static str>,
}

/// Spawn the catalogue entry `id` at `position` in the 2D world, select it, and
/// put it on the undo stack. `None` if there is no such entry.
///
/// One function for both ways a shape is added (a click puts it at the origin,
/// a drop under the cursor), so they cannot come out differently.
pub fn place_shape_2d(world: &mut World, id: &str, position: Vec2) -> Option<Entity> {
    let spawn = world.get_resource::<Shape2dCatalogue>()?.get(id)?.spawn;
    let entity = spawn(world);
    if let Some(mut t) = world.get_mut::<Transform>(entity) {
        t.translation.x = position.x;
        t.translation.y = position.y;
    }
    if let Some(sel) = world.get_resource::<crate::EditorSelection>() {
        sel.set(Some(entity));
    }
    Some(entity)
}
