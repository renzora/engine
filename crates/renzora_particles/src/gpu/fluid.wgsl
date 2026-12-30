// The fluid solver's fixed kernels, after `library.wgsl` and
// `fluid_bindings.wgsl`. They run after the emitter's own `update`, which has
// aged, moved and collided every particle as if it were alone.
//
// In order, per substep:
//   fluid_clear .. fluid_scatter   sort the live particles into grid cells
//   fluid_apply (generated)        find the walls near each particle
//   fluid_density, fluid_shift, fluid_apply, repeated
//                                  measure crowding, move apart, collide
//   fluid_settle                   turn the correction into velocity
//   fluid_smooth                   viscosity and surface tension, write back

const NO_CELL: u32 = 0xFFFFFFFFu;
// The most particles read from one cell. A settled cell holds about eight, but
// an emitter that births its whole pool at one point puts all of it in one
// cell, and reading every pair would hang the GPU.
const CELL_WINDOW: u32 = 32u;
// Seconds until a particle takes the solver's corrections in full as speed.
const NEW_FOR: f32 = 0.1;
// The viscosity of liquid that is all but still.
const STILL_VISCOSITY: f32 = 0.5;
// The share of its speed slow liquid loses in a second, as a rate.
const STILL_DRAG: f32 = 1.0;

fn cell_of(p: vec3<f32>) -> vec3<i32> {
    return vec3<i32>(floor(p * fluid.scale.z));
}

// The grid has no edges: it repeats. Two particles that share a cell from
// different repeats are further apart than h, so the distance test drops them.
fn cell_index(c: vec3<i32>) -> u32 {
    let mask = (vec3<u32>(1u) << fluid.grid.yzw) - vec3<u32>(1u);
    let w = bitcast<vec3<u32>>(c) & mask;
    return w.x | (w.y << fluid.grid.y) | (w.z << (fluid.grid.y + fluid.grid.z));
}

fn level1_base() -> u32 {
    return fluid.grid.x + 1u;
}

fn level1_len() -> u32 {
    return fluid.grid.x / 64u;
}

fn level2_base() -> u32 {
    return level1_base() + level1_len();
}

fn level2_len() -> u32 {
    return (level1_len() + 63u) / 64u;
}

@compute @workgroup_size(64)
fn fluid_clear(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x < fluid.grid.x {
        atomicStore(&cells[gid.x], 0u);
    }
}

@compute @workgroup_size(64)
fn fluid_bin(@builtin(global_invocation_id) gid: vec3<u32>) {
    let slot = gid.x;
    if slot >= step.counts.z {
        return;
    }
    let at = particles[slot].position;
    if particles[slot].lifetime < 0.0 || !finite3(at) {
        links[slot] = NO_CELL;
        return;
    }
    let c = cell_index(cell_of(at));
    links[slot] = c;
    atomicAdd(&cells[c], 1u);
}

// The prefix sum, one thread per block of 64: sums up two levels, a scan of
// the last one, and back down.
@compute @workgroup_size(64)
fn fluid_sum1(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x >= level1_len() {
        return;
    }
    var sum = 0u;
    for (var k = 0u; k < 64u; k = k + 1u) {
        sum = sum + atomicLoad(&cells[gid.x * 64u + k]);
    }
    atomicStore(&cells[level1_base() + gid.x], sum);
}

@compute @workgroup_size(64)
fn fluid_sum2(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x >= level2_len() {
        return;
    }
    let end = min(gid.x * 64u + 64u, level1_len());
    var sum = 0u;
    for (var k = gid.x * 64u; k < end; k = k + 1u) {
        sum = sum + atomicLoad(&cells[level1_base() + k]);
    }
    atomicStore(&cells[level2_base() + gid.x], sum);
}

@compute @workgroup_size(1)
fn fluid_top() {
    var run = 0u;
    for (var k = 0u; k < level2_len(); k = k + 1u) {
        let here = atomicLoad(&cells[level2_base() + k]);
        atomicStore(&cells[level2_base() + k], run);
        run = run + here;
    }
    atomicStore(&cells[fluid.grid.x], run);
}

