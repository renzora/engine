//! "New Tile Layer" in the Hierarchy panel's footer.
//!
//! In 2D the Hierarchy is the draw order, so a tile layer is made where the
//! layers are: from the Hierarchy, next to what is selected. With a tilemap (or
//! anything inside one) selected it adds a paint layer to that tilemap; with
//! nothing tilemap-related selected it starts a new, empty tilemap, which the
//! Tilemap panel then offers a tileset slot for.

use bevy::prelude::*;

use renzora_editor_api::{
    place_above, place_above_selection, place_first_in, AppEditorExt, EditorSelection,
    HierarchyFooterButton, HierarchyRenameRequest,
};
use renzora_scene_api::Node2d;
use renzora_tilemap::{TilemapLayer, TilemapPaintLayer, PAINT_LAYER_Z_STEP};

use crate::{ActivePaintLayer, ActiveTilemap};

pub(crate) fn register(app: &mut App) {
    app.register_hierarchy_footer_button(
        HierarchyFooterButton::new("tilemap.new_layer", "stack-plus", "New Tile Layer")
            // After New Group, before Duplicate.
            .order(10)
            .visible_if(crate::is_2d_view)
            .on_activate(new_tile_layer),
    );
}

/// The tilemap `entity` belongs to: itself, or its nearest ancestor that is one.
fn owning_tilemap(world: &World, entity: Entity) -> Option<Entity> {
    let mut cur = Some(entity);
    while let Some(e) = cur {
        if world.get::<TilemapLayer>(e).is_some() {
            return Some(e);
        }
        cur = world.get::<ChildOf>(e).map(|c| c.parent());
    }
    None
}

fn new_tile_layer(world: &mut World) {
    let selected = world.get_resource::<EditorSelection>().and_then(|s| s.get());
    let created = match selected.and_then(|e| owning_tilemap(world, e)) {
        Some(tilemap) => add_paint_layer(world, tilemap, selected),
        None => add_tilemap(world),
    };
    if let Some(sel) = world.get_resource::<EditorSelection>() {
        sel.set(Some(created));
    }
    renzora_undo::record_spawned(world, &[created], "New tile layer");
    HierarchyRenameRequest::request(world, created);
}

/// A paint layer in `tilemap`: directly above `selected` when that is one of
/// its layers, otherwise at the top of the tilemap. Named and numbered the way
/// the Tilemap panel's "+ add layer" does it, and made the paint target.
fn add_paint_layer(world: &mut World, tilemap: Entity, selected: Option<Entity>) -> Entity {
    let (top_order, count) = {
        let mut q = world.query::<(&TilemapPaintLayer, &ChildOf)>();
        q.iter(world)
            .filter(|(_, c)| c.parent() == tilemap)
            .fold((0, 0), |(top, n), (pl, _)| (top.max(pl.order), n + 1))
    };
    let selected_layer = selected.filter(|&s| {
        world.get::<ChildOf>(s).is_some_and(|c| c.parent() == tilemap) && world.get::<TilemapPaintLayer>(s).is_some()
    });
    // The Hierarchy decides the stacking now; `order` is kept roughly in step
    // (higher is nearer the top) for whatever still reads it.
    let order = match selected_layer.and_then(|s| world.get::<TilemapPaintLayer>(s)) {
        Some(below) => below.order + 1,
        None if count == 0 => 1,
        None => top_order + 1,
    };
    let layer = world
        .spawn((
            Name::new(format!("Layer {}", count + 1)),
            Node2d,
            TilemapPaintLayer {
                order,
                ..Default::default()
            },
            Transform::from_xyz(0.0, 0.0, order as f32 * PAINT_LAYER_Z_STEP),
            Visibility::default(),
        ))
        .id();
    match selected_layer {
        Some(s) => place_above(world, layer, Some(s)),
        None => place_first_in(world, layer, Some(tilemap)),
    }
    world.resource_mut::<ActiveTilemap>().0 = Some(tilemap);
    world.resource_mut::<ActivePaintLayer>().0 = Some(layer);
    layer
}

/// A new, empty tilemap above the selection. It has no tileset yet; the
/// Tilemap panel shows a drop slot for one.
fn add_tilemap(world: &mut World) -> Entity {
    let tilemap = world
        .spawn((
            Name::new("Tilemap"),
            Transform::default(),
            Visibility::default(),
            Node2d,
            TilemapLayer::default(),
        ))
        .id();
    place_above_selection(world, tilemap);
    world.resource_mut::<ActiveTilemap>().0 = Some(tilemap);
    world.resource_mut::<ActivePaintLayer>().0 = None;
    tilemap
}
