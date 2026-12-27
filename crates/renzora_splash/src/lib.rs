pub mod config;
pub mod github;
mod hero;
pub mod launcher;
pub mod loading;
mod loading_ui;
pub mod project;
#[cfg(not(target_arch = "wasm32"))]
mod project_plugins;
mod loading_screen;
pub mod releases;
mod season;
mod waves;
#[cfg(target_arch = "wasm32")]
pub mod web_storage;

pub use config::AppConfig;
pub use github::GithubStats;
/// The dashboard page registry. A crate that can depend on this one adds its own
/// page with [`launcher::register_splash_section`] — see `launcher::sections`.
pub use launcher::{
    register_splash_section, ActiveSection, SectionBuilder, SplashSection, SplashSections,
};
/// The dashboard's palette and shared controls, for pages registered from other
/// crates: they stand on the same backdrop and have to match it.
pub use launcher::style;
pub use releases::{ReleaseEntry, ReleaseFeed};
pub use loading::{
    EditorLoadingOverlayActive, LoadingBytes, LoadingTask, LoadingTaskHandle, LoadingTasks,
    TextureLoadProgress,
};
#[cfg(not(target_arch = "wasm32"))]
pub use project::create_project;
pub use project::{open_project, CurrentProject, ProjectConfig, WindowConfig};

/// The id of the **Templates** dashboard page.
///
/// Declared here rather than by the page itself because the dependency runs the
/// other way: the Projects page's "New from Template" button has to name the
/// section it switches to, and the crate that *provides* that section
/// (`renzora_marketplace`) depends on this one. A build without the marketplace
/// registers no such section, and the button hides itself.
pub const TEMPLATES_SECTION_ID: &str = "templates";

/// Open a project that was just created, as the splash's own New Project does:
/// record it in recents and start the transition into the editor.
///
/// Public because a dashboard page can be registered from another crate, and a
/// page that creates a project needs the same ending as the one built in.
pub fn enter_created_project(world: &mut World, project: CurrentProject) {
    launcher::enter_project(world, project);
}

use bevy::prelude::*;

// SplashState now lives in the `renzora` SDK — coordination contract used
// by both the splash UI and the editor framework. Re-exported here for
// back-compat so existing `renzora_splash::SplashState` paths keep working.
pub use renzora_project_api::SplashState;

#[derive(Default)]
pub struct SplashPlugin;

impl Plugin for SplashPlugin {
    fn build(&self, app: &mut App) {
        info!("[editor] SplashPlugin");

        let app_config = AppConfig::load();

        app.init_state::<SplashState>()
            .insert_resource(app_config)
            .insert_resource(GithubStats::new())
            // Kicked off here, not on first view of the Changelog page: the
            // request is unauthenticated and rate-limited per IP, so it is worth
            // exactly one per launch, and starting it now means the page has an
            // answer by the time anyone clicks through to it.
            .insert_resource(releases::ReleaseFeed::new())
            .init_resource::<LoadingTasks>()
            .init_resource::<LoadingBytes>()
            .init_resource::<TextureLoadProgress>()
            .init_resource::<EditorLoadingOverlayActive>()
            .add_systems(
                Update,
                loading::auto_advance_to_editor.run_if(in_state(SplashState::Loading)),
            )
            .init_resource::<renzora_project_api::RecentProjects>()
            .add_systems(
                Update,
                // These must work from inside the editor (File > Open Project,
                // File > Recent Projects), so they are not gated on a state. Each
                // condition is exactly the early return its system starts with,
                // which lets the executor skip the start instead of paying for a
                // system that only finds nothing to do.
                (
                    handle_request_open_project
                        .run_if(resource_exists::<renzora_project_api::RequestOpenProject>),
                    handle_request_open_project_path
                        .run_if(resource_exists::<renzora_project_api::RequestOpenProjectPath>),
                    // `resource_changed` asks the same "changed since I last looked"
                    // question the body's `is_changed` did, so no edit is missed.
                    mirror_recent_projects.run_if(resource_changed::<AppConfig>),
                ),
            )
            .add_systems(
                OnEnter(SplashState::Loading),
                (loading::log_loading_entered, size_for_editor),
            );

        // Dev shortcut: `--project <path>` skips the splash UI and jumps
        // straight into the project. This moved here from the binary's `main()`
        // when the editor became a removable bundle — the splash plugin lives
        // in the bundle, so the lean game binary no longer references it.
        #[cfg(not(target_arch = "wasm32"))]
        app.add_systems(Startup, apply_project_arg);

        app.add_systems(Startup, launcher::style::load_faces);

        // The launcher, the loading screen, and the wave backdrop both draw on.
        launcher::register(app);
        loading_ui::register(app);
        waves::register(app);
        hero::register(app);
        loading_screen::register(app);
    }
}

