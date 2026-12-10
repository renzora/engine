//! Editor-only half of `renzora_tilemap`.
//!
//! `renzora_tilemap` compiles lean (the data types, no editor deps). This
//! crate adds everything that only matters in the editor:
//!
//! - the **Tilemap** panel owns tileset **importing**: drop image(s) on it and
//!   each becomes its own [`TilemapLayer`] entity in the scene (re-dropping a
//!   tileset that's already imported just activates it). There is no
//!   Add-Entity preset — the panel is the one import surface;
//! - **multiple tilemaps**: a tab strip in the panel lists every layer in the
//!   scene and switches [`ActiveTilemap`], which everything else (palette,
//!   brush, painting) keys off — the layer entity does *not* need to stay
//!   selected in the hierarchy while painting. Clicking the active tab again
//!   deselects it (and drops the brush);
//! - selecting tiles in the palette **arms the brush** by switching the
//!   viewport's Mode dropdown to **Paint** (the dropdown is the single source
//!   of truth; **Tab** toggles Scene ↔ Paint over the 2D viewport, **Esc**
//!   drops back to Scene). The selection follows the cursor as a snapped
//!   ghost block (see [`preview`]); left-drag **paints real sprite entities**
//!   (children of the layer, one per cell — see `renzora_tilemap`'s crate
//!   doc) with stroke interpolation, **Shift+drag** fills a rectangle, and
//!   Alt+left-drag erases. Right-drag stays free for the 2D camera pan.
//! - a viewport-toolbar **Randomise** button ([`randomize_selection`]) — the
//!   "make a forest" action. With painted tiles selected in 2D, one click
//!   scatters them to random cells within their own bounding box, turning a
//!   rigid grid into a natural, gappy field. Registered via [`ToolEntry`].
//!
//! Registered via `renzora::add!(TilemapEditorPlugin, Editor)` and linked only by
//! the editor bundle.

mod footing;
mod hierarchy_footer;
mod palette;
mod palette_images;
mod panel;
mod preview;
mod select;
mod terrain;
mod terrain_panel;
mod tile_collision_panel;
mod toolbar;

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};

use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use renzora_viewport_api::{ViewportSettings, ViewportState, ViewportView};
use renzora_scene_api::{
    EditorCamera2d, Node2d, SpriteAtlasRegion, SpriteCustomSize, SpriteImagePath, SpriteLook, SpriteSheet,
};
use renzora_project_api::{CurrentProject, PlayModeState, ViewportBrushActive};
use renzora_editor_api::{AppEditorExt, EditorSelection, ToolEntry, ToolSection};
use renzora_project_api::SplashState;
use renzora_tilemap::{
    GridShape, TileObject, TileObjectCell, TileObjectCollider, TilemapLayer, TilemapPaintLayer, TilemapTile,
    TilesetHandle, TilesetImages,
};
use renzora_editor_api::AssetDragPayload;

use footing::{most_common_floor_lift, read_tile_footing, TileFooting};
use palette::Palette;

/// A single tile's transform and sort on `layer` at `cell`, for a sprite of
/// `size`, moved by the image's own `nudge`. Square tiles take the brush's
/// quarter turns; an isometric diamond turned a quarter is no longer a
/// diamond, so isometric tiles only flip.
pub(crate) fn tile_transform(
    layer: &TilemapLayer,
    cell: IVec2,
    size: Vec2,
    nudge: Vec2,
    xf: BrushTransform,
) -> (Transform, Option<renzora_scene_api::YSort>) {
    let placed = layer.tile_placement(cell, (1, 1), size).nudged(nudge);
    let mut transform = Transform::from_translation(placed.translation.extend(0.0));
    if layer.layout == GridShape::Square {
        transform = transform.with_rotation(xf.rotation());
    }
    (transform, placed.y_sort)
}

/// Shared read query over a layer's painted children: each carries its grid
/// cell, and either nothing (a single tile), a [`SpriteAtlasRegion`] (a
/// solid-rectangle object) or a [`TileObject`] (a baked composite object). Used
/// by the paint/erase helpers to find, replace and clear tiles and objects.
type TileQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static TilemapTile,
        &'static ChildOf,
        Option<&'static SpriteAtlasRegion>,
        Option<&'static TileObject>,
    ),
>;

/// Whether `path` can be a tileset atlas: anything that loads as an `Image`
/// (the shared list, SVG included). A vector tileset rasterizes at its
/// intrinsic size, so its cells line up exactly as authored.
pub(crate) fn is_tileset(path: &std::path::Path) -> bool {
    renzora_project_api::is_image_path(path)
}

/// The tilemap the panel and paint brush operate on. Driven by the panel's tab
/// strip and by hierarchy selection (selecting a `TilemapLayer` entity follows
/// it); painting always writes into this layer, so the user can paint without
/// keeping the entity selected. [`sync_active_tilemap`] keeps it live.
#[derive(Resource, Default)]
pub struct ActiveTilemap(pub Option<Entity>);

/// The **paint layer** strokes write into (a `TilemapPaintLayer` child of the
/// active tilemap, driven by the panel's layer list). `None` = the tilemap
/// root itself — the implicit base layer every pre-layer scene already has,
/// so tilemaps without explicit layers keep painting exactly as before.
#[derive(Resource, Default)]
pub struct ActivePaintLayer(pub Option<Entity>);

/// The current paint brush: the set of atlas cells picked in the palette.
///
/// A plain click/drag selects a solid rectangle; **Ctrl+click** toggles an
/// individual cell and **Shift+click** adds one, so the set can be
/// non-rectangular (a tree's canopy branches over a narrow trunk). `col`/`row`/
/// `w`/`h` are the bounding box of `selected` (kept in sync), and `atlas_cols`
/// is the source atlas's column count so a cell's atlas index can be
/// reconstructed. When `selected` fills the bounding box it's a solid rect and
/// paints via the cheap atlas-crop path; otherwise it bakes a composite object.
#[derive(Resource)]
pub struct TilemapBrush {
    pub col: u32,
    pub row: u32,
    pub w: u32,
    pub h: u32,
    pub atlas_cols: u32,
    /// Picked atlas cells, absolute `(col, row)`. Kept unique.
    pub selected: Vec<UVec2>,
}

impl Default for TilemapBrush {
    fn default() -> Self {
        Self {
            col: 0,
            row: 0,
            w: 1,
            h: 1,
            atlas_cols: 1,
            selected: vec![UVec2::ZERO],
        }
    }
}

impl TilemapBrush {
    /// The picked cells as `(dx, dy, atlas_index)` — `dx`/`dy` are offsets from
    /// the bounding-box top-left (grow right / down), `atlas_index` is the tile.
    pub fn cells(&self) -> Vec<(i32, i32, u32)> {
        let cols = self.atlas_cols.max(1);
        self.selected
            .iter()
            .map(|c| {
                (
                    (c.x - self.col) as i32,
                    (c.y - self.row) as i32,
                    c.y * cols + c.x,
                )
            })
            .collect()
    }

    /// Recompute the bounding box from `selected`. Empty → a zero-size box.
    fn recompute_bounds(&mut self) {
        let Some(first) = self.selected.first() else {
            self.col = 0;
            self.row = 0;
            self.w = 0;
            self.h = 0;
            return;
        };
        let (mut min, mut max) = (*first, *first);
        for c in &self.selected {
            min = min.min(*c);
            max = max.max(*c);
        }
        self.col = min.x;
        self.row = min.y;
        self.w = max.x - min.x + 1;
        self.h = max.y - min.y + 1;
    }

    /// Replace the selection with an explicit set of cells (kept as-is; the
    /// caller guarantees uniqueness). Used by Shift+drag rectangle-add.
    pub fn set_cells(&mut self, cells: Vec<UVec2>, atlas_cols: u32) {
        self.selected = cells;
        self.atlas_cols = atlas_cols;
        self.recompute_bounds();
    }

    /// Replace the selection with the solid rectangle `[c0..=c1] × [r0..=r1]`.
    pub fn set_rect(&mut self, c0: u32, r0: u32, c1: u32, r1: u32, atlas_cols: u32) {
        self.selected.clear();
        for r in r0.min(r1)..=r0.max(r1) {
            for c in c0.min(c1)..=c0.max(c1) {
                self.selected.push(UVec2::new(c, r));
            }
        }
        self.atlas_cols = atlas_cols;
        self.recompute_bounds();
    }

    /// Toggle a single cell in/out of the selection (Ctrl+click). Never empties
    /// the selection — the last cell can't be toggled off.
    pub fn toggle(&mut self, col: u32, row: u32, atlas_cols: u32) {
        let cell = UVec2::new(col, row);
        if let Some(i) = self.selected.iter().position(|&c| c == cell) {
            if self.selected.len() > 1 {
                self.selected.remove(i);
            }
        } else {
            self.selected.push(cell);
        }
        self.atlas_cols = atlas_cols;
        self.recompute_bounds();
    }

    /// Add a single cell to the selection if not already present (Shift+click).
    pub fn add(&mut self, col: u32, row: u32, atlas_cols: u32) {
        let cell = UVec2::new(col, row);
        if !self.selected.contains(&cell) {
            self.selected.push(cell);
        }
        self.atlas_cols = atlas_cols;
        self.recompute_bounds();
    }

    /// Whether the picked cells exactly fill their bounding box (a solid
    /// rectangle) — the cells are unique, so a full count means no holes.
    pub fn is_solid_rect(&self) -> bool {
        self.selected.len() as u32 == self.w.max(1) * self.h.max(1)
    }
}

/// Whether tile painting is live RIGHT NOW. Derived every frame by
/// [`sync_paint_mode`] from the viewport's Mode dropdown (`ViewportMode::Paint`
/// or `ViewportMode::Erase` + an active tilemap) — the dropdown is the single
/// source of truth for the mode; this resource is the cheap bool the
/// paint/preview/brush systems read. While on it raises
/// [`ViewportBrushActive`] so the 2D picker stands down.
#[derive(Resource, Default)]
pub struct TilemapPaintMode {
    pub active: bool,
    /// True in Erase mode: strokes always erase, no Alt needed.
    pub erase: bool,
}

/// An in-flight Shift+drag rectangle fill: `(anchor cell, current cell,
/// erasing)`. Published as a resource (not a `Local`) so the ghost preview can
/// draw the pending region. `None` when no rectangle drag is active.
#[derive(Resource, Default)]
pub struct PaintRectDrag(pub Option<(IVec2, IVec2, bool)>);

/// What a left-drag does in Paint mode, picked from the Tilemap panel's tool
/// row. Shift still makes any stroke a rectangle and Alt still erases, so the
/// old gestures keep working whatever tool is up.
#[derive(Resource, Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum TilemapTool {
    /// Paint where the cursor goes.
    #[default]
    Brush,
    /// Drag from one cell to another and release to paint the straight line
    /// between them.
    Line,
    /// Drag a rectangle and release to fill it (what Shift+drag does).
    Rect,
    /// Click to fill the connected area of the same tile (or of empty cells,
    /// within the painted area) with the brush.
    Fill,
    /// Click a painted tile to make it the brush, then go back to Brush.
    Pick,
    /// Drag a box of cells, then copy, cut, paste or delete them (`select`).
    Select,
    /// Paint the active terrain; each cell shows the tile its neighbours call
    /// for (`terrain`).
    Terrain,
}

