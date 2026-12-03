//! Ghost preview of the tilemap brush in the 2D viewport.
//!
//! While the brush is armed (paint mode on, 2D edit view, cursor over the
//! viewport) the palette selection follows the cursor snapped to the active
//! layer's grid — one semi-transparent sprite per brush cell, so the user sees
//! exactly what a click will stamp and where. The preview entities carry no
//! `Name`, which keeps them out of the scene saver (it only serializes named
//! entities) and out of the hierarchy panel.
//!
//! Every ghost sprite is placed with the same `tile_placement` the stamp uses,
//! so on an isometric layer the ghost stands on its diamond exactly as the
//! painted tile will. Regions that would be one plain overlay sprite on a
//! square grid (an erase, or a fill too big to ghost cell by cell) are a
//! diamond-shaped outline on an isometric one instead, drawn by
//! [`draw_ghost_outline`], since a sprite cannot be a parallelogram.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use renzora_project_api::PlayModeState;
use renzora_scene_api::EditorCamera2d;
use renzora_tilemap::{GridShape, TilemapLayer, TilesetHandle, TilesetImages};
use renzora_viewport_api::{ViewportSettings, ViewportState, ViewportView};

use crate::palette::Palette;
use crate::{
    cursor_to_world, line_cells, ActivePaintLayer, ActiveTilemap, BrushTransform, PaintRectDrag, TilemapBrush, TilemapPaintMode,
    TilemapTool,
};

/// Ghost cells drawn for a pending Shift+drag rectangle are capped — a huge
/// region gets a translucent plain-colour overlay instead of thousands of
/// per-cell sprites.
const RECT_GHOST_MAX_CELLS: i64 = 2048;

/// Root of the ghost block; the per-cell sprites are its children.
#[derive(Component)]
pub(crate) struct BrushPreview;

/// Above sprites/tilemaps at their typical author z, but below the 2D
/// selection overlay (z 100), so the ghost never covers editor chrome.
const PREVIEW_Z: f32 = 90.0;
const PREVIEW_ALPHA: f32 = 0.55;
const ERASE_COLOR: Color = Color::srgba(1.0, 0.35, 0.3, 0.25);
const OVERLAY_COLOR: Color = Color::srgba(1.0, 1.0, 1.0, 0.18);

/// An outline the ghost wants drawn this frame (world-space line segments),
/// for regions a diamond or hex grid cannot show as one rectangular sprite.
#[derive(Resource, Default)]
pub(crate) struct GhostOutline(Option<(Vec<[Vec2; 2]>, Color)>);

/// Run condition for [`draw_ghost_outline`]: there is an outline to draw.
pub(crate) fn ghost_outline_shown(outline: Res<GhostOutline>) -> bool {
    outline.0.is_some()
}

/// Traced picture outlines, by image and crop (see
/// `renzora_viewport_api::outline`), so the eraser does not re-read a tile's
/// pixels every frame it hovers it.
type OutlineCache = bevy::platform::collections::HashMap<
    (AssetId<Image>, Option<[u32; 4]>),
    Option<Vec<Vec<Vec2>>>,
>;

/// Painted tiles with their cell, layer, picture and placement.
pub(crate) type TileSprites<'w, 's> = Query<
    'w,
    's,
    (&'static renzora_tilemap::TilemapTile, &'static ChildOf, &'static Sprite, &'static GlobalTransform),
    Without<BrushPreview>,
>;

/// Paint layers' own transforms and the tilemap each belongs to.
type PaintLayerPlaces<'w, 's> = Query<
    'w,
    's,
    (&'static Transform, &'static ChildOf),
    (With<renzora_tilemap::TilemapPaintLayer>, Without<BrushPreview>),
>;

/// The cell of the frontmost tile on `paint_root` whose picture is under
/// `world`, if any. The eraser works on what the cursor is over, not on the
/// cell under it: a wall tile's panel stands well above its cell (an upper
/// row of wall is lifted a whole wall height by its image offset), so going
/// by the cell meant pointing at the floor below a wall to reach it.
pub(crate) fn tile_cell_under(
    world: Vec2,
    paint_root: Entity,
    tiles: &TileSprites,
    images: &Assets<Image>,
) -> Option<IVec2> {
    tiles
        .iter()
        .filter(|(_, parent, sprite, gt)| {
            parent.parent() == paint_root && renzora_viewport_api::sprite_pick::sprite_hit(sprite, gt, images, world)
        })
        // Drawn last is in front: the highest z after y-sorting.
        .max_by(|a, b| a.3.translation().z.total_cmp(&b.3.translation().z))
        .map(|(t, _, _, _)| IVec2::new(t.x, t.y))
}