/// Consume `renzora_project_api::RequestOpenProject` markers (inserted by the editor's
/// File menu). Owns the file dialog + validation + AppConfig update +
/// state transition so `renzora_editor_framework` doesn't need to depend on splash.
#[cfg(not(target_arch = "wasm32"))]
fn handle_request_open_project(
    mut commands: Commands,
    request: Option<Res<renzora_project_api::RequestOpenProject>>,
) {
    if request.is_none() {
        return;
    }
    commands.remove_resource::<renzora_project_api::RequestOpenProject>();

    let Some(file) = rfd::FileDialog::new()
        .set_title("Open Project")
        .add_filter("Project File", &["toml"])
        .pick_file()
    else {
        return;
    };

    let project = match project::open_project(&file) {
        Ok(p) => p,
        Err(e) => {
            error!("Failed to open project: {}", e);
            rfd::MessageDialog::new()
                .set_title("Invalid Project")
                .set_description(format!("Failed to open project: {}", e))
                .set_buttons(rfd::MessageButtons::Ok)
                .show();
            return;
        }
    };

    commands.queue(move |world: &mut World| switch_project(world, project));
}

/// Swap the open project for another from inside the editor.
///
/// Queued by both handlers rather than run in them, because settling the new
/// project's plugins needs the whole world (see [`project_plugins::admit`]).
/// Backing out of that question leaves the editor where it was.
#[cfg(not(target_arch = "wasm32"))]
fn switch_project(world: &mut World, project: CurrentProject) {
    if !project_plugins::admit(world, &project.path) {
        return;
    }
    info!("Opening project {}", project.path.display());
    world.insert_resource(project);
    world.insert_resource(PendingProjectReopen);
    world.resource_mut::<NextState<SplashState>>().set(SplashState::Splash);
}

#[cfg(target_arch = "wasm32")]
fn handle_request_open_project(
    mut commands: Commands,
    request: Option<Res<renzora_project_api::RequestOpenProject>>,
) {
    if request.is_some() {
        commands.remove_resource::<renzora_project_api::RequestOpenProject>();
        warn!("Open Project is not available in the browser");
    }
}

/// Consume `renzora_project_api::RequestOpenProjectPath` — File > Recent Projects, which
/// already knows the root and so skips the dialog `handle_request_open_project`
/// opens. Everything after the pick is the same, deliberately: the entry is
/// re-recorded so opening a project moves it back to the top of the list.
///
/// A recents entry can name a folder that has since been moved or deleted, so
/// the failure here is ordinary rather than exceptional — say so and leave the
/// editor where it is, exactly as an invalid pick does.
#[cfg(not(target_arch = "wasm32"))]
fn handle_request_open_project_path(
    mut commands: Commands,
    request: Option<Res<renzora_project_api::RequestOpenProjectPath>>,
) {
    let Some(request) = request else { return };
    let root = request.0.clone();
    commands.remove_resource::<renzora_project_api::RequestOpenProjectPath>();

    let project = match project::open_project(&root.join("project.toml")) {
        Ok(p) => p,
        Err(e) => {
            error!("Failed to open recent project {}: {}", root.display(), e);
            rfd::MessageDialog::new()
                .set_title("Project Unavailable")
                .set_description(format!("Could not open {}:\n{}", root.display(), e))
                .set_buttons(rfd::MessageButtons::Ok)
                .show();
            return;
        }
    };

    commands.queue(move |world: &mut World| switch_project(world, project));
}

/// Web: a recents entry is a folder *name*, and reopening it goes back through
/// the directory handle the browser stored when it was first picked — the same
/// route the dashboard's recents cards take.
#[cfg(target_arch = "wasm32")]
fn handle_request_open_project_path(
    mut commands: Commands,
    request: Option<Res<renzora_project_api::RequestOpenProjectPath>>,
) {
    let Some(request) = request else { return };
    let root = request.0.clone();
    commands.remove_resource::<renzora_project_api::RequestOpenProjectPath>();
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| root.to_string_lossy().to_string());
    renzora_webfs::reopen_project(name);
}

