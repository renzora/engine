// What the fluid solver binds beside the emitter's own group 0: shared by the
// fixed solver kernels (fluid.wgsl) and the generated `fluid_apply`.
//
// Particles are worked on in cell order, not slot order: a neighbour search
// reads runs of `fpos`, sixteen bytes a particle, where the pool would cost a
// scattered 96-byte read each.

struct FluidParams {
    // x smoothing radius h, y h * h, z 1 / h, w rest spacing
    scale: vec4<f32>,
    // x density factor, y gradient factor, z constraint softness, w longest move per pass
    kernel: vec4<f32>,
    // x viscosity, y surface tension, z speed a correction may always add,
    // w speed under which it counts as still
    tune: vec4<f32>,
    // x cells, y z w bits per axis
    grid: vec4<u32>,
};

@group(1) @binding(0) var<uniform> fluid: FluidParams;
// Per cell: where its particles start, once the prefix sum has run. Then the
// number of particles in the grid, then the prefix sum's upper levels.
@group(1) @binding(1) var<storage, read_write> cells: array<atomic<u32>>;
// Per slot its cell, then per sorted index its slot.
@group(1) @binding(2) var<storage, read_write> links: array<u32>;
// By sorted index, `capacity` each: the position being solved (w its
// constraint multiplier), the next pass's position (w the walls' density
// between passes), the position before (w the room round it in the level).
@group(1) @binding(3) var<storage, read_write> fpos: array<vec4<f32>>;
// By sorted index: the corrected velocity.
@group(1) @binding(4) var<storage, read_write> fvel: array<vec4<f32>>;

fn fluid_count() -> u32 {
    return atomicLoad(&cells[fluid.grid.x]);
}
