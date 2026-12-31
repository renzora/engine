// The level's shadow on a gas, for gpu/gas_sun.rs: whether the sun reaches each
// cell of its light volume, asked of Solari's traced scene.

import bevy_solari::scene::bindings::{trace_ray, RAY_T_MIN, RAY_T_MAX};
import super::gas_march::Gas;

enable wgpu_ray_query;

@group(1) @binding(0) var<uniform> gas: Gas;
// As `light` in gpu/gas.wgsl leaves it: x the sun's light that gets through the
// smoke, w 0 in clear air.
@group(1) @binding(1) var light: texture_storage_3d<rgba16float, read_write>;

@compute @workgroup_size(4, 4, 4)
fn shade(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id >= textureDimensions(light)) {
        return;
    }
    let lit = textureLoad(light, id);
    if lit.w == 0.0 || lit.x <= 0.0 {
        return;
    }
    // A cell of light is two of air each way.
    let place = gas.origin.xyz + (vec3<f32>(id) + 0.5) * 2.0 * gas.origin.w;
    let at = (gas.world_from_box * vec4<f32>(place, 1.0)).xyz;
    let to_sun = normalize((gas.world_from_box * vec4<f32>(gas.to_sun.xyz, 0.0)).xyz);
    let hit = trace_ray(at, to_sun, RAY_T_MIN, RAY_T_MAX, RAY_FLAG_TERMINATE_ON_FIRST_HIT);
    if hit.kind != RAY_QUERY_INTERSECTION_NONE {
        textureStore(light, id, vec4<f32>(0.0, lit.yzw));
    }
}
