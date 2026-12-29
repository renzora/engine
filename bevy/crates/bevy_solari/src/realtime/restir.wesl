//! https://intro-to-restir.cwyman.org/presentations/2023ReSTIR_Course_Notes.pdf

import bevy_core_pipeline::tonemapping::tonemapping_luminance as luminance;
import bevy_pbr::render::utils::{rand_f, rand_u, sample_disk};
import bevy_render::utils::octahedral_decode;
import package::scene::brdf::{brdf_pdf, evaluate_diffuse_brdf, evaluate_specular_brdf, F_AB};
import package::realtime::gbuffer_utils::{gpixel_resolve, permute_pixel, pixel_dissimilar};
import package::realtime::initial_path::{generate_initial_path, nee_probability};
import package::realtime::bindings::{depth_buffer, empty_reservoir, gbuffer, lighting_scaled, lighting_view_pixel, load_motion_vector, noisy_diffuse, noisy_specular, previous_depth_buffer, previous_gbuffer, previous_lighting_view_pixel, previous_view, reservoirs_a, reservoirs_b, Reservoir, constants, view, view_output};
import package::realtime::lighting_grid::view_to_lighting_position;
import package::realtime::denoise_input::write_noisy_signal;
import package::realtime::debug_layout::{flush_ray_counts, SLOT_RAYS_INITIAL, SLOT_RAYS_REUSE};
import package::scene::sampling::{area_to_solid_angle_pdf, balance_heuristic, calculate_resolved_light_contribution, isinf, isnan, local_light_count, NULL_LIGHT_ID, power_heuristic, resolve_light_sample, ResolvedLightSample, trace_visibility, trace_visibility_previous_frame};
import package::scene::bindings::{light_sources, LIGHT_NOT_PRESENT_THIS_FRAME, previous_frame_light_id_translations, RAY_T_MIN, ResolvedMaterial};
import package::realtime::world_cache_query::{query_world_cache, WORLD_CACHE_CELL_LIFETIME};

enable wgpu_ray_query;

const SPATIAL_REUSE_RADIUS_PIXELS = 30.0;

// RENZORA PATCH: both passes run over the lighting grid (`lighting_grid.wesl`),
// not the view: `global_id` is a lighting cell, reservoirs are indexed by cell,
// and the surface a cell shades is the view pixel `lighting_view_pixel` picks
// for it this frame. At full scale the two are the same pixel.

@compute @workgroup_size(8, 8, 1)
fn initial(@builtin(workgroup_id) workgroup_id: vec3<u32>, @builtin(global_invocation_id) global_id: vec3<u32>) {
    if any(global_id.xy >= constants.lighting_size) { return; }

    let pixel_index = global_id.x + global_id.y * constants.lighting_size.x;
    var rng = pixel_index + constants.frame_rng;

    let view_pixel = lighting_view_pixel(global_id.xy);
    let depth = textureLoad(depth_buffer, view_pixel, 0);
    if depth == 0.0 {
        reservoirs_b[pixel_index] = empty_reservoir();
        return;
    }
    let surface = gpixel_resolve(textureLoad(gbuffer, view_pixel, 0), depth, view_pixel, view.main_pass_viewport.zw, view.world_from_clip, view.world_position);

    let initial = generate_initial_path(surface.world_position, surface.world_normal, surface.material, workgroup_id.xy, global_id.xy, &rng);
    // RENZORA PATCH: both parts parked in the denoiser's input, by cell, until
    // `spatial_and_shade` writes the final split signal over them. Upstream
    // parked the total in the view's own colour, which on a coarse grid would
    // write cells over the view's pixels, sky included.
    textureStore(noisy_diffuse, global_id.xy, vec4(initial.radiance, 0.0));
    textureStore(noisy_specular, global_id.xy, vec4(initial.radiance_specular, 0.0));
    reservoirs_b[pixel_index] = storable_reservoir(initial.reservoir);

    // RENZORA PATCH: the diagnostics' ray counts.
    flush_ray_counts(SLOT_RAYS_INITIAL, pixel_index);
}

