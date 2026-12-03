//! The tilemap's Select tool: a box of cells to copy, cut, paste or delete.
//!
//! Drag in the view to select cells on the layer being painted. Then:
//!
//! | Key | What it does |
//! |---|---|
//! | `Ctrl+C` | Copy the selected tiles |
//! | `Ctrl+X` | Copy them and clear the cells |
//! | `Delete` | Clear the cells |
//! | `Ctrl+V` | Pick up the copy: it follows the cursor and each click stamps it |
//! | `Esc` | Put the copy down, or clear the selection |
//!
//! Every change is one undo step. A tile is in the selection when its cell is;
//! an object belongs to the cell it is anchored at (its top-left).
//!
//! The copy is the tiles' saved state (`TileSnap`), the same record tile undo
//! keeps, so a pasted tile is exactly the copied one moved: its frame, flip,
//! tint, sort pivot and collider all come with it.
//!
//! These keys also mean copy, paste and delete for *entities*. While the tool
//! has something to act on, it takes the key in `PreUpdate` and clears it, so
//! the entity shortcuts in `Update` never see it. A shared "suppress" flag
//! cannot do this reliably: several panels write it every frame and overwrite
//! one another (see the asset browser's delete).

use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use renzora_project_api::{InputFocusState, PlayModeState, SplashState};
use renzora_scene_api::EditorCamera2d;
use renzora_tilemap::{TileGrid, TilemapLayer, TilemapPaintLayer, TilemapTile};
use renzora_viewport_api::{ViewportSettings, ViewportState, ViewportView};

use crate::{
    capture_layer_tiles, cursor_to_world, entity_footprint, restore_tilemap, spawn_tile, ActivePaintLayer,
    ActiveTilemap, TileSnap, TilemapLayerSnapshot, TilemapPaintMode, TilemapTool,
};

const MARQUEE: Color = Color::srgb(0.35, 0.8, 1.0);
const GHOST: Color = Color::srgba(1.0, 1.0, 1.0, 0.7);

/// The selected box, in cells, on the layer it was made on.
#[derive(Resource, Default)]
pub(crate) struct TileSelection {
    layer: Option<Entity>,
    a: IVec2,
    b: IVec2,
    dragging: bool,
}

impl TileSelection {
    fn rect(&self) -> Option<(Entity, IVec2, IVec2)> {
        self.layer.map(|l| (l, self.a.min(self.b), self.a.max(self.b)))
    }
}

/// What was copied: each tile with its cell made relative to the box's
/// top-left, the box's size in cells (for the paste ghost), and where that
/// top-left was. A tile's position is kept as copied, so a paste moves it by
/// how far the new top-left is from the old one.
#[derive(Resource, Default)]
pub(crate) struct TileClipboard {
    tiles: Vec<TileSnap>,
    size: IVec2,
    origin: IVec2,
}

/// Whether the copy is picked up, following the cursor until a click stamps it.
#[derive(Resource, Default)]
pub(crate) struct TilePasting(bool);

pub(crate) fn register(app: &mut App) {
    app.init_resource::<TileSelection>()
        .init_resource::<TileClipboard>()
        .init_resource::<TilePasting>()
        // After the input systems, which write this frame's presses: before
        // them there is nothing to take yet.
        //
        // Both pointer and key systems are exclusive, so an ungated one is a
        // sync point for its whole schedule every frame. Each is gated on the
        // Select tool being up, plus the one piece of state its body clears
        // when the tool is down (the paste flag, the drag flag), so that
        // clearing still happens on the frame the tool is put away.
        .add_systems(
            PreUpdate,
            select_keys
                .after(bevy::input::InputSystems)
                .run_if(in_state(SplashState::Editor))
                .run_if(select_tool_live.or_else(pasting)),
        )
        .add_systems(
            Update,
            (
                select_pointer.run_if(select_tool_live.or_else(dragging_selection)),
                draw_selection.run_if(select_tool_live),
            )
                .chain()
                .after(renzora_viewport_api::Camera2dControlSystems)
                .run_if(in_state(SplashState::Editor)),
        );
}

