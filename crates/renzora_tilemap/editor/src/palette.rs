//! What a palette index paints, for both kinds of palette.
//!
//! An atlas palette is one image sliced into cells: index `i` is a frame of
//! it. An image-folder palette is a list of separate images: index `i` is the
//! `i`th image, shown whole at its own size. Painting, filling, the brush ghost
//! and Pick all ask this module for a [`TileArt`] instead of slicing the atlas
//! themselves, which is what lets every one of them work on either kind
//! without a second copy of each path.

use bevy::prelude::*;

use renzora_scene_api::SpriteSheet;
use renzora_tilemap::{TilemapLayer, TilesetHandle, TilesetImages};

/// Everything one painted tile needs: the image, the persisted path and frame,
/// the crop rectangle for a ghost sprite, and the size it draws at.
#[derive(Clone, Debug)]
pub(crate) struct TileArt {
    pub image: Handle<Image>,
    pub path: String,
    pub sheet: SpriteSheet,
    /// The atlas cell in pixels, for sprites that crop by hand (the ghost).
    /// `None` for a whole image.
    pub rect: Option<Rect>,
    pub size: Vec2,
    /// The image's own nudge from where its cell puts it (folder palettes).
    pub offset: Vec2,
}

/// A layer's palette, resolved against the loaded images. Built per use; it
/// holds handles and sizes, not the images themselves.
pub(crate) enum Palette {
    Atlas {
        image: Handle<Image>,
        path: String,
        cols: u32,
        rows: u32,
        atlas_px: f32,
        tile_size: f32,
    },
    Folder {
        /// `(path, handle, size, nudge)` per palette image; `None` size while
        /// it is still loading.
        images: Vec<(String, Handle<Image>, Option<Vec2>, Vec2)>,
    },
}

impl Palette {
    /// The palette of `layer`, or `None` while its atlas is still loading (a
    /// half-loaded atlas would slice into the wrong number of frames).
    pub(crate) fn new(
        layer: &TilemapLayer,
        atlas: Option<&TilesetHandle>,
        folder: Option<&TilesetImages>,
        images: &Assets<Image>,
    ) -> Option<Self> {
        if layer.is_image_folder() {
            let folder = folder?;
            let list = layer
                .tileset_images
                .iter()
                .zip(&folder.handles)
                .enumerate()
                .map(|(i, (p, h))| {
                    (p.clone(), h.clone(), images.get(h).map(|i| i.size_f32()), layer.image_offset(i as u32))
                })
                .collect();
            return Some(Palette::Folder { images: list });
        }
        let atlas = atlas?;
        let size = images.get(&atlas.image)?.size_f32();
        let atlas_px = layer.atlas_tile_px.max(1) as f32;
        Some(Palette::Atlas {
            image: atlas.image.clone(),
            path: layer.tileset_path.clone(),
            cols: layer.effective_columns(size.x).max(1),
            rows: ((size.y / atlas_px).floor() as u32).max(1),
            atlas_px,
            tile_size: layer.tile_size,
        })
    }

    /// Columns of the palette grid, which the brush uses to turn a picked
    /// `(col, row)` into an index. A folder is one long row.
    pub(crate) fn cols(&self) -> u32 {
        match self {
            Palette::Atlas { cols, .. } => *cols,
            Palette::Folder { images } => (images.len() as u32).max(1),
        }
    }

    /// Whether multi-cell objects can be cut from this palette. They are
    /// slices of an atlas; a folder's images are already whole.
    pub(crate) fn supports_objects(&self) -> bool {
        matches!(self, Palette::Atlas { .. })
    }

    /// The tile at palette index `idx`, or `None` if there is no such tile
    /// or its image has not loaded yet.
    pub(crate) fn art(&self, idx: u32) -> Option<TileArt> {
        match self {
            Palette::Atlas { image, path, cols, rows, atlas_px, tile_size } => {
                if idx >= cols * rows {
                    return None;
                }
                let (c, r) = ((idx % cols) as f32, (idx / cols) as f32);
                Some(TileArt {
                    image: image.clone(),
                    path: path.clone(),
                    sheet: SpriteSheet { hframes: *cols, vframes: *rows, frame: idx },
                    rect: Some(Rect::new(c * atlas_px, r * atlas_px, (c + 1.0) * atlas_px, (r + 1.0) * atlas_px)),
                    size: Vec2::splat(*tile_size),
                    offset: Vec2::ZERO,
                })
            }
            Palette::Folder { images } => {
                let (path, handle, size, offset) = images.get(idx as usize)?;
                Some(TileArt {
                    image: handle.clone(),
                    path: path.clone(),
                    sheet: SpriteSheet { hframes: 1, vframes: 1, frame: 0 },
                    rect: None,
                    size: (*size)?,
                    offset: *offset,
                })
            }
        }
    }

    /// The palette index a painted tile shows: its frame on an atlas, its
    /// image's place in a folder.
    pub(crate) fn index_of(layer: &TilemapLayer, sheet: Option<&SpriteSheet>, path: Option<&str>) -> Option<u32> {
        if layer.is_image_folder() {
            path.and_then(|p| layer.image_index(p))
        } else {
            Some(sheet.map_or(0, |s| s.frame))
        }
    }
}
