//! Renzora Tilemap — 2D tilemap data types.
//!
//! A [`TilemapLayer`] is the authored, scene-saved palette config: which
//! tileset atlas the layer paints with, how big a tile is, and how the atlas
//! is sliced. The painted tiles themselves are **ordinary sprite entities** —
//! children of the layer entity carrying [`TilemapTile`] (their grid cell)
//! plus the engine's persisted sprite components (`SpriteImagePath`,
//! `SpriteSheet`, `SpriteCustomSize`), so tiles render, save, load, pick and
//! animate exactly like hand-placed sprites in both the editor and the
//! shipped game. (An earlier iteration rendered tiles as chunked meshes; that
//! made tiles invisible to the hierarchy and the 2D picker, so it was
//! replaced with real entities.)
//!
//! The atlas handle is *not* stored in the saved component — handle ids are
//! runtime-only and don't survive save/load. Instead `TilemapLayer.tileset_path`
//! holds the asset-relative image path (mirroring `SpriteImagePath`), and
//! [`sync_tilesets`] rehydrates the `Handle<Image>` on load or whenever the
//! path changes.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use bevy::asset::{AssetServer, RenderAssetUsages};
use bevy::image::{ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use serde::{Deserialize, Serialize};

pub use renzora_scene_api::grid::{GridShape, TileGrid};

pub mod terrain;
pub mod tile_shape;
pub use terrain::{TerrainMode, TerrainTile, TileTerrain};
pub use tile_shape::{TileCollision, TileShape};

/// The authored tilemap, saved to scenes: the palette configuration painting
/// reads. Its painted tiles are child entities (see [`TilemapTile`]), so
/// moving this entity's `Transform` moves the whole map and toggling its
/// `Visibility` hides it.
#[derive(Component, Reflect, Clone, Debug, Serialize, Deserialize)]
#[reflect(Component, Default, Serialize, Deserialize)]
pub struct TilemapLayer {
    /// Asset-relative path of the tileset atlas image. Empty → nothing to
    /// paint with (the panel shows a drop slot).
    pub tileset_path: String,
    /// World units per tile (square). Matches the sprite convention where a
    /// 1-pixel source maps to 1 world unit, so a 16px atlas tile at
    /// `tile_size = 16` renders 1:1.
    pub tile_size: f32,
    /// Pixel size of one tile in the atlas (square). Used to slice the atlas
    /// into cells.
    pub atlas_tile_px: u32,
    /// Atlas columns. `0` → derive from the image width (`image_w / atlas_tile_px`).
    pub columns: u32,
    /// Atlas cell indices (row-major, `row * columns + col`) marked **solid**
    /// in the palette. Painted tiles showing one of these frames grow merged
    /// static 2D colliders — see [`rebuild_tile_colliders`]. Defaults keep
    /// pre-collision scenes loading unchanged.
    #[serde(default)]
    #[reflect(default)]
    pub solid_tiles: Vec<u32>,
    /// Collision boxes authored in the palette for multi-tile **objects**
    /// (trees, houses), keyed by the pick's atlas bounding box. Stamping an
    /// object whose pick matches a key auto-inserts the equivalent
    /// `CollisionShapeData` on the spawned entity — see
    /// [`TileObjectCollider::shape_data`].
    #[serde(default)]
    #[reflect(default)]
    pub object_colliders: Vec<TileObjectCollider>,
    /// Terrains authored in the palette for autotiling (see [`terrain`]).
    /// Shared by every paint layer of the tilemap, like the solid set.
    #[serde(default)]
    #[reflect(default)]
    pub terrains: Vec<TileTerrain>,
    /// Shapes for solid tiles that are not a plain full cell: halves, slopes,
    /// one-way platforms (see [`tile_shape`]). A solid tile missing here is a
    /// full cell.
    #[serde(default)]
    #[reflect(default)]
    pub tile_collisions: Vec<TileCollision>,
    /// Whether this tilemap's paint layers are stacked by their place among
    /// its children (the Hierarchy) rather than by `TilemapPaintLayer::order`.
    /// Scenes saved before 2D draw order followed the hierarchy load with this
    /// false, and [`stack_layers_by_hierarchy`] arranges their layers once from
    /// the old numbers; a new tilemap starts true.
    #[serde(default)]
    #[reflect(default)]
    pub layers_by_hierarchy: bool,
    /// Square cells, or isometric diamonds or hexagons `tile_size` wide and
    /// [`Self::tile_height`] tall (see `renzora::core::grid`). Painting, fills
    /// and colliders work on all of them; terrain autotiling and the
    /// half-cell and slope collision shapes are for square and diamond cells,
    /// and a solid hex cell is always a whole hexagon.
    #[serde(default)]
    #[reflect(default)]
    pub layout: GridShape,
    /// Height of an isometric diamond or a hexagon in world units. 0 means the
    /// layout's usual shape: half of `tile_size` for the 2:1 diamond almost
    /// every isometric pack is drawn for, a regular hexagon for hex layouts.
    /// Unused by a square layout.
    #[serde(default)]
    #[reflect(default)]
    pub tile_height: f32,
    /// Nudges every isometric tile's sprite by this much, for packs whose
    /// images do not end exactly at the diamond's bottom point (a floor tile
    /// with a few rows of transparent padding under it, or a thick block whose
    /// sides hang below the top face). Unused by a square layout.
    #[serde(default)]
    #[reflect(default)]
    pub tile_offset_x: f32,
    #[serde(default)]
    #[reflect(default)]
    pub tile_offset_y: f32,
    /// An **image-folder** palette: one image per palette cell, for packs that
    /// ship every tile as its own file. Empty means `tileset_path` is a single
    /// atlas. Saved as a list rather than read from the folder each time, so a
    /// shipped game never has to list a directory (an archive cannot), and so
    /// a palette index means the same image after files are added: a refresh
    /// appends new images and never reorders, which is what keeps solid marks
    /// keyed by index pointing at the right tile.
    #[serde(default)]
    #[reflect(default)]
    pub tileset_images: Vec<String>,
    /// Per-image nudges for an image-folder palette, keyed by palette index;
    /// an image missing here sits where the layer's tile offset puts it.
    ///
    /// One offset per layer cannot place a whole pack: packs draw different
    /// kinds of tile at different spots in the frame. TinyHouse's floors are
    /// centred, while its walls stand 16 px lower with the left and right walls
    /// shifted 4 px in opposite directions, so a wall either hung off the floor
    /// or, painted one cell back, dipped into the floor cell in front and was
    /// drawn over by it. The nudge moves only the picture: the tile still sorts
    /// by its own cell.
    #[serde(default)]
    #[reflect(default)]
    pub tileset_image_offsets: Vec<TileImageOffset>,
}

/// How far one palette image is moved from where its cell puts it, in world
/// units (x right, y up). Plain fields, like [`TilemapTile`], for the
/// reflection scene serializer.
#[derive(Reflect, Default, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TileImageOffset {
    pub index: u32,
    pub x: f32,
    pub y: f32,
}

impl Default for TilemapLayer {
    fn default() -> Self {
        Self {
            tileset_path: String::new(),
            tile_size: 16.0,
            atlas_tile_px: 16,
            columns: 0,
            solid_tiles: Vec::new(),
            object_colliders: Vec::new(),
            terrains: Vec::new(),
            tile_collisions: Vec::new(),
            layers_by_hierarchy: true,
            layout: GridShape::Square,
            tile_height: 0.0,
            tile_offset_x: 0.0,
            tile_offset_y: 0.0,
            tileset_images: Vec::new(),
            tileset_image_offsets: Vec::new(),
        }
    }
}

/// Where a painted tile goes and how it sorts: its local translation, plus the
/// `YSort` an isometric tile needs so nearer cells draw over further ones.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TilePlacement {
    pub translation: Vec2,
    pub y_sort: Option<renzora_scene_api::YSort>,
}

impl TilePlacement {
    /// Move the picture by `offset` while keeping the point it sorts by, so a
    /// nudged image still draws in its own cell's turn.
    pub fn nudged(mut self, offset: Vec2) -> Self {
        self.translation += offset;
        if let Some(y) = self.y_sort.as_mut() {
            y.offset -= offset.y;
        }
        self
    }
}

impl TilemapLayer {
    /// The grid this layer's cells live on, in the layer's local space.
    pub fn grid(&self) -> TileGrid {
        match self.layout {
            GridShape::Square => TileGrid::square(self.tile_size),
            shape => TileGrid::new(shape, self.tile_size, self.tile_height),
        }
    }

    /// Whether the palette is a folder of images rather than one atlas.
    pub fn is_image_folder(&self) -> bool {
        !self.tileset_images.is_empty()
    }

    /// The palette index of an image in an image-folder palette.
    pub fn image_index(&self, path: &str) -> Option<u32> {
        self.tileset_images.iter().position(|p| p == path).map(|i| i as u32)
    }

    /// The nudge for palette image `index` (zero when it has none).
    pub fn image_offset(&self, index: u32) -> Vec2 {
        self.tileset_image_offsets
            .iter()
            .find(|o| o.index == index)
            .map_or(Vec2::ZERO, |o| Vec2::new(o.x, o.y))
    }

    /// The nudge for the image a painted tile shows, by its path.
    pub fn image_offset_for(&self, path: Option<&str>) -> Vec2 {
        path.and_then(|p| self.image_index(p)).map_or(Vec2::ZERO, |i| self.image_offset(i))
    }

    /// Set palette image `index`'s nudge; zero removes the entry, so the saved
    /// list only holds images that actually move.
    pub fn set_image_offset(&mut self, index: u32, offset: Vec2) {
        self.tileset_image_offsets.retain(|o| o.index != index);
        if offset != Vec2::ZERO {
            self.tileset_image_offsets.push(TileImageOffset { index, x: offset.x, y: offset.y });
            self.tileset_image_offsets.sort_by_key(|o| o.index);
        }
    }