/// Run condition: the Select tool is up while painting. Looser than
/// [`selecting`] (no view or play check), which the systems still make.
fn select_tool_live(tool: Res<TilemapTool>, paint: Res<TilemapPaintMode>) -> bool {
    *tool == TilemapTool::Select && paint.active
}

fn pasting(pasting: Res<TilePasting>) -> bool {
    pasting.0
}

fn dragging_selection(selection: Res<TileSelection>) -> bool {
    selection.dragging
}

/// The Select tool is up in Paint mode in the 2D view, outside play.
fn selecting(world: &World) -> bool {
    *world.resource::<TilemapTool>() == TilemapTool::Select
        && world.get_resource::<TilemapPaintMode>().is_some_and(|p| p.active)
        && world.get_resource::<ViewportSettings>().is_some_and(|s| s.viewport_view == ViewportView::Two)
        && !world.get_resource::<PlayModeState>().is_some_and(|p| p.is_in_play_mode())
}

/// The layer painting writes to: the active paint layer if it belongs to the
/// active tilemap and is not locked, otherwise the tilemap itself. `None` for a
/// locked layer, which takes nothing, as with painting.
fn target_layer(world: &World) -> Option<Entity> {
    let tilemap = world.get_resource::<ActiveTilemap>().and_then(|a| a.0)?;
    let Some(layer) = world.get_resource::<ActivePaintLayer>().and_then(|a| a.0) else {
        return Some(tilemap);
    };
    if world.get::<ChildOf>(layer).is_none_or(|c| c.parent() != tilemap) {
        return Some(tilemap);
    }
    if world.get::<TilemapPaintLayer>(layer).is_some_and(|p| p.locked) {
        return None;
    }
    Some(layer)
}

/// The cell under the cursor and the tilemap's grid.
fn pointer_cell(world: &mut World) -> Option<(IVec2, TileGrid, Vec2)> {
    let tilemap = world.get_resource::<ActiveTilemap>().and_then(|a| a.0)?;
    let grid = world.get::<TilemapLayer>(tilemap)?.grid();
    if !grid.is_valid() {
        return None;
    }
    let origin = world.get::<GlobalTransform>(tilemap)?.translation().truncate();
    let cursor = world.query_filtered::<&Window, With<PrimaryWindow>>().single(world).ok()?.cursor_position()?;
    let (camera, cam_gt) = {
        let mut q = world.query_filtered::<(&Camera, &GlobalTransform), With<EditorCamera2d>>();
        let (c, g) = q.single(world).ok()?;
        (c.clone(), *g)
    };
    let vs = world.get_resource::<ViewportState>()?;
    let p = cursor_to_world(cursor, vs, &camera, &cam_gt)? - origin;
    Some((grid.cell_at(p), grid, origin))
}

/// Tiles on `layer` whose cell is inside the box.
fn tiles_in(world: &mut World, layer: Entity, min: IVec2, max: IVec2) -> Vec<Entity> {
    let mut q = world.query::<(Entity, &TilemapTile, &ChildOf)>();
    q.iter(world)
        .filter(|(_, t, p)| p.parent() == layer && t.x >= min.x && t.x <= max.x && t.y >= min.y && t.y <= max.y)
        .map(|(e, ..)| e)
        .collect()
}

/// Record a change to `layer`'s tiles, from `before` to now, as one step.
fn record(world: &mut World, layer: Entity, before: Vec<TileSnap>, label: &str) {
    let after = capture_layer_tiles(world, layer);
    if before == after {
        return;
    }
    let ctx = renzora_undo::active_context(world);
    renzora_undo::record(
        world,
        ctx.clone(),
        Box::new(renzora_undo::SnapshotCmd {
            label: label.to_string(),
            before: TilemapLayerSnapshot { layer, tiles: before },
            after: TilemapLayerSnapshot { layer, tiles: after },
            restore: restore_tilemap,
            merge_key: None,
        }),
    );
    renzora_undo::seal(world, &ctx);
}

