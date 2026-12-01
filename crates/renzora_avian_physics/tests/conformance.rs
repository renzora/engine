//! The shared physics contract suite, run against Avian. Every case lives in
//! `renzora_physics_conformance`; this file only says which backend to install.

fn avian(app: &mut bevy::prelude::App) {
    app.add_plugins(renzora_avian_physics::AvianPhysicsPlugin);
}

renzora_physics_conformance::conformance_suite!(avian);