@compute @workgroup_size(64)
fn fluid_spread1(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x >= level2_len() {
        return;
    }
    let end = min(gid.x * 64u + 64u, level1_len());
    var run = atomicLoad(&cells[level2_base() + gid.x]);
    for (var k = gid.x * 64u; k < end; k = k + 1u) {
        let here = atomicLoad(&cells[level1_base() + k]);
        atomicStore(&cells[level1_base() + k], run);
        run = run + here;
    }
}

// Leaves each cell its end, not its start: the scatter counts back from it, and
// what is left when every particle has been placed is the start.
@compute @workgroup_size(64)
fn fluid_spread0(@builtin(global_invocation_id) gid: vec3<u32>) {
    if gid.x >= level1_len() {
        return;
    }
    var run = atomicLoad(&cells[level1_base() + gid.x]);
    for (var k = 0u; k < 64u; k = k + 1u) {
        let c = gid.x * 64u + k;
        run = run + atomicLoad(&cells[c]);
        atomicStore(&cells[c], run);
    }
}

@compute @workgroup_size(64)
fn fluid_scatter(@builtin(global_invocation_id) gid: vec3<u32>) {
    let slot = gid.x;
    let capacity = step.counts.z;
    if slot >= capacity {
        return;
    }
    let c = links[slot];
    if c == NO_CELL {
        return;
    }
    let i = atomicSub(&cells[c], 1u) - 1u;
    let at = vec4<f32>(particles[slot].position, 0.0);
    links[capacity + i] = slot;
    fpos[i] = at;
    // Where `fluid_apply` reads: it runs once before the first density pass, to
    // find the walls near each particle.
    fpos[capacity + i] = at;
    fpos[2u * capacity + i] = at;
}

fn density_kernel(r2: f32) -> f32 {
    let q = fluid.scale.y - r2;
    return fluid.kernel.x * q * q * q;
}

// The density's gradient at `d` from a neighbour. Two particles in one place
// have no direction to part in, so each takes one of its own.
fn gradient_kernel(d: vec3<f32>, r2: f32, i: u32) -> vec3<f32> {
    let r = sqrt(r2);
    var away: vec3<f32>;
    if r > fluid.scale.x * 1e-4 {
        away = d / r;
    } else {
        away = unit_sphere(unit_float(pcg(i)), unit_float(pcg(i ^ 0x9E3779B9u)));
    }
    let q = fluid.scale.x - r;
    return away * (fluid.kernel.y * q * q);
}

// The run of sorted indices to read from the cell `offset` (0 to 26) away.
fn neighbour_run(home: vec3<i32>, offset: u32) -> vec2<u32> {
    let by = vec3<i32>(vec3<u32>(offset % 3u, (offset / 3u) % 3u, offset / 9u)) - vec3<i32>(1);
    let c = cell_index(home + by);
    let start = atomicLoad(&cells[c]);
    return vec2<u32>(start, min(atomicLoad(&cells[c + 1u]), start + CELL_WINDOW));
}

@compute @workgroup_size(64)
fn fluid_density(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if i >= fluid_count() {
        return;
    }
    let x = fpos[i].xyz;
    let home = cell_of(fpos[2u * step.counts.z + i].xyz);
    // The walls' part, which `fluid_apply` left (fluid_walls.wgsl).
    var density = density_kernel(0.0) + fpos[step.counts.z + i].w;
    var own = vec3<f32>(0.0);
    var squares = 0.0;
    for (var o = 0u; o < 27u; o = o + 1u) {
        let run = neighbour_run(home, o);
        for (var j = run.x; j < run.y; j = j + 1u) {
            let d = x - fpos[j].xyz;
            let r2 = dot(d, d);
            if j == i || r2 >= fluid.scale.y {
                continue;
            }
            density = density + density_kernel(r2);
            let g = gradient_kernel(d, r2, i);
            own = own + g;
            squares = squares + dot(g, g);
        }
    }
    // Only crowding is corrected. Pulling a sparse particle in as well would
    // clump every spray; surface tension does that job gently.
    let crowding = max(density - 1.0, 0.0);
    fpos[i].w = -crowding / (squares + dot(own, own) + fluid.kernel.z);
}