    /// Palette images in the same family as `index`: the same file name up to
    /// its last `_`, so `Wall_L_32_BlueLight` names every `Wall_L_32_*`. Packs
    /// name a set of tiles drawn the same way like this, and they need the same
    /// nudge. A numbered variant (`Wall_L_32_Japan_1`) drops its number first,
    /// or it would make a family of its own and miss the offset.
    pub fn image_family(&self, index: u32) -> Vec<u32> {
        let stem = |p: &str| {
            let name = p.rsplit('/').next().unwrap_or(p);
            let mut name = name.rsplit_once('.').map_or(name, |(s, _)| s);
            while let Some((head, tail)) = name.rsplit_once('_') {
                let numbered = !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit());
                name = head;
                if !numbered {
                    break;
                }
            }
            name.to_string()
        };
        let Some(own) = self.tileset_images.get(index as usize).map(|p| stem(p)) else { return Vec::new() };
        self.tileset_images
            .iter()
            .enumerate()
            .filter(|(_, p)| stem(p) == own)
            .map(|(i, _)| i as u32)
            .collect()
    }

    /// Fold a fresh folder listing into the palette: images already in it keep
    /// their index, new ones go on the end, and images no longer on disk stay
    /// listed (a tile painted with one still names it, and dropping it would
    /// shift every index after it).
    pub fn merge_images(&mut self, listing: impl IntoIterator<Item = String>) {
        for path in listing {
            if !self.tileset_images.contains(&path) {
                self.tileset_images.push(path);
            }
        }
    }

    /// Where a tile (or a `w` by `h` object anchored at `cell`, growing right
    /// and down the palette the way objects always have) is placed, given the
    /// size its sprite draws at.
    ///
    /// Square: centred on its cells, unchanged from before layouts existed.
    /// Isometric and hex: the sprite's bottom centre rests on the footprint's
    /// lowest point plus the layer's tile offset, the usual rule for tiles
    /// taller than their cell, and it sorts by the footprint's centre.
    pub fn tile_placement(&self, cell: IVec2, footprint: (u32, u32), sprite_size: Vec2) -> TilePlacement {
        let grid = self.grid();
        let (w, h) = (footprint.0.max(1) as i32, footprint.1.max(1) as i32);
        let min = IVec2::new(cell.x, cell.y - h + 1);
        let max = IVec2::new(cell.x + w - 1, cell.y);
        let centre = (grid.cell_center(min) + grid.cell_center(max)) * 0.5;
        match self.layout {
            // A single square tile does not sort; a multi-cell object sorts by
            // its bottom edge, so a character walks behind a tree's canopy and
            // in front of its trunk, as objects always have.
            GridShape::Square => TilePlacement {
                translation: centre,
                y_sort: (footprint != (1, 1)).then_some(renzora_scene_api::YSort {
                    z_base: 1.0,
                    offset: -sprite_size.y * 0.5,
                }),
            },
            GridShape::Isometric | GridShape::HexPointy | GridShape::HexFlat => {
                let translation = grid.cell_bottom(min)
                    + Vec2::new(self.tile_offset_x, self.tile_offset_y + sprite_size.y * 0.5);
                TilePlacement {
                    translation,
                    y_sort: Some(renzora_scene_api::YSort { z_base: 1.0, offset: centre.y - translation.y }),
                }
            }
        }
    }

    /// The cell under a point in the layer's local space.
    pub fn cell_at(&self, local: Vec2) -> IVec2 {
        self.grid().cell_at(local)
    }
    /// Atlas columns actually in effect, given the loaded image width in pixels.
    pub fn effective_columns(&self, image_width_px: f32) -> u32 {
        if self.columns > 0 {
            self.columns
        } else if self.atlas_tile_px > 0 {
            ((image_width_px / self.atlas_tile_px as f32).floor() as u32).max(1)
        } else {
            1
        }
    }

    /// A solid tile's shape and whether it is one-way; a full, two-way cell
    /// unless `tile_collisions` says otherwise.
    pub fn collision_of(&self, cell: u32) -> (TileShape, bool) {
        self.tile_collisions
            .iter()
            .find(|c| c.cell == cell)
            .map_or((TileShape::Full, false), |c| (c.shape, c.one_way))
    }

    /// The authored object collider for a palette pick with this atlas
    /// bounding box, if any.
    pub fn collider_for(&self, col: u32, row: u32, w: u32, h: u32) -> Option<TileObjectCollider> {
        self.object_colliders
            .iter()
            .copied()
            .find(|c| c.col == col && c.row == row && c.w == w && c.h == h)
    }
}

/// A collision box authored in the tilemap palette for one multi-tile object
/// pick, keyed by the pick's atlas bounding box (`col`/`row`/`w`/`h`, cells).
/// The box itself (`rect_*`) is in **cell units relative to the bounding
/// box's top-left**, x right / y down — palette orientation, so the editor
/// overlay maps 1:1 onto the atlas. Keying by the bounding box (rather than
/// the exact cell set) means a re-pick of the same tree region recalls its
/// collider; two different picks sharing a bounding box share one collider,
/// which in practice is the same object. Plain fields (not Rect/Vec2) for the
/// reflection scene serializer, like [`TilemapTile`].
#[derive(Reflect, Default, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TileObjectCollider {
    pub col: u32,
    pub row: u32,
    pub w: u32,
    pub h: u32,
    pub rect_x: f32,
    pub rect_y: f32,
    pub rect_w: f32,
    pub rect_h: f32,
    /// Collision shape the rect authors: Box (the rect itself), Sphere (the
    /// 2D circle inscribed in the rect — radius from its shorter side) or
    /// Capsule (vertical; radius = half the rect width, caps inside the rect
    /// ends). Default keeps pre-shape scenes loading as Box.
    #[serde(default)]
    #[reflect(default)]
    pub shape: renzora_physics::CollisionShapeType,
}

impl TileObjectCollider {
    /// The entity collider equivalent for an object stamped at `tile_size`
    /// world units per cell, with the offset measured from the centre-anchored
    /// object sprite. Palette y grows DOWN, world y UP — hence the flip.
    pub fn shape_data(&self, tile_size: f32) -> renzora_physics::CollisionShapeData {
        use renzora_physics::{CollisionShapeData, CollisionShapeType};
        let (w, h) = (self.w.max(1) as f32, self.h.max(1) as f32);
        let cx = self.rect_x + self.rect_w * 0.5;
        let cy = self.rect_y + self.rect_h * 0.5;
        let offset = Vec3::new((cx - w * 0.5) * tile_size, (h * 0.5 - cy) * tile_size, 0.0);
        // Half-extents of the authored rect in world units.
        let hw = (self.rect_w * 0.5 * tile_size).max(0.5);
        let hh = (self.rect_h * 0.5 * tile_size).max(0.5);
        match self.shape {
            CollisionShapeType::Sphere => CollisionShapeData {
                shape_type: CollisionShapeType::Sphere,
                offset,
                radius: hw.min(hh),
                ..Default::default()
            },
            CollisionShapeType::Capsule => {
                // Vertical capsule (avian's capsule axis is Y): radius from the
                // narrower dimension, cylinder part fills the rest of the rect
                // height. A rect wider than tall degenerates to a circle.
                let radius = hw.min(hh);
                CollisionShapeData {
                    shape_type: CollisionShapeType::Capsule,
                    offset,
                    radius,
                    half_height: (hh - radius).max(0.0),
                    ..Default::default()
                }
            }
            _ => CollisionShapeData {
                shape_type: CollisionShapeType::Box,
                offset,
                half_extents: Vec3::new(hw, hh, tile_size * 0.5),
                ..Default::default()
            },
        }
    }
}

/// One **paint layer** of a tilemap — Ground / Decoration / Overhead — an
/// intermediate child entity between the [`TilemapLayer`] root and its painted
/// tiles. All paint layers share the root's tileset/palette config; each owns
/// its own tiles (they're its children), its own draw order and opacity, and
/// an editor lock. A tilemap without paint layers still works: tiles painted
/// directly under the root behave as an implicit base layer, so pre-layer
/// scenes load unchanged.
#[derive(Component, Reflect, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[reflect(Component, Default, Serialize, Deserialize)]
pub struct TilemapPaintLayer {
    /// Draw order: the layer entity's local Z is `order * 10` (see
    /// [`apply_paint_layer_order`]). The 10-unit step leaves the whole ±0.5
    /// y-sort band (plus its `z_base` of 1) inside one layer, so an overhead
    /// layer always draws above a lower layer's y-sorted props.
    pub order: i32,
    /// 0..1, multiplied into child tile sprite alpha (editor QoL for e.g.
    /// dimming an overhead layer while painting under it — it ships too).
    pub opacity: f32,
    /// Editor-only meaning: a locked layer can't be painted or erased.
    pub locked: bool,
    /// How many tiers tall every tile on this layer stands: 1 (or 0) is the
    /// tile as painted, 3 stacks two more copies of it on top. For walls,
    /// whose packs draw one block a tile tall when a room wants a wall three or
    /// four tiles high (see [`TileTier`]).
    #[serde(default)]
    #[reflect(default)]
    pub tiers: u32,
    /// World units between one tier and the next: the height of the block's
    /// upright face. 20 suits the TinyHouse 32 px walls.
    #[serde(default)]
    #[reflect(default)]
    pub tier_step: f32,
}

impl Default for TilemapPaintLayer {
    fn default() -> Self {
        Self { order: 0, opacity: 1.0, locked: false, tiers: 0, tier_step: 0.0 }
    }
}

/// Runtime-only: one stacked copy of a painted tile, a child of it, `index`
/// tiers above it (see [`TilemapPaintLayer::tiers`]).
///
/// A child rather than a tile on a second paint layer raised by hand, which is
/// what stacking took before: a layer draws wholly above the layers under it,
/// so the upper tiers of a back wall covered a bed standing in front of it. As
/// children, the tiers draw straight after their own tile in its depth turn,
/// so anything nearer still draws over the whole wall. Unnamed and hidden from
/// the Hierarchy, so a scene never saves them; [`sync_tile_tiers`] rebuilds
/// them from the layer's setting.
#[derive(Component, Clone, Copy, Debug)]
pub struct TileTier(pub u32);

