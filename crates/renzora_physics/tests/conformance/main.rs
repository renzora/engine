//! The physics contract, as tests.
//!
//! Each case here is a `pub fn name(install: Install)`: it builds the
//! runtime's app shape (minus rendering), drives the world only through
//! renzora's components, actions and
//! [`PhysicsCommands`](renzora_physics_api::physics::PhysicsCommands), and
//! asserts on what renzora reads back. Nothing names the engine's own types,
//! so the same cases hold any physics engine to the same contract: a plugin
//! engine is tested by passing an `install` that adds its backend.
//!
//! ## Caps decide what a backend is held to
//!
//! A case that needs something a backend may legitimately not do (the 2D
//! world, joints, trimeshes) checks [`supports`] first and returns early when
//! the selected backend does not claim it, printing why. A backend is only
//! required to pass what its `Caps` say it does, which is the same promise
//! the engine makes to a scene's author. Run with `--nocapture` to see what
//! was skipped.
//!
//! The timing scenes are in `bench.rs`, run by the `physics_bench` example.

mod harness;
pub use harness::*;

pub mod bodies;
pub mod collision_2d;
pub mod contract;
pub mod one_way_2d;
pub mod scene_query;

/// Renzora Physics, which `PhysicsPlugin` already brings.
fn renzora(_: &mut bevy::prelude::App) {}

/// Every case, run against Renzora Physics. In a module of its own because
/// the suite makes one module per case module, named the same.
mod suite {
    use super::renzora;
    crate::conformance_suite!(renzora);
}

/// One `#[test]` per conformance case, run against the backend `$install` (a
/// function of type [`Install`] in scope where the macro is called).
///
/// The list is written out by hand because a macro cannot discover functions.
/// A case missing from it would simply never run, so a test in this crate
/// checks every `pub fn ...(install: Install)` in the case modules is listed.
#[macro_export]
macro_rules! conformance_suite {
    ($install:ident) => {
        $crate::__conformance_suite! { $install;
            contract {
                a_falling_body_lands_and_reports_the_contact,
                set_velocity_moves_a_body_and_reads_back,
                a_body_loaded_with_its_read_state_still_reads_its_velocity,
                apply_force_every_frame_accelerates_a_body,
                pause_freezes_the_world_and_unpause_resumes_it,
                a_stripped_collider_stays_out_until_its_shape_changes,
                move_controller_slides_along_a_wall_and_stands_on_the_floor,
                a_mesh_collider_is_built_once_its_mesh_loads,
                a_heightfield_holds_a_body_up,
                a_model_root_mesh_collider_holds_a_body_up,
                a_model_root_mesh_collider_without_a_body_holds_a_body_up,
                set_velocity_reaches_a_2d_body,
                landing_triggers_collision_started_with_the_contact,
                collision_layers_filter_from_either_side,
                a_turned_collider_collides_turned,
                a_3d_collider_offset_is_kept,
                scenery_under_a_moved_group_moves_with_it,
                impulses_divide_by_mass_and_spin_reads_back,
                a_distance_joint_holds_a_body_at_its_length,
                a_spherical_chain_stays_linked,
                removing_physics_data_takes_it_out_of_the_world,
                an_overlap_finds_what_it_touches,
                a_2d_revolute_joint_swings_a_body_round_its_pin,
                a_rolling_ball_follows_the_rolling_equations,
                rolling_resistance_brings_a_ball_to_rest,
                physics_stats_count_what_the_world_holds,
                a_sleeping_body_still_reports_its_contacts,
                a_body_loaded_with_its_collision_state_still_reports_contacts,
                a_vehicle_settles_on_its_suspension,
                a_vehicle_drives_on_throttle_and_stays_upright,
                a_vehicle_revs_its_driven_wheels_in_the_air,
                a_vehicle_straightens_a_turned_wheel_and_keeps_its_caliper_still,
                a_vehicle_poses_wheels_spawned_again_after_it_found_them,
                a_vehicle_driven_off_a_ledge_noses_down,
            }
            collision_2d {
                a_2d_body_is_blocked_by_a_static_collider,
                a_stripped_2d_wall_blocks_again_once_its_shape_returns,
                an_offset_2d_collider_collides_at_its_offset,
                an_offset_concave_polygon_collides_at_its_offset,
            }
            one_way_2d {
                a_body_from_below_passes_up_through_a_one_way_platform,
                a_body_from_above_lands_on_a_one_way_platform,
                without_the_flag_the_platform_blocks_from_below,
            }
            scene_query {
                a_ray_and_a_sphere_stop_on_a_box_and_a_sensor_is_not_solid,
                a_planar_ray_asks_the_2d_world,
            }
            bodies {
                a_dominant_body_is_not_pushed,
                speed_limits_cap_a_body,
                density_weighs_a_body_with_no_mass_of_its_own,
                a_moved_center_of_mass_is_where_blows_and_forces_turn_about,
                an_inertia_override_is_what_spin_divides_by,
                friction_combine_min_makes_ice,
                restitution_combine_max_makes_a_trampoline,
                rolling_resistance_stops_a_ball_twisting_in_place,
                friction_stops_a_box_spinning_flat,
                sleep_and_wake_commands_and_never_sleep,
                a_body_made_static_reports_still_and_awake,
            }
        }
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __conformance_suite {
    ($install:ident; $($module:ident { $($case:ident),* $(,)? })*) => {
        $(
            mod $module {
                $(
                    #[test]
                    fn $case() {
                        $crate::$module::$case(super::$install)
                    }
                )*
            }
        )*
    };
}

#[cfg(test)]
mod tests {
    /// Every case function is listed in `conformance_suite!`. A case left out
    /// of the list compiles, passes review and never runs.
    #[test]
    fn every_case_is_in_the_suite() {
        let lib = include_str!("main.rs");
        let listed: Vec<&str> = lib.lines().map(str::trim).collect();
        let modules = [
            ("contract", include_str!("contract.rs")),
            ("collision_2d", include_str!("collision_2d.rs")),
            ("one_way_2d", include_str!("one_way_2d.rs")),
            ("scene_query", include_str!("scene_query.rs")),
            ("bodies", include_str!("bodies.rs")),
        ];
        let mut missing = Vec::new();
        let mut found = 0;
        for (module, source) in modules {
            for line in source.lines() {
                let Some(rest) = line.strip_prefix("pub fn ") else { continue };
                let Some((name, args)) = rest.split_once('(') else { continue };
                if !args.starts_with("install: Install)") {
                    continue;
                }
                found += 1;
                if !listed.contains(&format!("{name},").as_str()) {
                    missing.push(format!("{module}::{name}"));
                }
            }
        }
        // The other direction (a listed case that does not exist) is a compile
        // error in the backend's test file, so only this one needs checking.
        assert!(found >= 50, "the case scan found only {found}; has the signature changed?");
        assert!(missing.is_empty(), "not in conformance_suite!: {missing:?}");
    }
}
