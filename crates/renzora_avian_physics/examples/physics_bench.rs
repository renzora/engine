//! The shared physics benchmark scenes, run against Avian:
//! `cargo run --profile dist -p renzora_avian_physics --example physics_bench`.

fn main() {
    renzora_physics_conformance::bench::main("avian", |app| {
        app.add_plugins(renzora_avian_physics::AvianPhysicsPlugin);
    });
}