/// Rotation and mirroring applied to every tile the brush stamps, from the
/// panel's rotate / flip buttons and the Z key. Kept across strokes until
/// changed, so a run of wall corners can be laid without re-flipping each one.
#[derive(Resource, Default, Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct BrushTransform {
    /// Clockwise quarter turns, 0 to 3.
    pub quarter_turns: u8,
    pub flip_x: bool,
    pub flip_y: bool,
}

impl BrushTransform {
    pub fn rotation(&self) -> Quat {
        Quat::from_rotation_z(-f32::from(self.quarter_turns % 4) * std::f32::consts::FRAC_PI_2)
    }

    /// `look` with this brush's flips written in, keeping its tint and draw
    /// mode. Repainting a tile replaces its flips but not its colour.
    pub fn apply_to(&self, look: Option<SpriteLook>) -> SpriteLook {
        let mut look = look.unwrap_or_default();
        look.flip_x = self.flip_x;
        look.flip_y = self.flip_y;
        look
    }

    fn flips(&self) -> bool {
        self.flip_x || self.flip_y
    }
}

/// Hard cap on cells a rectangle fill may touch in one commit. A Shift+drag
/// across a zoomed-out view can span millions of cells; spawning that many
/// entities would hang the editor.
const RECT_FILL_MAX_CELLS: i64 = 16_384;

#[derive(Default)]
pub struct TilemapEditorPlugin;

impl Plugin for TilemapEditorPlugin {
    fn build(&self, app: &mut App) {
        info!("[editor] TilemapEditorPlugin");
        app.init_resource::<TilemapBrush>()
            .init_resource::<TilemapPaintMode>()
            .init_resource::<ActiveTilemap>()
            .init_resource::<ActivePaintLayer>()
            .init_resource::<ArmedTilesetDrop>()
            .init_resource::<PaintRectDrag>()
            .init_resource::<ViewportBrushActive>()
            .init_resource::<RandomizeState>()
            .init_resource::<TileStrokeSnapshot>()
            .init_resource::<TilemapTool>()
            .init_resource::<BrushTransform>()
            .init_resource::<preview::GhostOutline>();

        panel::register(app);
        toolbar::register(app);
        select::register(app);
        terrain::register(app);
        terrain_panel::register(app);
        tile_collision_panel::register(app);
        hierarchy_footer::register(app);

        // A viewport-toolbar button (2D only, shown once tiles are selected):
        // one click scatters the selection within its own bounds — see
        // [`randomize_selection`]. It's an action, not a mode, so it never reads
        // as "active".
        app.register_tool(
            ToolEntry::new(
                "tilemap.randomise",
                "dice-five",
                "Randomise: scatter the selected tiles within their bounds",
                ToolSection::Custom("tilemap"),
            )
            .visible_if(|w| is_2d_view(w) && selection_has_tiles(w))
            .active_if(|_| false)
            .on_activate(randomize_selection),
        );

        // Chained so painting and the ghost preview see this frame's active
        // tilemap + resolved paint mode (a drop/tab click/mode switch one
        // frame earlier would otherwise lag).
        //
        // Every system carries the condition its own body opens with (a key
        // or button edge, paint mode, a pending drag), so an editor with no
        // tilemap in use starts almost none of them. A condition is evaluated
        // when its system is about to run, so one that reads a resource an
        // earlier system in the chain just wrote sees the new value.
        use bevy::input::common_conditions::{input_just_pressed, input_just_released, input_pressed};
        app.add_systems(
            Update,
            (
                // Has work when the selection moved (it may pick a tilemap,
                // or drop the brush) or while a tilemap is active (it may
                // have been despawned).
                sync_active_tilemap.run_if(resource_changed::<EditorSelection>.or_eager(tilemap_active)),
                toggle_paint_mode_shortcut.run_if(input_just_pressed(KeyCode::Tab)),
                escape_to_scene_mode.run_if(input_just_pressed(KeyCode::Escape)),
                // Any right-button activity: press, hold or release. Its
                // press-and-drag `Local`s are therefore seen on every frame
                // that could change them, so they never go stale.
                right_click_to_select.run_if(input_pressed(MouseButton::Right).or_else(input_just_released(MouseButton::Right))),
                // `or_eager` wherever a `resource_changed` term is one side, so
                // that term runs every frame and its "since last run" never
                // reaches back to a change the other side already covered.
                //
                // Both are pure functions of their inputs, so they only have
                // work on a frame an input changed. `sync_brush_active` is the
                // only writer of `ViewportBrushActive`, so nothing can move it
                // out of step between changes.
                sync_paint_mode.run_if(
                    resource_changed::<ActiveTilemap>.or_eager(resource_exists_and_changed::<ViewportSettings>),
                ),
                sync_brush_active.run_if(resource_changed::<TilemapPaintMode>),
                // Both stroke ends are exclusive, so each is a sync point for
                // the whole schedule even on the frames it returns at once.
                // Each opens on the left button's edge, which is the condition.
                // The end is not gated on paint mode: a stroke that began
                // painting must still be recorded if the mode changed mid-drag.
                tilemap_stroke_begin.run_if(input_just_pressed(MouseButton::Left).and_then(paint_mode_on)),
                rotate_brush_shortcut.run_if(input_just_pressed(KeyCode::KeyZ)),
                // Between the stroke ends, so a fill is one undo step.
                fill_and_pick_tiles.run_if(input_just_pressed(MouseButton::Left).and_then(paint_mode_on)),
                terrain::paint_terrain.run_if(input_pressed(MouseButton::Left)),
                // Also while a rectangle drag is pending, so leaving paint mode
                // mid-drag still runs the branch that drops it. Without that,
                // the next release after re-entering Paint would commit it.
                // Its stroke `Local`s are cleared on every release frame while
                // painting, so pausing it between strokes leaves none stale.
                paint_tiles.run_if(paint_mode_on.or_else(rect_drag_pending)),
                tilemap_stroke_end.run_if(input_just_released(MouseButton::Left)),
                // Also on the frame paint mode changes, which is the one frame
                // it has to hide the ghost after painting stops.
                preview::update_brush_preview.run_if(paint_mode_on.or_eager(resource_changed::<TilemapPaintMode>)),
                preview::draw_ghost_outline.run_if(preview::ghost_outline_shown),
                // Arming keeps the last snapshot when there is no payload, and
                // committing opens on the release edge: each condition is the
                // system's own first check.
                arm_tileset_drop.run_if(resource_exists::<AssetDragPayload>),
                commit_tileset_drop.run_if(input_just_released(MouseButton::Left)),
            )
                .chain()
                .run_if(in_state(SplashState::Editor)),
        );
    }
}

/// Run condition: painting is live (Paint or Erase mode with a tilemap active).
pub(crate) fn paint_mode_on(paint: Res<TilemapPaintMode>) -> bool {
    paint.active
}

/// Run condition: a tilemap is the paint target.
fn tilemap_active(active: Res<ActiveTilemap>) -> bool {
    active.0.is_some()
}

/// Run condition: a Shift or Line/Rectangle drag is waiting for its release.
fn rect_drag_pending(drag: Res<PaintRectDrag>) -> bool {
    drag.0.is_some()
}


// ── Undo integration ─────────────────────────────────────────────────────────
//
// Painted tiles are child sprite entities, so undo can't be a component field
// diff — instead a stroke snapshots the active layer's tile children (their
// *saved* components; `Sprite` is rebuilt by the same observers that hydrate a
// scene load) at press, again at release, and records one `SnapshotCmd`.
// `restore` despawns the layer's current tiles and respawns them from the blob,
// exactly as a scene load does.

/// One painted tile's persistent state (everything that survives scene save;
/// `Sprite` is intentionally omitted — it's rebuilt from these on respawn).
#[derive(Clone, PartialEq)]
struct TileSnap {
    tile: TilemapTile,
    transform: Transform,
    name: String,
    image_path: Option<SpriteImagePath>,
    custom_size: Option<SpriteCustomSize>,
    sheet: Option<SpriteSheet>,
    atlas_region: Option<SpriteAtlasRegion>,
    object: Option<TileObject>,
    /// Flip (and tint), so undoing a flipped stroke brings the flip back.
    look: Option<SpriteLook>,
    /// An object's sort pivot and its palette-authored collider. Left out, an
    /// undo (and a paste) brought a tree back that sorted by its centre and
    /// had no collision.
    ysort: Option<renzora_scene_api::YSort>,
    collider: Option<renzora_physics::CollisionShapeData>,
}

/// A snapshot of one tilemap layer's painted children, keyed by the (stable)
/// layer entity. The `SnapshotCmd` payload for tilemap undo.
#[derive(Clone)]
struct TilemapLayerSnapshot {
    layer: Entity,
    tiles: Vec<TileSnap>,
}

/// Holds the pre-stroke snapshot while a paint gesture is in progress.
#[derive(Resource, Default)]
struct TileStrokeSnapshot {
    before: Option<Vec<TileSnap>>,
    layer: Option<Entity>,
}

/// Collect the saved state of every painted child of `layer`.
fn capture_layer_tiles(world: &mut World, layer: Entity) -> Vec<TileSnap> {
    let mut out = Vec::new();
    let mut q = world.query::<(
        &ChildOf,
        &TilemapTile,
        &Transform,
        Option<&Name>,
        Option<&SpriteImagePath>,
        Option<&SpriteCustomSize>,
        Option<&SpriteSheet>,
        Option<&SpriteAtlasRegion>,
        Option<&TileObject>,
        Option<&SpriteLook>,
        Option<&renzora_scene_api::YSort>,
        Option<&renzora_physics::CollisionShapeData>,
    )>();
    for (parent, tile, tf, name, img, size, sheet, region, obj, look, ysort, collider) in q.iter(world) {
        if parent.parent() != layer {
            continue;
        }
        out.push(TileSnap {
            tile: *tile,
            transform: *tf,
            name: name.map(|n| n.as_str().to_string()).unwrap_or_default(),
            image_path: img.cloned(),
            custom_size: size.cloned(),
            sheet: sheet.cloned(),
            atlas_region: region.cloned(),
            object: obj.cloned(),
            look: look.copied(),
            ysort: ysort.copied(),
            collider: collider.cloned(),
        });
    }
    out
}

/// Restore a tilemap layer to a snapshot — the `restore` fn for the tilemap
/// `SnapshotCmd`. Despawns the layer's current tiles and respawns the snapshot's;
/// the sprite-hydration observers rebuild each `Sprite` from the saved
/// components (image path / atlas region / baked object), just like a scene load.
fn restore_tilemap(world: &mut World, snap: &TilemapLayerSnapshot) {
    // Despawn current painted children of the layer.
    let mut to_despawn = Vec::new();
    {
        let mut q = world.query::<(Entity, &ChildOf, &TilemapTile)>();
        for (e, parent, _) in q.iter(world) {
            if parent.parent() == snap.layer {
                to_despawn.push(e);
            }
        }
    }
    for e in to_despawn {
        if let Ok(ent) = world.get_entity_mut(e) {
            ent.despawn();
        }
    }
    // Respawn from the blob. The layer entity itself is untouched (it's not a
    // painted child), so it stays valid across undo.
    for t in &snap.tiles {
        spawn_tile(world, snap.layer, t);
    }
}