/// Keep every tile on a stacked paint layer carrying its tier copies: the
/// right number, the right height, and showing the tile's current picture.
///
/// Compared each frame rather than on change because a tile's picture changes
/// through several components (a repaint swaps the image path, the sheet crop
/// rewrites `rect`, a flip goes through the look); copying only what differs
/// keeps an idle map from touching anything.
#[allow(clippy::type_complexity)]
fn sync_tile_tiers(
    mut commands: Commands,
    layers: Query<(&TilemapPaintLayer, &Children)>,
    tiles: Query<(&Sprite, Option<&Children>), (With<TilemapTile>, Without<TileTier>)>,
    mut tiers: Query<(&TileTier, &mut Sprite, &mut Transform), Without<TilemapTile>>,
) {
    for (layer, children) in &layers {
        let wanted = layer.tiers.saturating_sub(1);
        for tile in children.iter() {
            let Ok((base, kids)) = tiles.get(tile) else { continue };
            let mut have = 0;
            for kid in kids.into_iter().flat_map(|k| k.iter()) {
                let Ok((tier, mut sprite, mut transform)) = tiers.get_mut(kid) else { continue };
                if tier.0 > wanted {
                    commands.entity(kid).try_despawn();
                    continue;
                }
                have = have.max(tier.0);
                let y = layer.tier_step * tier.0 as f32;
                if transform.translation.y != y {
                    transform.translation.y = y;
                }
                if !same_picture(&sprite, base) {
                    *sprite = base.clone();
                }
            }
            // Highest first: the first child draws last, so each tier draws
            // over the top face of the one below it.
            for index in ((have + 1)..=wanted).rev() {
                commands.spawn((
                    TileTier(index),
                    base.clone(),
                    Transform::from_xyz(0.0, layer.tier_step * index as f32, 0.0),
                    Visibility::default(),
                    renzora_scene_api::HideInHierarchy,
                    ChildOf(tile),
                ));
            }
        }
    }
}

fn same_picture(a: &Sprite, b: &Sprite) -> bool {
    a.image == b.image
        && a.rect == b.rect
        && a.custom_size == b.custom_size
        && a.flip_x == b.flip_x
        && a.flip_y == b.flip_y
        && a.color == b.color
}

/// Local Z per unit of [`TilemapPaintLayer::order`].
pub const PAINT_LAYER_Z_STEP: f32 = 10.0;

// A whole y-sort band — the ±0.5 spread plus its `z_base` of 1 — has to fit
// inside one layer's step. Shrink this below that and a lower layer's y-sorted
// prop starts drawing over an overhead layer, which reads as a random depth bug
// in a scene rather than as a constant someone tuned. Checked at compile time
// because there is no runtime state involved.
const _: () = assert!(PAINT_LAYER_Z_STEP > 2.0);

/// Keep each paint layer's transform Z and its tiles' alpha in sync with the
/// authored `order`/`opacity`. Runs on change only; new tiles are painted
/// opaque, so a repaint on a translucent layer re-applies via the layer
/// being `Changed` when the panel next touches it (acceptable for an editor
/// dimming aid).
fn apply_paint_layer_visuals(
    mut layers: Query<
        (&TilemapPaintLayer, &mut Transform, Option<&Children>),
        Changed<TilemapPaintLayer>,
    >,
    mut sprites: Query<&mut Sprite>,
) {
    for (layer, mut transform, children) in &mut layers {
        let z = layer.order as f32 * PAINT_LAYER_Z_STEP;
        if transform.translation.z != z {
            transform.translation.z = z;
        }
        let alpha = layer.opacity.clamp(0.0, 1.0);
        if let Some(children) = children {
            for child in children.iter() {
                if let Ok(mut sprite) = sprites.get_mut(child) {
                    if sprite.color.alpha() != alpha {
                        sprite.color.set_alpha(alpha);
                    }
                }
            }
        }
    }
}

/// Arrange an older scene's paint layers in the hierarchy by their old order
/// numbers, once per tilemap.
///
/// 2D draws in Hierarchy order now (the first child is the top), but layers
/// used to be stacked by `TilemapPaintLayer::order`, and they sit among the
/// tilemap's children in the order they were made, which is the reverse: the
/// newest, frontmost layer is last. Left alone, every older scene would load
/// with its layers upside down. So: layers above the base (order above 0)
/// first, highest first; then the base's own tiles and anything else, as they
/// were; then layers that were below the base. After that the Hierarchy is the
/// only thing that decides, and the flag is saved with the scene.
fn stack_layers_by_hierarchy(
    mut commands: Commands,
    mut tilemaps: Query<(Entity, &mut TilemapLayer, Option<&Children>)>,
    layers: Query<&TilemapPaintLayer>,
) {
    for (entity, mut tilemap, children) in &mut tilemaps {
        // Wait for the children: a scene load can insert the component before
        // the entities under it are attached.
        let Some(children) = children else { continue };
        if tilemap.layers_by_hierarchy {
            continue;
        }
        tilemap.layers_by_hierarchy = true;
        let order = |e: &Entity| layers.get(*e).ok().map(|l| l.order);
        let mut above: Vec<Entity> = children.iter().filter(|e| order(e).is_some_and(|o| o > 0)).collect();
        let mut below: Vec<Entity> = children.iter().filter(|e| order(e).is_some_and(|o| o <= 0)).collect();
        above.sort_by_key(|e| std::cmp::Reverse(order(e)));
        below.sort_by_key(|e| std::cmp::Reverse(order(e)));
        let rest = children.iter().filter(|e| order(e).is_none());
        let stacked: Vec<Entity> = above.into_iter().chain(rest).chain(below).collect();
        if stacked.iter().copied().ne(children.iter()) {
            commands.entity(entity).replace_children(&stacked);
        }
    }
}

/// A painted tile's grid cell within its parent [`TilemapLayer`]. The visual
/// is the entity's own `Sprite` (+ `SpriteSheet` picking the atlas frame) —
/// this component is what lets the painter find/replace/erase the tile at a
/// cell. Plain `i32` fields (not an `IVec2`) because the reflection-based
/// scene serializer round-trips simple fields more reliably than math types.
#[derive(Component, Reflect, Default, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[reflect(Component, Default, Serialize, Deserialize)]
#[require(renzora_scene_api::PaintedTile)]
pub struct TilemapTile {
    pub x: i32,
    pub y: i32,
}

/// Runtime-only (not saved): the rehydrated atlas image, plus the path it was
/// built from so [`sync_tilesets`] can detect a path change.
#[derive(Component)]
pub struct TilesetHandle {
    pub path: String,
    pub image: Handle<Image>,
}

/// Runtime-only (not saved): the loaded images of an image-folder palette, in
/// palette order, plus a hash of the list they were loaded from. Holding the
/// handles keeps every palette image resident, so the first stroke with a new
/// tile does not wait on a load, and gives the editor each image's size.
#[derive(Component)]
pub struct TilesetImages {
    pub key: u64,
    pub handles: Vec<Handle<Image>>,
}

fn images_key(paths: &[String]) -> u64 {
    let mut h = DefaultHasher::new();
    paths.hash(&mut h);
    h.finish()
}

/// Runtime-only: the placement settings a layer's tiles were last laid out
/// with (see [`relayout_tiles`]).
#[derive(Component)]
struct PlacementKey(u64);

fn placement_key(layer: &TilemapLayer) -> u64 {
    let mut h = DefaultHasher::new();
    layer.layout.hash(&mut h);
    let g = layer.grid();
    (g.cell.x.to_bits(), g.cell.y.to_bits(), layer.tile_offset_x.to_bits(), layer.tile_offset_y.to_bits())
        .hash(&mut h);
    for o in &layer.tileset_image_offsets {
        (o.index, o.x.to_bits(), o.y.to_bits()).hash(&mut h);
    }
    h.finish()
}

/// Move a layer's painted tiles when its layout, cell size or tile offset
/// changes, so switching a map to isometric (or tuning the offset until a pack
/// sits right) re-lays what is already painted instead of leaving it on the old
/// grid. The first sighting of a layer only records its key: a loaded scene's
/// tiles are already where they belong, and moving them would undo any by-hand
/// nudge on every load.
#[allow(clippy::type_complexity)]
fn relayout_tiles(
    mut commands: Commands,
    layers: Query<(Entity, &TilemapLayer, Option<&PlacementKey>, Option<&Children>), Changed<TilemapLayer>>,
    paint_layers: Query<&Children, With<TilemapPaintLayer>>,
    mut tiles: Query<(
        &TilemapTile,
        &mut Transform,
        Option<&renzora_scene_api::SpriteCustomSize>,
        Option<&renzora_scene_api::SpriteAtlasRegion>,
        Option<&TileObject>,
        Option<&renzora_scene_api::SpriteImagePath>,
    )>,
) {
    for (entity, layer, key, children) in &layers {
        let now = placement_key(layer);
        let Some(key) = key else {
            commands.entity(entity).insert(PlacementKey(now));
            continue;
        };
        if key.0 == now {
            continue;
        }
        commands.entity(entity).insert(PlacementKey(now));
        // The root's own tiles, then each paint layer's.
        let mut owned: Vec<Entity> = Vec::new();
        for child in children.into_iter().flat_map(|c| c.iter()) {
            match paint_layers.get(child) {
                Ok(grand) => owned.extend(grand.iter()),
                Err(_) => owned.push(child),
            }
        }
        for e in owned {
            let Ok((tile, mut transform, size, region, object, path)) = tiles.get_mut(e) else { continue };
            let footprint = region.map(|r| (r.w, r.h)).or_else(|| object.map(|o| (o.w, o.h))).unwrap_or((1, 1));
            let size = size.map(|s| s.0).unwrap_or(Vec2::splat(layer.tile_size));
            let nudge = layer.image_offset_for(path.map(|p| p.0.as_str()));
            let placed = layer.tile_placement(IVec2::new(tile.x, tile.y), footprint, size).nudged(nudge);
            transform.translation.x = placed.translation.x;
            transform.translation.y = placed.translation.y;
            // Turned tiles only make sense on a square grid.
            if layer.layout == GridShape::Isometric {
                transform.rotation = Quat::IDENTITY;
            }
            match placed.y_sort {
                Some(y) => {
                    commands.entity(e).insert(y);
                }
                None => {
                    commands.entity(e).remove::<renzora_scene_api::YSort>();
                }
            }
        }
    }
}

