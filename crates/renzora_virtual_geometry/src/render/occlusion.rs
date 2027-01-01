//! Occlusion culling: not drawing the clusters something nearer hides.
//!
//! The frustum alone keeps every building on the far side of the one in front
//! of the camera. What hides them is only known once the frame's depth is, and
//! the depth is only known once things are drawn, so a view is culled twice:
//!
//! 1. Each cluster is tested against **last frame's** depth, from where the
//!    camera and the cluster were then. Those that were in the open are drawn;
//!    the others are put on a list ([`Occlusion::retest`]).
//! 2. The depth just drawn is reduced to a pyramid of farthest depths
//!    ([`Pyramid`], `pyramid.wesl`).
//! 3. The list is tested again, against that pyramid and from where everything
//!    is now, and what is not hidden after all is drawn on top.
//!
//! The first test is only a guess, and a wrong one costs time, never a hole:
//! whatever it leaves out is tested again against what this very frame drew. So
//! a camera cut, a door opening or a wall falling shows no gap, not even for a
//! frame.
//!
//! The pyramid is not rebuilt after the second draw. What that added is missing
//! from it when the next frame reads it, which hides a little less for one
//! frame, and the clusters it added are drawn by the first draw from then on.
//!
//! Only virtual geometry hides and is hidden here. Ordinary meshes are drawn
//! afterwards against the same depth buffer, as before.

use bevy::prelude::*;
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderDevice, RenderQueue};

/// The words before the list in [`Occlusion::retest`]: an indirect dispatch,
/// then how many clusters are on it. Matches `VgRetest` in `cull.wesl`.
const RETEST_HEADER: [u32; 4] = [0, 1, 1, 0];

/// `CullParams::flags`: test clusters against the pyramid.
pub(crate) const OCCLUSION: u32 = 1;
/// `CullParams::flags`: count what is drawn (`counts.rs`).
pub(crate) const COUNT: u32 = 2;

/// Set `RENZORA_VG_OCCLUSION=0` to draw hidden clusters too, to compare.
pub(crate) fn switched_off() -> bool {
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OFF.get_or_init(|| std::env::var("RENZORA_VG_OCCLUSION").is_ok_and(|v| v == "0"))
}

/// Whether the device can start an indirect draw partway into the visible
/// list, which is how the second draw skips what the first one drew.
pub(crate) fn supported(device: &RenderDevice) -> bool {
    device.features().contains(WgpuFeatures::INDIRECT_FIRST_INSTANCE)
}

/// Where a view was when its pyramid was drawn.
#[derive(Clone, Copy)]
pub(crate) struct SeenFrom {
    pub view_from_world: Mat4,
    pub clip_from_view: Mat4,
    /// Offset and size of the view, in pixels.
    pub viewport: Vec4,
}

/// The farthest depth under each texel, at every scale. See `pyramid.wesl`.
pub(crate) struct Pyramid {
    /// One past the last pixel the view draws, which is what it covers.
    drawn: UVec2,
    pub sampled: TextureView,
    /// Each level to write, and how large it is.
    pub levels: Vec<(TextureView, UVec2)>,
    /// How each level after the first is made from the one before it. Built
    /// once, by `view::prepare_bind_groups`.
    pub steps: Vec<BindGroup>,
}

/// The size of a pyramid's first level.
fn first_level(drawn: UVec2) -> UVec2 {
    UVec2::new(
        drawn.x.div_ceil(2).max(1).next_power_of_two(),
        drawn.y.div_ceil(2).max(1).next_power_of_two(),
    )
}