@compute @workgroup_size(64)
fn fluid_shift(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if i >= fluid_count() {
        return;
    }
    let here = fpos[i];
    let capacity = step.counts.z;
    let home = cell_of(fpos[2u * capacity + i].xyz);
    var move_by = vec3<f32>(0.0);
    for (var o = 0u; o < 27u; o = o + 1u) {
        let run = neighbour_run(home, o);
        for (var j = run.x; j < run.y; j = j + 1u) {
            let there = fpos[j];
            let d = here.xyz - there.xyz;
            let r2 = dot(d, d);
            if j == i || r2 >= fluid.scale.y {
                continue;
            }
            move_by = move_by + gradient_kernel(d, r2, i) * (here.w + there.w);
        }
    }
    move_by = san3(move_by);
    let far = length(move_by);
    if far > fluid.kernel.w {
        move_by = move_by * (fluid.kernel.w / far);
    }
    fpos[capacity + i] = vec4<f32>(here.xyz + move_by, 0.0);
}

// The correction as velocity, capped: a crowd born on top of itself would
// otherwise leave at whatever speed parting it in one step takes. The cap
// grows with the particle's own speed, so a fast stream can still be stopped
// by the pool it lands in.
@compute @workgroup_size(64)
fn fluid_settle(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if i >= fluid_count() {
        return;
    }
    let capacity = step.counts.z;
    let slot = links[capacity + i];
    let v = san3(particles[slot].velocity);
    var push = san3((fpos[i].xyz - fpos[2u * capacity + i].xyz) / max(step.time.x, 1e-6));
    // Births land at random points, some on top of each other, and parting
    // those is no motion of the liquid's: taken as speed it threw a twelfth of
    // a jet clear of it as spray. So the new are moved apart at once but take
    // up speed from it over their first moments.
    push = push * clamp(particles[slot].age / NEW_FOR, 0.0, 1.0);
    let speed = length(push);
    let cap = length(v) + fluid.tune.z;
    if speed > cap {
        push = push * (cap / speed);
    }
    fvel[i] = vec4<f32>(v + push, 0.0);
}

@compute @workgroup_size(64)
fn fluid_smooth(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if i >= fluid_count() {
        return;
    }
    let capacity = step.counts.z;
    let x = fpos[i].xyz;
    let v = fvel[i].xyz;
    let home = cell_of(fpos[2u * capacity + i].xyz);
    var drift = vec3<f32>(0.0);
    var pull = vec3<f32>(0.0);
    for (var o = 0u; o < 27u; o = o + 1u) {
        let run = neighbour_run(home, o);
        for (var j = run.x; j < run.y; j = j + 1u) {
            let d = fpos[j].xyz - x;
            let r2 = dot(d, d);
            if j == i || r2 >= fluid.scale.y {
                continue;
            }
            let w = density_kernel(r2);
            drift = drift + (fvel[j].xyz - v) * w;
            pull = pull + d * w;
        }
    }
    // The viscosity setting is per 60th of a second, whatever the substep.
    let dt = step.time.x;
    // What moves slower than the solver's own unrest, which never dies down by
    // itself, is held closer to its neighbours, so a pool comes to rest. A wave
    // carries its neighbours along and is not slowed by this.
    let still = 1.0 - smoothstep(0.5, 1.0, length(v) / fluid.tune.w);
    let thick = max(fluid.tune.x, STILL_VISCOSITY * still);
    let share = 1.0 - pow(max(1.0 - thick, 1e-4), dt * 60.0);
    // A pool that drifts or sways as a whole has no neighbour to be slowed by,
    // and nothing else here takes its last motion away: walls are slippery.
    let slow = 1.0 - smoothstep(1.0, 4.0, length(v) / fluid.tune.w);
    let rest = v * exp(-STILL_DRAG * slow * dt);
    let next = rest + drift * share + pull * (fluid.scale.z * fluid.tune.y * dt);
    let slot = links[capacity + i];
    particles[slot].velocity = san3(next);
    particles[slot].position = x;
}