/// Spawn one painted tile from its saved state, under `layer`. Shared by undo
/// and by paste.
fn spawn_tile(world: &mut World, layer: Entity, t: &TileSnap) {
    let mut e = world.spawn((
        Name::new(t.name.clone()),
        Node2d,
        t.tile,
        t.transform,
        Visibility::default(),
        ChildOf(layer),
    ));
    if let Some(v) = &t.image_path {
        e.insert(v.clone());
    }
    if let Some(v) = &t.custom_size {
        e.insert(*v);
    }
    if let Some(v) = &t.sheet {
        e.insert(*v);
    }
    if let Some(v) = &t.atlas_region {
        e.insert(*v);
    }
    if let Some(v) = &t.object {
        e.insert(v.clone());
    }
    if let Some(v) = &t.look {
        e.insert(*v);
    }
    if let Some(v) = &t.ysort {
        e.insert(*v);
    }
    if let Some(v) = &t.collider {
        e.insert(v.clone());
    }
}

/// Snapshot the active layer's tiles when a paint gesture starts (runs before
/// `paint_tiles` so the "before" excludes this frame's first stamp).
fn tilemap_stroke_begin(world: &mut World) {
    if !world
        .resource::<ButtonInput<MouseButton>>()
        .just_pressed(MouseButton::Left)
    {
        return;
    }
    let painting = world
        .get_resource::<TilemapPaintMode>()
        .is_some_and(|p| p.active);
    let hovered = world
        .get_resource::<ViewportState>()
        .is_some_and(|v| v.hovered);
    let Some(tilemap) = world.get_resource::<ActiveTilemap>().and_then(|a| a.0) else {
        return;
    };
    if !painting || !hovered {
        return;
    }
    // Select's edits record their own steps (`select`); wrapping a paste in a
    // stroke as well made it two undo steps.
    if *world.resource::<TilemapTool>() == TilemapTool::Select {
        return;
    }
    // The tiles live under the active paint layer when there is one, not under
    // the tilemap itself. Snapshotting the tilemap saw none of them change, so
    // a stroke on a paint layer never reached the undo stack.
    let layer = world
        .get_resource::<ActivePaintLayer>()
        .and_then(|a| a.0)
        .filter(|&e| world.get::<ChildOf>(e).is_some_and(|c| c.parent() == tilemap))
        .unwrap_or(tilemap);
    let before = capture_layer_tiles(world, layer);
    let mut snap = world.resource_mut::<TileStrokeSnapshot>();
    snap.before = Some(before);
    snap.layer = Some(layer);
}

/// Record the completed stroke on release (runs after `paint_tiles` so the
/// "after" includes any rect-fill committed on the release frame).
fn tilemap_stroke_end(world: &mut World) {
    if !world
        .resource::<ButtonInput<MouseButton>>()
        .just_released(MouseButton::Left)
    {
        return;
    }
    let (before, layer) = {
        let mut snap = world.resource_mut::<TileStrokeSnapshot>();
        (snap.before.take(), snap.layer.take())
    };
    let (Some(before), Some(layer)) = (before, layer) else {
        return;
    };
    let after = capture_layer_tiles(world, layer);
    if before == after {
        return; // click that painted nothing new — no undo step
    }
    let ctx = renzora_undo::active_context(world);
    renzora_undo::record(
        world,
        ctx.clone(),
        Box::new(renzora_undo::SnapshotCmd {
            label: "Paint tiles".to_string(),
            before: TilemapLayerSnapshot { layer, tiles: before },
            after: TilemapLayerSnapshot { layer, tiles: after },
            restore: restore_tilemap,
            merge_key: None,
        }),
    );
    renzora_undo::seal(world, &ctx);
}

/// Whether the 2D view is the active viewport view (the Randomise button only
/// makes sense there).
fn is_2d_view(world: &World) -> bool {
    world
        .get_resource::<ViewportSettings>()
        .is_some_and(|s| s.viewport_view == ViewportView::Two)
}

/// Whether the current selection contains at least one painted tile/object, so
/// the Randomise button only appears when it has something to act on.
fn selection_has_tiles(world: &World) -> bool {
    world.get_resource::<EditorSelection>().is_some_and(|s| {
        s.get_all()
            .iter()
            .any(|&e| world.get::<TilemapTile>(e).is_some())
    })
}

/// Advanced once per Randomise click so each press produces a fresh layout.
/// Editor-only and non-deterministic across sessions is fine; a static avoids
/// threading a seed resource through the tool's `&mut World` activator.
static RANDOMIZE_SEED: AtomicU64 = AtomicU64::new(0x243F_6A88_85A3_08D3);

/// SplitMix64 — a tiny, well-distributed integer hash. Derives the per-tile
/// target cell without pulling in a `rand` dependency.
fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = x;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Salt mixed with the per-tile hash + an attempt counter to derive candidate
/// cells (one hash yields both coordinates via `% bw`, `/ bw % bh`).
const RNG_STEP_SALT: u64 = 0x9E37_79B9_7F4A_7C15;

/// Remembers the last Randomise pass so pressing the dice **again** reshuffles
/// the SAME tiles within the SAME box instead of thinning + shrinking every
/// press (which pulled the whole field inward). Keyed on the selected tile set:
/// a *matching* selection is a repeat (no thinning, cached box); a *changed*
/// selection is a fresh pass (recompute box, may thin a packed block into gaps).
#[derive(Resource, Default)]
struct RandomizeState(Option<RandomizeSnapshot>);

struct RandomizeSnapshot {
    /// Order-independent hash of the tile entities the last pass produced.
    key: u64,
    /// The bounding box (cells) that pass scattered within — reused on repeats
    /// so the field never shrinks.
    min: IVec2,
    max: IVec2,
}

/// A selected painted tile gathered by [`randomize_selection`]: its entity, its
/// object footprint (`None` for a plain single tile), and its layer's tile size.
struct RandomTile {
    entity: Entity,
    footprint: Option<(u32, u32)>,
    /// The tilemap whose grid the tile is on (the root's config, even for a
    /// tile on one of its paint layers).
    layer: TilemapLayer,
    /// The size the tile's sprite draws at, which places an isometric tile.
    size: Vec2,
}

/// The tilemap config a painted tile answers to: its parent's, or, for a tile
/// on a paint layer, the tilemap above that.
fn owning_tilemap(world: &World, tile: Entity) -> Option<TilemapLayer> {
    let parent = world.get::<ChildOf>(tile)?.parent();
    world
        .get::<TilemapLayer>(parent)
        .or_else(|| world.get::<ChildOf>(parent).and_then(|p| world.get::<TilemapLayer>(p.parent())))
        .cloned()
}

/// Order-independent hash of a set of tile entities — the [`RandomizeState`] key
/// identifying "the same selection" across presses.
fn tile_set_key(entities: &[Entity]) -> u64 {
    // XOR-fold per-entity hashes so order doesn't matter and no sort is needed.
    entities
        .iter()
        .fold(0u64, |acc, e| acc ^ splitmix64(e.to_bits()))
}

/// **Randomise** the current viewport selection: move every selected tile/object
/// to a random cell **within the selection's own bounding box** — the "grid of
/// trees → forest" action, driven by the viewport-toolbar dice button.
///
/// The catch pressing it repeatedly must avoid is collapsing the field inward.
/// So the first press on a given selection **thins** it (tiles that collide on a
/// random cell are dropped, turning a packed block into a ~63%-coverage scatter
/// with natural gaps) and records the selection's bounding box in
/// [`RandomizeState`]. Every later press on that same (thinned) selection is a
/// **repeat**: it reuses the cached box and places the tiles at *unique* cells —
/// no more deletion and no shrinking box — so it just reshuffles the same trees
/// into a fresh layout. Changing the selection starts a new pass.
///
/// `TilemapTile`, `Transform` and the entity `Name` all move to the new cell so
/// the data stays truthful (erase/repaint by cell keep working). Only real
/// painted tiles are touched; anything else in a mixed selection is left as-is.
/// Runs as a deferred `&mut World` tool activator. Wraps the scatter in an undo
/// snapshot of the active layer so the whole reshuffle is one Ctrl+Z step.
fn randomize_selection(world: &mut World) {
    // Snapshot every layer the selected tiles live in. It used to be the active
    // tilemap's root only, but painted tiles sit under its paint layers, so the
    // root's before and after matched and nothing was ever recorded.
    let mut layers: Vec<Entity> = world
        .get_resource::<EditorSelection>()
        .map(|s| s.get_all())
        .unwrap_or_default()
        .into_iter()
        .filter(|&e| world.get::<TilemapTile>(e).is_some())
        .filter_map(|e| world.get::<ChildOf>(e).map(|c| c.parent()))
        .collect();
    layers.sort();
    layers.dedup();
    let before: Vec<TilemapLayerSnapshot> =
        layers.iter().map(|&layer| TilemapLayerSnapshot { layer, tiles: capture_layer_tiles(world, layer) }).collect();
    randomize_selection_inner(world);
    let after: Vec<TilemapLayerSnapshot> =
        layers.iter().map(|&layer| TilemapLayerSnapshot { layer, tiles: capture_layer_tiles(world, layer) }).collect();
    if before.iter().zip(&after).all(|(b, a)| b.tiles == a.tiles) {
        return;
    }
    // `&Vec`, not a slice: it is `SnapshotCmd`'s `fn(&mut World, &S)` with `S = Vec<_>`.
    #[allow(clippy::ptr_arg)]
    fn restore_layers(world: &mut World, snaps: &Vec<TilemapLayerSnapshot>) {
        for snap in snaps {
            restore_tilemap(world, snap);
        }
    }
    let ctx = renzora_undo::active_context(world);
    renzora_undo::record(
        world,
        ctx.clone(),
        Box::new(renzora_undo::SnapshotCmd {
            label: "Randomise tiles".to_string(),
            before,
            after,
            restore: restore_layers,
            merge_key: None,
        }),
    );
    renzora_undo::seal(world, &ctx);
}

