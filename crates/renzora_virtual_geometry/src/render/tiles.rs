//! Drawing each material only where it is on screen.
//!
//! The material passes used to draw one fullscreen triangle per material and
//! leave the depth test to reject the pixels of every other. Rejecting is cheap
//! but not free, and it was paid for every pixel by every material in the level,
//! in view or not: on a level with a few hundred of them the G-buffer pass was
//! the most expensive thing in the frame, and grew with the resolution.
//!
//! So after the raster, `tiles.wesl` marks which tiles of the screen hold which
//! material, and gives each material an indirect draw of only its tiles. A
//! material out of view draws nothing. The depth test still decides within a
//! tile, so what is drawn is the same to the pixel.

use bevy::camera::{MainPassResolutionOverride, Viewport};
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderDevice, RenderQueue};

use super::scene::GpuScene;

/// The smallest tile, in pixels. `mark` works on 16 by 16 pixels at a time and
/// each group must fall in one tile, so any size has to be a multiple of 16.
const TILE: u32 = 32;

/// The most the longest buffer may take. Past it the tiles are made larger,
/// for a session that has gone through tens of thousands of materials.
const MOST_BYTES: u64 = 32 << 20;

/// 32 tiles a block, two triangles a tile: `BLOCK_VERTICES` in `material.wesl`.
const BLOCK_VERTICES: u32 = 32 * 6;

/// Matches `VgTiles` in `types.wesl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct TileParams {
    /// Offset and size, in pixels.
    pub viewport: [u32; 4],
    pub tile: u32,
    /// Blocks in a row.
    pub across: u32,
    pub blocks: u32,
    /// One past the highest material id.
    pub materials: u32,
}

impl TileParams {
    fn new(origin: UVec2, size: UVec2, materials: u32) -> Self {
        let mut tile = TILE;
        loop {
            let across = size.x.div_ceil(tile * 8).max(1);
            let blocks = across * size.y.div_ceil(tile * 4).max(1);
            // One block is as coarse as it gets.
            if blocks == 1 || u64::from(materials) * u64::from(blocks) * 8 <= MOST_BYTES {
                return Self {
                    viewport: [origin.x, origin.y, size.x, size.y],
                    tile,
                    across,
                    blocks,
                    materials,
                };
            }
            tile *= 2;
        }
    }

    fn words(&self) -> u32 {
        self.materials * self.blocks
    }

    /// Workgroups for `mark`.
    pub fn mark_groups(&self) -> (u32, u32) {
        (self.viewport[2].div_ceil(16), self.viewport[3].div_ceil(16))
    }

    /// Workgroups for `list`, split over two dimensions as the cull pass's are.
    pub fn list_groups(&self) -> (u32, u32) {
        let groups = self.words().div_ceil(64);
        let x = groups.min(65535);
        (x, groups.div_ceil(x.max(1)))
    }
}

/// A view's tile buffers, kept from frame to frame.
#[derive(Clone)]
pub(crate) struct Tiles {
    pub params: TileParams,
    pub uniform: Buffer,
    pub marks: Buffer,
    pub listed: Buffer,
    pub draws: Buffer,
    /// How many words and how many draws the buffers have room for.
    room: (u32, u32),
}

impl Tiles {
    /// This frame's tiles for a view, in the last frame's buffers when they are
    /// large enough.
    pub fn prepare(
        kept: Option<Self>,
        camera: &ExtractedCamera,
        target: UVec2,
        resolution: Option<&MainPassResolutionOverride>,
        gpu: &GpuScene,
        device: &RenderDevice,
        queue: &RenderQueue,
    ) -> Self {
        // What the material passes set, or they would cover other pixels than
        // the ones marked.
        let viewport = Viewport::from_viewport_and_override(camera.viewport.as_ref(), resolution);
        let (origin, size) = viewport.map_or((UVec2::ZERO, target), |v| (v.physical_position, v.physical_size));
        let materials = gpu.list.materials.iter().map(|m| u32::from(m.1)).max().unwrap_or(0) + 1;
        let params = TileParams::new(origin, size.max(UVec2::ONE), materials);

        let mut tiles = match kept {
            Some(kept) if kept.room.0 >= params.words() && kept.room.1 >= materials => kept,
            _ => {
                // Rounded up, so models streaming in do not remake them often.
                let room = (params.words().next_power_of_two(), materials.next_power_of_two());
                let buffer = |label, size: u64, usage| {
                    device.create_buffer(&BufferDescriptor {
                        label: Some(label),
                        size,
                        usage: usage | BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    })
                };
                Self {
                    params,
                    uniform: buffer("vg_tiles", size_of::<TileParams>() as u64, BufferUsages::UNIFORM),
                    marks: buffer("vg_tile_marks", u64::from(room.0) * 4, BufferUsages::STORAGE),
                    listed: buffer("vg_tile_list", u64::from(room.0) * 8, BufferUsages::STORAGE),
                    draws: buffer(
                        "vg_tile_draws",
                        u64::from(room.1) * 16,
                        BufferUsages::STORAGE | BufferUsages::INDIRECT,
                    ),
                    room,
                }
            }
        };
        tiles.params = params;
        queue.write_buffer(&tiles.uniform, 0, bytemuck::bytes_of(&params));
        // The first vertex is how the vertex shader knows the material.
        let draws: Vec<[u32; 4]> = (0..materials).map(|id| [BLOCK_VERTICES, 0, id * BLOCK_VERTICES, 0]).collect();
        queue.write_buffer(&tiles.draws, 0, bytemuck::cast_slice(&draws));
        tiles
    }

    /// Whether there is a draw for this material. One past the end is skipped,
    /// since an indirect draw out of range loses the GPU device.
    pub fn has(&self, id: u16) -> bool {
        u32::from(id) < self.params.materials
    }
}

/// Mark and list the tiles. After the raster, which writes what it reads.
pub(crate) fn run(
    encoder: &mut CommandEncoder,
    tiles: &Tiles,
    group: &BindGroup,
    mark: &ComputePipeline,
    list: &ComputePipeline,
) {
    encoder.clear_buffer(&tiles.marks, 0, None);
    let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor {
        label: Some("vg_tiles"),
        timestamp_writes: None,
    });
    pass.set_bind_group(0, group, &[]);
    for (pipeline, (x, y)) in [(mark, tiles.params.mark_groups()), (list, tiles.params.list_groups())] {
        pass.set_pipeline(pipeline);
        pass.dispatch_workgroups(x, y, 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_blocks_cover_the_whole_view() {
        for size in [UVec2::new(1, 1), UVec2::new(1920, 1080), UVec2::new(5120, 1440), UVec2::new(257, 129)] {
            let p = TileParams::new(UVec2::ZERO, size, 400);
            assert_eq!(p.tile % 16, 0);
            assert!(p.across * p.tile * 8 >= size.x);
            assert!(p.blocks / p.across * p.tile * 4 >= size.y);
        }
    }

    #[test]
    fn very_many_materials_get_larger_tiles() {
        let p = TileParams::new(UVec2::ZERO, UVec2::new(7680, 4320), u32::from(u16::MAX));
        assert!(p.tile > TILE);
        assert!(u64::from(p.words()) * 8 <= MOST_BYTES);
        let (x, y) = p.list_groups();
        assert!(x <= 65535 && y <= 65535);
        assert!(u64::from(x) * u64::from(y) * 64 >= u64::from(p.words()));
    }
}