@compute @workgroup_size(8, 8, 1)
fn temporal(@builtin(global_invocation_id) global_id: vec3<u32>) {
    if any(global_id.xy >= constants.lighting_size) { return; }

    let pixel_index = global_id.x + global_id.y * constants.lighting_size.x;
    var rng = pixel_index + constants.frame_rng + 0xBB67AE85u;

    let view_pixel = lighting_view_pixel(global_id.xy);
    let depth = textureLoad(depth_buffer, view_pixel, 0);
    if depth == 0.0 { return; }
    let surface = gpixel_resolve(textureLoad(gbuffer, view_pixel, 0), depth, view_pixel, view.main_pass_viewport.zw, view.world_from_clip, view.world_position);

    let initial_reservoir = reservoirs_b[pixel_index];

    let previous_camera_homogeneous = previous_view.world_from_clip * (previous_view.clip_from_view * vec4(0.0, 0.0, 0.0, 1.0));
    let previous_camera_world_position = previous_camera_homogeneous.xyz / previous_camera_homogeneous.w;
    let temporal = load_temporal_reservoir(global_id.xy, view_pixel, depth, surface.world_position, surface.world_normal, previous_camera_world_position);
    let merge_result = merge_reservoirs(initial_reservoir, surface.world_position, surface.world_normal, surface.material,
        temporal.reservoir, temporal.world_position, temporal.world_normal, temporal.material, previous_camera_world_position, &rng);

    reservoirs_b[pixel_index] = storable_reservoir(merge_result.merged_reservoir);

    // RENZORA PATCH: the diagnostics' ray counts. Counted with the initial
    // pass's, which this was part of until upstream split temporal reuse off.
    flush_ray_counts(SLOT_RAYS_INITIAL, pixel_index);
}

@compute @workgroup_size(8, 8, 1)
fn spatial_and_shade(@builtin(global_invocation_id) global_id: vec3<u32>) {
    if any(global_id.xy >= constants.lighting_size) { return; }

    let pixel_index = global_id.x + global_id.y * constants.lighting_size.x;
    var rng = pixel_index + constants.frame_rng + 0x6A09E667u;

    let view_pixel = lighting_view_pixel(global_id.xy);
    let depth = textureLoad(depth_buffer, view_pixel, 0);
    if depth == 0.0 {
        reservoirs_a[pixel_index] = empty_reservoir();
        return;
    }
    let surface = gpixel_resolve(textureLoad(gbuffer, view_pixel, 0), depth, view_pixel, view.main_pass_viewport.zw, view.world_from_clip, view.world_position);

    let input_reservoir = reservoirs_b[pixel_index];
    let spatial = load_spatial_reservoir(global_id.xy, depth, surface.world_position, surface.world_normal, &rng);
    let merge_result = merge_reservoirs(input_reservoir, surface.world_position, surface.world_normal, surface.material,
        spatial.reservoir, spatial.world_position, spatial.world_normal, spatial.material, view.world_position, &rng);

    reservoirs_a[pixel_index] = storable_reservoir(merge_result.merged_reservoir);

    let reservoir_weight = merge_result.merged_reservoir.unbiased_contribution_weight;
    var pixel_color = merge_result.selected_sample_brdf_radiance * reservoir_weight;
    pixel_color += textureLoad(noisy_diffuse, global_id.xy).rgb;

    // RENZORA PATCH: the same estimate split into its two lobes, for the denoiser.
    let specular = merge_result.selected_sample_specular_radiance * reservoir_weight + textureLoad(noisy_specular, global_id.xy).rgb;
    write_noisy_signal(global_id.xy, pixel_color, specular, surface.material, surface.world_normal, surface.world_position);

    // RENZORA PATCH: the ray-count flush comes before the view colour, which a
    // coarse grid leaves to the denoiser's composite (it writes every view
    // pixel; a cell here would cover only one of its cell's).
    flush_ray_counts(SLOT_RAYS_REUSE, pixel_index);
    if lighting_scaled() { return; }

    pixel_color *= view.exposure;
    // RENZORA PATCH: a directly visible emissive surface is added after
    // exposure, not before, which is what `bevy_pbr` does for a material at its
    // default `emissive_exposure_weight` of 0 (and what its deferred lighting
    // does always, since the G-buffer carries no weight). Upstream scaled it by
    // exposure, so an emissive of 8 rendered about a thousand times dimmer under
    // Solari than under raster at a daylight exposure, too dim to bloom. Emissive
    // surfaces still light the scene through the path radiance above, exposed
    // like any other light.
    pixel_color += surface.material.emissive;
    textureStore(view_output, global_id.xy, vec4(pixel_color, 1.0));

    @if(VISUALIZE_WORLD_CACHE)
    textureStore(view_output, global_id.xy, vec4(query_world_cache(surface.world_position, surface.world_normal, view.world_position, WORLD_CACHE_CELL_LIFETIME, &rng) * view.exposure, 1.0));
}