fn randomize_selection_inner(world: &mut World) {
    let Some(selected) = world.get_resource::<EditorSelection>().map(|s| s.get_all()) else {
        return;
    };
    if selected.is_empty() {
        return;
    }

    // Pass 1: collect the painted tiles (footprint + tile size) and the bounding
    // box of their cells. Non-tile entities are kept selected, untouched.
    let mut tiles: Vec<RandomTile> = Vec::new();
    let mut others: Vec<Entity> = Vec::new();
    let mut min = IVec2::splat(i32::MAX);
    let mut max = IVec2::splat(i32::MIN);
    for &e in &selected {
        let cell = match world.get::<TilemapTile>(e) {
            Some(t) => IVec2::new(t.x, t.y),
            None => {
                others.push(e);
                continue;
            }
        };
        // Tiles on a paint layer answer to the tilemap above it. Looking only
        // at the direct parent left every paint-layer tile out of the shuffle.
        let layer = match owning_tilemap(world, e) {
            Some(l) if l.tile_size > 0.0 => l,
            _ => {
                others.push(e);
                continue;
            }
        };
        let footprint = world
            .get::<SpriteAtlasRegion>(e)
            .map(|r| (r.w, r.h))
            .or_else(|| world.get::<TileObject>(e).map(|o| (o.w, o.h)));
        min = min.min(cell);
        max = max.max(cell);
        let size = world.get::<SpriteCustomSize>(e).map_or(Vec2::splat(layer.tile_size), |s| s.0);
        tiles.push(RandomTile { entity: e, footprint, layer, size });
    }
    if tiles.is_empty() {
        return;
    }

    // Is this the same selection as the last pass? If so, reuse its box and don't
    // thin (repeat); otherwise it's a fresh pass over this selection's own box.
    let tile_ids: Vec<Entity> = tiles.iter().map(|t| t.entity).collect();
    let key = tile_set_key(&tile_ids);
    let cached = world
        .get_resource::<RandomizeState>()
        .and_then(|s| s.0.as_ref())
        .filter(|snap| snap.key == key)
        .map(|snap| (snap.min, snap.max));
    let (bmin, bmax, thin) = match cached {
        Some((mn, mx)) => (mn, mx, false),
        None => (min, max, true),
    };

    let seed = splitmix64(RANDOMIZE_SEED.fetch_add(0x9E37_79B9_7F4A_7C15, Ordering::Relaxed));
    let bw = (bmax.x - bmin.x + 1).max(1) as u64;
    let bh = (bmax.y - bmin.y + 1).max(1) as u64;
    // Candidate cell for a tile's `base` hash on attempt `a` (one hash → both
    // axes). Attempt varies the hash so a rejected cell retries elsewhere.
    let cell_for = |base: u64, a: u64| {
        let h = splitmix64(base ^ RNG_STEP_SALT.wrapping_mul(a + 1));
        IVec2::new(
            bmin.x + (h % bw) as i32,
            bmin.y + ((h / bw) % bh) as i32,
        )
    };

    // Pass 2: place each tile. On a fresh pass a collision drops the tile (gaps);
    // on a repeat we probe for a free cell (no deletion — count stays put).
    let mut occupied: HashSet<(i32, i32)> = HashSet::with_capacity(tiles.len());
    let mut survivors = others;
    let mut placed_tiles: Vec<Entity> = Vec::with_capacity(tiles.len());
    for t in &tiles {
        let base = splitmix64(t.entity.to_bits() ^ seed);
        let cell = if thin {
            let c = cell_for(base, 0);
            if !occupied.insert((c.x, c.y)) {
                world.despawn(t.entity);
                continue;
            }
            c
        } else {
            // Repeat: find a free cell (up to 32 tries), else fall back to the
            // first candidate and allow the rare overlap rather than deleting.
            let mut chosen = cell_for(base, 0);
            for a in 0..32 {
                let c = cell_for(base, a);
                if occupied.insert((c.x, c.y)) {
                    chosen = c;
                    break;
                }
            }
            occupied.insert((chosen.x, chosen.y));
            chosen
        };
        let placed = t.layer.tile_placement(cell, t.footprint.unwrap_or((1, 1)), t.size);
        if let Some(mut tf) = world.get_mut::<Transform>(t.entity) {
            tf.translation.x = placed.translation.x;
            tf.translation.y = placed.translation.y;
        }
        // An isometric tile's sort point is measured from where it now stands.
        if let Some(y) = placed.y_sort {
            world.entity_mut(t.entity).insert(y);
        }
        if let Some(mut tile) = world.get_mut::<TilemapTile>(t.entity) {
            tile.x = cell.x;
            tile.y = cell.y;
        }
        if let Some(mut name) = world.get_mut::<Name>(t.entity) {
            *name = Name::new(if t.footprint.is_some() {
                format!("Object ({}, {})", cell.x, cell.y)
            } else {
                format!("Tile ({}, {})", cell.x, cell.y)
            });
        }
        placed_tiles.push(t.entity);
        survivors.push(t.entity);
    }

    // Remember this pass keyed on the tiles that survived, so the next press on
    // the same set is recognised as a repeat (reuse box, don't thin again).
    if let Some(mut state) = world.get_resource_mut::<RandomizeState>() {
        state.0 = Some(RandomizeSnapshot {
            key: tile_set_key(&placed_tiles),
            min: bmin,
            max: bmax,
        });
    }
    if survivors.len() != selected.len() {
        if let Some(selection) = world.get_resource::<EditorSelection>() {
            selection.set_multiple(survivors);
        }
    }
}

/// Keep [`ActiveTilemap`] pointing at a live layer: follow hierarchy selection
/// when it lands on a tilemap and drop despawned entities. Deliberately does
/// NOT auto-adopt a layer when none is active — "no active tilemap" is a real
/// state (the user deselected via the tab strip); while in it painting stays
/// dormant (see [`sync_paint_mode`]) so the viewport behaves normally.
fn sync_active_tilemap(
    selection: Res<EditorSelection>,
    layers: Query<Entity, With<TilemapLayer>>,
    paint_layers: Query<(), With<TilemapPaintLayer>>,
    tiles: Query<(), With<TilemapTile>>,
    parents: Query<&ChildOf>,
    mut active: ResMut<ActiveTilemap>,
    mut active_layer: ResMut<ActivePaintLayer>,
    mut settings: Option<ResMut<ViewportSettings>>,
) {
    if selection.is_changed() {
        if let Some(e) = selection.get() {
            // Selecting something that is not part of a tilemap means working
            // on it, not painting: drop the brush, or a drag on the sprite just
            // picked would paint tiles under it instead of moving it.
            let tile_related = tiles.contains(e) || layers.contains(e) || paint_layers.contains(e);
            if !tile_related {
                if let Some(s) = settings.as_deref_mut() {
                    use renzora_viewport_api::ViewportMode;
                    if matches!(s.viewport_mode, ViewportMode::Paint | ViewportMode::Erase) {
                        s.viewport_mode = ViewportMode::Scene;
                    }
                }
            }
            // Selecting in the Hierarchy picks what you paint on, as clicking a
            // layer does in an image editor: a tilemap paints its base, a paint
            // layer itself, and a painted tile the layer it sits on.
            let owner = if tiles.contains(e) { parents.get(e).ok().map(|c| c.parent()) } else { Some(e) };
            let target = owner.and_then(|o| {
                if layers.contains(o) {
                    Some((o, None))
                } else if paint_layers.contains(o) {
                    parents.get(o).ok().map(|c| c.parent()).filter(|r| layers.contains(*r)).map(|r| (r, Some(o)))
                } else {
                    None
                }
            });
            if let Some((tilemap, layer)) = target {
                if active.0 != Some(tilemap) {
                    active.0 = Some(tilemap);
                }
                if active_layer.0 != layer {
                    active_layer.0 = layer;
                }
            }
        }
    }
    if let Some(e) = active.0 {
        if !layers.contains(e) {
            active.0 = None;
        }
    }
}

/// Derive [`TilemapPaintMode`] from the viewport's Mode dropdown: painting is
/// live while the mode is **Paint** or **Erase** and a tilemap is active.
/// The dropdown is the single source of truth — the palette arms it by
/// setting the mode (see `select_tiles_from_atlas`), Esc/Tab switch it back,
/// and there is no separate toolbar button to disagree with it.
fn sync_paint_mode(
    settings: Option<Res<ViewportSettings>>,
    active: Res<ActiveTilemap>,
    mut paint: ResMut<TilemapPaintMode>,
) {
    use renzora_viewport_api::ViewportMode;
    let mode = settings.map(|s| s.viewport_mode).unwrap_or_default();
    let want = matches!(mode, ViewportMode::Paint | ViewportMode::Erase) && active.0.is_some();
    let erase = mode == ViewportMode::Erase;
    if paint.active != want {
        paint.active = want;
    }
    if paint.erase != erase {
        paint.erase = erase;
    }
}

/// Mirror paint mode into the shared [`ViewportBrushActive`] flag so the 2D
/// picker/drag systems stand down while painting.
fn sync_brush_active(paint: Res<TilemapPaintMode>, mut brush_active: ResMut<ViewportBrushActive>) {
    let want = paint.active;
    if brush_active.0 != want {
        brush_active.0 = want;
    }
}

/// **Tab** toggles Scene ↔ Paint mode while the pointer is over the 2D
/// viewport and a tilemap is active — the keyboard mirror of the header's
/// Mode dropdown. Gated on viewport hover so Tab keeps its meaning in text
/// fields and other panels.
fn toggle_paint_mode_shortcut(
    keys: Res<ButtonInput<KeyCode>>,
    viewport: Option<Res<ViewportState>>,
    active: Res<ActiveTilemap>,
    mut settings: Option<ResMut<ViewportSettings>>,
) {
    use renzora_viewport_api::ViewportMode;
    if !keys.just_pressed(KeyCode::Tab) || active.0.is_none() {
        return;
    }
    if !viewport.is_some_and(|v| v.hovered) {
        return;
    }
    let Some(settings) = settings.as_deref_mut() else {
        return;
    };
    if settings.viewport_view != ViewportView::Two {
        return;
    }
    settings.viewport_mode = if settings.viewport_mode == ViewportMode::Paint {
        ViewportMode::Scene
    } else {
        ViewportMode::Paint
    };
}

/// Esc drops the brush/eraser by switching the viewport mode back to Select.
fn escape_to_scene_mode(
    keys: Res<ButtonInput<KeyCode>>,
    paint: Res<TilemapPaintMode>,
    mut settings: Option<ResMut<ViewportSettings>>,
) {
    use renzora_viewport_api::ViewportMode;
    if !paint.active || !keys.just_pressed(KeyCode::Escape) {
        return;
    }
    if let Some(settings) = settings.as_deref_mut() {
        if matches!(
            settings.viewport_mode,
            ViewportMode::Paint | ViewportMode::Erase
        ) {
            settings.viewport_mode = ViewportMode::Scene;
        }
    }
}

/// A right-*click* (press + release with no meaningful movement) over the 2D
/// viewport drops the brush/eraser back to Select — a quick "get out of paint
/// mode" without reaching for Esc/Tab or the dropdown. A right-*drag* is the 2D
/// camera pan and must be preserved, so the switch only fires when the cursor
/// barely moved between press and release; any drift past [`RIGHT_CLICK_DRAG_PX`]
/// marks it a pan and cancels the switch.
fn right_click_to_select(
    mouse: Res<ButtonInput<MouseButton>>,
    viewport: Option<Res<ViewportState>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut settings: Option<ResMut<ViewportSettings>>,
    // Press position (window px) + whether the hold has become a drag.
    mut press: Local<Option<Vec2>>,
    mut dragged: Local<bool>,
) {
    use renzora_viewport_api::ViewportMode;
    /// Movement (window px) past which a right hold is a pan, not a click.
    const RIGHT_CLICK_DRAG_PX: f32 = 5.0;

    let cursor = windows.single().ok().and_then(|w| w.cursor_position());

    if mouse.just_pressed(MouseButton::Right) {
        *press = cursor;
        *dragged = false;
    }
    // Latch "this became a pan" as soon as the cursor leaves the click radius,
    // so a drag that returns near the start still counts as a pan.
    if mouse.pressed(MouseButton::Right) && !*dragged {
        if let (Some(p), Some(c)) = (*press, cursor) {
            if p.distance(c) > RIGHT_CLICK_DRAG_PX {
                *dragged = true;
            }
        }
    }
    if !mouse.just_released(MouseButton::Right) {
        return;
    }
    let was_click = !*dragged && press.is_some();
    *press = None;
    *dragged = false;
    if !was_click {
        return; // it was a pan — leave the mode alone
    }
    // Only when the pointer is over the 2D viewport and we're actually painting.
    if !viewport.is_some_and(|v| v.hovered) {
        return;
    }
    let Some(settings) = settings.as_deref_mut() else {
        return;
    };
    if settings.viewport_view != ViewportView::Two {
        return;
    }
    if matches!(
        settings.viewport_mode,
        ViewportMode::Paint | ViewportMode::Erase
    ) {
        settings.viewport_mode = ViewportMode::Scene;
    }
}