/// The world-space outline of the painted tile in `cell` on `paint_root`: the
/// edge of its picture, so the eraser shows exactly what a click removes
/// rather than the cell, which a tall wall or a slab stands well outside of.
fn tile_picture_outline(
    cell: IVec2,
    paint_root: Entity,
    tiles: &TileSprites,
    images: &Assets<Image>,
    cache: &mut OutlineCache,
) -> Option<Vec<[Vec2; 2]>> {
    let (_, _, sprite, gt) = tiles
        .iter()
        .find(|(t, parent, _, _)| parent.parent() == paint_root && t.x == cell.x && t.y == cell.y)?;
    let size = renzora_viewport_api::sprite_pick::sprite_size(sprite, images)?;
    let key = (
        sprite.image.id(),
        sprite.rect.map(|r| [r.min.x as u32, r.min.y as u32, r.max.x as u32, r.max.y as u32]),
    );
    let image = images.get(&sprite.image)?;
    let loops = cache
        .entry(key)
        .or_insert_with(|| renzora_viewport_api::outline::image_outline(image, sprite.rect))
        .clone()?;
    let flip = Vec2::new(if sprite.flip_x { -1.0 } else { 1.0 }, if sprite.flip_y { -1.0 } else { 1.0 });
    let to_world = |p: Vec2| gt.transform_point((p * flip * size).extend(0.0)).truncate();
    let mut edges = Vec::new();
    for l in &loops {
        for i in 0..l.len() {
            edges.push([to_world(l[i]), to_world(l[(i + 1) % l.len()])]);
        }
    }
    Some(edges)
}

/// Everything the ghost needs from the active layer this frame.
struct Target {
    /// The cell the ghost root sits on: the hovered cell, or the rectangle's
    /// min cell during a drag.
    anchor: IVec2,
    layer: TilemapLayer,
    palette: Palette,
    origin: Vec2,
    /// A pending Shift+drag rectangle, as `(cells_wide, cells_high, erasing)`.
    /// `None` = plain brush-block ghost under the cursor.
    rect: Option<(i32, i32, bool)>,
    /// A pending Line drag: its cells as offsets from `anchor`, and whether it
    /// erases. Takes the place of `rect`.
    line: Option<(Vec<IVec2>, bool)>,
    /// Erase mode: the cursor ghost is a red cell, not the brush block.
    erase: bool,
    /// The cursor in world space, when the ghost follows it (not mid-drag).
    cursor: Option<Vec2>,
}

