//! The **Terrain** tool: autotile painting.
//!
//! With a terrain picked in the Tilemap panel, a left-drag marks cells as that
//! terrain and every marked cell shows the tile its neighbours call for (see
//! `renzora_tilemap::terrain`). Each stamp re-picks the cell and its eight
//! neighbours, so drawing a path widens its edges and corners as it goes, and
//! `Alt` (or Erase mode) removes cells and lets the neighbours close up.
//!
//! The painter is exclusive and sits between the stroke snapshot systems, so a
//! whole drag is one undo step like any other stroke.

use std::collections::{HashMap, HashSet};

use bevy::ecs::system::SystemState;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use renzora_project_api::PlayModeState;
use renzora_scene_api::{
    EditorCamera2d, Node2d, SpriteAtlasRegion, SpriteCustomSize, SpriteImagePath, SpriteLook, SpriteSheet,
};
use renzora_tilemap::terrain::{cell_salt, neighbour_mask, DIRECTIONS};
use renzora_tilemap::{TileObject, TilemapLayer, TilemapPaintLayer, TilemapTile, TilesetHandle};
use renzora_viewport_api::{ViewportSettings, ViewportState, ViewportView};

use crate::{
    cursor_to_world, entity_footprint, line_cells, object_covers, ActivePaintLayer, ActiveTilemap,
    BrushTransform, TilemapPaintMode, TilemapTool,
};

/// Which of the active tilemap's terrains the Terrain tool paints, by index
/// into `TilemapLayer::terrains`. Reset when the tilemap changes or the index
/// falls off the end (a terrain was deleted).
#[derive(Resource, Default)]
pub struct ActiveTerrain {
    pub index: Option<usize>,
    pub tilemap: Option<Entity>,
}

/// While on, palette clicks set the active terrain's neighbour bits instead of
/// picking a brush.
#[derive(Resource, Default)]
pub struct TerrainEditing(pub bool);

/// Per-stroke state for the painter.
#[derive(Resource, Default)]
struct TerrainStroke {
    last: Option<IVec2>,
    painting: bool,
    warned: bool,
}

pub(crate) fn register(app: &mut App) {
    app.init_resource::<ActiveTerrain>()
        .init_resource::<TerrainEditing>()
        .init_resource::<TerrainStroke>();
    app.add_systems(
        Update,
        (
            keep_active_terrain_valid.run_if(terrain_pick_held),
            draw_terrain_cursor.run_if(terrain_tool_live),
        )
            .run_if(in_state(renzora_project_api::SplashState::Editor)),
    );
}

/// Run condition for [`keep_active_terrain_valid`]: something it could find
/// stale. With no terrain picked, editing off and the pick already following
/// the active tilemap, its body has nothing to drop.
fn terrain_pick_held(tilemap: Res<ActiveTilemap>, active: Res<ActiveTerrain>, editing: Res<TerrainEditing>) -> bool {
    active.index.is_some() || active.tilemap != tilemap.0 || editing.0
}

/// Run condition for the Terrain tool's viewport work: the tool is up and
/// painting is live, the first thing its systems check.
fn terrain_tool_live(tool: Res<TilemapTool>, paint: Res<TilemapPaintMode>) -> bool {
    *tool == TilemapTool::Terrain && paint.active
}

/// Drop the active terrain when its tilemap is no longer the active one or the
/// terrain was deleted.
fn keep_active_terrain_valid(
    tilemap: Res<ActiveTilemap>,
    layers: Query<&TilemapLayer>,
    mut active: ResMut<ActiveTerrain>,
    mut editing: ResMut<TerrainEditing>,
) {
    let count = tilemap.0.and_then(|e| layers.get(e).ok()).map_or(0, |l| l.terrains.len());
    let stale = active.tilemap != tilemap.0 || active.index.is_some_and(|i| i >= count);
    if stale && (active.index.is_some() || active.tilemap != tilemap.0) {
        active.index = None;
        active.tilemap = tilemap.0;
    }
    if active.index.is_none() && editing.0 {
        editing.0 = false;
    }
}

