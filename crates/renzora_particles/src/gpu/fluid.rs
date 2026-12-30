//! The fluid solver's render-world half: its pipelines, one emitter's solver
//! buffers, and the dispatches a substep takes. `super::render` calls in here
//! after an emitter's `update`; what the kernels do is in `fluid.wgsl`.
//!
//! The buffers are the render world's own rather than assets: nothing draws
//! from them or reads them back, and every step fills them afresh, so a reset
//! has nothing to clear.

use std::num::NonZeroU64;
use std::sync::Arc;

use bevy::prelude::*;
use bevy::render::render_resource::binding_types::{storage_buffer_sized, uniform_buffer};
use bevy::render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BufferDescriptor, BufferInitDescriptor, BufferUsages,
    CachedComputePipelineId, ComputePass, ComputePipeline, PipelineCache, ShaderStages, UniformBuffer,
};
use bevy::render::renderer::{RenderDevice, RenderQueue};

use super::level::Level;
use super::render::{groups, queue};
use crate::fluid::{cell_words, table_size, Fluid, GpuFluidParams};

/// The fixed solver kernels' shader, made in the main world.
#[derive(Resource, Clone)]
pub struct GpuFluidShader(pub Handle<Shader>);

/// Kernels that sort the particles into cells, in order. Each runs once a
/// substep.
const GRID: [&str; 8] =
    ["fluid_clear", "fluid_bin", "fluid_sum1", "fluid_sum2", "fluid_top", "fluid_spread1", "fluid_spread0", "fluid_scatter"];

pub(super) struct FluidPipelines {
    grid: [CachedComputePipelineId; GRID.len()],
    density: CachedComputePipelineId,
    shift: CachedComputePipelineId,
    settle: CachedComputePipelineId,
    smooth: CachedComputePipelineId,
}

/// [`FluidPipelines`], compiled.
pub(super) struct ReadyPipelines<'a> {
    grid: Vec<&'a ComputePipeline>,
    density: &'a ComputePipeline,
    shift: &'a ComputePipeline,
    settle: &'a ComputePipeline,
    smooth: &'a ComputePipeline,
}

impl FluidPipelines {
    pub fn new(cache: &PipelineCache, group0: &BindGroupLayoutDescriptor, shader: &Handle<Shader>) -> Self {
        let make = |entry| queue(cache, entry, vec![group0.clone(), layout()], shader, entry);
        Self {
            grid: GRID.map(make),
            density: make("fluid_density"),
            shift: make("fluid_shift"),
            settle: make("fluid_settle"),
            smooth: make("fluid_smooth"),
        }
    }

    pub fn ready<'a>(&self, cache: &'a PipelineCache) -> Option<ReadyPipelines<'a>> {
        Some(ReadyPipelines {
            grid: self.grid.iter().map(|id| cache.get_compute_pipeline(*id)).collect::<Option<_>>()?,
            density: cache.get_compute_pipeline(self.density)?,
            shift: cache.get_compute_pipeline(self.shift)?,
            settle: cache.get_compute_pipeline(self.settle)?,
            smooth: cache.get_compute_pipeline(self.smooth)?,
        })
    }
}

/// Group 1 of every solver kernel, the generated `fluid_apply` included.
pub(super) fn layout() -> BindGroupLayoutDescriptor {
    let (word, vec4) = (NonZeroU64::new(4), NonZeroU64::new(16));
    BindGroupLayoutDescriptor::new(
        "renzora_particles:fluid:group1",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
                uniform_buffer::<GpuFluidParams>(false),
                storage_buffer_sized(false, word),
                storage_buffer_sized(false, word),
                storage_buffer_sized(false, vec4),
                storage_buffer_sized(false, vec4),
            ),
        ),
    )
}

/// One emitter's solver, ready to dispatch.
#[derive(Clone)]
pub(super) struct FluidSolver {
    group1: BindGroup,
    /// Group 2 of `update` and `fluid_apply`, for a fluid that collides with
    /// the level, and the level it was made from.
    level: Option<(Arc<Vec<u32>>, BindGroup)>,
    capacity: u32,
    table: u32,
    iterations: u32,
}