/// A composite tilemap **object**: the set of atlas cells the user picked in
/// the palette (a tree = trunk + canopy branches), baked into ONE sprite so it
/// selects, moves, rotates, saves and ships as a single entity.
///
/// A single sprite can only show a rectangular slice of one image, so a
/// non-rectangular pick (wide canopy over a narrow trunk) can't just crop the
/// atlas — the bounding box would drag in the neighbouring bush/dirt tiles.
/// Instead [`build_tile_object_sprites`] bakes a fresh texture: it copies just
/// the picked cells into the object's `w × h` grid, leaving the gaps
/// transparent. This component is the saved, image-independent description
/// (mirroring how [`TilemapTile`]/`SpriteSheet` persist while `Sprite` doesn't),
/// so the texture is regenerated on load and in the exported game.
#[derive(Component, Reflect, Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[reflect(Component, Serialize, Deserialize)]
#[require(renzora_scene_api::PaintedTile)]
pub struct TileObject {
    /// Asset-relative path of the source tileset atlas.
    pub tileset_path: String,
    /// Pixel size of one atlas cell (square).
    pub tile_px: u32,
    /// Bounding-box width in cells.
    pub w: u32,
    /// Bounding-box height in cells.
    pub h: u32,
    /// The picked cells: each maps a source atlas cell to a slot in the object.
    pub cells: Vec<TileObjectCell>,
}

/// One picked cell of a [`TileObject`]: which atlas cell to copy (`col`, `row`)
/// and where it sits in the object's grid (`dx` right, `dy` down from the
/// bounding-box top-left). Plain `u32` fields so the reflection scene
/// serializer round-trips it cleanly.
#[derive(Reflect, Default, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TileObjectCell {
    pub dx: u32,
    pub dy: u32,
    pub col: u32,
    pub row: u32,
}

impl TileObject {
    /// Content hash of what the baked texture depends on — the atlas, cell
    /// size, and the exact picked cells. Re-bake only when this changes.
    fn bake_key(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.tileset_path.hash(&mut hasher);
        self.tile_px.hash(&mut hasher);
        self.w.hash(&mut hasher);
        self.h.hash(&mut hasher);
        for c in &self.cells {
            (c.dx, c.dy, c.col, c.row).hash(&mut hasher);
        }
        hasher.finish()
    }
}

/// Runtime-only marker: the entity's `Sprite` was baked from a [`TileObject`]
/// whose content hashes to this key. Re-baking only when the key changes keeps
/// the baker from rebuilding a texture (and re-uploading it) every frame.
#[derive(Component)]
struct TileObjectBaked(u64);

/// Bake every [`TileObject`] into a single-sprite texture: allocate a
/// transparent `w·tile_px × h·tile_px` RGBA image and copy each picked atlas
/// cell into its slot. This is what makes a hand-picked, possibly
/// non-rectangular set of tiles render as ONE sprite (unpicked cells stay
/// transparent). Inserts the `Sprite` (the entity carries no `SpriteImagePath`,
/// so nothing else builds it), and re-runs when the picked set changes or after
/// a scene load rebuilds the entity without its runtime texture. Editor and
/// shipped runtime both, so painted objects look identical in the exported game.
fn build_tile_object_sprites(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    mut images: ResMut<Assets<Image>>,
    objects: Query<(
        Entity,
        &TileObject,
        Option<&TileObjectBaked>,
        Option<&renzora_scene_api::SpriteCustomSize>,
    )>,
) {
    for (entity, obj, baked, custom) in &objects {
        let key = obj.bake_key();
        if baked.map(|b| b.0) == Some(key) {
            continue;
        }
        if obj.cells.is_empty() || obj.tile_px == 0 || obj.w == 0 || obj.h == 0 {
            continue;
        }
        let tp = obj.tile_px;
        let atlas_handle = asset_server.load::<Image>(obj.tileset_path.clone());
        // Scope the atlas borrow so it ends before `images.add()` needs `&mut`.
        let baked_img = {
            let Some(atlas) = images.get(&atlas_handle) else {
                continue; // atlas still loading — retry next frame
            };
            let asize = atlas.size_f32();
            let (aw, ah) = (asize.x as u32, asize.y as u32);
            let mut img = Image::new_fill(
                Extent3d {
                    width: obj.w * tp,
                    height: obj.h * tp,
                    depth_or_array_layers: 1,
                },
                TextureDimension::D2,
                &[0, 0, 0, 0],
                TextureFormat::Rgba8UnormSrgb,
                RenderAssetUsages::default(),
            );
            for cell in &obj.cells {
                for py in 0..tp {
                    for px in 0..tp {
                        let (sx, sy) = (cell.col * tp + px, cell.row * tp + py);
                        if sx >= aw || sy >= ah {
                            continue;
                        }
                        if let Ok(color) = atlas.get_color_at(sx, sy) {
                            let _ = img.set_color_at(cell.dx * tp + px, cell.dy * tp + py, color);
                        }
                    }
                }
            }
            // Nearest sampling keeps the baked pixels crisp, same as the atlas.
            img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor::nearest());
            img
        };
        let handle = images.add(baked_img);
        commands.entity(entity).insert((
            Sprite {
                image: handle,
                custom_size: custom.map(|c| c.0),
                ..default()
            },
            TileObjectBaked(key),
        ));
    }
}

#[derive(Default)]
pub struct TilemapPlugin;

impl Plugin for TilemapPlugin {
    fn build(&self, app: &mut App) {
        info!("[runtime] TilemapPlugin");
        app.register_type::<TilemapLayer>()
            .register_type::<TilemapTile>()
            .register_type::<TileObject>()
            .register_type::<TileObjectCell>()
            .register_type::<TileObjectCollider>()
            .register_type::<TilemapPaintLayer>()
            .register_type::<TileTerrain>()
            .register_type::<TerrainTile>()
            .register_type::<TerrainMode>()
            .register_type::<TileCollision>()
            .register_type::<TileImageOffset>()
            .register_type::<TileShape>()
            .register_type::<GridShape>();
        //
        // Every system here works only on tilemap entities, so a scene without
        // a tilemap skips them all. Those keyed on `Changed`/`Added` lose
        // nothing: a change made while gated is still newer than their last run.
        app.add_systems(
            Update,
            (sync_tilesets, sync_tileset_images, force_nearest_tileset_sampler)
                .chain()
                .run_if(
                    any_with_component::<TilemapLayer>
                        .or_else(any_with_component::<TilesetHandle>)
                        .or_else(any_with_component::<TilesetImages>),
                ),
        );
        // Re-lay painted tiles when a layer's grid or tile offset changes.
        // Older scenes: stack their layers by the old order numbers, once.
        app.add_systems(
            Update,
            (relayout_tiles, stack_layers_by_hierarchy).run_if(any_with_component::<TilemapLayer>),
        );
        // Bake picked-cell objects into single sprites (editor + shipped game).
        app.add_systems(Update, build_tile_object_sprites.run_if(any_with_component::<TileObject>));
        // Merged static colliders for solid-marked tiles (editor + shipped game).
        // With no owner it builds nothing; a tile removal it misses while gated
        // only asks for a recheck, which the content key makes a no-op.
        app.add_systems(
            Update,
            rebuild_tile_colliders.run_if(any_match_filter::<
                Or<(With<TilemapLayer>, With<TilemapPaintLayer>)>,
            >),
        );
        // Paint-layer opacity → tiles (editor + shipped game).
        // Tall walls: stacked tier copies of each tile (editor + shipped game).
        app.add_systems(
            Update,
            (apply_paint_layer_visuals, sync_tile_tiers.after(apply_paint_layer_visuals))
                .run_if(any_with_component::<TilemapPaintLayer>),
        );
    }
}


/// Runtime marker on a generated tile-collider child. Lets a rebuild find and
/// despawn the previous generation; never saved (the entities also carry
/// `HideInHierarchy`, which the scene saver excludes) — colliders are derived
/// data, regenerated from the painted tiles wherever the scene loads.
#[derive(Component)]
struct TilemapColliderShape;

/// Runtime cache on the layer: hash of the solid-cell picture the current
/// collider children were built from. Rebuild only when it changes.
#[derive(Component)]
struct TileColliderKey(u64);

