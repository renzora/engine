//! Every path and example on docs/r1-alpha9/api/platform.md, compiled. A failure here means the page needs the same change.
//!
//! The one exception is the `renzora::plugin!(SpinThing, Runtime);` line: outside the
//! editor's plugin driver the macro deliberately expands to a `compile_error!`, so the
//! path is imported below but the macro is not invoked.
#![allow(unused_imports, dead_code, unused_variables)]
use renzora_sdk as renzora;

// Module paths.
use renzora::companion::CompanionJobs as ModCompanionJobs;
use renzora::core::AuthBridge as CoreAuthBridge;
use renzora::desktop_session::is_wayland;
use renzora::streaming::world_streaming_active as mod_world_streaming_active;
use renzora::{app_link, child_process, desktop_session, dlss_runtime, resize, version};

// Engine version.
use renzora::version::{
    build_commit, channel, display, fallback_tag_prefix, host_platform_key, release_tag, BuildChannel,
    ENGINE_VERSION,
};

// Native plugins.
use renzora::{
    editor, native_plugin_abi_record, plugin, NativePluginScope, WithEditor, NATIVE_PLUGIN_ABI_MARKER,
    NATIVE_PLUGIN_ABI_RECORD_LEN,
};

// Plugins on disk.
use renzora::{
    delete_plugin, delete_project_plugin, plugin_dir, plugin_is_removable, plugin_thumbnail_path, plugins_dir,
    project_plugin_thumbnail_path, project_plugins_dir, record_plugin, record_project_plugin, reveal_in_explorer, save_disabled_plugins, DisabledPlugins, PluginEntry, PluginInventory, PluginState,
};

// Plugin updates.
use renzora::{
    InstalledPluginAsset, PluginInstallState, PluginUpdate, PluginUpdateReminders, PluginUpdates,
    PluginUpdatesRequested, PLUGIN_INSTALLED_GREEN, PLUGIN_UPDATE_AMBER,
};

// Rust toolchain.
use renzora::{RustToolchain, RustToolchainAnswer};

// Companion jobs.
use renzora::job_args::{
    MaterialThumbnail, ModelThumbnail, ProfilerFrameQuery, ProfilerQuery, ProfilerRecord, ProjectIndexWalk,
    RustScriptBuild, RvgBake, RvgBakeOutcome, RvgMigrate, RvgMigrateOutcome, ShapeThumbnail, TextureBake,
    TextureThumbnail,
};
use renzora::{
    init_companion_jobs, job_args, CompanionJobDone, CompanionJobId, CompanionJobProgress, CompanionJobRequest,
    CompanionJobs, CompanionRemote,
};

// Project index.
use renzora::{walk_project, IndexChange, IndexedFile, ProjectIndex};

// Scene load work.
use renzora::SceneLoadWork;

// Streaming.
use renzora::{editor_camera_pos, editor_editing, streaming_camera_pos, world_streaming_active};

// New project.
use renzora::create_project;

// Sign-in.
use renzora::{AuthBridge, AuthJustSignedIn, AuthSignOutRequest, AuthToggleWindowRequest};

// Child processes.
use renzora::child_process::{forward_to_console, read_game_line, tie_to_editor};

// DLSS.
use renzora::dlss_runtime::{
    install_dir, install_root, libraries, libraries_present, library_url, license_url, point_env_at_install,
    DlssInstall, Library, RELEASE,
};

// Links.
use renzora::app_link::{
    forward, from_args, is_link, listen, pending, percent_encode, push, register_scheme, requeue, take,
    take_focus_request, AppLink, SCHEME,
};

// Resize.
use renzora::resize::{not_resizing, resize_in_flight, ResizeBusy};

mod engine_version {
    use renzora_sdk as renzora;
    use renzora::version::{self, BuildChannel, ENGINE_VERSION};

    fn about_line() -> String {
        match version::channel() {
            BuildChannel::Dev => format!("{ENGINE_VERSION}, built from source"),
            BuildChannel::Nightly | BuildChannel::Release => version::display(),
        }
    }
}

mod native_plugin {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;

    pub struct SpinThing;

    impl Plugin for SpinThing {
        fn build(&self, app: &mut App) {
            app.add_systems(Update, spin);
            renzora::editor! {
                info!("loaded beside the editor");
            }
        }
    }

    fn spin() {}

    // renzora::plugin!(SpinThing, Runtime); // see the file's doc comment
}

mod on_disk {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;
    use renzora::{save_disabled_plugins, DisabledPlugins, PluginInventory, PluginState};

    fn report(inventory: Res<PluginInventory>, mut disabled: ResMut<DisabledPlugins>) {
        for entry in inventory.sorted() {
            if let PluginState::Failed(error) = &entry.state {
                warn!("{} failed: {error}", entry.id);
            }
        }
        if disabled.set_enabled("system_monitor", false) {
            let _ = save_disabled_plugins(&disabled.0);
        }
    }
}

mod updates {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;
    use renzora::{PluginInstallState, PluginUpdates, PluginUpdatesRequested};

    fn badge(mut commands: Commands, updates: Res<PluginUpdates>) {
        if updates.checked && updates.ready() > 0 {
            commands.insert_resource(PluginUpdatesRequested);
        }
        let state = PluginInstallState::of(&updates, "asset-123");
    }
}