/// Position (and when the brush/tileset/pending-rect changed, rebuild) the
/// ghost under the cursor; hide it whenever the brush isn't usable right now.
#[allow(clippy::too_many_arguments)]
pub(crate) fn update_brush_preview(
    mut commands: Commands,
    paint: Res<TilemapPaintMode>,
    brush: Res<TilemapBrush>,
    active: Res<ActiveTilemap>,
    rect_drag: Res<PaintRectDrag>,
    (tool, xform, images, mut outline, paint_layer, layer_transforms): (
        Res<TilemapTool>,
        Res<BrushTransform>,
        Res<Assets<Image>>,
        ResMut<GhostOutline>,
        Res<ActivePaintLayer>,
        PaintLayerPlaces,
    ),
    (tile_sprites, mut outline_cache): (TileSprites, Local<OutlineCache>),
    settings: Option<Res<ViewportSettings>>,
    viewport: Option<Res<ViewportState>>,
    play: Option<Res<PlayModeState>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cameras_2d: Query<(&Camera, &GlobalTransform), With<EditorCamera2d>>,
    layers: Query<(&TilemapLayer, Option<&TilesetHandle>, Option<&TilesetImages>, &GlobalTransform)>,
    mut roots: Query<(Entity, &mut Transform, &mut Visibility), With<BrushPreview>>,
    mut built: Local<Option<(Entity, u64)>>,
) {
    let target = 'find: {
        // Select draws its own marquee and paste ghost (`select`), not a brush.
        if !paint.active
            || matches!(*tool, TilemapTool::Select | TilemapTool::Terrain)
            || play.is_some_and(|p| p.is_in_play_mode())
            || settings.map(|s| s.viewport_view).unwrap_or_default() != ViewportView::Two
        {
            break 'find None;
        }
        let Some(vs) = viewport else { break 'find None };
        // A rect drag keeps its ghost even when the cursor drifts off the
        // panel mid-drag (mirrors paint_tiles' commit-on-release rule).
        if !vs.hovered && rect_drag.0.is_none() {
            break 'find None;
        }
        let Some((layer, tileset, folder, gt)) = active.0.and_then(|e| layers.get(e).ok()) else {
            break 'find None;
        };
        if !layer.grid().is_valid() {
            break 'find None;
        }
        let Some(palette) = Palette::new(layer, tileset, folder, &images) else {
            break 'find None;
        };
        let origin = gt.translation().truncate();

        if let Some((a, b, erase)) = rect_drag.0 {
            // Pending rectangle fill: ghost the whole region.
            let min = a.min(b);
            let max = a.max(b);
            // The Line tool ghosts the line it will paint, not the box.
            let line = (*tool == TilemapTool::Line)
                .then(|| (line_cells(a, b).into_iter().map(|c| c - min).collect(), erase));
            break 'find Some(Target {
                anchor: min,
                layer: layer.clone(),
                palette,
                origin,
                rect: line.is_none().then_some((max.x - min.x + 1, max.y - min.y + 1, erase)),
                line,
                erase: paint.erase,
                cursor: None,
            });
        }

        let Ok(window) = windows.single() else { break 'find None };
        let Some(cursor) = window.cursor_position() else {
            break 'find None;
        };
        let Ok((camera, cam_gt)) = cameras_2d.single() else {
            break 'find None;
        };
        let Some(world) = cursor_to_world(cursor, &vs, camera, cam_gt) else {
            break 'find None;
        };
        // Same snap as paint_tiles, so the ghost sits exactly where a click
        // will stamp.
        Some(Target {
            anchor: layer.cell_at(world - origin),
            layer: layer.clone(),
            palette,
            origin,
            rect: None,
            line: None,
            erase: paint.erase,
            cursor: Some(world),
        })
    };

    let Some(target) = target else {
        outline.0 = None;
        if let Ok((_, _, mut vis)) = roots.single_mut() {
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
        }
        return;
    };

    let grid = target.layer.grid();
    // Cells that are not axis-aligned squares: an erase or oversized region is
    // outlined rather than covered by one rectangle sprite.
    let iso = target.layer.layout != GridShape::Square;
    // A paint layer moved within its tilemap (an isometric wall layer raised
    // so its blocks stand on the floor's top face) draws every tile that much
    // off its cell; the ghost shifts with it so it previews where the tile
    // will show, while the cell itself still comes from the tilemap's grid.
    let layer_shift = paint_layer
        .0
        .and_then(|e| layer_transforms.get(e).ok())
        .map_or(Vec2::ZERO, |(t, _)| t.translation.truncate());
    // Where a stroke lands: the active paint layer when it belongs to this
    // tilemap, else the tilemap root (the base layer), as `paint_tiles` decides.
    let paint_root = paint_layer
        .0
        .filter(|e| layer_transforms.get(*e).is_ok_and(|(_, parent)| Some(parent.parent()) == active.0))
        .or(active.0);
    // The root sits on the anchor cell's corner; every ghost sprite is placed
    // relative to it, which works because placement is a fixed offset from
    // the corner for every cell.
    // Measured from lattice point zero rather than taken as is: a hex grid's
    // lattice does not pass through the origin, and every ghost child is laid
    // out as if the anchor were cell (0, 0).
    let root_at = target.origin + layer_shift + grid.corner(target.anchor.as_vec2()) - grid.corner(Vec2::ZERO);
    let local_outline = |min: IVec2, max: IVec2| -> Vec<[Vec2; 2]> {
        grid.region_edges(min, max).into_iter().map(|e| e.map(|p| p + root_at)).collect()
    };
    outline.0 = match (target.rect, target.erase) {
        (Some((w, h, erase)), _) if iso && (erase || w as i64 * h as i64 > RECT_GHOST_MAX_CELLS) => Some((
            local_outline(IVec2::ZERO, IVec2::new(w - 1, h - 1)),
            if erase { ERASE_COLOR.with_alpha(0.9) } else { OVERLAY_COLOR.with_alpha(0.7) },
        )),
        // The eraser over a painted tile outlines that tile's picture; over an
        // empty cell, the cell (an isometric one cannot be a plain sprite).
        // Only a tile with a visible pixel under the cursor: falling back to
        // the tile in the cell under it outlined a wall drawn far above that
        // cell while the cursor was on something else.
        (None, true) if target.line.is_none() => paint_root
            .and_then(|root| {
                let cell = match target.cursor {
                    Some(w) => tile_cell_under(w, root, &tile_sprites, &images)?,
                    None => target.anchor,
                };
                tile_picture_outline(cell, root, &tile_sprites, &images, &mut outline_cache)
            })
            .or_else(|| iso.then(|| local_outline(IVec2::ZERO, IVec2::ZERO)))
            .map(|edges| (edges, ERASE_COLOR.with_alpha(0.9))),
        _ => None,
    };

    let root = match roots.single_mut() {
        Ok((root, mut tf, mut vis)) => {
            // Compared first: this runs every frame the brush is over the
            // viewport, and a blind write marks the ghost moved while the
            // cursor is still.
            let at = root_at.extend(PREVIEW_Z);
            if tf.translation != at {
                tf.translation = at;
            }
            if *vis != Visibility::Visible {
                *vis = Visibility::Visible;
            }
            root
        }
        Err(_) => commands
            .spawn((Transform::from_translation(root_at.extend(PREVIEW_Z)), Visibility::Visible, BrushPreview))
            .id(),
    };

    // Rebuild the ghost sprites only when what they show changes — the brush,
    // the palette, the layer's grid, or the pending fill region (or the root
    // itself was respawned). Moving the cursor only moves the root.
    let mut hasher = DefaultHasher::new();
    (brush.col, brush.row, brush.w, brush.h).hash(&mut hasher);
    // The picked cells, so a non-rectangular pick with the same bounding box as
    // a previous one still rebuilds the per-cell ghost.
    for c in &brush.selected {
        (c.x, c.y).hash(&mut hasher);
    }
    for (_, _, idx) in brush.cells() {
        if let Some(art) = target.palette.art(idx) {
            art.image.id().hash(&mut hasher);
            (art.size.x.to_bits(), art.size.y.to_bits()).hash(&mut hasher);
        }
    }
    target.layer.layout.hash(&mut hasher);
    (grid.cell.x.to_bits(), grid.cell.y.to_bits()).hash(&mut hasher);
    (target.layer.tile_offset_x.to_bits(), target.layer.tile_offset_y.to_bits()).hash(&mut hasher);
    target.rect.hash(&mut hasher);
    target.line.hash(&mut hasher);
    target.erase.hash(&mut hasher);
    xform.hash(&mut hasher);
    let key = hasher.finish();
    if *built == Some((root, key)) {
        return;
    }
    *built = Some((root, key));

    commands.entity(root).despawn_related::<Children>();
    let ts = target.layer.tile_size;
    // A single tile is stamped turned and flipped, so its ghost is too. A
    // multi-tile object is not turned, and its ghost shows it as it will land.
    let single = brush.selected.len() <= 1;
    let xf = if single { *xform } else { BrushTransform::default() };

    // One ghost tile at cell offset `d` from the anchor showing palette `idx`.
    let spawn_tile = |commands: &mut Commands, d: IVec2, idx: u32, flips: bool| {
        let Some(art) = target.palette.art(idx) else { return };
        let (transform, y_sort) = crate::tile_transform(&target.layer, d, art.size, art.offset, if flips { xf } else { BrushTransform::default() });
        // Nearer cells over further ones within the ghost, as the painted
        // tiles will sort.
        let sort_y = transform.translation.y + y_sort.map_or(0.0, |y| y.offset);
        commands.spawn((
            Sprite {
                image: art.image,
                rect: art.rect,
                custom_size: Some(art.size),
                color: Color::srgba(1.0, 1.0, 1.0, PREVIEW_ALPHA),
                flip_x: flips && xf.flip_x,
                flip_y: flips && xf.flip_y,
                ..default()
            },
            transform.with_translation(transform.translation.with_z(-sort_y * 1e-3)),
            ChildOf(root),
        ));
    };
    let plain_cell = |commands: &mut Commands, d: IVec2, color: Color| {
        commands.spawn((
            Sprite { color, custom_size: Some(Vec2::splat(ts)), ..default() },
            Transform::from_translation(grid.cell_center(d).extend(0.0)),
            ChildOf(root),
        ));
    };
    let object_brush = !single && target.palette.supports_objects();

    if let Some((cells, erase)) = &target.line {
        for c in cells {
            if *erase {
                if !iso {
                    plain_cell(&mut commands, *c, ERASE_COLOR);
                }
            } else {
                for (dx, dy, idx) in brush.cells() {
                    spawn_tile(&mut commands, *c + IVec2::new(dx, -dy), idx, true);
                }
            }
        }
        return;
    }

    if let Some((w, h, erase)) = target.rect {
        let count = w as i64 * h as i64;
        if erase || count > RECT_GHOST_MAX_CELLS {
            if iso {
                return; // drawn as an outline by `draw_ghost_outline`
            }
            // Erase region (or an over-cap fill): one translucent overlay —
            // red for erase, white for a fill too large to ghost per cell.
            let size = Vec2::new(w as f32 * ts, h as f32 * ts);
            commands.spawn((
                Sprite { color: if erase { ERASE_COLOR } else { OVERLAY_COLOR }, custom_size: Some(size), ..default() },
                // Root is the region's min corner; sprites centre-anchor.
                Transform::from_xyz(size.x * 0.5, size.y * 0.5, 0.0),
                ChildOf(root),
            ));
            return;
        }
        // Ghost the fill: the brush block tiled across the region, pattern
        // anchored at the region's TOP-LEFT — exactly what release commits.
        let bw = brush.w.max(1) as i32;
        let bh = brush.h.max(1) as i32;
        let bcols = brush.atlas_cols.max(1);
        for y in 0..h {
            for x in 0..w {
                let dx = x.rem_euclid(bw) as u32;
                let dy = ((h - 1 - y).rem_euclid(bh)) as u32;
                let idx = (brush.row + dy) * bcols + (brush.col + dx);
                spawn_tile(&mut commands, IVec2::new(x, y), idx, false);
            }
        }
        return;
    }

    if target.erase {
        // Eraser cursor: one red cell (an outline on an isometric grid).
        if !iso {
            plain_cell(&mut commands, IVec2::ZERO, ERASE_COLOR);
        }
        return;
    }

    if object_brush && iso {
        // An isometric object is one sprite standing on its footprint's
        // lowest point, so its ghost is the picked block as one sprite too.
        if let Palette::Atlas { image, atlas_px, .. } = &target.palette {
            let (w, h) = (brush.w.max(1), brush.h.max(1));
            let size = Vec2::new(w as f32 * ts, h as f32 * ts);
            let placed = target.layer.tile_placement(IVec2::ZERO, (w, h), size);
            let (u, v) = (brush.col as f32 * atlas_px, brush.row as f32 * atlas_px);
            commands.spawn((
                Sprite {
                    image: image.clone(),
                    rect: Some(Rect::new(u, v, u + w as f32 * atlas_px, v + h as f32 * atlas_px)),
                    custom_size: Some(size),
                    color: Color::srgba(1.0, 1.0, 1.0, PREVIEW_ALPHA),
                    flip_x: xform.flip_x,
                    flip_y: xform.flip_y,
                    ..default()
                },
                Transform::from_translation(placed.translation.extend(0.0)),
                ChildOf(root),
            ));
        }
        return;
    }

    // The brush block: `dx` grows right (+x), `dy` grows down (−y), mirroring
    // paint_tiles.
    for (dx, dy, idx) in brush.cells() {
        spawn_tile(&mut commands, IVec2::new(dx, -dy), idx, true);
    }
}

/// Draw the outline [`update_brush_preview`] asked for, if any.
pub(crate) fn draw_ghost_outline(outline: Res<GhostOutline>, mut gizmos: Gizmos) {
    if let Some((edges, color)) = &outline.0 {
        for [a, b] in edges {
            gizmos.line_2d(*a, *b, *color);
        }
    }
}
