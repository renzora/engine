//! The physics contract, as tests every backend runs.
//!
//! Each case here is a `pub fn name(install: Install)`: it builds the
//! runtime's app shape (minus rendering), lets `install` add the backend under
//! test, drives the world only through renzora's components, actions and
//! [`PhysicsCommands`](renzora_physics_api::physics::PhysicsCommands), and
//! asserts on what renzora reads back. Nothing names a backend's own types,
//! which is the point: the same case run against Avian and against a new
//! engine is the only fair way to say the new one does the job.
//!
//! A backend crate runs the whole suite from one file in its `tests/`:
//!
//! ```ignore
//! fn avian(app: &mut bevy::prelude::App) {
//!     app.add_plugins(renzora_avian_physics::AvianPhysicsPlugin);
//! }
//! renzora_physics_conformance::conformance_suite!(avian);
//! ```
//!
//! ## Caps decide what a backend is held to
//!
//! A case that needs something a backend may legitimately not do (the 2D
//! world, joints, trimeshes) checks [`supports`] first and returns early when
//! the selected backend does not claim it, printing why. A backend is only
//! required to pass what its [`Caps`] say it does, which is the same promise
//! the engine makes to a scene's author. Run with `--nocapture` to see what
//! was skipped.
//!
//! The [`bench`] module holds the timing scenes for the same purpose.

use std::time::Duration;

use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use renzora_physics::PhysicsPlugin;
use renzora_physics_api::physics::{Caps, PhysicsBackends, PhysicsDim};

pub mod bench;
pub mod collision_2d;
pub mod contract;
pub mod one_way_2d;
pub mod scene_query;
pub mod traversal;

/// Adds the backend under test to an app that already has renzora's own
/// `PhysicsPlugin`. A plain function so the suite macro can name it.
pub type Install = fn(&mut App);

/// The runtime's app shape without rendering or `finish`, for a case that
/// still has plugins to add (traversal adds the parkour controller).
///
/// Manual time, so every `app.update()` advances exactly 1/60 s and the fixed
/// physics schedule runs once per update. `Assets<Mesh>` because mesh colliders
/// read it, and `DiagnosticsPlugin` because Avian's systems take resources it
/// only inserts when diagnostics exist (as they always do under DefaultPlugins).
pub fn base_app(install: Install) -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        bevy::diagnostic::DiagnosticsPlugin,
        bevy::asset::AssetPlugin::default(),
        TransformPlugin,
    ));
    app.init_asset::<Mesh>();
    app.add_plugins(PhysicsPlugin);
    install(&mut app);
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(1.0 / 60.0)));
    app
}

/// [`base_app`], finished. `finish` and `cleanup` are what a real runner calls
/// and a bare `app.update()` loop never does; backends register resources there.
pub fn physics_app(install: Install) -> App {
    let mut app = base_app(install);
    app.finish();
    app.cleanup();
    app
}

/// True when the backend simulating `dim` claims `caps` (and `dim` itself).
/// Prints the reason when it does not, so a skipped case is visible under
/// `--nocapture` rather than passing in silence.
pub fn supports(app: &App, dim: PhysicsDim, caps: Caps) -> bool {
    let backend = app.world().get_resource::<PhysicsBackends>().and_then(|b| b.selected(dim));
    let ok = backend.is_some_and(|b| b.caps().contains(caps.union(Caps::dim(dim))));
    if !ok {
        let name = backend.map_or("no backend", |b| b.name());
        eprintln!("skipped: {name} for {dim:?} does not claim {caps:?}");
    }
    ok
}

pub fn step(app: &mut App, frames: usize) {
    for _ in 0..frames {
        app.update();
    }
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
                impulses_divide_by_mass_and_spin_reads_back,
                a_distance_joint_holds_a_body_at_its_length,
                a_spherical_chain_stays_linked,
                removing_physics_data_takes_it_out_of_the_world,
                an_overlap_finds_what_it_touches,
                a_2d_revolute_joint_swings_a_body_round_its_pin,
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
            traversal {
                character_falls_and_lands_on_the_floor,
                runs_at_a_rail_and_vaults_over_it,
                runs_at_a_platform_and_mantles_onto_it,
                a_blocker_stops_the_rail_being_vaulted,
                climbs_a_ladder_and_stays_on_it,
                a_tall_wall_is_neither_a_ledge_nor_a_traversal,
                script_actions_become_movement_intent,
                jumps_at_a_high_ledge_and_hangs_off_it,
                grabs_a_swing_anchor_and_swings_from_it,
                runs_along_a_wall_and_kicks_off_it,
                a_wall_run_ends_on_its_own_clock,
                a_collider_on_a_child_does_not_block_its_own_character,
                facing_offset_turns_the_model_without_turning_the_movement,
                walks_at_the_speed_it_was_asked_for,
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
        let lib = include_str!("lib.rs");
        let listed: Vec<&str> = lib.lines().map(str::trim).collect();
        let modules = [
            ("contract", include_str!("contract.rs")),
            ("collision_2d", include_str!("collision_2d.rs")),
            ("one_way_2d", include_str!("one_way_2d.rs")),
            ("scene_query", include_str!("scene_query.rs")),
            ("traversal", include_str!("traversal.rs")),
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