fn copy(world: &mut World) -> bool {
    let Some((layer, min, max)) = world.resource::<TileSelection>().rect() else { return false };
    let top_left = IVec2::new(min.x, max.y);
    let tiles: Vec<TileSnap> = capture_layer_tiles(world, layer)
        .into_iter()
        .filter(|t| t.tile.x >= min.x && t.tile.x <= max.x && t.tile.y >= min.y && t.tile.y <= max.y)
        .map(|mut t| {
            t.tile.x -= top_left.x;
            t.tile.y -= top_left.y;
            t
        })
        .collect();
    if tiles.is_empty() {
        return false;
    }
    *world.resource_mut::<TileClipboard>() = TileClipboard { tiles, size: max - min + IVec2::ONE, origin: top_left };
    true
}

fn clear_cells(world: &mut World, label: &str) {
    let Some((layer, min, max)) = world.resource::<TileSelection>().rect() else { return };
    let before = capture_layer_tiles(world, layer);
    for e in tiles_in(world, layer, min, max) {
        if let Ok(ent) = world.get_entity_mut(e) {
            ent.despawn();
        }
    }
    record(world, layer, before, label);
}

/// Stamp the copy with its top-left at `at`, replacing what is under it.
fn stamp(world: &mut World, layer: Entity, at: IVec2, grid: TileGrid) {
    let (tiles, origin) = {
        let c = world.resource::<TileClipboard>();
        (c.tiles.clone(), c.origin)
    };
    if tiles.is_empty() {
        return;
    }
    let before = capture_layer_tiles(world, layer);

    // The cells the paste covers, objects by their whole footprint, so what
    // was there is replaced rather than stacked under.
    let footprint = |t: &TileSnap| entity_footprint(t.atlas_region.as_ref(), t.object.as_ref()).unwrap_or((1, 1));
    let mut covered: Vec<(IVec2, IVec2)> = Vec::new(); // (min, max) per pasted tile
    for t in &tiles {
        let (w, h) = footprint(t);
        let anchor = at + IVec2::new(t.tile.x, t.tile.y);
        covered.push((IVec2::new(anchor.x, anchor.y - h as i32 + 1), IVec2::new(anchor.x + w as i32 - 1, anchor.y)));
    }
    let mut existing = world.query::<(Entity, &TilemapTile, &ChildOf, Option<&renzora_scene_api::SpriteAtlasRegion>, Option<&renzora_tilemap::TileObject>)>();
    let doomed: Vec<Entity> = existing
        .iter(world)
        .filter(|(_, _, p, ..)| p.parent() == layer)
        .filter(|(_, t, _, region, object)| {
            let (w, h) = entity_footprint(*region, *object).unwrap_or((1, 1));
            let (emin, emax) = (IVec2::new(t.x, t.y - h as i32 + 1), IVec2::new(t.x + w as i32 - 1, t.y));
            covered.iter().any(|(cmin, cmax)| emin.x <= cmax.x && emax.x >= cmin.x && emin.y <= cmax.y && emax.y >= cmin.y)
        })
        .map(|(e, ..)| e)
        .collect();
    for e in doomed {
        if let Ok(ent) = world.get_entity_mut(e) {
            ent.despawn();
        }
    }

    for t in &tiles {
        spawn_tile(world, layer, &placed(t, at, origin, grid));
    }
    record(world, layer, before, "Paste tiles");
}