/// RENZORA PATCH: `cell` is this frame's lighting cell and `view_pixel` the view
/// pixel it shades. Last frame's reservoir is looked up by cell, and its
/// surface read from the view pixel that cell shaded then.
fn load_temporal_reservoir(cell: vec2<u32>, view_pixel: vec2<u32>, depth: f32, world_position: vec3<f32>, world_normal: vec3<f32>, previous_camera_world_position: vec3<f32>) -> NeighborInfo {
    if bool(constants.reset) {
        return NeighborInfo(empty_reservoir(), vec3(0.0), vec3(0.0), empty_material());
    }

    let lighting_size = vec2<f32>(constants.lighting_size);
    let motion_vector = load_motion_vector(view_pixel);
    let previous_position = vec2<f32>(view_pixel) - (motion_vector * view.main_pass_viewport.zw);
    let temporal_pixel_id_float = round(view_to_lighting_position(previous_position, constants.previous_lighting_jitter, constants.lighting_size, view.main_pass_viewport.zw));

    // If reprojection lands off-screen, fall back to this pixel's own previous reservoir rather than
    // dropping history. The dissimilarity check below still validates the surface, and a same-pixel
    // guess that passes it beats restarting from a confidence-1 reservoir at the screen edge.
    var point_temporal_pixel_id = cell;
    if all(temporal_pixel_id_float >= vec2(0.0)) && all(temporal_pixel_id_float < lighting_size) {
        point_temporal_pixel_id = vec2<u32>(temporal_pixel_id_float);
    }

    var permute_rng = constants.frame_rng;
    let permuted_temporal_pixel_id = permute_pixel(point_temporal_pixel_id, rand_u(&permute_rng), lighting_size);

    // Check if the pixel features have changed heavily between the current and previous frame
    let temporal_view_pixel = previous_lighting_view_pixel(permuted_temporal_pixel_id);
    let temporal_depth = textureLoad(previous_depth_buffer, temporal_view_pixel, 0);
    let temporal_surface = gpixel_resolve(textureLoad(previous_gbuffer, temporal_view_pixel, 0), temporal_depth, temporal_view_pixel, view.main_pass_viewport.zw, previous_view.world_from_clip, previous_camera_world_position);
    if pixel_dissimilar(depth, world_position, temporal_surface.world_position, world_normal, temporal_surface.world_normal, view) {
        return NeighborInfo(empty_reservoir(), vec3(0.0), vec3(0.0), empty_material());
    }

    let temporal_pixel_index = permuted_temporal_pixel_id.x + permuted_temporal_pixel_id.y * constants.lighting_size.x;
    var temporal = NeighborInfo(reservoirs_a[temporal_pixel_index], temporal_surface.world_position, temporal_surface.world_normal, temporal_surface.material);

    // Check if the light selected in the previous frame no longer exists in the current frame (e.g. entity despawned)
    if temporal.reservoir.light_sample.light_id != NULL_LIGHT_ID {
        let previous_light_id = temporal.reservoir.light_sample.light_id >> 16u;
        let triangle_id = temporal.reservoir.light_sample.light_id & 0xFFFFu;
        let light_id = previous_frame_light_id_translations[previous_light_id];
        if light_id == LIGHT_NOT_PRESENT_THIS_FRAME {
            return NeighborInfo(empty_reservoir(), vec3(0.0), vec3(0.0), empty_material());
        }
        temporal.reservoir.light_sample.light_id = (light_id << 16u) | triangle_id;
    }

    temporal.reservoir.confidence_weight = min(temporal.reservoir.confidence_weight, constants.confidence_weight_cap);

    return temporal;
}