/// Grow merged static 2D colliders under every layer with solid-marked tiles.
///
/// One collider per painted solid tile would hand avian thousands of bodies
/// and seam-catch moving characters on every tile boundary, so contiguous
/// solid cells are greedy-merged into rectangles first (extend right, then
/// down). Each rectangle becomes a hidden child carrying `CollisionShapeData`
/// (+ `Physics2d`, which routes it to the avian2d backend regardless of the
/// entity having no sprite). Runs in the editor and the shipped game — the
/// children are never saved, so every load regenerates them from the tiles.
///
/// The change gate is two-stage: cheap `Changed`/`Removed` queries decide
/// whether to look at all, then a content hash of the layer's solid-cell set
/// decides whether the colliders actually need rebuilding (a repaint that
/// swaps grass for other grass hashes identically and is skipped).
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn rebuild_tile_colliders(
    mut commands: Commands,
    dirty_layers: Query<(), Changed<TilemapLayer>>,
    // A tile's flips and turn move its shape round the cell, so they count.
    dirty_tiles: Query<
        (),
        (
            With<TilemapTile>,
            Or<(
                Changed<TilemapTile>,
                Changed<renzora_scene_api::SpriteSheet>,
                Changed<renzora_scene_api::SpriteLook>,
                Changed<Transform>,
            )>,
        ),
    >,
    mut removed_tiles: RemovedComponents<TilemapTile>,
    // Every entity that can OWN tiles: a tilemap root, or one of its paint
    // layers. Colliders hang under whichever entity owns the tiles.
    owners: Query<
        (Entity, Option<&TileColliderKey>, Option<&ChildOf>),
        Or<(With<TilemapLayer>, With<TilemapPaintLayer>)>,
    >,
    configs: Query<&TilemapLayer>,
    tiles: Query<(
        &TilemapTile,
        &renzora_scene_api::SpriteSheet,
        &ChildOf,
        Option<&renzora_scene_api::SpriteLook>,
        &Transform,
        Option<&renzora_scene_api::SpriteImagePath>,
    )>,
    shapes: Query<(Entity, &ChildOf), With<TilemapColliderShape>>,
) {
    let any_removed = removed_tiles.read().next().is_some();
    if dirty_layers.is_empty() && dirty_tiles.is_empty() && !any_removed {
        return;
    }
    for (owner, key, owner_parent) in &owners {
        // The palette config (tile size + solid set) lives on the tilemap
        // ROOT; a paint layer reads its parent's.
        let Some(layer) = configs
            .get(owner)
            .ok()
            .or_else(|| owner_parent.and_then(|p| configs.get(p.parent()).ok()))
        else {
            continue; // orphan paint layer — nothing sensible to build
        };
        // Never marked anything solid and never built → nothing to do or undo.
        if layer.solid_tiles.is_empty() && key.is_none() {
            continue;
        }
        let solid: std::collections::HashSet<u32> = layer.solid_tiles.iter().copied().collect();

        // Solid cells grouped by what they collide as (shape, one-way), and
        // an order-independent content hash (query iteration order is not
        // stable, so per-cell hashes are combined by addition).
        let mut groups: std::collections::HashMap<(TileShape, bool), Vec<IVec2>> =
            std::collections::HashMap::new();
        let mut acc: u64 = {
            let mut h = DefaultHasher::new();
            layer.tile_size.to_bits().hash(&mut h);
            layer.layout.hash(&mut h);
            layer.grid().cell.y.to_bits().hash(&mut h);
            let mut sorted: Vec<u32> = layer.solid_tiles.clone();
            sorted.sort_unstable();
            sorted.hash(&mut h);
            h.finish()
        };
        for (tile, sheet, child_of, look, transform, image) in &tiles {
            if child_of.parent() != owner {
                continue;
            }
            // An image-folder tile's palette index is its image's place in the
            // list; an atlas tile's is its frame.
            let idx = if layer.is_image_folder() {
                match image.and_then(|p| layer.image_index(&p.0)) {
                    Some(i) => i,
                    None => continue,
                }
            } else {
                sheet.frame % (sheet.hframes.max(1) * sheet.vframes.max(1))
            };
            if !solid.contains(&idx) {
                continue;
            }
            let (shape, one_way) = layer.collision_of(idx);
            let shape = shape.transformed(
                look.is_some_and(|l| l.flip_x),
                look.is_some_and(|l| l.flip_y),
                tile_shape::quarter_turns(transform.rotation),
            );
            groups.entry((shape, one_way)).or_default().push(IVec2::new(tile.x, tile.y));
            let mut h = DefaultHasher::new();
            (tile.x, tile.y, shape, one_way).hash(&mut h);
            acc = acc.wrapping_add(h.finish());
        }
        if key.map(|k| k.0) == Some(acc) {
            continue;
        }

        for (shape, child_of) in &shapes {
            if child_of.parent() == owner {
                commands.entity(shape).try_despawn();
            }
        }
        let ts = layer.tile_size;
        let grid = layer.grid();
        for ((shape, one_way), cells) in groups {
            // Hexagons do not merge into larger convex shapes, and a half or
            // slope of a hexagon is not a shape anyone draws, so each solid hex
            // cell is its own hexagon.
            if layer.layout.is_hex() {
                for cell in cells {
                    let (center, collider) = polygon_collider(grid.cell_polygon(cell), ts, one_way);
                    commands.spawn((
                        Name::new(format!("Tile Collider ({}, {})", cell.x, cell.y)),
                        renzora_scene_api::HideInHierarchy,
                        renzora_physics::Physics2d,
                        renzora_physics::auto_fit::SkipAutoFit,
                        collider,
                        Transform::from_translation(center.extend(0.0)),
                        TilemapColliderShape,
                        ChildOf(owner),
                    ));
                }
                continue;
            }
            for (min, max) in merge_cells(&cells, shape.merge()) {
                // On a diamond grid every collider is a polygon: the same
                // cell-space outline the square grid uses, with each point
                // carried through the grid. A merged block of cells is still
                // one collider, just a parallelogram instead of a box.
                if layer.layout == GridShape::Isometric {
                    let outline: Vec<Vec2> = match shape.rect() {
                        Some((lo, hi)) => {
                            let (a, b) = (min.as_vec2() + lo, max.as_vec2() + hi);
                            vec![a, Vec2::new(b.x, a.y), b, Vec2::new(a.x, b.y)]
                        }
                        None => shape.outline().into_iter().map(|p| min.as_vec2() + p).collect(),
                    };
                    let points = outline.iter().map(|&p| grid.corner(p)).collect();
                    let (center, collider) = polygon_collider(points, ts, one_way);
                    commands.spawn((
                        Name::new(format!("Tile Collider ({}..{}, {}..{})", min.x, max.x, min.y, max.y)),
                        renzora_scene_api::HideInHierarchy,
                        renzora_physics::Physics2d,
                        renzora_physics::auto_fit::SkipAutoFit,
                        collider,
                        Transform::from_translation(center.extend(0.0)),
                        TilemapColliderShape,
                        ChildOf(owner),
                    ));
                    continue;
                }
                let data = match shape.rect() {
                    // A run of cells covering the shape's part of each: from
                    // the first cell's low corner to the last one's high.
                    Some((lo, hi)) => {
                        let a = (min.as_vec2() + lo) * ts;
                        let b = (max.as_vec2() + hi) * ts;
                        (
                            (a + b) * 0.5,
                            renzora_physics::CollisionShapeData {
                                shape_type: renzora_physics::CollisionShapeType::Box,
                                half_extents: ((b - a) * 0.5).extend(ts * 0.5),
                                one_way,
                                ..Default::default()
                            },
                        )
                    }
                    // A slope: its outline around the cell's centre.
                    None => (
                        (min.as_vec2() + Vec2::splat(0.5)) * ts,
                        renzora_physics::CollisionShapeData {
                            shape_type: renzora_physics::CollisionShapeType::Polygon,
                            points: shape.outline().into_iter().map(|p| (p - Vec2::splat(0.5)) * ts).collect(),
                            half_extents: Vec3::splat(ts * 0.5),
                            one_way,
                            ..Default::default()
                        },
                    ),
                };
                let (center, collider) = data;
                commands.spawn((
                    Name::new(format!("Tile Collider ({}..{}, {}..{})", min.x, max.x, min.y, max.y)),
                    renzora_scene_api::HideInHierarchy,
                    renzora_physics::Physics2d,
                    renzora_physics::auto_fit::SkipAutoFit,
                    collider,
                    Transform::from_translation(center.extend(0.0)),
                    TilemapColliderShape,
                    ChildOf(owner),
                ));
            }
        }
        commands.entity(owner).insert(TileColliderKey(acc));
    }
}

/// A polygon collider through `points` (layer space), centred on their
/// average so the entity's transform sits in the middle of the shape: an
/// isometric block carried through the grid, or one hexagon.
fn polygon_collider(points: Vec<Vec2>, ts: f32, one_way: bool) -> (Vec2, renzora_physics::CollisionShapeData) {
    let center = points.iter().copied().sum::<Vec2>() / points.len().max(1) as f32;
    let half = points.iter().fold(Vec2::ZERO, |m, p| m.max((*p - center).abs()));
    (
        center,
        renzora_physics::CollisionShapeData {
            shape_type: renzora_physics::CollisionShapeType::Polygon,
            points: points.into_iter().map(|p| p - center).collect(),
            half_extents: half.extend(ts * 0.5),
            one_way,
            ..Default::default()
        },
    )
}

/// Join cells of one shape into as few colliders as the shape allows: full
/// cells into blocks, halves into runs along their long side, slopes not at
/// all. A stack of top halves joined into one box would fill the gaps between
/// them, which is why halves only join one way.
fn merge_cells(cells: &[IVec2], merge: tile_shape::Merge) -> Vec<(IVec2, IVec2)> {
    use tile_shape::Merge;
    let runs = |along_x: bool| {
        let mut sorted: Vec<IVec2> = cells.to_vec();
        // Row-major for rows, column-major for columns.
        sorted.sort_by_key(|c| if along_x { (c.y, c.x) } else { (c.x, c.y) });
        let mut out: Vec<(IVec2, IVec2)> = Vec::new();
        for c in sorted {
            let step = if along_x { IVec2::X } else { IVec2::Y };
            match out.last_mut() {
                Some((_, end)) if *end + step == c => *end = c,
                _ => out.push((c, c)),
            }
        }
        out
    };
    match merge {
        Merge::Rectangles => greedy_rects(cells),
        Merge::Rows => runs(true),
        Merge::Columns => runs(false),
        Merge::Single => cells.iter().map(|c| (*c, *c)).collect(),
    }
}

/// Greedy rectangle merge over a set of grid cells: take the first unclaimed
/// cell (row-major), extend the run rightward, then extend the row block
/// downward while every column stays solid. Not globally optimal, but it turns
/// the common shapes (walls, platforms, filled areas) into a handful of
/// rectangles instead of one collider per tile.
fn greedy_rects(cells: &[IVec2]) -> Vec<(IVec2, IVec2)> {
    use std::collections::BTreeSet;
    // (y, x) ordering = row-major iteration.
    let mut remaining: BTreeSet<(i32, i32)> = cells.iter().map(|c| (c.y, c.x)).collect();
    let mut out = Vec::new();
    while let Some(&(y0, x0)) = remaining.iter().next() {
        let mut x1 = x0;
        while remaining.contains(&(y0, x1 + 1)) {
            x1 += 1;
        }
        let mut y1 = y0;
        'grow: loop {
            for x in x0..=x1 {
                if !remaining.contains(&(y1 + 1, x)) {
                    break 'grow;
                }
            }
            y1 += 1;
        }
        for y in y0..=y1 {
            for x in x0..=x1 {
                remaining.remove(&(y, x));
            }
        }
        out.push((IVec2::new(x0, y0), IVec2::new(x1, y1)));
    }
    out
}