/// Publish the launcher's recents list to the contract crate, so the editor's
/// File > Recent Projects submenu can read it without depending on this crate.
///
/// A copy rather than a move because `AppConfig` is what is written to disk and
/// what the dashboard's cards are built from; this is the read-only view of it
/// that crosses a crate boundary.
fn mirror_recent_projects(cfg: Res<AppConfig>, mut recents: ResMut<renzora_project_api::RecentProjects>) {
    if !cfg.is_changed() {
        return;
    }
    recents.0 = cfg.recent_projects.clone();
}

/// Startup: honor a `--project <path>` argument by opening that project and
/// arming the splash to jump straight to Loading (skipping the UI). Inserts
/// `CurrentProject` + `PendingProjectReopen`; `reopen_last_project` picks the marker
/// up on the first `Update` and transitions to `Loading`. No-op without the
/// argument or on a failed open.
#[cfg(not(target_arch = "wasm32"))]
fn apply_project_arg(mut commands: Commands) {
    let Some(path) = std::env::args()
        .skip_while(|a| a != "--project")
        .nth(1)
        .map(std::path::PathBuf::from)
    else {
        return;
    };
    info!("[splash] --project {}", path.display());
    let project_toml = path.join("project.toml");
    match project::open_project(&project_toml) {
        Ok(project) => {
            renzora_shell_api::set_restart_project(Some(&project.path));
            commands.insert_resource(project);
            commands.insert_resource(PendingProjectReopen);
        }
        Err(e) => {
            // Or every later restart would try, and fail, to open it again.
            renzora_shell_api::set_restart_project(None);
            error!("[splash] Failed to open --project: {}", e);
        }
    }
}

/// The window size a project opens at, in logical pixels. Smaller than 1080p
/// on purpose, so it fits any desktop display with room around it, and the
/// maximize button is one click away for anyone who wants the whole screen.
#[cfg(not(target_arch = "wasm32"))]
const EDITOR_WINDOW: (f32, f32) = (1600.0, 900.0);

/// Grow the window to an editor-sized, centred window now that a project is
/// opening.
///
/// The editor window is *created* at `renzora_runtime::SPLASH_WINDOW` — a
/// launcher-sized box in the middle of the screen — because that is the right
/// size for the dashboard, and the wrong one for an editor. This is the moment
/// the second becomes true: `Loading` is entered only from choosing a project,
/// so it is the last frame before the workspace appears.
///
/// Not on `OnEnter(Editor)`: the loading screen is the editor's own, and having
/// it play out inside the launcher-sized window only to snap open at the end
/// reads as a stutter at exactly the point the user is waiting.
///
/// This used to maximize. On a 49" 5120x1440 display that put the loading
/// screen and every editor frame at 3.5x the pixels of 1080p, which nobody had
/// asked for. A user who wants that clicks maximize; nothing here runs again.
/// The size is clamped to 90% of the primary monitor so a small laptop screen
/// still gets a window that fits.
#[cfg(not(target_arch = "wasm32"))]
fn size_for_editor(
    mut windows: Query<&mut bevy::window::Window, With<bevy::window::PrimaryWindow>>,
    monitors: Query<&bevy::window::Monitor, With<bevy::window::PrimaryMonitor>>,
) {
    let Ok(mut window) = windows.single_mut() else {
        return;
    };
    let (mut width, mut height) = EDITOR_WINDOW;
    if let Some(monitor) = monitors.iter().next() {
        let scale = monitor.scale_factor.max(0.5) as f32;
        let max_w = monitor.physical_width as f32 / scale * 0.9;
        let max_h = monitor.physical_height as f32 / scale * 0.9;
        let fit = (max_w / width).min(max_h / height).min(1.0);
        width *= fit;
        height *= fit;
    }
    window.resolution.set(width.round(), height.round());
    window.position =
        bevy::window::WindowPosition::Centered(bevy::window::MonitorSelection::Current);
}

/// The browser has no OS window to resize; the canvas is sized by the page.
#[cfg(target_arch = "wasm32")]
fn size_for_editor() {}

/// Marker resource: splash should immediately transition back to editor
/// (e.g. project opened via File menu).
#[derive(Resource)]
pub struct PendingProjectReopen;