/// A copied tile as it lands when the copy is stamped with its top-left at
/// `at`: its cell, name and position. Moved by whole cells from where it was
/// copied, so its place within its cell (an object's centre, a tile's) is kept
/// exactly. `t.tile` is relative to the copy's box, but the position is the
/// copied one, so the move is from the copied top-left `origin` to `at`. On
/// either grid shape a whole-cell move is the same offset for every cell, the
/// distance between the two cells' corners.
fn placed(t: &TileSnap, at: IVec2, origin: IVec2, grid: TileGrid) -> TileSnap {
    let cell = at + IVec2::new(t.tile.x, t.tile.y);
    let mut out = t.clone();
    out.transform.translation += (grid.corner(at.as_vec2()) - grid.corner(origin.as_vec2())).extend(0.0);
    out.tile = TilemapTile { x: cell.x, y: cell.y };
    out.name = if t.object.is_some() || t.atlas_region.is_some() {
        format!("Object ({}, {})", cell.x, cell.y)
    } else {
        format!("Tile ({}, {})", cell.x, cell.y)
    };
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A copied tile's cell is stored relative to the copied box, but its
    /// position is the one it was copied from. Moving it by the relative cell
    /// instead of by the distance between the two boxes lands the paste in
    /// the wrong place.
    #[test]
    fn a_pasted_tile_lands_where_the_click_put_the_box() {
        // A tile copied from cell (10, -3), the box's top-left being (9, -2),
        // so it sits one right of and one below the corner.
        let copied = TileSnap {
            tile: TilemapTile { x: 1, y: -1 },
            transform: Transform::from_xyz(10.0 * 16.0 + 8.0, -3.0 * 16.0 + 8.0, 0.0),
            name: "Tile (10, -3)".into(),
            image_path: None,
            custom_size: None,
            sheet: None,
            atlas_region: None,
            object: None,
            look: None,
            ysort: None,
            collider: None,
        };
        let p = placed(&copied, IVec2::new(2, 5), IVec2::new(9, -2), TileGrid::square(16.0));
        assert_eq!((p.tile.x, p.tile.y), (3, 4));
        // Cell (3, 4)'s centre, exactly as painting puts a tile there.
        assert_eq!(p.transform.translation.truncate(), Vec2::new(3.0 * 16.0 + 8.0, 4.0 * 16.0 + 8.0));
        assert_eq!(p.name, "Tile (3, 4)");
    }

    /// On an isometric grid the paste must land where painting would put the
    /// tile at its new cell, not move by a square-grid distance.
    #[test]
    fn an_isometric_paste_lands_on_its_new_diamond() {
        let layer = TilemapLayer { tile_size: 32.0, layout: renzora_tilemap::GridShape::Isometric, ..default() };
        let grid = layer.grid();
        let size = Vec2::splat(32.0);
        let at_cell = |c: IVec2| layer.tile_placement(c, (1, 1), size).translation;
        let copied = TileSnap {
            tile: TilemapTile { x: 0, y: 0 },
            transform: Transform::from_translation(at_cell(IVec2::new(4, 1)).extend(0.0)),
            name: "Tile (4, 1)".into(),
            image_path: None,
            custom_size: None,
            sheet: None,
            atlas_region: None,
            object: None,
            look: None,
            ysort: None,
            collider: None,
        };
        let p = placed(&copied, IVec2::new(-2, 3), IVec2::new(4, 1), grid);
        assert_eq!(p.transform.translation.truncate(), at_cell(IVec2::new(-2, 3)));
    }
}

/// Take and act on the select keys, before the entity shortcuts can see them.
fn select_keys(world: &mut World) {
    if !selecting(world) {
        world.resource_mut::<TilePasting>().0 = false;
        return;
    }
    let typing = world.get_resource::<InputFocusState>().is_some_and(|f| f.ui_wants_keyboard);
    let over_view = world.get_resource::<ViewportState>().is_some_and(|v| v.hovered);
    if typing || !over_view {
        return;
    }
    let keys = world.resource::<ButtonInput<KeyCode>>();
    let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
    let has_selection = world.resource::<TileSelection>().layer.is_some();
    let has_copy = !world.resource::<TileClipboard>().tiles.is_empty();
    let pasting = world.resource::<TilePasting>().0;
    let keys = world.resource::<ButtonInput<KeyCode>>();
    let pressed = |k: KeyCode| keys.just_pressed(k);
    let (c, x, v, del, esc) = (
        ctrl && pressed(KeyCode::KeyC) && has_selection,
        ctrl && pressed(KeyCode::KeyX) && has_selection,
        ctrl && pressed(KeyCode::KeyV) && has_copy,
        (pressed(KeyCode::Delete) || pressed(KeyCode::Backspace)) && has_selection,
        pressed(KeyCode::Escape) && (pasting || has_selection),
    );
    {
        let mut keys = world.resource_mut::<ButtonInput<KeyCode>>();
        for (taken, key) in [(c, KeyCode::KeyC), (x, KeyCode::KeyX), (v, KeyCode::KeyV), (esc, KeyCode::Escape)] {
            if taken {
                keys.clear_just_pressed(key);
            }
        }
        if del {
            keys.clear_just_pressed(KeyCode::Delete);
            keys.clear_just_pressed(KeyCode::Backspace);
        }
    }
    if c {
        copy(world);
    }
    if x && copy(world) {
        clear_cells(world, "Cut tiles");
    }
    if del {
        clear_cells(world, "Delete tiles");
    }
    if v {
        world.resource_mut::<TilePasting>().0 = true;
    }
    if esc {
        if pasting {
            world.resource_mut::<TilePasting>().0 = false;
        } else {
            *world.resource_mut::<TileSelection>() = TileSelection::default();
        }
    }
}

