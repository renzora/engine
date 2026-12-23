//! Building the project plugin whose file is open: the toolbar's Build button,
//! the build that follows a save, and what the compiler said.
//!
//! The build is only ever compiled here, never loaded. A plugin's systems are in
//! the running schedule and cannot be taken back out, so the editor picks a new
//! build up when it restarts, and says so. The game is a process of its own and
//! has it on the next Play.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;

use bevy::prelude::*;

use renzora_diagnostics_api::content_problems::{ContentProblem, ContentProblems, ProblemSeverity};
use renzora_editor_framework::{EditorSettings, SplashState};
use renzora_log_api::{console_error, console_info, console_warn};
use renzora_native_plugin::prebuild::{rebuild, InstalledBuild};
use renzora_plugin_build::project::plugin_containing;
use renzora_project_api::{CurrentProject, PluginBuilds, RequestEditorRestart};
use renzora_ui::font::{icon_text, ui_font, EmberFonts};
use renzora_ui::interaction::{BLOCK, PASS_THROUGH};
use renzora_ui::reactive::tracked::{bind_display, bind_text};
use renzora_ui::theme::{accent, rgb, text_primary};
use renzora_ui::UiInteraction;

use crate::state::CodeEditorState;

type Outcome = Result<InstalledBuild, String>;

/// The build under way and the ones after it. One at a time: a compile already
/// uses the whole machine.
#[derive(Resource, Default)]
struct Queue {
    running: Option<(PathBuf, JoinHandle<Outcome>)>,
    waiting: Vec<PathBuf>,
    /// Which files each plugin's last build put problems on, so the next one
    /// can take them off again.
    reported: BTreeMap<PathBuf, Vec<String>>,
}

impl Queue {
    /// Ask for a build. One already waiting will read the new source anyway; one
    /// already running may have read the old, so it goes again.
    fn ask(&mut self, plugin: PathBuf) {
        if !self.waiting.contains(&plugin) {
            self.waiting.push(plugin);
        }
    }
}

#[derive(Component)]
struct BuildBtn;

#[derive(Component)]
struct RestartBtn;

pub(crate) fn register(app: &mut App) {
    app.init_resource::<Queue>().init_resource::<PluginBuilds>().add_systems(
        Update,
        (
            (build_click, restart_click).in_set(renzora_ui::UiInteractionReactions),
            (build_saved, drive).chain(),
        )
            .run_if(in_state(SplashState::Editor)),
    );
}

/// The plugin the active file is in.
fn active_plugin(state: &CodeEditorState) -> Option<PathBuf> {
    plugin_containing(&state.open_files.get(state.active_tab?)?.path)
}