/// On a new or changed [`TilemapLayer`]: (re)load the atlas when the path
/// changed. Reloading only on an actual path change keeps config edits (which
/// also trigger `Changed`) from thrashing the asset server.
fn sync_tilesets(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    changed: Query<
        (Entity, &TilemapLayer, Option<&TilesetHandle>),
        Or<(Added<TilemapLayer>, Changed<TilemapLayer>)>,
    >,
) {
    for (entity, layer, existing) in &changed {
        let path_changed = existing.map(|h| h.path != layer.tileset_path).unwrap_or(true);
        // An image-folder palette has no atlas: its `tileset_path` is the
        // folder, which the asset server cannot load as an image.
        if path_changed && !layer.tileset_path.is_empty() && !layer.is_image_folder() {
            let image = load_tileset_nearest(&asset_server, layer.tileset_path.clone());
            commands.entity(entity).insert(TilesetHandle {
                path: layer.tileset_path.clone(),
                image,
            });
        }
    }
}

/// Load an image-folder palette's images, again only when its list changed.
fn sync_tileset_images(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    changed: Query<(Entity, &TilemapLayer, Option<&TilesetImages>), Changed<TilemapLayer>>,
) {
    for (entity, layer, existing) in &changed {
        if !layer.is_image_folder() {
            if existing.is_some() {
                commands.entity(entity).remove::<TilesetImages>();
            }
            continue;
        }
        let key = images_key(&layer.tileset_images);
        if existing.is_some_and(|e| e.key == key) {
            continue;
        }
        let handles = layer
            .tileset_images
            .iter()
            .map(|p| load_tileset_nearest(&asset_server, p.clone()))
            .collect();
        commands.entity(entity).insert(TilesetImages { key, handles });
    }
}

/// Pin every loaded tileset atlas to **nearest** filtering by mutating the
/// `Image` asset itself.
///
/// The per-load sampler override in [`load_tileset_nearest`] only takes effect
/// when the tileset is the FIRST loader of its path: loading with settings on
/// an already-loaded path returns the existing asset with the existing
/// (possibly linear) sampler. In practice an asset-browser thumbnail or a
/// plain sprite often loads the image first, so tiles rendered blurry and bled
/// neighbouring atlas cells across tile seams until the next project load
/// happened to reorder the loads. Forcing the sampler on the asset is
/// load-order-proof and applies to every user of the image.
fn force_nearest_tileset_sampler(
    tilesets: Query<&TilesetHandle>,
    folders: Query<&TilesetImages>,
    mut images: ResMut<Assets<Image>>,
) {
    let handles = tilesets.iter().map(|t| &t.image).chain(folders.iter().flat_map(|f| f.handles.iter()));
    for handle in handles {
        // Read first, mutate only when needed — `get_mut` marks the asset
        // changed (GPU re-upload), which must not happen every frame.
        let needs_fix = images
            .get(handle)
            .is_some_and(|img| !matches!(
                &img.sampler,
                ImageSampler::Descriptor(d)
                    if d.min_filter == ImageFilterMode::Nearest
                        && d.mag_filter == ImageFilterMode::Nearest
            ));
        if needs_fix {
            if let Some(mut img) = images.get_mut(handle) {
                img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor::nearest());
            }
        }
    }
}

