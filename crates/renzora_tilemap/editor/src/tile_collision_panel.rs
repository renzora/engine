//! A solid tile's shape and one-way switch, in the Tilemap panel's header.
//!
//! Shown beside the wall button while the palette pick is one solid tile: a
//! dropdown of shapes (full, the four halves, four slopes) and a one-way
//! toggle. Each change is an undo step on the tilemap's `TilemapLayer`, and
//! the colliders rebuild from it everywhere the tile is painted.

use bevy::prelude::*;

use renzora_ember::font::EmberFonts;
use renzora_ember::reactive::tracked::bind_2way;
use renzora_ember::reactive::Rx;
use renzora_ember::theme::{accent, rgb, text_muted};
use renzora_ember::widgets::{dropdown, icon_button, HoverTooltip};
use renzora_ember::UiInteraction;
use renzora_project_api::SplashState;
use renzora_tilemap::{TileCollision, TileShape, TilemapLayer};

use crate::panel::edit_undoable;
use crate::{ActiveTilemap, TilemapBrush};

/// The wrapper shown while the pick is one solid tile.
#[derive(Component)]
struct TileShapeWrap;

/// The one-way toggle.
#[derive(Component)]
struct OneWayBtn;

pub(crate) fn register(app: &mut App) {
    app.add_systems(
        Update,
        (sync_visibility, one_way_click, one_way_highlight)
            .run_if(in_state(SplashState::Editor))
            // The section lives in the Tilemap panel and all three only touch
            // its widgets; both syncs recompute from state when it shows again.
            .run_if(renzora_ember::dock::panel_active(crate::panel::PANEL)),
    );
}

/// The active tilemap and the picked atlas cell, when the pick is one tile
/// that is marked solid.
fn picked_solid(world: &World) -> Option<(Entity, u32)> {
    let tilemap = world.get_resource::<ActiveTilemap>()?.0?;
    let brush = world.get_resource::<TilemapBrush>()?;
    if brush.selected.len() != 1 {
        return None;
    }
    let cell = brush.row * brush.atlas_cols.max(1) + brush.col;
    world.get::<TilemapLayer>(tilemap)?.solid_tiles.contains(&cell).then_some((tilemap, cell))
}

/// [`picked_solid`] for a reactive read.
fn picked_solid_rx(world: &Rx) -> Option<(Entity, u32)> {
    let tilemap = world.get_resource::<ActiveTilemap>()?.0?;
    let brush = world.get_resource::<TilemapBrush>()?;
    if brush.selected.len() != 1 {
        return None;
    }
    let cell = brush.row * brush.atlas_cols.max(1) + brush.col;
    world.get::<TilemapLayer>(tilemap)?.solid_tiles.contains(&cell).then_some((tilemap, cell))
}

/// Set a tile's shape and one-way flag; a full two-way tile needs no entry.
pub(crate) fn set_collision(layer: &mut TilemapLayer, cell: u32, shape: TileShape, one_way: bool) {
    layer.tile_collisions.retain(|c| c.cell != cell);
    if shape != TileShape::Full || one_way {
        layer.tile_collisions.push(TileCollision { cell, shape, one_way });
    }
}

pub(crate) fn build(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let wrap = commands
        .spawn((
            Node {
                display: Display::None,
                align_items: AlignItems::Center,
                column_gap: Val::Px(2.0),
                ..default()
            },
            TileShapeWrap,
        ))
        .id();
    let labels: Vec<&str> = TileShape::ALL.iter().map(|s| s.label()).collect();
    let shape = dropdown(commands, fonts, &labels, 0);
    bind_2way(
        commands,
        shape,
        |w: &Rx| -> usize {
            picked_solid_rx(w)
                .and_then(|(tm, cell)| {
                    let (shape, _) = w.get::<TilemapLayer>(tm)?.collision_of(cell);
                    TileShape::ALL.iter().position(|s| *s == shape)
                })
                .unwrap_or(0)
        },
        |w: &mut World, i: &usize| {
            let Some((tm, cell)) = picked_solid(w) else { return };
            let shape = TileShape::ALL.get(*i).copied().unwrap_or_default();
            let Some((current, one_way)) = w.get::<TilemapLayer>(tm).map(|l| l.collision_of(cell)) else { return };
            if current != shape {
                edit_undoable::<TilemapLayer>(w, tm, "Tile shape", |l| set_collision(l, cell, shape, one_way));
            }
        },
    );
    let one_way = icon_button(commands, fonts, "arrow-fat-line-up");
    commands.entity(one_way).insert((
        OneWayBtn,
        HoverTooltip::new("One-way: stood on from above, passed through from below and the sides"),
    ));
    commands.entity(wrap).add_children(&[shape, one_way]);
    wrap
}

fn sync_visibility(
    tilemap: Res<ActiveTilemap>,
    brush: Res<TilemapBrush>,
    layers: Query<&TilemapLayer>,
    mut wraps: Query<&mut Node, With<TileShapeWrap>>,
) {
    let cell = brush.row * brush.atlas_cols.max(1) + brush.col;
    let want = brush.selected.len() == 1
        && tilemap.0.and_then(|e| layers.get(e).ok()).is_some_and(|l| l.solid_tiles.contains(&cell));
    let display = if want { Display::Flex } else { Display::None };
    for mut node in &mut wraps {
        if node.display != display {
            node.display = display;
        }
    }
}

fn one_way_click(buttons: Query<&UiInteraction, (With<OneWayBtn>, Changed<UiInteraction>)>, mut commands: Commands) {
    if !buttons.iter().any(|i| *i == UiInteraction::Pressed) {
        return;
    }
    commands.queue(|w: &mut World| {
        let Some((tm, cell)) = picked_solid(w) else { return };
        edit_undoable::<TilemapLayer>(w, tm, "One-way tile", |l| {
            let (shape, one_way) = l.collision_of(cell);
            set_collision(l, cell, shape, !one_way);
        });
    });
}

/// Light the one-way icon while the picked tile is one-way.
fn one_way_highlight(
    tilemap: Res<ActiveTilemap>,
    brush: Res<TilemapBrush>,
    layers: Query<&TilemapLayer>,
    buttons: Query<&Children, With<OneWayBtn>>,
    mut icons: Query<&mut TextColor>,
) {
    let cell = brush.row * brush.atlas_cols.max(1) + brush.col;
    let on = tilemap.0.and_then(|e| layers.get(e).ok()).is_some_and(|l| l.collision_of(cell).1);
    let want = TextColor(rgb(if on { accent() } else { text_muted() }));
    for children in &buttons {
        for child in children.iter() {
            if let Ok(mut color) = icons.get_mut(child) {
                if *color != want {
                    *color = want;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_two_way_tile_keeps_no_entry() {
        let mut layer = TilemapLayer::default();
        set_collision(&mut layer, 3, TileShape::SlopeUpLeft, false);
        set_collision(&mut layer, 3, TileShape::SlopeUpLeft, true);
        assert_eq!(layer.tile_collisions.len(), 1, "replaced, not added twice");
        set_collision(&mut layer, 3, TileShape::Full, false);
        assert!(layer.tile_collisions.is_empty());
    }
}