impl FluidSolver {
    /// Bind `level` from here on, uploading it if it is not the one bound.
    pub fn set_level(&mut self, device: &RenderDevice, cache: &PipelineCache, level: &Level) {
        let Level::Ready(words) = level else { return };
        if self.level.as_ref().is_some_and(|(bound, _)| Arc::ptr_eq(bound, words)) {
            return;
        }
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let buffer = device.create_buffer_with_data(&BufferInitDescriptor {
            label: Some("renzora_particles:fluid:level"),
            contents: &bytes,
            usage: BufferUsages::STORAGE,
        });
        let group = device.create_bind_group(
            "renzora_particles:fluid:level",
            &cache.get_bind_group_layout(&super::level::layout()),
            &BindGroupEntries::single(buffer.as_entire_binding()),
        );
        self.level = Some((words.clone(), group));
    }

    /// Bind what `update` reads beyond the emitter's own group: the level.
    pub fn bind_level<'a>(&'a self, pass: &mut ComputePass<'a>) {
        if let Some((_, group)) = &self.level {
            pass.set_bind_group(1, &self.group1, &[]);
            pass.set_bind_group(2, group, &[]);
        }
    }

    /// Allocate the solver of a pool of `capacity`. The bind group keeps the
    /// buffers alive.
    pub fn new(device: &RenderDevice, render_queue: &RenderQueue, cache: &PipelineCache, fluid: &Fluid, capacity: u32) -> Option<Self> {
        let table = table_size(capacity);
        let slots = u64::from(capacity.max(1));
        let storage = |label, size| {
            device.create_buffer(&BufferDescriptor {
                label: Some(label),
                size,
                usage: BufferUsages::STORAGE,
                mapped_at_creation: false,
            })
        };
        let cells = storage("renzora_particles:fluid:cells", u64::from(cell_words(table)) * 4);
        let links = storage("renzora_particles:fluid:links", slots * 2 * 4);
        let fpos = storage("renzora_particles:fluid:positions", slots * 3 * 16);
        let fvel = storage("renzora_particles:fluid:velocities", slots * 16);
        let mut params = UniformBuffer::from(GpuFluidParams::new(fluid, capacity));
        params.write_buffer(device, render_queue);
        let group1 = device.create_bind_group(
            "renzora_particles:fluid:group1",
            &cache.get_bind_group_layout(&layout()),
            &BindGroupEntries::sequential((
                params.binding()?,
                cells.as_entire_binding(),
                links.as_entire_binding(),
                fpos.as_entire_binding(),
                fvel.as_entire_binding(),
            )),
        );
        Some(Self { group1, level: None, capacity, table, iterations: fluid.sanitized().iterations })
    }

    /// One substep. The caller has bound the emitter's group 0 at this step's
    /// record, and runs its `update` first.
    pub fn encode<'a>(&'a self, pass: &mut ComputePass<'a>, p: &ReadyPipelines<'a>, apply: &'a ComputePipeline) {
        let pool = groups(self.capacity);
        let blocks = groups(self.table / 64);
        let sizes = [groups(self.table), pool, blocks, 1, 1, 1, blocks, pool];
        pass.set_bind_group(1, &self.group1, &[]);
        for (pipeline, size) in p.grid.iter().zip(sizes) {
            pass.set_pipeline(pipeline);
            pass.dispatch_workgroups(size, 1, 1);
        }
        pass.set_pipeline(apply);
        pass.dispatch_workgroups(pool, 1, 1);
        for _ in 0..self.iterations {
            for pipeline in [p.density, p.shift, apply] {
                pass.set_pipeline(pipeline);
                pass.dispatch_workgroups(pool, 1, 1);
            }
        }
        for pipeline in [p.settle, p.smooth] {
            pass.set_pipeline(pipeline);
            pass.dispatch_workgroups(pool, 1, 1);
        }
    }
}