/// Window-cursor → 2D world position through the editor 2D camera + viewport
/// panel rect. `None` if the cursor is outside the panel.
pub(crate) fn cursor_to_world(
    cursor: Vec2,
    vs: &ViewportState,
    camera: &Camera,
    cam_gt: &GlobalTransform,
) -> Option<Vec2> {
    let in_rect = cursor - vs.screen_position;
    if in_rect.x < 0.0
        || in_rect.y < 0.0
        || in_rect.x >= vs.screen_size.x
        || in_rect.y >= vs.screen_size.y
    {
        return None;
    }
    let image_size = vs.current_size.as_vec2();
    if image_size.x <= 0.0 || image_size.y <= 0.0 {
        return None;
    }
    let scaled = Vec2::new(
        in_rect.x * image_size.x / vs.screen_size.x,
        in_rect.y * image_size.y / vs.screen_size.y,
    );
    camera.viewport_to_world_2d(cam_gt, scaled).ok()
}

/// Paint (left-drag) or erase (Alt+left-drag) tiles in the active layer while
/// paint mode is on and we're in 2D edit view. Right-drag is deliberately NOT
/// an eraser — it belongs to the 2D camera pan.
///
/// Every painted tile is a real sprite entity, child of the layer: `Sprite`
/// bound to the tileset (via the persisted `SpriteImagePath`), `SpriteSheet`
/// picking the atlas frame (the engine derives `Sprite.rect` from it), and
/// [`TilemapTile`] recording the grid cell so re-painting a cell replaces its
/// tile instead of stacking a second one.
///
/// Strokes are **interpolated**: each frame stamps every cell on the line
/// from the previous cell to the current one, so a fast drag can't skip
/// cells and leave holes. **Shift+drag** switches to a rectangle fill — the
/// press anchors a corner, the drag sizes the region (the ghost preview shows
/// it), and release fills it by tiling the brush block (or erases it when Alt
/// was held at press).
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn paint_tiles(
    // Tupled: a bare system tops out at 16 params and this one needs 17.
    (mouse, keys): (Res<ButtonInput<MouseButton>>, Res<ButtonInput<KeyCode>>),
    paint: Res<TilemapPaintMode>,
    brush: Res<TilemapBrush>,
    settings: Option<Res<ViewportSettings>>,
    viewport: Option<Res<ViewportState>>,
    play: Option<Res<PlayModeState>>,
    // Tupled (the system rides the 16-param cap): the active tilemap, which
    // paint layer strokes write into, and the query to validate/lock-check it.
    (active, active_layer, paint_layers, tool, xform): (
        Res<ActiveTilemap>,
        Res<ActivePaintLayer>,
        Query<(&TilemapPaintLayer, &ChildOf)>,
        Res<TilemapTool>,
        Res<BrushTransform>,
    ),
    images: Res<Assets<Image>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cameras_2d: Query<(&Camera, &GlobalTransform), With<EditorCamera2d>>,
    layers: Query<(&TilemapLayer, Option<&TilesetHandle>, Option<&TilesetImages>, &GlobalTransform)>,
    // Tupled with the tile query (the 16-param cap): each tile's current image
    // path, so a repaint can put the tileset back on a tile showing another.
    (tiles, image_paths, looks, pictures): (
        TileQuery,
        Query<&SpriteImagePath>,
        Query<&SpriteLook>,
        preview::TileSprites,
    ),
    mut sheets: Query<&mut SpriteSheet>,
    mut rect_drag: ResMut<PaintRectDrag>,
    mut commands: Commands,
    // Tupled Locals: `last_cell` gates stroke interpolation for 1×1 tiles;
    // `last_object` tracks the last multi-tile object's anchor so a drag tiles
    // objects edge-to-edge instead of stamping one per cell; `painting` latches
    // whether the current mouse-hold is an actual paint gesture (press began over
    // the viewport) vs. a drag that merely wandered in. (The system is at the
    // 16-param cap, so the Locals share one slot.)
    (mut last_cell, mut last_object, mut painting): (
        Local<Option<IVec2>>,
        Local<Option<IVec2>>,
        Local<bool>,
    ),
) {
    if !paint.active
        || play.is_some_and(|p| p.is_in_play_mode())
        || settings.map(|s| s.viewport_view).unwrap_or_default() != ViewportView::Two
    {
        if rect_drag.0.is_some() {
            rect_drag.0 = None;
        }
        // Clear stroke state so re-entering Paint starts fresh — a stale
        // `last_object` anchor must not gate the first click of a new stroke.
        *last_cell = None;
        *last_object = None;
        return;
    }
    // Fill and Pick are clicks, handled by `fill_and_pick_tiles`; Select is
    // `select`'s.
    if matches!(*tool, TilemapTool::Fill | TilemapTool::Pick | TilemapTool::Select | TilemapTool::Terrain) {
        rect_drag.0 = None;
        *last_cell = None;
        *last_object = None;
        return;
    }
    let xf = *xform;
    let Some(layer_entity) = active.0 else {
        rect_drag.0 = None;
        return;
    };
    let Ok((layer, tileset, folder, gt)) = layers.get(layer_entity) else {
        rect_drag.0 = None;
        return;
    };
    let ts = layer.tile_size;
    if ts <= 0.0 || !layer.grid().is_valid() {
        return;
    }
    // Strokes write into the active PAINT LAYER when it belongs to this
    // tilemap; otherwise the tilemap root (the implicit base layer). A locked
    // layer swallows the stroke entirely — no fallback to another layer, that
    // would paint somewhere the user isn't looking.
    let paint_root = match active_layer.0.and_then(|e| paint_layers.get(e).ok().map(|p| (e, p))) {
        Some((e, (pl, child_of))) if child_of.parent() == layer_entity => {
            if pl.locked {
                return;
            }
            e
        }
        _ => layer_entity,
    };
    // What each palette index paints. Waits for an atlas to load so a
    // half-loaded one doesn't bake a wrong hframes/vframes.
    let Some(palette) = Palette::new(layer, tileset, folder, &images) else {
        return;
    };
    let tile_px = layer.atlas_tile_px.max(1);
    // The atlas image and path an object is cut from (objects are atlas-only).
    let (atlas_image, atlas_path) = match &palette {
        Palette::Atlas { image, path, .. } => (image.clone(), path.clone()),
        Palette::Folder { .. } => (Handle::default(), layer.tileset_path.clone()),
    };
    // More than one picked cell paints a single composite "object" sprite (a
    // tree/house) rather than one sprite per cell. A solid-rectangle pick uses
    // the cheap atlas-crop object (`stamp_object`); a non-rectangular pick bakes
    // a texture (`stamp_tile_object`). One cell → ordinary per-cell tiling.
    let object_brush = brush.selected.len() > 1 && palette.supports_objects();
    // The palette-authored collision box for this pick (if the user set one
    // via the panel's wall button) — stamped objects carry it as an entity
    // collider so they block 2D bodies out of the box.
    let obj_collider = layer.collider_for(brush.col, brush.row, brush.w.max(1), brush.h.max(1));

    // Shared per-cell ops (`fn`s, not closures — both need `commands`/`sheets`
    // mutably and are called from several paths below).
    #[allow(clippy::too_many_arguments)]
    fn stamp_cell(
        tc: IVec2,
        idx: u32,
        layer: &TilemapLayer,
        palette: &Palette,
        layer_entity: Entity,
        tiles: &TileQuery,
        image_paths: &Query<&SpriteImagePath>,
        looks: &Query<&SpriteLook>,
        xf: BrushTransform,
        sheets: &mut Query<&mut SpriteSheet>,
        commands: &mut Commands,
    ) {
        // An index past the palette, or a folder image still loading: nothing
        // to paint yet (its size decides where an isometric tile stands).
        let Some(art) = palette.art(idx) else { return };
        let (transform, y_sort) = tile_transform(layer, tc, art.size, art.offset, xf);
        let (cols, rows, path) = (art.sheet.hframes, art.sheet.vframes, art.path.as_str());
        // Only a *single* tile (no composite object) at this cell is the replace
        // target — an object here is left for the object paths.
        let existing = tiles
            .iter()
            .find(|(_, t, p, region, object)| {
                region.is_none()
                    && object.is_none()
                    && p.parent() == layer_entity
                    && t.x == tc.x
                    && t.y == tc.y
            })
            .map(|(e, _, _, _, _)| (e, image_paths.get(e).ok().map(|p| p.0.clone())));
        if let Some((existing, current_path)) = existing {
            // Re-painting a cell just swaps the frame — cheaper than a
            // despawn/respawn and keeps any user tweaks on the entity.
            if let Ok(mut sheet) = sheets.get_mut(existing) {
                if sheet.hframes != cols || sheet.vframes != rows || sheet.frame != art.sheet.frame {
                    *sheet = art.sheet;
                }
                // A tile showing some other image (one retargeted in the
                // Inspector, or by an image drop before drops skipped tiles)
                // gets the tileset back. Painting over it is what a person
                // tries to fix it with, and before this it changed nothing.
                // Inserted, not mutated, so the lifecycle observer rebinds
                // `Sprite.image`.
                if current_path.as_deref() != Some(path) {
                    commands.entity(existing).try_insert(SpriteImagePath(path.to_string()));
                }
                // The brush's turn and flips replace the tile's. A tile that
                // has a look keeps getting one (set back to unflipped rather
                // than removed, since `Sprite` would otherwise keep its flip).
                let had = looks.get(existing).ok().copied();
                let look = xf.apply_to(had);
                // Folder images differ in size, and the size decides where an
                // isometric tile stands, so both follow the new tile.
                commands.entity(existing).try_insert((transform, SpriteCustomSize(art.size)));
                match y_sort {
                    Some(y) => {
                        commands.entity(existing).try_insert(y);
                    }
                    None => {
                        commands.entity(existing).try_remove::<renzora_scene_api::YSort>();
                    }
                }
                if had.is_some() || look != SpriteLook::default() {
                    commands.entity(existing).try_insert(look);
                }
                return;
            }
            // No SpriteSheet (shouldn't happen for painted tiles) — rebuild.
            commands.entity(existing).try_despawn();
        }
        let spawned = commands.spawn((
            Name::new(format!("Tile ({}, {})", tc.x, tc.y)),
            Node2d,
            TilemapTile { x: tc.x, y: tc.y },
            transform,
            Visibility::default(),
            Sprite {
                image: art.image.clone(),
                custom_size: Some(art.size),
                ..default()
            },
            SpriteImagePath(art.path.clone()),
            SpriteCustomSize(art.size),
            art.sheet,
            ChildOf(layer_entity),
        ))
        .id();
        if let Some(y) = y_sort {
            commands.entity(spawned).insert(y);
        }
        if xf.flips() {
            commands.entity(spawned).insert(xf.apply_to(None));
        }
    }
    fn erase_cell(tc: IVec2, layer_entity: Entity, tiles: &TileQuery, commands: &mut Commands) {
        // Erase the single tile at this exact cell, plus any composite object
        // whose footprint covers it — so erasing anywhere on a stamped tree
        // deletes the whole tree, not a phantom cell it doesn't own.
        for (e, t, p, region, object) in tiles.iter() {
            if p.parent() != layer_entity {
                continue;
            }
            let hit = match entity_footprint(region, object) {
                Some((w, h)) => object_covers(IVec2::new(t.x, t.y), w, h, tc),
                None => t.x == tc.x && t.y == tc.y,
            };
            if hit {
                commands.entity(e).try_despawn();
            }
        }
    }
    /// Clear what a new object at top-left cell `c` (footprint `w × h`) will sit
    /// on: an object already anchored on `c` (clean re-stamp) and any loose
    /// single tiles inside the footprint (so the object doesn't render tangled
    /// with same-z tiles). Overlapping *other* objects are left alone — a drag
    /// lays them down on purpose.
    fn clear_under(
        c: IVec2,
        w: u32,
        h: u32,
        layer_entity: Entity,
        tiles: &TileQuery,
        commands: &mut Commands,
    ) {
        for (e, t, p, region, object) in tiles.iter() {
            if p.parent() != layer_entity {
                continue;
            }
            let remove = if region.is_some() || object.is_some() {
                t.x == c.x && t.y == c.y
            } else {
                object_covers(c, w, h, IVec2::new(t.x, t.y))
            };
            if remove {
                commands.entity(e).try_despawn();
            }
        }
    }
    /// Spawn one composite object for a **solid rectangular** pick, anchored at
    /// top-left cell `c`. A single sprite cropped to the atlas block (persisted
    /// via [`SpriteAtlasRegion`]) — the cheap path that shares the atlas
    /// texture, used when the pick has no holes.
    #[allow(clippy::too_many_arguments)]
    fn stamp_object(
        c: IVec2,
        brush: &TilemapBrush,
        tile_px: u32,
        ts: f32,
        layer: &TilemapLayer,
        layer_entity: Entity,
        image: &Handle<Image>,
        path: &str,
        collider: Option<TileObjectCollider>,
        xf: BrushTransform,
        tiles: &TileQuery,
        commands: &mut Commands,
    ) {
        let w = brush.w.max(1);
        let h = brush.h.max(1);
        clear_under(c, w, h, layer_entity, tiles, commands);
        let cw = w as f32 * ts;
        let ch = h as f32 * ts;
        // `c` is the block's TOP-LEFT cell (palette orientation): it extends
        // right (+x) and down (−y in world), matching the per-tile paint below.
        // On a square grid it sits centred on its cells and sorts by its
        // bottom edge; on an isometric one it stands on the footprint's lowest
        // point.
        let placed = layer.tile_placement(c, (w, h), Vec2::new(cw, ch));
        let px = tile_px.max(1) as f32;
        // Same edge inset the engine's crop uses, so a fractional zoom can't
        // bleed the neighbouring atlas cell across the block's outer edge.
        const EDGE_INSET: f32 = 0.05;
        let rect = Rect::new(
            brush.col as f32 * px + EDGE_INSET,
            brush.row as f32 * px + EDGE_INSET,
            (brush.col + w) as f32 * px - EDGE_INSET,
            (brush.row + h) as f32 * px - EDGE_INSET,
        );
        let spawned = commands.spawn((
            Name::new(format!("Object ({}, {})", c.x, c.y)),
            Node2d,
            TilemapTile { x: c.x, y: c.y },
            Transform::from_translation(placed.translation.extend(0.0)),
            Visibility::default(),
            // Objects y-sort out of the box (see `tile_placement`): a tree
            // sorts by its base, so a character above it draws behind the
            // canopy and one below draws in front. Toggleable per entity in
            // the inspector's Sprite Image card.
            placed.y_sort.unwrap_or_default(),
            Sprite {
                image: image.clone(),
                custom_size: Some(Vec2::new(cw, ch)),
                rect: Some(rect),
                ..default()
            },
            SpriteImagePath(path.to_string()),
            SpriteCustomSize(Vec2::new(cw, ch)),
            SpriteAtlasRegion {
                col: brush.col,
                row: brush.row,
                w,
                h,
                tile_px: tile_px.max(1),
            },
            ChildOf(layer_entity),
        ))
        .id();
        // Palette-authored collision box → real entity collider. The sprite
        // routes the shape to the 2D physics backend; the non-default values
        // opt it out of auto-fit (which fits factory-default shapes only).
        if let Some(col) = collider {
            commands.entity(spawned).insert(col.shape_data(ts));
        }
        // An object mirrors as a whole. It does not turn: a non-square block
        // would leave its footprint, and its y-sort pivot with it.
        if xf.flips() {
            commands.entity(spawned).insert(xf.apply_to(None));
        }
    }
    /// Spawn one composite object for a **non-rectangular** pick (scattered
    /// cells, e.g. a canopy over a narrow trunk), anchored at top-left cell `c`.
    /// Records the picked cells in a [`TileObject`]; the runtime baker builds
    /// the transparent-gap texture and inserts the `Sprite`, so this is one
    /// entity that shows only the tiles the user chose.
    #[allow(clippy::too_many_arguments)]
    fn stamp_tile_object(
        c: IVec2,
        brush: &TilemapBrush,
        tile_px: u32,
        ts: f32,
        layer: &TilemapLayer,
        layer_entity: Entity,
        path: &str,
        collider: Option<TileObjectCollider>,
        xf: BrushTransform,
        tiles: &TileQuery,
        commands: &mut Commands,
    ) {
        let w = brush.w.max(1);
        let h = brush.h.max(1);
        clear_under(c, w, h, layer_entity, tiles, commands);
        let cells: Vec<TileObjectCell> = brush
            .cells()
            .into_iter()
            .map(|(dx, dy, _idx)| TileObjectCell {
                dx: dx as u32,
                dy: dy as u32,
                col: brush.col + dx as u32,
                row: brush.row + dy as u32,
            })
            .collect();
        let cw = w as f32 * ts;
        let ch = h as f32 * ts;
        let placed = layer.tile_placement(c, (w, h), Vec2::new(cw, ch));
        let spawned = commands
            .spawn((
                Name::new(format!("Object ({}, {})", c.x, c.y)),
                Node2d,
                TilemapTile { x: c.x, y: c.y },
                Transform::from_translation(placed.translation.extend(0.0)),
                Visibility::default(),
                // Same y-sort as the atlas-crop object path.
                placed.y_sort.unwrap_or_default(),
                SpriteCustomSize(Vec2::new(cw, ch)),
                TileObject {
                    tileset_path: path.to_string(),
                    tile_px: tile_px.max(1),
                    w,
                    h,
                    cells,
                },
                ChildOf(layer_entity),
            ))
            .id();
        // Same palette-authored collider as the atlas-crop path above.
        if let Some(col) = collider {
            commands.entity(spawned).insert(col.shape_data(ts));
        }
        if xf.flips() {
            commands.entity(spawned).insert(xf.apply_to(None));
        }
    }
    /// Stamp one object at top-left cell `c`, picking the cheap atlas-crop path
    /// for a solid-rectangle pick and the baked-texture path otherwise.
    #[allow(clippy::too_many_arguments)]
    fn stamp_auto(
        c: IVec2,
        brush: &TilemapBrush,
        tile_px: u32,
        ts: f32,
        layer: &TilemapLayer,
        layer_entity: Entity,
        image: &Handle<Image>,
        path: &str,
        collider: Option<TileObjectCollider>,
        xf: BrushTransform,
        tiles: &TileQuery,
        commands: &mut Commands,
    ) {
        if brush.is_solid_rect() {
            stamp_object(
                c, brush, tile_px, ts, layer, layer_entity, image, path, collider, xf, tiles, commands,
            );
        } else {
            stamp_tile_object(
                c, brush, tile_px, ts, layer, layer_entity, path, collider, xf, tiles, commands,
            );
        }
    }

    // Release edge: commit a pending rectangle fill. Runs before the hover
    // guards on purpose — releasing with the cursor off the panel must still
    // commit (the region was authored in-world while dragging).
    if !mouse.pressed(MouseButton::Left) {
        *last_cell = None;
        *last_object = None;
        *painting = false;
        if let Some((a, b, erase)) = rect_drag.0.take() {
            let min = a.min(b);
            let max = a.max(b);
            let count = (max.x - min.x + 1) as i64 * (max.y - min.y + 1) as i64;
            if count > RECT_FILL_MAX_CELLS {
                warn!(
                    "[tilemap] rectangle fill skipped: {count} cells exceeds the {RECT_FILL_MAX_CELLS} cap"
                );
                return;
            }
            let bw = brush.w.max(1) as i32;
            let bh = brush.h.max(1) as i32;
            let bcols = brush.atlas_cols.max(1);
            if *tool == TilemapTool::Line {
                // The straight line from where the drag began to where it
                // ended, painted like a stroke along it.
                let mut last_anchor: Option<IVec2> = None;
                for c in line_cells(a, b) {
                    if erase {
                        erase_cell(c, paint_root, &tiles, &mut commands);
                    } else if object_brush {
                        if last_anchor.is_none_or(|p| !object_covers(p, brush.w, brush.h, c)) {
                            stamp_auto(
                                c, &brush, tile_px, ts, layer, paint_root, &atlas_image,
                                &atlas_path, obj_collider, xf, &tiles, &mut commands,
                            );
                            last_anchor = Some(c);
                        }
                    } else {
                        for (dx, dy, idx) in brush.cells() {
                            stamp_cell(
                                IVec2::new(c.x + dx, c.y - dy), idx, layer, &palette, paint_root,
                                &tiles, &image_paths, &looks, xf, &mut sheets, &mut commands,
                            );
                        }
                    }
                }
                return;
            }
            if erase {
                for y in min.y..=max.y {
                    for x in min.x..=max.x {
                        erase_cell(IVec2::new(x, y), paint_root, &tiles, &mut commands);
                    }
                }
            } else if object_brush {
                // Multi-tile object brush: tile whole objects on a block-sized
                // lattice from the region's TOP-LEFT (min.x, max.y), so the
                // fill reads as a field of trees/houses, not sliced cells.
                let mut y = max.y;
                while y >= min.y {
                    let mut x = min.x;
                    while x <= max.x {
                        stamp_auto(
                            IVec2::new(x, y), &brush, tile_px, ts, layer, paint_root,
                            &atlas_image, &atlas_path, obj_collider, xf, &tiles,
                            &mut commands,
                        );
                        x += bw;
                    }
                    y -= bh;
                }
            } else {
                for y in min.y..=max.y {
                    for x in min.x..=max.x {
                        // Tile the brush pattern from the region's TOP-LEFT
                        // (min.x, max.y) so it reads in palette orientation.
                        let dx = (x - min.x).rem_euclid(bw) as u32;
                        let dy = (max.y - y).rem_euclid(bh) as u32;
                        let idx = (brush.row + dy) * bcols + (brush.col + dx);
                        stamp_cell(
                            IVec2::new(x, y), idx, layer, &palette, paint_root, &tiles,
                            &image_paths, &looks, xf, &mut sheets, &mut commands,
                        );
                    }
                }
            }
        }
        return;
    }

    // Erase mode makes every stroke an erase; in Paint mode Alt is the
    // momentary eraser, as before.
    let erasing = paint.erase || keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    let Some(vs) = viewport else { return };
    // Only a press that BEGAN over the viewport arms a stroke. `hovered` merely
    // tracks the cursor, so without this a mouse-hold for something else — dragging
    // a dock panel/tab, a scrollbar — that passes over the 2D viewport would start
    // painting. Latch the gesture at press time from where the press landed.
    if mouse.just_pressed(MouseButton::Left) {
        *painting = vs.hovered;
    }
    if !*painting {
        return;
    }
    if !vs.hovered && rect_drag.0.is_none() {
        return;
    }
    let Ok(window) = windows.single() else { return };
    let Some(cursor) = window.cursor_position() else {
        return;
    };
    let Ok((camera, cam_gt)) = cameras_2d.single() else {
        return;
    };
    let Some(world) = cursor_to_world(cursor, &vs, camera, cam_gt) else {
        return;
    };
    let origin = gt.translation().truncate();
    let local = world - origin;
    let cell = layer.cell_at(local);
    // A brush erase removes the tile with a visible pixel under the cursor,
    // which for a wall drawn high above its cell is not the tile in the cell
    // under the cursor; over nothing drawn it removes nothing. The eraser's
    // outline (`preview`) shows the same tile. No stroke interpolation: the
    // cells between two pictures are not what the cursor passed over.
    if erasing && rect_drag.0.is_none() && !(shift || matches!(*tool, TilemapTool::Line | TilemapTool::Rect)) {
        if let Some(hit) = preview::tile_cell_under(world, paint_root, &pictures, &images) {
            if *last_cell != Some(hit) {
                erase_cell(hit, paint_root, &tiles, &mut commands);
                *last_cell = Some(hit);
            }
        }
        return;
    }

    // Shift at press anchors a rectangle; the drag only sizes it (commit is
    // on release, above). Erase intent is captured at press so toggling Alt
    // mid-drag doesn't flip the region's meaning.
    // The Line and Rectangle tools are the same press-drag-release gesture;
    // the commit above decides which shape it becomes.
    let drag_tool = matches!(*tool, TilemapTool::Line | TilemapTool::Rect);
    if rect_drag.0.is_some() || (mouse.just_pressed(MouseButton::Left) && (shift || drag_tool)) {
        let (anchor, erase) = rect_drag.0.map(|(a, _, e)| (a, e)).unwrap_or((cell, erasing));
        rect_drag.0 = Some((anchor, cell, erase));
        *last_cell = Some(cell);
        return;
    }

    if *last_cell == Some(cell) {
        return;
    }
    // Interpolate the stroke: stamp every cell between the previous frame's
    // cell and this one, so a fast drag can't out-run the frame rate and
    // leave holes.
    let from = last_cell.unwrap_or(cell);
    *last_cell = Some(cell);
    if erasing {
        for c in line_cells(from, cell) {
            erase_cell(c, paint_root, &tiles, &mut commands);
        }
    } else if object_brush {
        // Multi-tile object brush: stamp ONE object per position. Only stamp
        // once the cursor has left the last object's footprint, so a drag
        // tiles objects edge-to-edge instead of smearing one per cell; a fresh
        // click always stamps (`last_object` is cleared on release). No
        // interpolation — objects are discrete placements, not a continuous
        // stroke.
        if last_object.is_none_or(|a| !object_covers(a, brush.w, brush.h, cell)) {
            stamp_auto(
                cell, &brush, tile_px, ts, layer, paint_root, &atlas_image,
                &atlas_path, obj_collider, xf, &tiles, &mut commands,
            );
            *last_object = Some(cell);
        }
    } else {
        for c in line_cells(from, cell) {
            // Stamp the whole brush block. `dx` grows right (+x), `dy` grows
            // down (−y in world), so the atlas's top-left tile lands on the
            // cursor cell and the block reads the same orientation it has in
            // the palette.
            for (dx, dy, idx) in brush.cells() {
                let tc = IVec2::new(c.x + dx, c.y - dy);
                stamp_cell(
                    tc, idx, layer, &palette, paint_root, &tiles, &image_paths, &looks, xf,
                    &mut sheets, &mut commands,
                );
            }
        }
    }
}