fn name_of(plugin: &Path) -> String {
    plugin.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// Build, and Restart to load once something has been built.
pub(crate) fn toolbar_buttons(commands: &mut Commands, fonts: &EmberFonts) -> [Entity; 2] {
    let build = toolbar_button(commands, fonts, "hammer", BuildBtn);
    bind_display(commands, build.0, |w| w.get_resource::<CodeEditorState>().is_some_and(|s| active_plugin(s).is_some()));
    bind_text(commands, build.1, |w| {
        if w.get_resource::<PluginBuilds>().is_some_and(|b| !b.building.is_empty()) {
            renzora_lang_api::t_or("code.building_plugin", "Building...")
        } else {
            renzora_lang_api::t_or("code.build_plugin", "Build Plugin")
        }
    });
    let restart = toolbar_button(commands, fonts, "arrow-clockwise", RestartBtn);
    bind_display(commands, restart.0, |w| {
        w.get_resource::<PluginBuilds>().is_some_and(|b| b.building.is_empty() && !b.ready.is_empty())
    });
    bind_text(commands, restart.1, |_| renzora_lang_api::t_or("code.restart_to_load", "Restart to Load"));
    [build.0, restart.0]
}

fn toolbar_button(commands: &mut Commands, fonts: &EmberFonts, icon: &str, marker: impl Component) -> (Entity, Entity) {
    let btn = commands
        .spawn((
            Node {
                height: Val::Px(20.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                column_gap: Val::Px(4.0),
                padding: UiRect::horizontal(Val::Px(8.0)),
                border_radius: BorderRadius::all(Val::Px(4.0)),
                flex_shrink: 0.0,
                display: Display::None,
                ..default()
            },
            BackgroundColor(rgb(accent()).with_alpha(0.22)),
            UiInteraction::default(),
            BLOCK,
            marker,
            renzora_ui::cursor_icon::HoverCursor(bevy::window::SystemCursorIcon::Pointer),
        ))
        .id();
    let glyph = icon_text(commands, &fonts.phosphor, icon, text_primary(), 11.0);
    commands.entity(glyph).insert(PASS_THROUGH);
    let label =
        commands.spawn((Text::new(""), ui_font(&fonts.ui, 12.0), TextColor(rgb(text_primary())), PASS_THROUGH)).id();
    commands.entity(btn).add_children(&[glyph, label]);
    (btn, label)
}

fn build_click(
    clicks: Query<&UiInteraction, (With<BuildBtn>, Changed<UiInteraction>)>,
    mut state: ResMut<CodeEditorState>,
    mut queue: ResMut<Queue>,
) {
    if !clicks.iter().any(|i| *i == UiInteraction::Pressed) {
        return;
    }
    let Some(plugin) = active_plugin(&state) else { return };
    // The compiler reads the disk, so what is on screen goes there first.
    for i in 0..state.open_files.len() {
        if state.open_files[i].is_modified && state.open_files[i].path.starts_with(&plugin) {
            state.save_file(i);
        }
    }
    queue.ask(plugin);
}

fn restart_click(
    clicks: Query<&UiInteraction, (With<RestartBtn>, Changed<UiInteraction>)>,
    mut state: ResMut<CodeEditorState>,
    mut commands: Commands,
) {
    if clicks.iter().any(|i| *i == UiInteraction::Pressed) {
        // The shell asks about unsaved scenes. It knows nothing of these.
        state.save_all();
        commands.insert_resource(RequestEditorRestart);
    }
}

/// Build the plugins that files were just saved in.
fn build_saved(mut state: ResMut<CodeEditorState>, settings: Res<EditorSettings>, mut queue: ResMut<Queue>) {
    // Looked at before it is taken: this runs every frame, and a mutable borrow
    // alone would wake everything that follows the state.
    if state.saved_for_build.is_empty() {
        return;
    }
    let saved = std::mem::take(&mut state.saved_for_build);
    if settings.code_build_plugins_on_save {
        for plugin in saved.iter().filter_map(|file| plugin_containing(file)) {
            queue.ask(plugin);
        }
    }
}

/// Start the next build and report the one that finished.
fn drive(
    mut queue: ResMut<Queue>,
    mut builds: ResMut<PluginBuilds>,
    mut problems: ResMut<ContentProblems>,
    project: Option<Res<CurrentProject>>,
) {
    if queue.running.is_none() && queue.waiting.is_empty() {
        return;
    }
    if queue.running.as_ref().is_some_and(|(_, build)| build.is_finished()) {
        if let Some((plugin, build)) = queue.running.take() {
            let outcome = build.join().unwrap_or_else(|_| Err("the build stopped unexpectedly".into()));
            let again = queue.waiting.contains(&plugin);
            finish(&plugin, outcome, again, &mut queue, &mut builds, &mut problems, project.as_deref());
        }
    }
    if queue.running.is_none() && !queue.waiting.is_empty() {
        let plugin = queue.waiting.remove(0);
        let dir = plugin.clone();
        queue.running = Some((plugin, std::thread::spawn(move || rebuild(&dir, &mut |_| {}))));
    }
    let building: Vec<String> =
        queue.running.iter().map(|(p, _)| p).chain(&queue.waiting).map(|p| name_of(p)).collect();
    if builds.building != building {
        builds.building = building;
    }
}

fn finish(
    plugin: &Path,
    outcome: Outcome,
    again: bool,
    queue: &mut Queue,
    builds: &mut PluginBuilds,
    problems: &mut ContentProblems,
    project: Option<&CurrentProject>,
) {
    let name = name_of(plugin);
    let mut found = BTreeMap::new();
    match outcome {
        Ok(InstalledBuild::Built) => {
            console_info("Plugins", format!("Built {name}. Play uses it now; restart the editor to load it here."));
            if !builds.ready.contains(&name) {
                builds.ready.push(name);
            }
        }
        Ok(InstalledBuild::Current) => console_info("Plugins", format!("{name} is up to date.")),
        // Saved while it compiled, and about to be built again.
        Ok(InstalledBuild::Deferred) if again => {}
        Ok(InstalledBuild::Deferred) => console_warn(
            "Plugins",
            format!("{name} was not built: it is turned off in Settings > Plugins, or this editor has no plugin SDK."),
        ),
        Ok(InstalledBuild::NeedsRust) => console_warn(
            "Plugins",
            format!("{name} was not built: Rust is not installed. Use Install Rust at the top of the start screen."),
        ),
        Err(e) => {
            console_error("Plugins", format!("{name} did not build:\n{e}"));
            let root = project.map_or_else(|| plugin.to_path_buf(), |p| p.path.clone());
            found = compiler_errors(&e, plugin, &root);
        }
    }
    for path in queue.reported.remove(plugin).unwrap_or_default() {
        if !found.contains_key(&path) {
            problems.set_severity(path, ProblemSeverity::Error, Vec::new());
        }
    }
    queue.reported.insert(plugin.to_path_buf(), found.keys().cloned().collect());
    for (path, list) in found {
        problems.set_severity(path, ProblemSeverity::Error, list);
    }
}

/// The compiler's errors by file, named the way the Problems panel names files:
/// relative to the project, with forward slashes.
///
/// Every error it gives a place in this plugin goes there. When there is none,
/// what was said goes on the plugin's `Cargo.toml` whole: a dependency that did
/// not resolve, or a build that never started, is about the plugin and not a line.
fn compiler_errors(output: &str, plugin: &Path, project: &Path) -> BTreeMap<String, Vec<ContentProblem>> {
    let slashes = |p: &Path| p.to_string_lossy().trim_start_matches(r"\\?\").replace('\\', "/");
    let inside = format!("{}/", slashes(plugin));
    let root = format!("{}/", slashes(project));
    let relative = |path: &str| path.strip_prefix(&root).unwrap_or(path).to_string();

    let mut found: BTreeMap<String, Vec<ContentProblem>> = BTreeMap::new();
    // rustc puts a blank line between one message and the next.
    for block in output.replace("\r\n", "\n").split("\n\n") {
        let Some(start) = block.lines().position(|l| l.starts_with("error")) else { continue };
        let block: Vec<&str> = block.lines().skip(start).collect();
        let place = block.iter().find_map(|line| {
            let place = slashes(Path::new(line.trim_start().strip_prefix("--> ")?));
            // From the right: a Windows path has a colon of its own.
            let mut parts = place.rsplitn(3, ':');
            let (_column, line, path) = (parts.next()?, parts.next()?, parts.next()?);
            Some((relative(path.strip_prefix(&inside).map(|_| path)?), line.parse().ok()?))
        });
        if let Some((path, line)) = place {
            found.entry(path).or_default().push(ContentProblem {
                severity: ProblemSeverity::Error,
                message: block.join("\n"),
                line: Some(line),
                node_id: None,
            });
        }
    }
    if found.is_empty() {
        let problem = ContentProblem {
            severity: ProblemSeverity::Error,
            message: output.trim().to_string(),
            line: None,
            node_id: None,
        };
        found.insert(relative(&format!("{inside}Cargo.toml")), vec![problem]);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_land_on_the_line_the_compiler_named() {
        let out = "warning: unused variable: `x`\n --> C:\\p\\plugins\\wind\\src/lib.rs:2:9\n\n\
                   error[E0425]: cannot find value `y` in this scope\n  --> C:\\p\\plugins\\wind\\src/lib.rs:12:5\n   |\n12 |     y\n   |     ^\n\n\
                   error: expected `;`\n --> C:\\p\\plugins\\wind\\src\\editor.rs:3:1\n\n\
                   error: aborting due to 2 previous errors; 1 warning emitted\n";
        let found = compiler_errors(out, Path::new(r"C:\p\plugins\wind"), Path::new(r"C:\p"));
        assert_eq!(found.keys().collect::<Vec<_>>(), ["plugins/wind/src/editor.rs", "plugins/wind/src/lib.rs"]);
        let lib = &found["plugins/wind/src/lib.rs"];
        assert_eq!((lib.len(), lib[0].line), (1, Some(12)));
        assert!(lib[0].message.starts_with("error[E0425]"));
        assert_eq!(found["plugins/wind/src/editor.rs"][0].line, Some(3));
    }

    #[test]
    fn an_error_with_no_line_in_the_plugin_is_still_shown() {
        for out in ["could not resolve `rapierr3d`", "error: bad macro\n --> C:\\sdk\\bevy.rs:1:1\n"] {
            let found = compiler_errors(out, Path::new(r"C:\p\plugins\wind"), Path::new(r"C:\p"));
            let manifest = &found["plugins/wind/Cargo.toml"];
            assert_eq!((manifest.len(), manifest[0].line), (1, None));
            assert_eq!(manifest[0].message, out.trim());
        }
    }

    #[test]
    fn a_plugin_saved_twice_is_built_once_more() {
        let mut queue = Queue::default();
        queue.ask("a".into());
        queue.ask("a".into());
        queue.ask("b".into());
        assert_eq!(queue.waiting, [PathBuf::from("a"), PathBuf::from("b")]);
    }
}