/// Drag out the selection, or stamp the picked-up copy on a click.
fn select_pointer(world: &mut World) {
    if !selecting(world) {
        let mut sel = world.resource_mut::<TileSelection>();
        if sel.dragging {
            sel.dragging = false;
        }
        return;
    }
    let mouse = world.resource::<ButtonInput<MouseButton>>();
    let (pressed, just) = (mouse.pressed(MouseButton::Left), mouse.just_pressed(MouseButton::Left));
    let over_view = world.get_resource::<ViewportState>().is_some_and(|v| v.hovered);
    let Some((cell, grid, _)) = pointer_cell(world) else {
        if !pressed {
            world.resource_mut::<TileSelection>().dragging = false;
        }
        return;
    };

    if world.resource::<TilePasting>().0 {
        if just && over_view {
            if let Some(layer) = target_layer(world) {
                stamp(world, layer, cell, grid);
            }
        }
        return;
    }

    let layer = target_layer(world);
    let mut sel = world.resource_mut::<TileSelection>();
    if just && over_view {
        *sel = TileSelection { layer, a: cell, b: cell, dragging: layer.is_some() };
    } else if sel.dragging {
        if pressed {
            sel.b = cell;
        } else {
            sel.dragging = false;
        }
    }
}

/// The marquee, and while pasting, the outline of the copy under the cursor.
#[allow(clippy::too_many_arguments)]
fn draw_selection(
    tool: Res<TilemapTool>,
    paint: Res<TilemapPaintMode>,
    active: Res<ActiveTilemap>,
    selection: Res<TileSelection>,
    clipboard: Res<TileClipboard>,
    pasting: Res<TilePasting>,
    viewport: Option<Res<ViewportState>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cameras: Query<(&Camera, &GlobalTransform), With<EditorCamera2d>>,
    layers: Query<(&TilemapLayer, &GlobalTransform)>,
    mut gizmos: Gizmos,
) {
    if *tool != TilemapTool::Select || !paint.active {
        return;
    }
    let Some((layer, gt)) = active.0.and_then(|e| layers.get(e).ok()) else { return };
    let (grid, origin) = (layer.grid(), gt.translation().truncate());
    if !grid.is_valid() {
        return;
    }
    // A rectangle on a square grid, a diamond-shaped block on an isometric
    // one, the stepped edge of the block on a hex one.
    let mut outline = |min: IVec2, max: IVec2, color: Color| {
        for [a, b] in grid.region_edges(min, max) {
            gizmos.line_2d(a + origin, b + origin, color);
        }
    };
    if let Some((_, min, max)) = selection.rect() {
        outline(min, max, MARQUEE);
    }
    if !pasting.0 {
        return;
    }
    let cell = (|| {
        let vs = viewport.as_deref()?;
        let cursor = windows.single().ok()?.cursor_position()?;
        let (camera, cam_gt) = cameras.single().ok()?;
        let p = cursor_to_world(cursor, vs, camera, cam_gt)? - origin;
        Some(grid.cell_at(p))
    })();
    if let Some(cell) = cell {
        let size = clipboard.size;
        outline(IVec2::new(cell.x, cell.y - size.y + 1), IVec2::new(cell.x + size.x - 1, cell.y), GHOST);
    }
}
