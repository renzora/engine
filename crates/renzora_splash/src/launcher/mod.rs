//! The splash **dashboard**: a top bar with the page tabs, one page at a time,
//! and a strip along the bottom, all standing on the wave backdrop
//! (`waves.rs`).
//!
//! It was a launcher: a search field, two buttons and a recents list. That is
//! now the *Projects* page, one of several, because everything else a launcher
//! is for (signing in, installing a plugin, reading what shipped) had no home
//! but the editor, and every one of them is something you want to do *before*
//! you open a project. Installing a plugin especially: plugins load from the
//! engine's own `plugins/` directory at startup, so installing one from inside
//! a project only takes effect on the next launch you are already standing in.
//!
//! Pages have no panel of their own: they sit straight on the sky, and only
//! cards are frosted glass. Keep surfaces translucent, the ribbons are the
//! theme.
//!
//! Renders while in [`SplashState::Splash`].
//!
//! **Every clickable node here carries an explicit [`BLOCK`].** Every UI node
//! starts as `PASS_THROUGH`, so a node that does not say otherwise does not
//! capture the pointer, it lets the
//! press fall through to every node behind it that also contains the cursor,
//! ancestors included. That is what made clicking the ✕ on a recents row both
//! remove the entry *and* open the project (GH #82). It also used to hand the
//! press to the whole-window drag handle, because the splash root *was* the drag
//! handle; the dashboard's drag handle is the top bar alone, so the page host
//! blocks instead: a press on its empty background does nothing, rather than
//! picking the window up.

use bevy::ecs::world::CommandQueue;
use bevy::prelude::*;
use bevy::time::Real;

use renzora_ui::font::EmberFonts;
use renzora_ui::interaction::{BLOCK, PASS_THROUGH};
use renzora_ui::UiInteraction;

use crate::github::GithubStats;
use crate::releases::poll_releases;
use crate::SplashState;

pub(crate) mod account;
pub(crate) mod changelog;
pub(crate) mod chrome;
pub(crate) mod fields;
pub(crate) mod language;
pub(crate) mod pager;
pub(crate) mod projects;
pub(crate) mod rust_setup;
pub(crate) mod sections;
pub mod style;

pub use sections::{
    register_splash_section, ActiveSection, SectionBuilder, SplashSection, SplashSections,
};

#[derive(Component)]
pub(crate) struct SplashRoot;

/// Smoothed real-time FPS shown in the status strip. The splash is GPU-light, so
/// this is a baseline for "is the app/window itself smooth?" to compare against
/// the editor's much heavier per-frame render cost.
#[derive(Resource, Default)]
pub(crate) struct SplashFps(pub f32);

pub(crate) fn register(app: &mut App) {
    app.init_resource::<SplashFps>()
        .init_resource::<SplashSections>()
        .init_resource::<ActiveSection>()
        // Owned by `renzora_rust_script`, which registers both as well. Done here
        // too so the Install button has somewhere to write in a build without
        // that crate (the web), where the strip simply never shows.
        .init_resource::<renzora_platform_api::RustToolchain>()
        .add_message::<renzora_platform_api::RustToolchainAnswer>();

    // The built-in pages register through the same door a plugin uses.
    projects::register(app);
    changelog::register(app);

    app.add_systems(
        Update,
        (
            // Only has work while the marker is present; the condition is the
            // body's own early return.
            reopen_last_project.run_if(resource_exists::<crate::PendingProjectReopen>),
            native_splash_poll.run_if(in_state(SplashState::Splash)),
            poll_releases.run_if(in_state(SplashState::Splash)),
            update_fps.run_if(in_state(SplashState::Splash)),
            // `manage_splash` is exclusive (`&mut World`) and ran every frame for
            // the editor's entire life to rediscover "no splash, nothing to do".
            //
            // It costs about the ~18 µs it measures — MEASURED, after an earlier
            // version of this comment claimed the exclusive-system scheduling
            // barrier made it "cost far more than it measures". Gating all three
            // splash pollers moved `main app` 0.147 ms, inside the ±0.36 ms noise
            // floor, while the splash zones fell by exactly their own measured
            // total. So don't hunt exclusive systems expecting outsized wins; the
            // reason to gate this one is that it is 100% waste, not that it is big.
            //
            // The condition is an `or`, not a plain `in_state`, because this system
            // both *builds and tears down*: on leaving `Splash` it must still get
            // one pass to despawn `SplashRoot`. Gating on state alone would strand
            // the splash UI in the editor forever. Once torn down, neither arm
            // holds and it stops for good — self-clearing, no flag needed.
            //
            // `rebuild_section` is chained after it so the page host exists on the
            // frame the dashboard is built, rather than one frame later.
            (manage_splash, sections::rebuild_section).chain().run_if(
                in_state(SplashState::Splash).or_else(any_with_component::<SplashRoot>),
            ),
            // Click handlers for the dashboard's own buttons. Every button they
            // read lives under a `SplashRoot`, so with no dashboard there is
            // nothing they could see; skipping them keeps five idle starts off
            // every editor frame.
            (
                (sections::nav_click, sections::glide_to_section).chain(),
                chrome::window_btn_click,
                chrome::drag_handle,
                chrome::resize_zone_click,
                chrome::url_click,
                rust_setup::install_click,
            )
                .run_if(any_with_component::<SplashRoot>),
            #[cfg(target_arch = "wasm32")]
            collect_web_project_pick,
        ),
    );

    projects::systems(app);
    account::systems(app);
    pager::systems(app);
    fields::systems(app);
    language::systems(app);
}

