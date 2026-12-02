//! The app the conformance cases and the bench scenes run in.
//!
//! Shared by the `conformance` test and the `physics_bench` example (which
//! includes this file by path), so a timing and a test build the same world.

use std::time::Duration;

use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use renzora_physics::PhysicsPlugin;
use renzora_physics_api::physics::{Caps, PhysicsBackends, PhysicsDim};

/// Adds anything more an app needs after renzora's `PhysicsPlugin` (which
/// brings Renzora Physics). Nothing, for Renzora Physics itself; a physics
/// engine installed as a plugin adds its backend here to be held to the same
/// cases. A plain function so the suite macro can name it.
pub type Install = fn(&mut App);

/// The runtime's app shape without rendering or `finish`, for a case that
/// still has plugins to add.
///
/// Manual time, so every `app.update()` advances exactly 1/60 s and the fixed
/// physics schedule runs once per update. `Assets<Mesh>` because mesh colliders
/// read it, and `DiagnosticsPlugin` because a game always has it (as part of
/// DefaultPlugins) and a backend may take its resources.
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

#[allow(dead_code)] // the bench example includes this file and never steps by hand
pub fn step(app: &mut App, frames: usize) {
    for _ in 0..frames {
        app.update();
    }
}