/// The Fill and Pick tools, both a single click in Paint mode.
///
/// Exclusive and run between `tilemap_stroke_begin` and `tilemap_stroke_end`,
/// so a fill is one undo step like any stroke. Fill floods the connected cells
/// that hold the same tile as the one clicked (4-way), or the connected empty
/// cells, which only makes sense inside what is already painted: an empty fill
/// outside the painted area has no edge and is refused with a Console line.
/// Either way it is capped like a rectangle fill.
fn fill_and_pick_tiles(world: &mut World) {
    use bevy::ecs::system::SystemState;
    use std::collections::{HashMap, VecDeque};

    let tool = *world.resource::<TilemapTool>();
    if !matches!(tool, TilemapTool::Fill | TilemapTool::Pick)
        || !world.resource::<ButtonInput<MouseButton>>().just_pressed(MouseButton::Left)
        || !world.get_resource::<TilemapPaintMode>().is_some_and(|p| p.active)
        || !world.get_resource::<ViewportState>().is_some_and(|v| v.hovered)
    {
        return;
    }
    let Some(layer_entity) = world.resource::<ActiveTilemap>().0 else { return };

    // The clicked cell, the tileset and its grid, as `paint_tiles` works them out.
    type Cursor<'w, 's> = (
        Res<'w, ViewportState>,
        Query<'w, 's, &'static Window, With<PrimaryWindow>>,
        Query<'w, 's, (&'static Camera, &'static GlobalTransform), With<EditorCamera2d>>,
    );
    type Layers<'w, 's> = (
        Query<
            'w,
            's,
            (
                &'static TilemapLayer,
                Option<&'static TilesetHandle>,
                Option<&'static TilesetImages>,
                &'static GlobalTransform,
            ),
        >,
        Res<'w, Assets<Image>>,
        Res<'w, ActivePaintLayer>,
        Query<'w, 's, (&'static TilemapPaintLayer, &'static ChildOf)>,
    );
    let mut state: SystemState<(Cursor, Layers)> = SystemState::new(world);
    let found = {
        let Ok(((vs, windows, cameras), (layers, images, active_layer, paint_layers))) = state.get(world) else {
            return;
        };
        (|| {
            let (layer, tileset, folder, gt) = layers.get(layer_entity).ok()?;
            if !layer.grid().is_valid() {
                return None;
            }
            let cursor = windows.single().ok()?.cursor_position()?;
            let (camera, cam_gt) = cameras.single().ok()?;
            let world_pos = cursor_to_world(cursor, &vs, camera, cam_gt)?;
            let local = world_pos - gt.translation().truncate();
            let cell = layer.cell_at(local);
            let palette = Palette::new(layer, tileset, folder, &images)?;
            // Same layer rule as painting: a locked paint layer takes nothing.
            let root = match active_layer.0.and_then(|e| paint_layers.get(e).ok().map(|p| (e, p))) {
                Some((_, (pl, _))) if pl.locked => return None,
                Some((e, (_, child_of))) if child_of.parent() == layer_entity => e,
                _ => layer_entity,
            };
            Some((cell, root, palette, layer.clone()))
        })()
    };
    let Some((cell, root, palette, layer)) = found else { return };
    let cols = palette.cols();

    // What is painted on this layer: single tiles by cell, and the cells the
    // multi-tile objects cover, which a fill treats as walls.
    let mut singles: HashMap<IVec2, (Entity, u32)> = HashMap::new();
    let mut covered: Vec<(IVec2, u32, u32, Option<SpriteAtlasRegion>)> = Vec::new();
    let mut q = world.query::<(
        Entity,
        &TilemapTile,
        &ChildOf,
        Option<&SpriteSheet>,
        Option<&SpriteAtlasRegion>,
        Option<&TileObject>,
        Option<&SpriteImagePath>,
    )>();
    for (e, t, parent, sheet, region, object, image) in q.iter(world) {
        if parent.parent() != root {
            continue;
        }
        let at = IVec2::new(t.x, t.y);
        match entity_footprint(region, object) {
            Some((w, h)) => covered.push((at, w, h, region.copied())),
            None => {
                // A folder tile whose image left the palette matches nothing,
                // so a fill stops at it like a wall.
                let idx = Palette::index_of(&layer, sheet, image.map(|p| p.0.as_str())).unwrap_or(u32::MAX);
                singles.insert(at, (e, idx));
            }
        }
    }
    let is_covered = |c: IVec2| covered.iter().any(|(a, w, h, _)| object_covers(*a, *w, *h, c));

    if tool == TilemapTool::Pick {
        let mut brush = world.resource_mut::<TilemapBrush>();
        if let Some((_, frame)) = singles.get(&cell).filter(|(_, f)| *f != u32::MAX) {
            let (c, r) = (frame % cols, frame / cols);
            brush.set_rect(c, r, c, r, cols);
        } else if let Some((_, _, _, Some(region))) =
            covered.iter().find(|(a, w, h, _)| object_covers(*a, *w, *h, cell))
        {
            brush.set_rect(region.col, region.row, region.col + region.w - 1, region.row + region.h - 1, cols);
        } else {
            return;
        }
        *world.resource_mut::<TilemapTool>() = TilemapTool::Brush;
        return;
    }

    // Fill.
    if is_covered(cell) {
        return;
    }
    let target = singles.get(&cell).map(|(_, f)| *f);
    let (min, max) = singles.keys().fold((cell, cell), |(lo, hi), c| (lo.min(*c), hi.max(*c)));
    if target.is_none() && (singles.is_empty() || cell.cmplt(min).any() || cell.cmpgt(max).any()) {
        renzora_log_api::console_warn(
            "Tilemap",
            "Fill on empty cells works inside the painted area; this one has no edge to stop at.",
        );
        return;
    }
    let mut region = Vec::new();
    let mut seen = std::collections::HashSet::from([cell]);
    let mut queue = VecDeque::from([cell]);
    while let Some(c) = queue.pop_front() {
        region.push(c);
        if region.len() as i64 > RECT_FILL_MAX_CELLS {
            renzora_log_api::console_warn(
                "Tilemap",
                format!("Fill skipped: the area is over {RECT_FILL_MAX_CELLS} cells."),
            );
            return;
        }
        // The grid's own neighbours: six on a hex grid, where the four square
        // steps leave two of each hexagon's sides unvisited.
        for n in layer.grid().neighbours(c) {
            let in_bounds = n.cmpge(min).all() && n.cmple(max).all();
            let same = singles.get(&n).map(|(_, f)| *f) == target;
            if in_bounds && same && !is_covered(n) && seen.insert(n) {
                queue.push_back(n);
            }
        }
    }

    // In Erase mode (or with Alt held, the momentary eraser) a fill clears
    // the connected area instead. Without this the viewport's Erase button
    // left the Fill tool painting the brush, the opposite of what the lit
    // eraser said a click would do.
    let keys = world.resource::<ButtonInput<KeyCode>>();
    let erasing = world.get_resource::<TilemapPaintMode>().is_some_and(|p| p.erase)
        || keys.pressed(KeyCode::AltLeft)
        || keys.pressed(KeyCode::AltRight);
    if erasing {
        for c in region {
            if let Some((e, _)) = singles.get(&c) {
                world.entity_mut(*e).despawn();
            }
        }
        return;
    }

    // The brush pattern, anchored on the clicked cell, so a multi-tile brush
    // fills as the tiling it would paint.
    let brush = world.resource::<TilemapBrush>();
    let pattern: HashMap<(i32, i32), u32> = brush.cells().into_iter().map(|(dx, dy, i)| ((dx, dy), i)).collect();
    let (bw, bh) = (brush.w.max(1) as i32, brush.h.max(1) as i32);
    let xf = *world.resource::<BrushTransform>();
    for c in region {
        let key = ((c.x - cell.x).rem_euclid(bw), (cell.y - c.y).rem_euclid(bh));
        let Some(&idx) = pattern.get(&key) else { continue };
        let Some(art) = palette.art(idx) else { continue };
        let (transform, y_sort) = tile_transform(&layer, c, art.size, art.offset, xf);
        let e = match singles.get(&c) {
            Some((e, _)) => {
                let had = world.get::<SpriteLook>(*e).copied();
                let look = xf.apply_to(had);
                let same_path = world.get::<SpriteImagePath>(*e).is_some_and(|p| p.0 == art.path);
                let mut entity = world.entity_mut(*e);
                entity.insert((art.sheet, transform, SpriteCustomSize(art.size)));
                // Inserted only on a change, so the image observer rebinds
                // the sprite when a folder tile becomes another image.
                if !same_path {
                    entity.insert(SpriteImagePath(art.path.clone()));
                }
                if had.is_some() || look != SpriteLook::default() {
                    entity.insert(look);
                }
                *e
            }
            None => {
                let e = world
                    .spawn((
                        Name::new(format!("Tile ({}, {})", c.x, c.y)),
                        Node2d,
                        TilemapTile { x: c.x, y: c.y },
                        transform,
                        Visibility::default(),
                        Sprite { image: art.image.clone(), custom_size: Some(art.size), ..default() },
                        SpriteImagePath(art.path.clone()),
                        SpriteCustomSize(art.size),
                        art.sheet,
                        ChildOf(root),
                    ))
                    .id();
                if xf.flips() {
                    world.entity_mut(e).insert(xf.apply_to(None));
                }
                e
            }
        };
        match y_sort {
            Some(y) => {
                world.entity_mut(e).insert(y);
            }
            None => {
                world.entity_mut(e).remove::<renzora_scene_api::YSort>();
            }
        }
    }
}