fn native_splash_poll(mut stats: ResMut<GithubStats>) {
    stats.poll();
}

/// Exponentially-smoothed real FPS, updated only while the splash is shown.
fn update_fps(time: Res<Time<Real>>, mut fps: ResMut<SplashFps>) {
    let dt = time.delta_secs();
    if dt > 0.0 {
        let instant = 1.0 / dt;
        fps.0 = if fps.0 <= 0.0 { instant } else { fps.0 * 0.9 + instant * 0.1 };
    }
}

fn reopen_last_project(
    mut commands: Commands,
    reopen: Option<Res<crate::PendingProjectReopen>>,
    mut next_state: ResMut<NextState<SplashState>>,
) {
    if reopen.is_some() {
        commands.remove_resource::<crate::PendingProjectReopen>();
        next_state.set(SplashState::Loading);
    }
}

// ── Lifecycle ────────────────────────────────────────────────────────────────

/// Spawn the dashboard while the splash is the screen, tear it down when it
/// isn't, and rebuild it when the active language changes.
///
/// The rebuild is why this reads `lang::revision()`. Every string on the
/// dashboard is resolved through `lang::t()` at *build* time and baked into a
/// `Text`, so picking a language from the rail footer changed the shared table
/// and left the screen exactly as it was: the picker did not even re-tick
/// itself. Rebuilding is the same answer the editor chrome reaches for
/// (`renzora_shell::relocalize_on_language_change`), and doing it here rather
/// than from a separate despawn system means the respawn happens in the same
/// pass, so there is no blank frame in between.
///
/// The counter is bumped by every pack registration too, so it ticks several
/// times while the language runtime loads its built-ins; the first observed
/// value is swallowed rather than treated as a change.
fn manage_splash(world: &mut World, mut last_rev: Local<u64>, mut seen_once: Local<bool>) {
    let want = matches!(world.resource::<State<SplashState>>().get(), SplashState::Splash);
    let mut q = world.query_filtered::<Entity, With<SplashRoot>>();
    let mut existing: Vec<Entity> = q.iter(world).collect();

    let rev = renzora_lang_api::revision();
    let language_changed = if *last_rev != rev {
        *last_rev = rev;
        std::mem::replace(&mut *seen_once, true)
    } else {
        false
    };
    if language_changed && want {
        for e in existing.drain(..) {
            world.entity_mut(e).despawn();
        }
    }

    if want && existing.is_empty() {
        if world.get_resource::<EmberFonts>().is_none() {
            return;
        }
        let fonts = world.resource::<EmberFonts>().clone();
        // Read out of the page registry here: `spawn_splash` has only `Commands`
        // and cannot see a resource.
        let tabs = sections::rail_entries(world);
        let mut queue = CommandQueue::default();
        {
            let mut commands = Commands::new(&mut queue, world);
            spawn_splash(&mut commands, &fonts, &tabs);
        }
        queue.apply(world);
    } else if !want && !existing.is_empty() {
        for e in existing {
            world.entity_mut(e).despawn();
        }
    }
}

fn spawn_splash(commands: &mut Commands, fonts: &EmberFonts, tabs: &[sections::RailEntry]) {
    // No background: the backdrop is drawn by the camera underneath all UI
    // (see `waves.rs`), and anything opaque here would hide it. Nothing else
    // is behind the launcher; the editor's chrome is built after it closes.
    let root = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                right: Val::Px(0.0),
                bottom: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                ..default()
            },
            GlobalZIndex(500),
            // Blocks so a press on the dashboard cannot reach anything behind it,
            // but carries no drag handle any more — that is the title bar's.
            BLOCK,
            UiInteraction::default(),
            SplashRoot,
            Name::new("splash-root"),
        ))
        .id();

    let waves = commands
        .spawn((
            fullscreen_abs(),
            PASS_THROUGH,
            crate::waves::WaveView,
            // Drawn by the camera, so the cards can frost it.
            crate::waves::WaveOnCamera,
            Name::new("splash-waves"),
        ))
        .id();

    // The selected project's picture, drawn by the waves under their ribbons.
    projects::bind_hero(commands, waves);

    let shell = build_shell(commands, fonts, tabs);

    commands.entity(root).add_children(&[waves, shell]);
    // The OS frame brings its own edges.
    if !renzora_shell_api::EDITOR_OS_FRAME {
        chrome::build_resize_zones(commands, root);
    }
}

