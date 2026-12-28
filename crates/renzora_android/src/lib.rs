use bevy::prelude::*;

#[bevy_main]
fn main() {
    // First, before anything can log: the first Console line settles it.
    #[cfg(feature = "editor_play")]
    renzora_log_api::enable_console_echo();

    #[allow(unused_mut)]
    let mut app = renzora_runtime::build_runtime_app();
    // After the engine's own plugins, where a loaded plugin would land too.
    #[cfg(feature = "static_plugins")]
    renzora_static_plugins::native_plugins(&mut app);
    #[cfg(feature = "static_scripts")]
    renzora_rust_script::link_scripts(
        &mut app,
        renzora_static_scripts::scripts(),
        renzora_static_scripts::hooks(),
    );
    app.run();
}