/// Z turns the brush a quarter clockwise while painting, as the panel's
/// rotate button does. Only with the cursor over the 2D view and no text field
/// taking keys, and only plain Z: Ctrl+Z is undo.
fn rotate_brush_shortcut(
    keys: Res<ButtonInput<KeyCode>>,
    paint: Res<TilemapPaintMode>,
    viewport: Option<Res<ViewportState>>,
    focus: Option<Res<renzora_project_api::InputFocusState>>,
    mut xform: ResMut<BrushTransform>,
) {
    let modifier = [
        KeyCode::ControlLeft,
        KeyCode::ControlRight,
        KeyCode::AltLeft,
        KeyCode::AltRight,
        KeyCode::ShiftLeft,
        KeyCode::ShiftRight,
    ]
    .iter()
    .any(|k| keys.pressed(*k));
    if paint.active
        && keys.just_pressed(KeyCode::KeyZ)
        && !modifier
        && viewport.is_some_and(|v| v.hovered)
        && !focus.is_some_and(|f| f.ui_wants_keyboard)
    {
        xform.quarter_turns = (xform.quarter_turns + 1) % 4;
    }
}

/// A painted child's object footprint in cells, if it's a composite object —
/// from either a solid-rectangle [`SpriteAtlasRegion`] or a baked
/// [`TileObject`]. `None` means it's an ordinary single tile.
fn entity_footprint(region: Option<&SpriteAtlasRegion>, object: Option<&TileObject>) -> Option<(u32, u32)> {
    region
        .map(|r| (r.w, r.h))
        .or_else(|| object.map(|o| (o.w, o.h)))
}