fn fullscreen_abs() -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: Val::Px(0.0),
        top: Val::Px(0.0),
        right: Val::Px(0.0),
        bottom: Val::Px(0.0),
        ..default()
    }
}

/// Top bar over page over bottom strip.
fn build_shell(commands: &mut Commands, fonts: &EmberFonts, tabs: &[sections::RailEntry]) -> Entity {
    let shell = commands
        .spawn((
            Node {
                flex_grow: 1.0,
                width: Val::Percent(100.0),
                // See `sections::build_page_host`: every node between the window
                // and a page's scroll view has to be allowed to shrink below its
                // content, or a tall page grows the whole column instead of
                // scrolling inside it.
                min_height: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                ..default()
            },
            PASS_THROUGH,
            Name::new("splash-shell"),
        ))
        .id();

    let title_bar = chrome::build_title_bar(commands, fonts, tabs);

    let body = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();
    // The side padding is inside the host's scroll column.
    let host = sections::build_page_host(commands);
    commands.entity(body).add_child(host);

    let status = account::build_status_bar(commands, fonts);
    // Above the page rather than inside it, so it is seen whichever page is
    // open. See `rust_setup`.
    let rust_strip = rust_setup::build_strip(commands, fonts);

    commands.entity(shell).add_children(&[title_bar, rust_strip, body, status]);
    shell
}

// ── Entering a project ───────────────────────────────────────────────────────

pub(crate) fn enter_project(world: &mut World, project: crate::project::CurrentProject) {
    // Asks about the project's own plugins, and may relaunch instead of
    // returning. Records the project in recents, so only the web does that here.
    #[cfg(not(target_arch = "wasm32"))]
    if !crate::project_plugins::admit(world, &project.path) {
        return;
    }
    #[cfg(target_arch = "wasm32")]
    if let Some(mut cfg) = world.get_resource_mut::<crate::config::AppConfig>() {
        cfg.add_recent_project(project.path.clone());
        let _ = cfg.save();
    }
    world.insert_resource(project);
    // Straight into loading. This used to insert an `Aperture` and let a
    // spectral iris close over the cinematic for 0.55s first; picking a project
    // is a decision already made, so the animation was 0.55s of nothing between
    // the click and the work.
    world.resource_mut::<NextState<SplashState>>().set(SplashState::Loading);
}

/// Finish a web Open Project once the browser's picker has resolved.
///
/// The desktop path is a single blocking call — `rfd` opens the dialog and
/// returns the chosen path. The browser's picker cannot work that way: it
/// resolves whenever the user gets round to choosing, which is no particular
/// frame. So the click only *starts* the pick, and this collects the result on
/// whichever frame it lands.
#[cfg(target_arch = "wasm32")]
fn collect_web_project_pick(mut commands: Commands) {
    let Some(picked) = renzora_webfs::take_picked_project() else {
        return;
    };
    commands.queue(move |world: &mut World| {
        let root = std::path::PathBuf::from(&picked.name);
        let config: crate::project::ProjectConfig = match picked.project_toml {
            Some(ref toml_src) => match toml::from_str(toml_src) {
                Ok(c) => c,
                Err(e) => {
                    error!("[webfs] project.toml is not valid: {e}");
                    return;
                }
            },
            // A new project. Mirrors the desktop `create_project`: the same
            // config, the same `scenes/` + `plugins/` skeleton, and the same
            // empty interim-BSN scene, so a project made in the browser opens
            // on the desktop and vice versa.
            None => {
                let config = crate::project::ProjectConfig {
                    name: picked.name.clone(),
                    version: "0.1.0".to_string(),
                    created_with: Some(renzora_platform_api::version::ENGINE_VERSION.to_string()),
                    main_scene: "scenes/main.bsn".to_string(),
                    ..Default::default()
                };
                let Ok(toml_src) = toml::to_string_pretty(&config) else {
                    error!("[webfs] could not serialize the new project config");
                    return;
                };
                // Fire-and-forget: these are local writes that land in
                // milliseconds, and the editor reads scenes lazily through the
                // same cache. If a very early read ever beats the write, it
                // shows as a missing main.bsn on first entry and is fixed by
                // awaiting these before entering.
                // No `plugins/`: the folder appears with a project's first
                // plugin, and the web loads none at all.
                renzora_webfs::spawn_write_text(
                    root.join("scenes").join("main.bsn"),
                    "// renzora interim bsn v1\n".to_string(),
                );
                renzora_webfs::spawn_write_text(root.join("project.toml"), toml_src);
                info!("[webfs] created project '{}'", picked.name);
                config
            }
        };
        // The browser hands back a directory HANDLE, never a path, so the only
        // identifier available is the folder's own name. Everything that reads
        // `CurrentProject::path` on the web is therefore addressing the picked
        // directory relatively — which is exactly what the handle wants anyway.
        let project = crate::project::CurrentProject {
            path: root,
            config,
        };
        info!("[webfs] opening project '{}'", picked.name);
        enter_project(world, project);
    });
}