/// Load a tileset atlas with **nearest** filtering. Pixel-art tiles must not be
/// linearly filtered — it blurs them and bleeds neighbouring atlas cells across
/// tile seams. (A per-load sampler override through the load builder. See
/// [`force_nearest_tileset_sampler`] for why this alone isn't enough.)
fn load_tileset_nearest(asset_server: &AssetServer, path: String) -> Handle<Image> {
    use bevy::image::ImageLoaderSettings;
    asset_server
        .load_builder()
        .with_settings(|settings: &mut ImageLoaderSettings| {
            settings.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor::nearest());
        })
        .load::<Image>(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use renzora_physics::CollisionShapeType;
    use renzora_test_harness::{minimal_app, pump};

    // ── atlas slicing ────────────────────────────────────────────────────────

    #[test]
    fn an_explicit_column_count_wins_over_the_image_width() {
        let layer = TilemapLayer { columns: 7, atlas_tile_px: 16, ..default() };
        assert_eq!(layer.effective_columns(1024.0), 7);
    }

    #[test]
    fn zero_columns_derives_the_count_from_the_image() {
        let layer = TilemapLayer { columns: 0, atlas_tile_px: 16, ..default() };
        assert_eq!(layer.effective_columns(160.0), 10);
        // A partial trailing cell is not a column — cropping it would sample
        // outside the image.
        assert_eq!(layer.effective_columns(167.0), 10);
    }

    /// An atlas narrower than one tile still has to slice into something, or a
    /// frame index divides by zero and the layer paints nothing.
    #[test]
    fn a_degenerate_atlas_still_yields_at_least_one_column() {
        let layer = TilemapLayer { columns: 0, atlas_tile_px: 16, ..default() };
        assert_eq!(layer.effective_columns(4.0), 1);

        let broken = TilemapLayer { columns: 0, atlas_tile_px: 0, ..default() };
        assert_eq!(broken.effective_columns(256.0), 1);
    }

    // ── object collider lookup ───────────────────────────────────────────────

    fn collider(col: u32, row: u32, w: u32, h: u32) -> TileObjectCollider {
        TileObjectCollider { col, row, w, h, rect_w: 1.0, rect_h: 1.0, ..default() }
    }

    #[test]
    fn a_collider_is_recalled_by_its_full_bounding_box() {
        let layer = TilemapLayer {
            object_colliders: vec![collider(2, 3, 2, 4), collider(9, 9, 1, 1)],
            ..default()
        };
        assert_eq!(layer.collider_for(2, 3, 2, 4), Some(collider(2, 3, 2, 4)));
        // Every component of the key must match: a same-origin pick of a
        // different size is a different object.
        assert!(layer.collider_for(2, 3, 2, 5).is_none());
        assert!(layer.collider_for(2, 4, 2, 4).is_none());
        assert!(layer.collider_for(0, 0, 1, 1).is_none());
    }

    #[test]
    fn a_layer_with_no_authored_colliders_recalls_nothing() {
        assert!(TilemapLayer::default().collider_for(0, 0, 1, 1).is_none());
    }

    // ── palette rect → world collider ────────────────────────────────────────

    fn boxed(w: u32, h: u32, rect: (f32, f32, f32, f32)) -> TileObjectCollider {
        TileObjectCollider {
            col: 0,
            row: 0,
            w,
            h,
            rect_x: rect.0,
            rect_y: rect.1,
            rect_w: rect.2,
            rect_h: rect.3,
            shape: CollisionShapeType::Box,
        }
    }

    /// A rect filling its whole bounding box is centred on the object, whatever
    /// the object's size. Any offset here would push every object's collider
    /// off its sprite.
    #[test]
    fn a_full_cover_rect_sits_centred_on_the_object() {
        let data = boxed(2, 3, (0.0, 0.0, 2.0, 3.0)).shape_data(16.0);
        assert_eq!(data.offset, Vec3::ZERO);
        assert_eq!(data.half_extents.x, 16.0); // 2 cells * 16 / 2
        assert_eq!(data.half_extents.y, 24.0); // 3 cells * 16 / 2
    }

    /// The palette draws with y growing DOWN and the world has y UP. A rect in
    /// the TOP half of the palette box must produce a POSITIVE world y offset;
    /// getting this backwards puts a tree's trunk collider up in its canopy.
    #[test]
    fn palette_y_is_flipped_into_world_y() {
        let top = boxed(1, 4, (0.0, 0.0, 1.0, 1.0));
        let bottom = TileObjectCollider { rect_y: 3.0, ..top };

        let top_y = top.shape_data(16.0).offset.y;
        let bottom_y = bottom.shape_data(16.0).offset.y;
        assert!(top_y > 0.0, "the palette's top must map above centre");
        assert!(bottom_y < 0.0, "the palette's bottom must map below centre");
        assert!((top_y + bottom_y).abs() < 1e-3, "should be symmetric about the centre");
    }

    #[test]
    fn x_offsets_are_not_flipped() {
        let left = boxed(4, 1, (0.0, 0.0, 1.0, 1.0));
        let right = TileObjectCollider { rect_x: 3.0, ..left };
        assert!(left.shape_data(16.0).offset.x < 0.0);
        assert!(right.shape_data(16.0).offset.x > 0.0);
    }

    #[test]
    fn a_sphere_takes_its_radius_from_the_shorter_side() {
        let c = TileObjectCollider {
            shape: CollisionShapeType::Sphere,
            ..boxed(4, 4, (0.0, 0.0, 4.0, 2.0))
        };
        let data = c.shape_data(10.0);
        assert_eq!(data.shape_type, CollisionShapeType::Sphere);
        // half-width 20, half-height 10 → inscribed circle radius 10.
        assert_eq!(data.radius, 10.0);
    }

    #[test]
    fn a_capsule_fills_the_rest_of_the_rect_height() {
        let c = TileObjectCollider {
            shape: CollisionShapeType::Capsule,
            ..boxed(2, 6, (0.0, 0.0, 2.0, 6.0))
        };
        let data = c.shape_data(10.0);
        assert_eq!(data.shape_type, CollisionShapeType::Capsule);
        // half-width 10, half-height 30 → radius 10, cylinder half-height 20.
        assert_eq!(data.radius, 10.0);
        assert_eq!(data.half_height, 20.0);
    }

    /// A capsule wider than it is tall has no cylinder left. It must degenerate
    /// to a circle rather than produce a negative half-height, which avian
    /// rejects.
    #[test]
    fn a_wide_capsule_degenerates_instead_of_going_negative() {
        let c = TileObjectCollider {
            shape: CollisionShapeType::Capsule,
            ..boxed(6, 2, (0.0, 0.0, 6.0, 2.0))
        };
        let data = c.shape_data(10.0);
        assert_eq!(data.half_height, 0.0);
        assert!(data.radius > 0.0);
    }

    /// A zero-area rect would otherwise build a collider avian treats as
    /// degenerate.
    #[test]
    fn a_zero_sized_rect_is_clamped_to_a_usable_extent() {
        let data = boxed(1, 1, (0.0, 0.0, 0.0, 0.0)).shape_data(16.0);
        assert!(data.half_extents.x >= 0.5);
        assert!(data.half_extents.y >= 0.5);
    }

    #[test]
    fn shape_data_scales_with_tile_size() {
        let c = boxed(2, 2, (0.0, 0.0, 2.0, 2.0));
        assert_eq!(
            c.shape_data(32.0).half_extents.x,
            2.0 * c.shape_data(16.0).half_extents.x
        );
    }

    #[test]
    fn an_unhandled_shape_falls_back_to_a_box() {
        let c = TileObjectCollider {
            shape: CollisionShapeType::Mesh,
            ..boxed(1, 1, (0.0, 0.0, 1.0, 1.0))
        };
        assert_eq!(c.shape_data(16.0).shape_type, CollisionShapeType::Box);
    }

    /// The box's Z half-extent gives the 2D collider depth so it is not a
    /// zero-thickness plane in a 3D world.
    #[test]
    fn a_box_collider_has_depth() {
        assert!(boxed(1, 1, (0.0, 0.0, 1.0, 1.0)).shape_data(16.0).half_extents.z > 0.0);
    }

    // ── bake key ─────────────────────────────────────────────────────────────

    fn object(cells: Vec<TileObjectCell>) -> TileObject {
        TileObject {
            tileset_path: "tiles/forest.png".into(),
            tile_px: 16,
            w: 2,
            h: 2,
            cells,
        }
    }

    #[test]
    fn the_bake_key_is_stable_for_identical_content() {
        let a = object(vec![TileObjectCell { dx: 0, dy: 0, col: 1, row: 2 }]);
        let b = object(vec![TileObjectCell { dx: 0, dy: 0, col: 1, row: 2 }]);
        assert_eq!(a.bake_key(), b.bake_key());
    }

    /// Every input the baked texture depends on must move the key, or a change
    /// silently keeps the stale texture on screen.
    #[test]
    fn the_bake_key_tracks_every_input_of_the_texture() {
        let base = object(vec![TileObjectCell { dx: 0, dy: 0, col: 1, row: 2 }]);
        let key = base.bake_key();

        assert_ne!(
            key,
            TileObject { tileset_path: "tiles/other.png".into(), ..base.clone() }.bake_key()
        );
        assert_ne!(key, TileObject { tile_px: 32, ..base.clone() }.bake_key());
        assert_ne!(key, TileObject { w: 3, ..base.clone() }.bake_key());
        assert_ne!(key, TileObject { h: 3, ..base.clone() }.bake_key());
        assert_ne!(key, object(vec![TileObjectCell { dx: 1, dy: 0, col: 1, row: 2 }]).bake_key());
        assert_ne!(key, object(vec![TileObjectCell { dx: 0, dy: 0, col: 5, row: 2 }]).bake_key());
        assert_ne!(key, object(vec![]).bake_key());
    }

    // ── paint layer ordering and opacity ─────────────────────────────────────

    fn visuals_app() -> App {
        let mut app = minimal_app();
        app.add_systems(Update, apply_paint_layer_visuals);
        app
    }

    #[test]
    fn a_paint_layers_order_becomes_its_local_z() {
        let mut app = visuals_app();
        let e = app
            .world_mut()
            .spawn((TilemapPaintLayer { order: 3, ..default() }, Transform::default()))
            .id();
        pump(&mut app, 1);
        assert_eq!(
            app.world().get::<Transform>(e).unwrap().translation.z,
            3.0 * PAINT_LAYER_Z_STEP
        );
    }

    #[test]
    fn a_negative_order_sits_behind_the_base_layer() {
        let mut app = visuals_app();
        let e = app
            .world_mut()
            .spawn((TilemapPaintLayer { order: -2, ..default() }, Transform::default()))
            .id();
        pump(&mut app, 1);
        assert_eq!(app.world().get::<Transform>(e).unwrap().translation.z, -20.0);
    }

    fn layer_with_tile(app: &mut App, layer: TilemapPaintLayer) -> Entity {
        let tile = app.world_mut().spawn(Sprite::default()).id();
        app.world_mut()
            .spawn((layer, Transform::default()))
            .add_child(tile);
        tile
    }

    #[test]
    fn layer_opacity_reaches_the_child_tile_sprites() {
        let mut app = visuals_app();
        let tile = layer_with_tile(&mut app, TilemapPaintLayer { opacity: 0.25, ..default() });
        pump(&mut app, 1);
        assert_eq!(app.world().get::<Sprite>(tile).unwrap().color.alpha(), 0.25);
    }

    fn tiers_of(app: &mut App, tile: Entity) -> Vec<(u32, f32)> {
        let mut q = app.world_mut().query::<(&TileTier, &Transform, &ChildOf)>();
        let mut v: Vec<(u32, f32)> =
            q.iter(app.world()).filter(|(_, _, c)| c.parent() == tile).map(|(t, tr, _)| (t.0, tr.translation.y)).collect();
        v.sort_by_key(|t| t.0);
        v
    }

    /// A wall layer three tiers tall stacks two copies on every tile, and
    /// lowering it takes them away again.
    #[test]
    fn a_tall_layer_stacks_tier_copies_on_its_tiles() {
        let mut app = minimal_app();
        app.add_systems(Update, sync_tile_tiers);
        let tile = app.world_mut().spawn((TilemapTile::default(), Sprite::default())).id();
        let layer = app
            .world_mut()
            .spawn((TilemapPaintLayer { tiers: 3, tier_step: 20.0, ..default() }, Transform::default()))
            .add_child(tile)
            .id();
        pump(&mut app, 2);
        assert_eq!(tiers_of(&mut app, tile), vec![(1, 20.0), (2, 40.0)]);
        app.world_mut().get_mut::<TilemapPaintLayer>(layer).unwrap().tiers = 2;
        pump(&mut app, 2);
        assert_eq!(tiers_of(&mut app, tile), vec![(1, 20.0)]);
    }

    /// An authored opacity outside 0..1 would otherwise reach the renderer as an
    /// alpha it clips unpredictably.
    #[test]
    fn out_of_range_opacity_is_clamped() {
        let mut app = visuals_app();
        let tile = layer_with_tile(&mut app, TilemapPaintLayer { opacity: 4.0, ..default() });
        pump(&mut app, 1);
        assert_eq!(app.world().get::<Sprite>(tile).unwrap().color.alpha(), 1.0);
    }

    #[test]
    fn a_layer_with_no_tiles_yet_is_not_a_panic() {
        let mut app = visuals_app();
        app.world_mut()
            .spawn((TilemapPaintLayer::default(), Transform::default()));
        pump(&mut app, 2);
    }

    // ── defaults that scene loading depends on ───────────────────────────────

    /// These are what `#[serde(default)]` hands a scene saved before collisions
    /// and paint layers existed, so changing them changes how old scenes load.
    #[test]
    fn layer_defaults_keep_older_scenes_loading_unchanged() {
        let layer = TilemapLayer::default();
        assert!(layer.tileset_path.is_empty());
        assert!(layer.solid_tiles.is_empty());
        assert!(layer.object_colliders.is_empty());
        assert!(layer.terrains.is_empty());
        assert!(layer.tile_size > 0.0);
        assert!(layer.atlas_tile_px > 0);

        let paint = TilemapPaintLayer::default();
        assert_eq!(paint.order, 0);
        assert_eq!(paint.opacity, 1.0);
        assert!(!paint.locked);
    }

    // ── tile shapes ──────────────────────────────────────────────────────────

    fn cells(list: &[(i32, i32)]) -> Vec<IVec2> {
        list.iter().map(|&(x, y)| IVec2::new(x, y)).collect()
    }

    #[test]
    fn top_halves_join_along_a_row_but_not_up_a_column() {
        use tile_shape::Merge;
        let row = merge_cells(&cells(&[(0, 0), (1, 0), (2, 0), (5, 0)]), Merge::Rows);
        assert_eq!(row, vec![(IVec2::new(0, 0), IVec2::new(2, 0)), (IVec2::new(5, 0), IVec2::new(5, 0))]);
        let stack = merge_cells(&cells(&[(0, 0), (0, 1)]), Merge::Rows);
        assert_eq!(stack.len(), 2, "a stack of halves must stay apart");
    }

    #[test]
    fn side_halves_join_down_a_column() {
        let col = merge_cells(&cells(&[(3, 0), (3, 1), (3, 2)]), tile_shape::Merge::Columns);
        assert_eq!(col, vec![(IVec2::new(3, 0), IVec2::new(3, 2))]);
    }

    #[test]
    fn slopes_never_join() {
        assert_eq!(merge_cells(&cells(&[(0, 0), (1, 1)]), tile_shape::Merge::Single).len(), 2);
    }

    #[test]
    fn an_unlisted_solid_tile_is_a_full_two_way_cell() {
        let layer = TilemapLayer {
            tile_collisions: vec![TileCollision { cell: 4, shape: TileShape::TopHalf, one_way: true }],
            ..default()
        };
        assert_eq!(layer.collision_of(4), (TileShape::TopHalf, true));
        assert_eq!(layer.collision_of(5), (TileShape::Full, false));
    }

    #[test]
    fn an_older_scenes_layers_are_stacked_by_their_old_order_once() {
        let mut app = minimal_app();
        app.add_systems(Update, stack_layers_by_hierarchy);
        let layer = |app: &mut App, order: i32| app.world_mut().spawn(TilemapPaintLayer { order, ..default() }).id();
        let first = layer(&mut app, 1);
        let tile = app.world_mut().spawn(TilemapTile { x: 0, y: 0 }).id();
        let second = layer(&mut app, 2);
        let under = layer(&mut app, -1);
        let tilemap = app
            .world_mut()
            .spawn(TilemapLayer { layers_by_hierarchy: false, ..default() })
            .add_children(&[first, tile, second, under])
            .id();
        pump(&mut app, 2);
        let children: Vec<Entity> = app.world().get::<Children>(tilemap).unwrap().iter().collect();
        assert_eq!(children, vec![second, first, tile, under], "highest order on top, below-base layers last");
        assert!(app.world().get::<TilemapLayer>(tilemap).unwrap().layers_by_hierarchy);

        // From now on the hierarchy decides: a later reorder is left alone.
        app.world_mut().entity_mut(tilemap).replace_children(&[first, second, tile, under]);
        pump(&mut app, 2);
        let after: Vec<Entity> = app.world().get::<Children>(tilemap).unwrap().iter().collect();
        assert_eq!(after, vec![first, second, tile, under]);
    }

    #[test]
    fn a_new_tilemap_needs_no_restacking() {
        assert!(TilemapLayer::default().layers_by_hierarchy);
    }

    // ── isometric layout ─────────────────────────────────────────────────────

    fn iso_layer() -> TilemapLayer {
        TilemapLayer { tile_size: 32.0, layout: GridShape::Isometric, ..default() }
    }

    /// A square layer must keep placing tiles exactly where it always did.
    #[test]
    fn a_square_layer_places_tiles_where_it_always_did() {
        let layer = TilemapLayer { tile_size: 16.0, ..default() };
        let p = layer.tile_placement(IVec2::new(2, -1), (1, 1), Vec2::splat(16.0));
        assert_eq!(p.translation, Vec2::new(40.0, -8.0));
        assert!(p.y_sort.is_none());
        // Objects: anchored top-left, growing right and down.
        let o = layer.tile_placement(IVec2::new(0, 0), (2, 3), Vec2::new(32.0, 48.0));
        assert_eq!(o.translation, Vec2::new(16.0, -8.0));
    }

    #[test]
    fn an_isometric_tile_stands_on_its_diamonds_bottom_point() {
        let layer = iso_layer();
        assert_eq!(layer.grid().cell, Vec2::new(32.0, 16.0), "height defaults to half the width");
        let sprite = Vec2::new(32.0, 32.0);
        let p = layer.tile_placement(IVec2::new(3, 1), (1, 1), sprite);
        let bottom = layer.grid().cell_bottom(IVec2::new(3, 1));
        assert_eq!(p.translation - Vec2::new(0.0, sprite.y * 0.5), bottom);
        // It sorts by the cell's centre, wherever the sprite's own centre is.
        let ys = p.y_sort.expect("isometric tiles sort by depth");
        assert_eq!(p.translation.y + ys.offset, layer.grid().cell_center(IVec2::new(3, 1)).y);
    }

    #[test]
    fn the_tile_offset_moves_the_sprite_but_not_its_sort_point() {
        let mut layer = iso_layer();
        let plain = layer.tile_placement(IVec2::ZERO, (1, 1), Vec2::splat(32.0));
        layer.tile_offset_y = -11.0;
        let moved = layer.tile_placement(IVec2::ZERO, (1, 1), Vec2::splat(32.0));
        assert_eq!(moved.translation.y, plain.translation.y - 11.0);
        let sort = |p: TilePlacement| p.translation.y + p.y_sort.unwrap().offset;
        assert_eq!(sort(moved), sort(plain));
    }

    /// Nearer cells (lower on screen) must sort in front, which `YSort` does
    /// by drawing lower sort points later.
    #[test]
    fn a_nearer_isometric_cell_sorts_lower() {
        let layer = iso_layer();
        let sort = |c: IVec2| {
            let p = layer.tile_placement(c, (1, 1), Vec2::splat(32.0));
            p.translation.y + p.y_sort.unwrap().offset
        };
        assert!(sort(IVec2::new(0, 0)) < sort(IVec2::new(1, 0)));
        assert!(sort(IVec2::new(0, 0)) < sort(IVec2::new(0, 1)));
    }

    #[test]
    fn refreshing_an_image_folder_keeps_every_index() {
        let mut layer = TilemapLayer::default();
        layer.merge_images(["a.png".to_string(), "c.png".to_string()]);
        // A refresh finds a new file that sorts between the two.
        layer.merge_images(["a.png".to_string(), "b.png".to_string(), "c.png".to_string()]);
        assert_eq!(layer.image_index("a.png"), Some(0));
        assert_eq!(layer.image_index("c.png"), Some(1));
        assert_eq!(layer.image_index("b.png"), Some(2));
        // A file gone from disk stays listed, so nothing after it shifts.
        layer.merge_images(["b.png".to_string()]);
        assert_eq!(layer.tileset_images.len(), 3);
        assert!(layer.is_image_folder());
    }

    /// A per-image nudge moves the picture and leaves the cell it sorts by, so
    /// a wall nudged down into the floor's row still draws in its own turn.
    #[test]
    fn an_image_offset_moves_only_that_images_picture() {
        let mut layer = iso_layer();
        layer.merge_images(["t/Floor_32_Red.png".to_string(), "t/Wall_L_32_Red.png".to_string()]);
        layer.set_image_offset(1, Vec2::new(-4.0, 16.0));
        assert_eq!(layer.image_offset(0), Vec2::ZERO);
        assert_eq!(layer.image_offset_for(Some("t/Wall_L_32_Red.png")), Vec2::new(-4.0, 16.0));
        let plain = layer.tile_placement(IVec2::ZERO, (1, 1), Vec2::splat(32.0));
        let wall = plain.nudged(layer.image_offset(1));
        assert_eq!(wall.translation, plain.translation + Vec2::new(-4.0, 16.0));
        let sort = |p: TilePlacement| p.translation.y + p.y_sort.unwrap().offset;
        assert_eq!(sort(wall), sort(plain));
        // Zero clears the entry, so the saved list holds only moved images.
        layer.set_image_offset(1, Vec2::ZERO);
        assert!(layer.tileset_image_offsets.is_empty());
    }

    #[test]
    fn an_image_family_is_every_image_named_alike() {
        let mut layer = TilemapLayer::default();
        layer.merge_images(
            ["Wall_L_32_Red.png", "Wall_R_32_Red.png", "Wall_L_32_Blue.png", "Floor_32_Red.png", "Wall_L_32_Japan_1.png"]
                .map(String::from),
        );
        assert_eq!(layer.image_family(0), vec![0, 2, 4]);
        assert_eq!(layer.image_family(1), vec![1]);
    }

    #[test]
    fn isometric_solid_cells_build_diamond_polygons() {
        let mut app = minimal_app();
        app.add_systems(Update, rebuild_tile_colliders);
        let mut layer = iso_layer();
        layer.solid_tiles = vec![0];
        let root = app.world_mut().spawn((layer, Transform::default())).id();
        for x in 0..2 {
            app.world_mut().spawn((
                TilemapTile { x, y: 0 },
                renzora_scene_api::SpriteSheet { hframes: 1, vframes: 1, frame: 0 },
                Transform::default(),
                ChildOf(root),
            ));
        }
        pump(&mut app, 2);
        let mut q = app.world_mut().query::<(&renzora_physics::CollisionShapeData, &Transform, &ChildOf)>();
        let shapes: Vec<_> = q.iter(app.world()).filter(|(_, _, c)| c.parent() == root).collect();
        assert_eq!(shapes.len(), 1, "two touching cells merge into one collider");
        let (data, transform, _) = shapes[0];
        assert_eq!(data.shape_type, CollisionShapeType::Polygon);
        let world: Vec<Vec2> = data.points.iter().map(|p| *p + transform.translation.truncate()).collect();
        let grid = TilemapLayer { tile_size: 32.0, layout: GridShape::Isometric, ..default() }.grid();
        assert_eq!(world, grid.cell_outline(IVec2::new(0, 0), IVec2::new(1, 0)).to_vec());
    }

    #[test]
    fn a_hex_tile_stands_on_its_hexagons_bottom_and_sorts_by_its_centre() {
        let layer = TilemapLayer { tile_size: 32.0, layout: GridShape::HexPointy, ..default() };
        let grid = layer.grid();
        assert!((grid.cell.y - 32.0 * 2.0 / 3f32.sqrt()).abs() < 1e-4, "height defaults to a regular hexagon");
        let cell = IVec2::new(2, -3);
        let p = layer.tile_placement(cell, (1, 1), Vec2::splat(40.0));
        assert!((p.translation - Vec2::new(0.0, 20.0) - grid.cell_bottom(cell)).length() < 1e-4);
        let ys = p.y_sort.expect("hex tiles sort by depth");
        assert!((p.translation.y + ys.offset - grid.cell_center(cell).y).abs() < 1e-4);
    }

    /// Each solid hex cell is its own hexagon collider: hexagons do not merge
    /// into one convex shape the way squares and diamonds do.
    #[test]
    fn hex_solid_cells_build_one_hexagon_each() {
        let mut app = minimal_app();
        app.add_systems(Update, rebuild_tile_colliders);
        let mut layer = TilemapLayer { tile_size: 32.0, layout: GridShape::HexFlat, ..default() };
        layer.solid_tiles = vec![0];
        let grid = layer.grid();
        let root = app.world_mut().spawn((layer, Transform::default())).id();
        for x in 0..2 {
            app.world_mut().spawn((
                TilemapTile { x, y: 0 },
                renzora_scene_api::SpriteSheet { hframes: 1, vframes: 1, frame: 0 },
                Transform::default(),
                ChildOf(root),
            ));
        }
        pump(&mut app, 2);
        let mut q = app.world_mut().query::<(&renzora_physics::CollisionShapeData, &Transform, &ChildOf)>();
        let shapes: Vec<_> = q.iter(app.world()).filter(|(_, _, c)| c.parent() == root).collect();
        assert_eq!(shapes.len(), 2);
        for (data, transform, _) in shapes {
            assert_eq!(data.shape_type, CollisionShapeType::Polygon);
            let world: Vec<Vec2> = data.points.iter().map(|p| *p + transform.translation.truncate()).collect();
            let cell = grid.cell_at(transform.translation.truncate());
            let want = grid.cell_polygon(cell);
            assert!(world.iter().zip(&want).all(|(a, b)| a.distance(*b) < 1e-3), "cell {cell}");
        }
    }

    /// A scene saved before layouts existed has none of the new fields, and
    /// must load as the square atlas tilemap it was.
    #[test]
    fn an_older_scene_loads_as_a_square_atlas_tilemap() {
        let json = r#"{"tileset_path":"t.png","tile_size":16.0,"atlas_tile_px":16,"columns":0}"#;
        let layer: TilemapLayer = serde_json::from_str(json).expect("old layer deserialises");
        assert_eq!(layer.layout, GridShape::Square);
        assert!(!layer.is_image_folder());
        assert_eq!(layer.grid(), TileGrid::square(16.0));
    }

    #[test]
    fn a_tile_records_its_grid_cell() {
        let tile = TilemapTile { x: -3, y: 7 };
        assert_eq!((tile.x, tile.y), (-3, 7));
        assert_eq!(TilemapTile::default(), TilemapTile { x: 0, y: 0 });
    }
}