/// Everything a stamp needs about the layer being painted.
struct Target {
    root: Entity,
    cell: IVec2,
    /// The tilemap's config, which places each tile on its grid.
    layer: TilemapLayer,
    cols: u32,
    rows: u32,
    image: Handle<Image>,
    path: String,
}

/// Resolve the cell under the cursor and the layer a stroke writes to, as
/// `paint_tiles` does: the active paint layer when it belongs to the tilemap,
/// else the tilemap itself. `None` when there is nothing to paint (no cursor,
/// atlas still loading, or the paint layer is locked).
fn resolve_target(world: &mut World, tilemap: Entity) -> Option<Target> {
    type Params<'w, 's> = (
        Res<'w, ViewportState>,
        Query<'w, 's, &'static Window, With<PrimaryWindow>>,
        Query<'w, 's, (&'static Camera, &'static GlobalTransform), With<EditorCamera2d>>,
        Query<'w, 's, (&'static TilemapLayer, &'static TilesetHandle, &'static GlobalTransform)>,
        Res<'w, Assets<Image>>,
        Res<'w, ActivePaintLayer>,
        Query<'w, 's, (&'static TilemapPaintLayer, &'static ChildOf)>,
    );
    let mut state: SystemState<Params> = SystemState::new(world);
    let (vs, windows, cameras, layers, images, active_layer, paint_layers) = state.get(world).ok()?;
    let (layer, tileset, gt) = layers.get(tilemap).ok()?;
    if !layer.grid().is_valid() {
        return None;
    }
    let cursor = windows.single().ok()?.cursor_position()?;
    let (camera, cam_gt) = cameras.single().ok()?;
    let local = cursor_to_world(cursor, &vs, camera, cam_gt)? - gt.translation().truncate();
    let img = images.get(&tileset.image)?.size_f32();
    let atlas_px = layer.atlas_tile_px.max(1) as f32;
    let root = match active_layer.0.and_then(|e| paint_layers.get(e).ok().map(|p| (e, p))) {
        Some((_, (pl, _))) if pl.locked => return None,
        Some((e, (_, child_of))) if child_of.parent() == tilemap => e,
        _ => tilemap,
    };
    Some(Target {
        root,
        cell: layer.cell_at(local),
        layer: layer.clone(),
        cols: layer.effective_columns(img.x).max(1),
        rows: ((img.y / atlas_px).floor() as u32).max(1),
        image: tileset.image.clone(),
        path: layer.tileset_path.clone(),
    })
}

/// Paint or erase terrain cells along the drag. Exclusive; runs every frame
/// between `tilemap_stroke_begin` and `tilemap_stroke_end`.
pub(crate) fn paint_terrain(world: &mut World) {
    let tool = *world.resource::<TilemapTool>();
    let paint = world.get_resource::<TilemapPaintMode>().map(|p| (p.active, p.erase));
    let in_2d = world
        .get_resource::<ViewportSettings>()
        .is_some_and(|s| s.viewport_view == ViewportView::Two);
    let playing = world.get_resource::<PlayModeState>().is_some_and(|p| p.is_in_play_mode());
    let mouse = world.resource::<ButtonInput<MouseButton>>();
    let (pressed, just_pressed) = (mouse.pressed(MouseButton::Left), mouse.just_pressed(MouseButton::Left));

    let Some((true, erase_mode)) = paint else {
        *world.resource_mut::<TerrainStroke>() = TerrainStroke::default();
        return;
    };
    if tool != TilemapTool::Terrain || !in_2d || playing || !pressed {
        *world.resource_mut::<TerrainStroke>() = TerrainStroke::default();
        return;
    }
    if just_pressed {
        let hovered = world.get_resource::<ViewportState>().is_some_and(|v| v.hovered);
        *world.resource_mut::<TerrainStroke>() = TerrainStroke { last: None, painting: hovered, warned: false };
    }
    if !world.resource::<TerrainStroke>().painting {
        return;
    }
    let Some(tilemap) = world.resource::<ActiveTilemap>().0 else { return };
    let index = {
        let active = world.resource::<ActiveTerrain>();
        active.index.filter(|_| active.tilemap == Some(tilemap))
    };
    let Some(terrain) = index.and_then(|i| world.get::<TilemapLayer>(tilemap)?.terrains.get(i).cloned()) else {
        warn_once(world, "Pick a terrain in the Tilemap panel to paint with the Terrain tool.");
        return;
    };
    if terrain.tiles.is_empty() {
        warn_once(
            world,
            &format!("\"{}\" has no tiles yet. Turn on terrain editing in the Tilemap panel and click tiles to add them.", terrain.name),
        );
        return;
    }
    let Some(target) = resolve_target(world, tilemap) else { return };
    let cell = target.cell;
    let from = {
        let mut stroke = world.resource_mut::<TerrainStroke>();
        if stroke.last == Some(cell) {
            return;
        }
        let from = stroke.last.unwrap_or(cell);
        stroke.last = Some(cell);
        from
    };
    let keys = world.resource::<ButtonInput<KeyCode>>();
    let erase = erase_mode || keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);
    apply(world, &target, &terrain, &line_cells(from, cell), erase);
}