mod toolchain {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;
    use renzora::{RustToolchain, RustToolchainAnswer};

    fn offer_install(toolchain: Option<Res<RustToolchain>>, mut answers: MessageWriter<RustToolchainAnswer>) {
        if let Some(RustToolchain::Missing { scripts_waiting: true, .. }) = toolchain.as_deref() {
            answers.write(RustToolchainAnswer::Install);
        }
    }
}

mod companion {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;
    use renzora::job_args::TextureThumbnail;
    use renzora::{CompanionJobDone, CompanionJobs};

    fn request_thumbnail(mut jobs: ResMut<CompanionJobs>) {
        let args = TextureThumbnail { source: "textures/rock.png".into(), cache: "rock_thumb.png".into(), size: 256 };
        if jobs.submit("texture_thumbnail", "rock.png", &args).is_none() {
            // No companion, or it cannot run this kind: make the thumbnail here.
        }
    }

    fn hear_back(mut done: MessageReader<CompanionJobDone>) {
        for job in done.read() {
            match &job.result {
                Ok(answer) => info!("{} finished: {answer}", job.kind),
                Err(reason) => warn!("{} failed: {reason}", job.kind),
            }
        }
    }

    fn from_a_thread(jobs: Res<CompanionJobs>) {
        let remote = jobs.remote();
        std::thread::spawn(move || {
            let args = TextureThumbnail { source: "textures/sand.png".into(), cache: "sand_thumb.png".into(), size: 128 };
            match remote.run("texture_thumbnail", "sand.png", &args, &mut |fraction, note| {}) {
                Some(Ok(path)) => {}
                Some(Err(reason)) => {}
                None => {} // no companion: do the work on this thread
            }
        });
    }
}

mod index {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;
    use renzora::ProjectIndex;

    fn list_models(index: Res<ProjectIndex>, mut seen: Local<u64>) {
        if !index.ready() || index.revision() == *seen {
            return;
        }
        *seen = index.revision();
        for file in index.with_extensions(&["rvg", "glb"]) {
            info!("{} ({} bytes)", file.path, file.size);
        }
    }
}

mod load_work {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;
    use renzora::SceneLoadWork;

    fn report_chunks(mut work: ResMut<SceneLoadWork>) {
        let chunks_left = 12;
        if work.get("my_terrain") != chunks_left {
            work.set("my_terrain", chunks_left);
        }
    }
}

mod streaming {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;
    use renzora::{streaming_camera_pos, world_streaming_active};

    fn stream_props(world: &mut World) {
        if !world_streaming_active(world) {
            return;
        }
        let Some(eye) = streaming_camera_pos(world) else { return };
    }
}

mod new_project {
    use renzora_sdk as renzora;
    use std::path::Path;
    use renzora::create_project;

    fn new_demo() {
        match create_project(Path::new("C:/games/demo"), "Demo") {
            Ok(project) => println!("created {}", project.path.display()),
            Err(e) => eprintln!("could not create the project: {e}"),
        }
    }
}

mod sign_in {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;
    use renzora::{AuthBridge, AuthToggleWindowRequest};

    fn account_button(mut commands: Commands, auth: Res<AuthBridge>) {
        if auth.signed_in_username.is_none() {
            commands.insert_resource(AuthToggleWindowRequest);
        }
    }
}

mod children {
    use renzora_sdk as renzora;
    use std::process::{Command, Stdio};
    use renzora::child_process::{forward_to_console, tie_to_editor};

    fn launch_tool() -> std::io::Result<()> {
        let mut child = Command::new("my_tool").stdout(Stdio::piped()).spawn()?;
        tie_to_editor(&child, "my tool");
        if let Some(out) = child.stdout.take() {
            forward_to_console(out, "MyTool");
        }
        Ok(())
    }
}

mod dlss {
    use renzora_sdk as renzora;
    use renzora::dlss_runtime::{libraries, libraries_present, library_url};

    fn missing_downloads() -> Vec<String> {
        if libraries_present() {
            return Vec::new();
        }
        libraries().iter().filter_map(library_url).collect()
    }
}

mod links {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;
    use renzora::app_link::{self, AppLink};

    fn open_links() {
        let mut later = Vec::new();
        for link in app_link::take() {
            match link {
                AppLink::MarketplaceItem { ref slug } if slug.is_empty() => later.push(link),
                AppLink::MarketplaceItem { slug } => info!("show {slug}"),
            }
        }
        app_link::requeue(later);
    }
}

mod resizing {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;
    use renzora::resize::not_resizing;

    fn build(app: &mut App) {
        app.add_systems(Update, start_box_select.run_if(not_resizing));
    }

    fn start_box_select() {}
}

mod desktop {
    use renzora::bevy::prelude::*;
    use renzora::bevy::window::{PrimaryWindow, RawHandleWrapperHolder};
    use renzora::desktop_session::is_wayland;
    use renzora_sdk as renzora;

    fn on_wayland(holder: Query<&RawHandleWrapperHolder, With<PrimaryWindow>>) -> bool {
        is_wayland(holder.single().ok())
    }
}

#[test]
fn every_documented_path_resolves() {}