/// Whether the multi-tile object anchored at top-left cell `anchor`, with a
/// `w × h` footprint that extends right (+x) and down (−y in world, palette
/// orientation), covers `cell`. Used for erase-the-whole-object, clean
/// re-stamp, and the drag stamp gate.
fn object_covers(anchor: IVec2, w: u32, h: u32, cell: IVec2) -> bool {
    let (w, h) = (w.max(1) as i32, h.max(1) as i32);
    cell.x >= anchor.x && cell.x < anchor.x + w && cell.y <= anchor.y && cell.y > anchor.y - h
}

/// All grid cells on the line segment `a → b`, inclusive (Bresenham). Used to
/// interpolate paint strokes between frames.
fn line_cells(a: IVec2, b: IVec2) -> Vec<IVec2> {
    let mut out = Vec::new();
    let d = (b - a).abs();
    let sx = if a.x < b.x { 1 } else { -1 };
    let sy = if a.y < b.y { 1 } else { -1 };
    let mut err = d.x - d.y;
    let mut c = a;
    loop {
        out.push(c);
        if c == b {
            break;
        }
        let e2 = 2 * err;
        if e2 > -d.y {
            err -= d.y;
            c.x += sx;
        }
        if e2 < d.x {
            err += d.x;
            c.y += sy;
        }
    }
    out
}

/// Tileset paths captured while a compatible drag hovers the panel. The asset
/// browser removes [`AssetDragPayload`] via a deferred command on mouse-up, and
/// an intervening exclusive system can flush that removal before a
/// release-frame read would see it — so (mirroring the viewport's armed drop)
/// the candidate is snapshotted every hover frame and consumed on release.
#[derive(Resource, Default)]
struct ArmedTilesetDrop(Option<Vec<std::path::PathBuf>>);

/// Every frame: arm the drop with the payload's image paths while a detached
/// drag hovers the Tilemap panel; disarm when it hovers elsewhere. When no
/// payload exists (the release frame) the snapshot is left for the commit.
fn arm_tileset_drop(
    payload: Option<Res<AssetDragPayload>>,
    panel_root: Query<&renzora_ember::UiCursor, With<panel::TilemapPanelRoot>>,
    mut armed: ResMut<ArmedTilesetDrop>,
) {
    let Some(payload) = payload else {
        return; // keep the last snapshot for the release frame
    };
    if !payload.is_detached || !panel_root.iter().any(|r| r.cursor_over) {
        armed.0 = None;
        return;
    }
    // A multi-select drag imports every image in it (non-images are skipped),
    // and a folder becomes an image-folder palette.
    let images: Vec<std::path::PathBuf> = payload
        .paths
        .iter()
        .filter(|p| is_tileset(p) || p.is_dir())
        .cloned()
        .collect();
    armed.0 = (!images.is_empty()).then_some(images);
}

/// The width most of these PNGs share, read from their headers rather than
/// decoded, so a folder of hundreds of tiles costs a few bytes each. A pack
/// mixes in the odd larger image (a preview sheet, a two-cell piece), so the
/// most common width is the tile, not the first or the largest.
fn most_common_png_width(paths: impl Iterator<Item = std::path::PathBuf>) -> Option<u32> {
    let mut counts: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
    for path in paths {
        if let Some(w) = png_width(&path) {
            *counts.entry(w).or_default() += 1;
        }
    }
    counts.into_iter().max_by_key(|(w, n)| (*n, std::cmp::Reverse(*w))).map(|(w, _)| w)
}

/// A PNG's width from its header, or `None` for anything else.
fn png_width(path: &std::path::Path) -> Option<u32> {
    use std::io::Read;
    let mut head = [0u8; 24];
    std::fs::File::open(path).ok()?.read_exact(&mut head).ok()?;
    if head[..8] != *b"\x89PNG\r\n\x1a\n" || head[12..16] != *b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes([head[16], head[17], head[18], head[19]]);
    (w > 0).then_some(w)
}

/// On the release edge, import the armed tileset(s): every dropped image
/// becomes its own [`TilemapLayer`] entity named after the file, and the last
/// one imported becomes the active tilemap. Re-dropping a tileset a layer
/// already uses doesn't duplicate it — it just activates that layer.
fn commit_tileset_drop(
    mouse: Res<ButtonInput<MouseButton>>,
    project: Option<Res<CurrentProject>>,
    view: Option<Res<renzora_viewport_api::ViewportSettings>>,
    layers: Query<(Entity, &TilemapLayer)>,
    mut armed: ResMut<ArmedTilesetDrop>,
    mut active: ResMut<ActiveTilemap>,
    mut commands: Commands,
) {
    if !mouse.just_released(MouseButton::Left) {
        return;
    }
    let Some(paths) = armed.0.take() else { return };

    for abs in &paths {
        let path = if let Some(project) = project.as_ref() {
            project.make_asset_relative(abs)
        } else {
            abs.to_string_lossy().to_string()
        };
        if let Some((existing, _)) = layers.iter().find(|(_, l)| l.tileset_path == path) {
            active.0 = Some(existing);
            continue;
        }
        let name = abs
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Tilemap")
            .to_string();
        let mut layer = TilemapLayer { tileset_path: path, ..default() };
        if abs.is_dir() {
            let listing = palette_images::list_folder_images(abs, project.as_deref());
            if listing.is_empty() {
                renzora_log_api::console_warn("Tilemap", format!("{name} has no images to paint with."));
                continue;
            }
            // A folder of tiles is almost always drawn for the grid the view
            // is showing, and its images' width is the tile size. Starting at
            // the atlas defaults (16, square) meant every isometric or hex
            // folder needed both fixed in the Inspector before the first tile
            // went down where it belonged.
            let resolve = |rel: &str| project.as_ref().map_or_else(|| std::path::PathBuf::from(rel), |p| p.resolve_path(rel));
            if let Some(width) = most_common_png_width(listing.iter().map(|rel| resolve(rel))) {
                layer.tile_size = width as f32;
            }
            if let Some(view) = view.as_ref() {
                layer.layout = view.grid_shape_2d;
            }
            // Isometric and hex art draws each floor as a slab whose bottom
            // tip sits somewhere above the image's bottom edge, and each wall
            // as a panel centred in its image. Standing every image's bottom
            // edge on its cell left floors floating above the grid and walls
            // straddling two cells until someone found the offsets by eye, so
            // both are read from the images themselves.
            let footings: Vec<Option<TileFooting>> = if layer.layout == GridShape::Square {
                Vec::new()
            } else {
                listing.iter().map(|rel| read_tile_footing(&resolve(rel))).collect()
            };
            if let Some(lift) = most_common_floor_lift(&footings) {
                layer.tile_offset_y = -(lift as f32);
            }
            // A fresh layer lists the folder in order, so an image's index is
            // its place in the listing.
            layer.merge_images(listing);
            if layer.layout == GridShape::Isometric {
                for (index, footing) in footings.iter().enumerate() {
                    if let Some(TileFooting::Wall { slide }) = footing {
                        layer.set_image_offset(index as u32, *slide);
                    }
                }
            }
        }
        let id = commands
            .spawn((Name::new(name), Transform::default(), Visibility::default(), Node2d, layer))
            .id();
        active.0 = Some(id);
        commands.queue(move |w: &mut World| renzora_undo::record_spawned(w, &[id], "Add tilemap"));
    }
}