fn warn_once(world: &mut World, message: &str) {
    let mut stroke = world.resource_mut::<TerrainStroke>();
    if !stroke.warned {
        stroke.warned = true;
        renzora_log_api::console_warn("Tilemap", message.to_string());
    }
}

/// Mark (or clear) `cells` as `terrain` and re-pick every terrain cell they
/// touch.
fn apply(world: &mut World, target: &Target, terrain: &renzora_tilemap::TileTerrain, cells: &[IVec2], erase: bool) {
    // The layer's single tiles by cell, and the cells its objects cover (an
    // object is never part of a terrain and is never painted over).
    let mut singles: HashMap<IVec2, (Entity, u32)> = HashMap::new();
    let mut covered: Vec<(IVec2, u32, u32)> = Vec::new();
    let mut q = world.query::<(
        Entity,
        &TilemapTile,
        &ChildOf,
        Option<&SpriteSheet>,
        Option<&SpriteAtlasRegion>,
        Option<&TileObject>,
    )>();
    for (e, t, parent, sheet, region, object) in q.iter(world) {
        if parent.parent() != target.root {
            continue;
        }
        let at = IVec2::new(t.x, t.y);
        match entity_footprint(region, object) {
            Some((w, h)) => covered.push((at, w, h)),
            None => {
                singles.insert(at, (e, sheet.map_or(u32::MAX, |s| s.frame)));
            }
        }
    }
    let is_covered = |c: IVec2| covered.iter().any(|(a, w, h)| object_covers(*a, *w, *h, c));

    // Which cells are this terrain once the stroke is applied.
    let mut members: HashSet<IVec2> =
        singles.iter().filter(|(_, (_, f))| terrain.contains(*f)).map(|(c, _)| *c).collect();
    let mut removed: Vec<Entity> = Vec::new();
    for &c in cells {
        if is_covered(c) {
            continue;
        }
        if erase {
            members.remove(&c);
            if let Some((e, _)) = singles.remove(&c) {
                removed.push(e);
            }
        } else {
            members.insert(c);
        }
    }
    for e in removed {
        if let Ok(ent) = world.get_entity_mut(e) {
            ent.despawn();
        }
    }

    // The stroke's cells and their neighbours: everything whose mask may have
    // changed.
    let mut dirty: HashSet<IVec2> = HashSet::new();
    for &c in cells {
        dirty.insert(c);
        for (_, offset) in DIRECTIONS {
            dirty.insert(c + offset);
        }
    }
    let ts = target.layer.tile_size;
    for c in dirty {
        if !members.contains(&c) {
            continue;
        }
        let mask = neighbour_mask(c, |n| members.contains(&n));
        let Some(frame) = terrain.choose(mask, cell_salt(c)) else { continue };
        let sheet = SpriteSheet { hframes: target.cols, vframes: target.rows, frame };
        // No turn: autotiled tiles are drawn as authored.
        let (transform, y_sort) = crate::tile_transform(&target.layer, c, Vec2::splat(ts), Vec2::ZERO, BrushTransform::default());
        match singles.get(&c) {
            Some(&(e, current)) => {
                // Autotiled tiles are drawn as authored, so a turn or flip
                // left by the brush is cleared.
                let unchanged = current == frame
                    && world.get::<SpriteSheet>(e) == Some(&sheet)
                    && world.get::<Transform>(e).is_some_and(|t| t.rotation == Quat::IDENTITY)
                    && world.get::<SpriteImagePath>(e).is_some_and(|p| p.0 == target.path);
                if unchanged {
                    continue;
                }
                let look = world.get::<SpriteLook>(e).copied().map(|mut l| {
                    l.flip_x = false;
                    l.flip_y = false;
                    l
                });
                let mut entity = world.entity_mut(e);
                entity.insert((sheet, transform));
                if entity.get::<SpriteImagePath>().is_none_or(|p| p.0 != target.path) {
                    entity.insert(SpriteImagePath(target.path.clone()));
                }
                if let Some(look) = look {
                    entity.insert(look);
                }
                if let Some(y) = y_sort {
                    entity.insert(y);
                }
            }
            None => {
                let e = world
                    .spawn((
                        Name::new(format!("Tile ({}, {})", c.x, c.y)),
                        Node2d,
                        TilemapTile { x: c.x, y: c.y },
                        transform,
                        Visibility::default(),
                        Sprite { image: target.image.clone(), custom_size: Some(Vec2::splat(ts)), ..default() },
                        SpriteImagePath(target.path.clone()),
                        SpriteCustomSize(Vec2::splat(ts)),
                        sheet,
                        ChildOf(target.root),
                    ))
                    .id();
                if let Some(y) = y_sort {
                    world.entity_mut(e).insert(y);
                }
            }
        }
    }
}