/// RENZORA PATCH: `pixel_id` is a lighting cell. Neighbours are cells, within
/// the same reach on screen as at full scale.
fn load_spatial_reservoir(pixel_id: vec2<u32>, depth: f32, world_position: vec3<f32>, world_normal: vec3<f32>, rng: ptr<function, u32>) -> NeighborInfo {
    let search_radius = SPATIAL_REUSE_RADIUS_PIXELS * f32(constants.lighting_size.x) / view.main_pass_viewport.z;
    for (var i = 0u; i < 5u; i++) {
        let spatial_pixel_id = get_neighbor_pixel_id(pixel_id, search_radius, rng);

        if all(spatial_pixel_id == pixel_id) {
            continue;
        }

        let spatial_view_pixel = lighting_view_pixel(spatial_pixel_id);
        let spatial_depth = textureLoad(depth_buffer, spatial_view_pixel, 0);
        let spatial_surface = gpixel_resolve(textureLoad(gbuffer, spatial_view_pixel, 0), spatial_depth, spatial_view_pixel, view.main_pass_viewport.zw, view.world_from_clip, view.world_position);
        if pixel_dissimilar(depth, world_position, spatial_surface.world_position, world_normal, spatial_surface.world_normal, view) {
            continue;
        }

        let spatial_pixel_index = spatial_pixel_id.x + spatial_pixel_id.y * constants.lighting_size.x;
        return NeighborInfo(reservoirs_b[spatial_pixel_index], spatial_surface.world_position, spatial_surface.world_normal, spatial_surface.material);
    }

    return NeighborInfo(empty_reservoir(), world_position, world_normal, empty_material());
}

fn get_neighbor_pixel_id(center_pixel_id: vec2<u32>, search_radius: f32, rng: ptr<function, u32>) -> vec2<u32> {
    var spatial_id = vec2<f32>(center_pixel_id) + sample_disk(search_radius, rng);
    spatial_id = clamp(spatial_id, vec2(0.0), vec2<f32>(constants.lighting_size) - 1.0);
    return vec2<u32>(spatial_id);
}

/// RENZORA PATCH: `reservoir` if every number in it is finite, else an empty one.
///
/// Reservoirs are reused by the same surface next frame and by its neighbours
/// this frame, so one NaN or infinity (dividing by a vanishingly small target
/// function is enough) was never forgotten: it spread from pixel to pixel, and
/// since the denoiser's input turns such values into 0, whole walls and floors
/// went black until Solari was reset. An empty reservoir only costs that pixel
/// its history.
fn storable_reservoir(reservoir: Reservoir) -> Reservoir {
    let sum = abs(reservoir.unbiased_contribution_weight)
        + abs(reservoir.confidence_weight)
        + dot(abs(reservoir.radiance), vec3(1.0))
        + dot(abs(reservoir.sample_point_world_position), vec3(1.0))
        + dot(abs(reservoir.sample_point_world_normal), vec2(1.0));
    if isnan(sum) || isinf(sum) { return empty_reservoir(); }
    return reservoir;
}

struct NeighborInfo {
    reservoir: Reservoir,
    world_position: vec3<f32>,
    world_normal: vec3<f32>,
    material: ResolvedMaterial,
}

fn empty_material() -> ResolvedMaterial {
    return ResolvedMaterial(vec3(0.0), vec3(0.0), 0.0, 0.0, 0.0, 0.0, false);
}

fn jacobian(
    new_world_position: vec3<f32>,
    original_world_position: vec3<f32>,
    sample_point_world_position: vec3<f32>,
    sample_point_world_normal: vec3<f32>,
) -> f32 {
    let r = new_world_position - sample_point_world_position;
    let q = original_world_position - sample_point_world_position;
    let rl = length(r);
    let ql = length(q);
    let phi_r = saturate(dot(r / rl, sample_point_world_normal));
    let phi_q = saturate(dot(q / ql, sample_point_world_normal));
    let jacobian = (phi_r * ql * ql) / (phi_q * rl * rl);
    return select(jacobian, 0.0, isinf(jacobian) || isnan(jacobian));
}