impl Pyramid {
    fn new(device: &RenderDevice, drawn: UVec2) -> Self {
        let size = first_level(drawn);
        let count = size.max_element().ilog2() + 1;
        let texture = device.create_texture(&TextureDescriptor {
            label: Some("vg_depth_pyramid"),
            size: Extent3d {
                width: size.x,
                height: size.y,
                depth_or_array_layers: 1,
            },
            mip_level_count: count,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::R32Float,
            usage: TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let levels = (0..count)
            .map(|level| {
                let view = texture.create_view(&TextureViewDescriptor {
                    label: Some("vg_depth_pyramid_level"),
                    base_mip_level: level,
                    mip_level_count: Some(1),
                    ..default()
                });
                (view, (size >> level).max(UVec2::ONE))
            })
            .collect();
        Self {
            drawn,
            sampled: texture.create_view(&TextureViewDescriptor::default()),
            levels,
            steps: Vec::new(),
        }
    }
}

/// What occlusion culling keeps for a view from frame to frame.
pub(crate) struct Occlusion {
    pub pyramid: Pyramid,
    /// [`RETEST_HEADER`], then the clusters the first test hid.
    pub retest: Buffer,
    /// How many clusters `retest` holds.
    room: u32,
    /// The second draw's version of `VgView::draws`.
    pub draws: Buffer,
    seen_from: Option<SeenFrom>,
}

impl Occlusion {
    /// This frame's, in the last frame's buffers where they fit, and where the
    /// view was when the pyramid in it was drawn: `None` when it holds nothing
    /// yet.
    pub fn prepare(
        kept: Option<Self>,
        now: SeenFrom,
        clusters: u32,
        empty_draws: &[u32; 8],
        device: &RenderDevice,
        queue: &RenderQueue,
    ) -> (Self, Option<SeenFrom>) {
        let drawn = (now.viewport.xy() + now.viewport.zw()).as_uvec2().max(UVec2::ONE);
        let mut this = kept.unwrap_or_else(|| Self {
            pyramid: Pyramid::new(device, drawn),
            retest: retest_buffer(device, clusters),
            room: clusters,
            draws: device.create_buffer(&BufferDescriptor {
                label: Some("vg_late_draws"),
                size: 32,
                usage: BufferUsages::STORAGE | BufferUsages::INDIRECT | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            seen_from: None,
        });
        if this.pyramid.drawn != drawn {
            this.pyramid = Pyramid::new(device, drawn);
            this.seen_from = None;
        }
        if this.room < clusters {
            this.retest = retest_buffer(device, clusters);
            this.room = clusters;
        }
        queue.write_buffer(&this.retest, 0, bytemuck::cast_slice(&RETEST_HEADER));
        queue.write_buffer(&this.draws, 0, bytemuck::cast_slice(empty_draws));
        let before = this.seen_from.replace(now);
        (this, before)
    }
}

fn retest_buffer(device: &RenderDevice, clusters: u32) -> Buffer {
    device.create_buffer(&BufferDescriptor {
        label: Some("vg_retest"),
        size: 16 + u64::from(clusters) * 8,
        usage: BufferUsages::STORAGE | BufferUsages::INDIRECT | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// The second draw starts where the first one stopped: copy each draw's count
/// into its counterpart's first instance.
pub(crate) fn continue_draws(encoder: &mut CommandEncoder, from: &Buffer, to: &Buffer, draws: u32) {
    for i in 0..u64::from(draws) {
        encoder.copy_buffer_to_buffer(from, i * 16 + 4, to, i * 16 + 12, 4);
    }
}

/// Reduce the depth just drawn. After the first draw, which it reads.
pub(crate) fn reduce(
    encoder: &mut CommandEncoder,
    pyramid: &Pyramid,
    from_depth: &BindGroup,
    first: &ComputePipeline,
    next: &ComputePipeline,
) {
    let mut pass = encoder.begin_compute_pass(&ComputePassDescriptor {
        label: Some("vg_depth_pyramid"),
        timestamp_writes: None,
    });
    let groups = std::iter::once(from_depth).chain(&pyramid.steps);
    for (i, (group, (_, size))) in groups.zip(&pyramid.levels).enumerate() {
        pass.set_pipeline(if i == 0 { first } else { next });
        pass.set_bind_group(0, group, &[]);
        pass.dispatch_workgroups(size.x.div_ceil(8), size.y.div_ceil(8), 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every pixel must lie under a texel of every level, or what is drawn
    /// there would be missing from the depth something else is tested against.
    #[test]
    fn the_pyramid_covers_every_pixel_at_every_level() {
        for drawn in [
            UVec2::new(1, 1),
            UVec2::new(1114, 626),
            UVec2::new(1920, 1080),
            UVec2::new(5120, 1440),
            UVec2::new(257, 3),
        ] {
            let size = first_level(drawn);
            for level in 0..=size.max_element().ilog2() {
                let texels = (size >> level).max(UVec2::ONE);
                let last = (drawn - 1) >> (level + 1);
                assert!(last.x < texels.x && last.y < texels.y, "{drawn} level {level}: {last} of {texels}");
            }
        }
    }
}