/// Outline the cell under the cursor while the Terrain tool is up; the brush
/// ghost does not apply, since the tile shown depends on the neighbours.
#[allow(clippy::too_many_arguments)]
fn draw_terrain_cursor(
    mut gizmos: Gizmos,
    tool: Res<TilemapTool>,
    paint: Res<TilemapPaintMode>,
    tilemap: Res<ActiveTilemap>,
    viewport: Option<Res<ViewportState>>,
    settings: Option<Res<ViewportSettings>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cameras: Query<(&Camera, &GlobalTransform), With<EditorCamera2d>>,
    layers: Query<(&TilemapLayer, &GlobalTransform)>,
    keys: Res<ButtonInput<KeyCode>>,
) {
    if *tool != TilemapTool::Terrain || !paint.active {
        return;
    }
    if settings.is_none_or(|s| s.viewport_view != ViewportView::Two) {
        return;
    }
    let Some(vs) = viewport.filter(|v| v.hovered) else { return };
    let Some((layer, gt)) = tilemap.0.and_then(|e| layers.get(e).ok()) else { return };
    let grid = layer.grid();
    if !grid.is_valid() {
        return;
    }
    let Some(cursor) = windows.single().ok().and_then(|w| w.cursor_position()) else { return };
    let Ok((camera, cam_gt)) = cameras.single() else { return };
    let Some(world) = cursor_to_world(cursor, &vs, camera, cam_gt) else { return };
    let origin = gt.translation().truncate();
    let cell = grid.cell_at(world - origin);
    let erase = paint.erase || keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);
    let color = if erase { Color::srgb(1.0, 0.3, 0.3) } else { Color::srgb(0.35, 0.9, 0.45) };
    for [a, b] in grid.region_edges(cell, cell) {
        gizmos.line_2d(a + origin, b + origin, color);
    }
}