struct ReservoirMergeResult {
    merged_reservoir: Reservoir,
    selected_sample_brdf_radiance: vec3<f32>,
    /// RENZORA PATCH: the specular part of `selected_sample_brdf_radiance`.
    selected_sample_specular_radiance: vec3<f32>,
}

fn merge_reservoirs(
    canonical_reservoir: Reservoir,
    canonical_world_position: vec3<f32>,
    canonical_world_normal: vec3<f32>,
    canonical_material: ResolvedMaterial,
    other_reservoir: Reservoir,
    other_world_position: vec3<f32>,
    other_world_normal: vec3<f32>,
    other_material: ResolvedMaterial,
    other_view_position: vec3<f32>,
    rng: ptr<function, u32>,
) -> ReservoirMergeResult {
    var canonical_resolved: ResolvedLightSample;
    if canonical_reservoir.light_sample.light_id != NULL_LIGHT_ID {
        canonical_resolved = resolve_light_sample(canonical_reservoir.light_sample, light_sources[canonical_reservoir.light_sample.light_id >> 16u]);
    }

    let canonical_wo = normalize(view.world_position - canonical_world_position);
    let canonical_NdotV = max(dot(canonical_world_normal, canonical_wo), 0.0001);
    let canonical_F_ab = F_AB(canonical_material.perceptual_roughness, canonical_NdotV);
    let canonical_sample_at_canonical = reservoir_contribution(canonical_reservoir, canonical_resolved, canonical_world_position, canonical_world_normal, canonical_wo, canonical_material, canonical_F_ab);

    // Skip resampling empty reservoirs
    if other_reservoir.confidence_weight == 0.0 {
        return ReservoirMergeResult(canonical_reservoir, canonical_sample_at_canonical.brdf_radiance, canonical_sample_at_canonical.specular_radiance);
    }

    var other_resolved: ResolvedLightSample;
    if other_reservoir.light_sample.light_id != NULL_LIGHT_ID {
        other_resolved = resolve_light_sample(other_reservoir.light_sample, light_sources[other_reservoir.light_sample.light_id >> 16u]);
    }
    let other_wo = normalize(other_view_position - other_world_position);
    let other_NdotV = max(dot(other_world_normal, other_wo), 0.0001);
    let other_F_ab = F_AB(other_material.perceptual_roughness, other_NdotV);

    // Contributions for resampling and MIS
    var other_sample_at_canonical = reservoir_contribution(other_reservoir, other_resolved, canonical_world_position, canonical_world_normal, canonical_wo, canonical_material, canonical_F_ab);
    var canonical_sample_at_other = reservoir_contribution(canonical_reservoir, canonical_resolved, other_world_position, other_world_normal, other_wo, other_material, other_F_ab);
    let other_sample_at_other = reservoir_contribution(other_reservoir, other_resolved, other_world_position, other_world_normal, other_wo, other_material, other_F_ab);

    // Jacobians for resampling and MIS. Light samples don't need a reprojection jacobian,
    // since calculate_resolved_light_contribution already accounts for the shading point's geometry.
    var other_sample_at_canonical_jacobian = 1.0;
    if other_reservoir.light_sample.light_id == NULL_LIGHT_ID {
        other_sample_at_canonical_jacobian = jacobian(
            canonical_world_position,
            other_world_position,
            other_reservoir.sample_point_world_position,
            octahedral_decode(other_reservoir.sample_point_world_normal)
        );
    }
    var canonical_sample_at_other_jacobian = 1.0;
    if canonical_reservoir.light_sample.light_id == NULL_LIGHT_ID {
        canonical_sample_at_other_jacobian = jacobian(
            other_world_position,
            canonical_world_position,
            canonical_reservoir.sample_point_world_position,
            octahedral_decode(canonical_reservoir.sample_point_world_normal)
        );
    }

    // Don't merge samples with huge jacobians, as it explodes the variance
    if other_sample_at_canonical_jacobian < 0.125 || other_sample_at_canonical_jacobian > 8.0 {
        other_sample_at_canonical_jacobian = 0.0;
    }
    if canonical_sample_at_other_jacobian < 0.125 || canonical_sample_at_other_jacobian > 8.0 {
        canonical_sample_at_other_jacobian = 0.0;
    }

    // Visibility for the cross-domain targets
    if other_sample_at_canonical.target_function > 0.0 && other_sample_at_canonical_jacobian > 0.0 {
        let visibility = trace_visibility(canonical_world_position + canonical_world_normal * RAY_T_MIN, other_sample_at_canonical.sample_world_position, RAY_FLAG_NONE);
        other_sample_at_canonical.target_function *= visibility;
    }
    if canonical_sample_at_other.target_function > 0.0 && canonical_sample_at_other_jacobian > 0.0 {
        @if(SPATIAL_MERGE)
        let visibility = trace_visibility(other_world_position + other_world_normal * RAY_T_MIN, canonical_sample_at_other.sample_world_position, RAY_FLAG_NONE);
        @else
        let visibility = trace_visibility_previous_frame(other_world_position + other_world_normal * RAY_T_MIN, canonical_sample_at_other.sample_world_position);
        canonical_sample_at_other.target_function *= visibility;
    }

    // Defensive balance heuristic MIS (for spatial reuse only)
    let total_confidence_weight = canonical_reservoir.confidence_weight + other_reservoir.confidence_weight;
    var defensive_t_c = 0.0;
    @if(SPATIAL_MERGE)
    defensive_t_c = select(1.0, canonical_reservoir.confidence_weight / total_confidence_weight, total_confidence_weight > 0.0);

    // Resampling weight for canonical sample
    let canonical_balance_mis_weight = balance_heuristic(
        canonical_reservoir.confidence_weight * canonical_sample_at_canonical.target_function,
        other_reservoir.confidence_weight * canonical_sample_at_other.target_function * canonical_sample_at_other_jacobian,
    );
    let canonical_sample_mis_weight = mix(canonical_balance_mis_weight, 1.0, defensive_t_c);
    let canonical_sample_resampling_weight = canonical_sample_mis_weight * canonical_sample_at_canonical.target_function * canonical_reservoir.unbiased_contribution_weight;

    // Resampling weight for other sample
    let other_balance_mis_weight = balance_heuristic(
        other_reservoir.confidence_weight * other_sample_at_other.target_function,
        canonical_reservoir.confidence_weight * other_sample_at_canonical.target_function * other_sample_at_canonical_jacobian,
    );
    let other_sample_mis_weight = mix(other_balance_mis_weight, 0.0, defensive_t_c);
    let other_sample_resampling_weight = other_sample_mis_weight * other_sample_at_canonical.target_function * other_reservoir.unbiased_contribution_weight * other_sample_at_canonical_jacobian;

    // Perform resampling
    var combined_reservoir = empty_reservoir();
    combined_reservoir.confidence_weight = canonical_reservoir.confidence_weight + other_reservoir.confidence_weight;
    let weight_sum = canonical_sample_resampling_weight + other_sample_resampling_weight;

    if rand_f(rng) * weight_sum < other_sample_resampling_weight {
        combined_reservoir.sample_point_world_position = other_reservoir.sample_point_world_position;
        combined_reservoir.sample_point_world_normal = other_reservoir.sample_point_world_normal;
        combined_reservoir.radiance = other_reservoir.radiance;
        combined_reservoir.light_sample = other_reservoir.light_sample;

        let inverse_target_function = select(0.0, 1.0 / other_sample_at_canonical.target_function, other_sample_at_canonical.target_function > 0.0);
        combined_reservoir.unbiased_contribution_weight = weight_sum * inverse_target_function;

        return ReservoirMergeResult(combined_reservoir, other_sample_at_canonical.brdf_radiance, other_sample_at_canonical.specular_radiance);
    } else {
        combined_reservoir.sample_point_world_position = canonical_reservoir.sample_point_world_position;
        combined_reservoir.sample_point_world_normal = canonical_reservoir.sample_point_world_normal;
        combined_reservoir.radiance = canonical_reservoir.radiance;
        combined_reservoir.light_sample = canonical_reservoir.light_sample;

        let inverse_target_function = select(0.0, 1.0 / canonical_sample_at_canonical.target_function, canonical_sample_at_canonical.target_function > 0.0);
        combined_reservoir.unbiased_contribution_weight = weight_sum * inverse_target_function;

        return ReservoirMergeResult(combined_reservoir, canonical_sample_at_canonical.brdf_radiance, canonical_sample_at_canonical.specular_radiance);
    }
}

struct ReservoirContribution {
    brdf_radiance: vec3<f32>,
    target_function: f32,
    sample_world_position: vec4<f32>,
    /// RENZORA PATCH: the part of `brdf_radiance` through the specular lobe.
    specular_radiance: vec3<f32>,
}

fn reservoir_contribution(reservoir: Reservoir, resolved: ResolvedLightSample, world_position: vec3<f32>, world_normal: vec3<f32>, wo: vec3<f32>, material: ResolvedMaterial, F_ab: vec2<f32>) -> ReservoirContribution {
    if reservoir.light_sample.light_id != NULL_LIGHT_ID {
        let light_contribution = calculate_resolved_light_contribution(resolved, world_position, world_normal);

        // MIS weight against the bounce-0 BRDF-emissive strategy, recomputed from this surface's
        // brdf and material rather than baked into the unbiased contribution weight at generation. Mirrors the bounce-0
        // nee_mis_weight in generate_nee_candidate and generate_emissive_candidate, which puts the same factor in the target.
        var nee_mis_weight = 1.0;
        if light_contribution.brdf_rays_can_hit && light_contribution.inverse_solid_angle_pdf > 0.0 {
            let selection_pdf = f32(constants.primary_local_light_samples) / f32(local_light_count());
            let p_nee = nee_probability(material);
            let p_nee_strategy = selection_pdf * (1.0 / light_contribution.inverse_solid_angle_pdf) * p_nee;
            let p_brdf_at_nee = brdf_pdf(wo, light_contribution.wi, world_normal, material, F_ab);
            nee_mis_weight = power_heuristic(p_nee_strategy, p_brdf_at_nee);
        }

        let L = light_contribution.radiance * nee_mis_weight;
        let specular_radiance = L * evaluate_specular_brdf(wo, light_contribution.wi, world_normal, material, F_ab);
        let brdf_radiance = specular_radiance + L * evaluate_diffuse_brdf(wo, light_contribution.wi, world_normal, material, F_ab);
        return ReservoirContribution(brdf_radiance, luminance(brdf_radiance), resolved.world_position, specular_radiance);
    } else if any(reservoir.radiance != vec3(0.0)) {
        let delta = reservoir.sample_point_world_position - (world_position + world_normal * RAY_T_MIN);
        let sample_distance = length(delta);
        let wi = delta / sample_distance;
        var specular_radiance = reservoir.radiance * evaluate_specular_brdf(wo, wi, world_normal, material, F_ab);
        var brdf_radiance = specular_radiance + reservoir.radiance * evaluate_diffuse_brdf(wo, wi, world_normal, material, F_ab);

        // Bounce-0 BRDF-emissive sample (directly-visible light). The seed field carries the light
        // triangle's bitcast area pdf, and the stored radiance is the raw emission. Rebuild the MIS
        // weight against this surface's NEE strategy, the dual of nee_mis_weight above and a mirror
        // of the emissive candidate in generate_initial_path.
        if reservoir.light_sample.seed != 0u {
            let area_pdf = bitcast<f32>(reservoir.light_sample.seed);
            let light_normal = octahedral_decode(reservoir.sample_point_world_normal);
            let cos_theta_light = dot(-wi, light_normal);
            if cos_theta_light <= 0.0 {
                brdf_radiance = vec3(0.0);
                specular_radiance = vec3(0.0);
            } else {
                let p_light = area_to_solid_angle_pdf(area_pdf, sample_distance, cos_theta_light);
                let p_nee = nee_probability(material);
                let p_brdf = brdf_pdf(wo, wi, world_normal, material, F_ab);
                let mis_weight = power_heuristic(p_brdf, p_light * p_nee * f32(constants.primary_local_light_samples));
                brdf_radiance *= mis_weight;
                specular_radiance *= mis_weight;
            }
        }

        return ReservoirContribution(brdf_radiance, luminance(brdf_radiance), vec4(reservoir.sample_point_world_position, 1.0), specular_radiance);
    } else {
        return ReservoirContribution(vec3(0.0), 0.0, vec4(reservoir.sample_point_world_position, 1.0), vec3(0.0));
    }
}
