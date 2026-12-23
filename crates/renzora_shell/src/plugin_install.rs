//! "File > Install Plugin": put a plugin's source folder where the editor loads
//! plugins from.
//!
//! Flow: pick the folder, confirm (a plugin is native code with the editor's
//! privileges), copy, offer the restart that loads it. It goes into the open
//! project unless "Use in all projects" is ticked, or there is no project.
//!
//! A folder rather than a library, because source is what a plugin is shipped
//! as: the editor compiles it against its own engine build. This used to copy a
//! loose `.dll` into `plugins/`, which nothing has looked for since plugins
//! became folders.

use std::path::PathBuf;

use bevy::ecs::world::CommandQueue;
use bevy::prelude::*;

use renzora_ui::font::{ui_font, EmberFonts};
use renzora_ui::theme::{rgb, text_primary};
use renzora_ui::widgets::{button, overlay_sized};
use renzora_ui::UiInteraction;

/// The picked folder awaiting confirmation. Lives only while the confirm
/// overlay is up; its buttons despawn with the overlay, so a stale resource
/// (overlay dismissed via Escape/backdrop) is inert and simply replaced by
/// the next "Install Plugin" invocation.
#[derive(Resource)]
pub(crate) struct PendingPluginInstall {
    source: PathBuf,
    name: String,
    /// The open project's `plugins/`, when there is one.
    project_plugins: Option<PathBuf>,
    /// The "Use in all projects" checkbox, when there is a choice.
    all_projects: Option<Entity>,
    overlay: Entity,
}

#[derive(Component)]
pub(crate) struct InstallConfirmBtn;

/// Closes the given overlay root (Cancel / OK buttons).
#[derive(Component)]
pub(crate) struct DismissOverlayBtn(pub(crate) Entity);

/// "Restart Now" on a notice.
#[derive(Component)]
pub(crate) struct RestartBtn;

/// `File > Install Plugin` on the web, which has no dynamic loading, no
/// `plugins/` folder and no synchronous file picker. The menu entry stays
/// (removing it would mean `#[cfg]` on an element inside the `vec![]` that
/// builds the File menu, which isn't stable) and says why instead.
#[cfg(target_arch = "wasm32")]
pub(crate) fn open_install_dialog(world: &mut World) {
    notice_overlay(
        world,
        "Not Available on the Web",
        "Plugins are native code the editor compiles. The web build cannot load \
         them: install plugins in the desktop editor.",
        false,
    );
}

/// `File > Install Plugin`.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn open_install_dialog(world: &mut World) {
    use renzora_plugin_build::{is_native_source, project};

    let Some(source) = rfd::FileDialog::new().set_title("Select a plugin's folder").pick_folder() else {
        return;
    };
    if !is_native_source(&source) {
        notice_overlay(
            world,
            "Not a Plugin",
            &format!(
                "{} is not a plugin's folder. A plugin has a Cargo.toml with crate-type = [\"dylib\"] \
                 and a src/lib.rs.",
                source.display()
            ),
            false,
        );
        return;
    }
    let Some(name) = project::package_name(&source) else {
        notice_overlay(
            world,
            "Not a Plugin",
            "Its Cargo.toml gives no usable name. A plugin's name starts with a letter and has only \
             letters, digits, - and _.",
            false,
        );
        return;
    };
    confirm_overlay(world, source, name);
}

/// The security prompt: what's being installed, where it goes, and what that
/// means, with explicit Cancel / Install buttons.
#[cfg(not(target_arch = "wasm32"))]
fn confirm_overlay(world: &mut World, source: PathBuf, name: String) {
    let Some(fonts) = world.get_resource::<EmberFonts>().cloned() else {
        return;
    };
    let project_plugins = world
        .get_resource::<renzora_project_api::CurrentProject>()
        .map(|p| renzora_platform_api::project_plugins_dir(&p.path));
    let installed = |plugins: Option<PathBuf>| plugins.is_some_and(|p| p.join(&name).exists());
    let in_project = installed(project_plugins.clone());
    let in_all = installed(renzora_platform_api::plugins_dir());

    let mut queue = CommandQueue::default();
    let mut commands = Commands::new(&mut queue, world);
    let (root, content) = overlay_sized(&mut commands, &fonts, "Install Plugin", 560.0, 300.0, true);

    let mut kids = vec![
        info_row(&mut commands, &fonts, "Plugin", &name),
        info_row(&mut commands, &fonts, "From", &source.display().to_string()),
    ];
    // Starts where the plugin already is, so installing a newer copy does not
    // quietly leave two.
    let all_projects = project_plugins.is_some().then(|| {
        let (row, check) = check_row(&mut commands, &fonts, "Use in all projects", in_all && !in_project);
        kids.push(row);
        check
    });
    let already = match (in_project, in_all) {
        (true, true) => Some("This project and your editor each have a copy already. The one you install over is replaced."),
        (true, false) => Some("This project already has it. Installing it here replaces that copy and any changes made to it."),
        (false, true) => Some("It is already installed for all projects. Installing it there again replaces that copy."),
        (false, false) => None,
    };
    if let Some(text) = already {
        kids.push(paragraph(&mut commands, &fonts, text, rgb((230, 200, 110))));
    }
    kids.push(paragraph(
        &mut commands,
        &fonts,
        "Plugins are native code and run with the same privileges as the editor: they can read and write \
         anything you can. Only install plugins from sources you trust.",
        rgb((230, 110, 110)),
    ));

    let cancel = button(&mut commands, &fonts.ui, "Cancel");
    commands.entity(cancel).insert(DismissOverlayBtn(root));
    let install = button(&mut commands, &fonts.ui, "Install Plugin");
    commands.entity(install).insert(InstallConfirmBtn);
    kids.push(button_row(&mut commands, &[cancel, install]));

    commands.entity(content).add_children(&kids);
    queue.apply(world);

    world.insert_resource(PendingPluginInstall { source, name, project_plugins, all_projects, overlay: root });
}

/// Confirm / dismiss / restart button handling. Runs every frame in the editor
/// shell; the queries are empty unless one of these overlays is open.
pub(crate) fn install_buttons(
    confirm: Query<&UiInteraction, (With<InstallConfirmBtn>, Changed<UiInteraction>)>,
    dismiss: Query<(&UiInteraction, &DismissOverlayBtn), Changed<UiInteraction>>,
    restart: Query<&UiInteraction, (With<RestartBtn>, Changed<UiInteraction>)>,
    checks: Query<&renzora_ui::reactive::Bound<bool>>,
    pending: Option<Res<PendingPluginInstall>>,
    fonts: Option<Res<EmberFonts>>,
    mut commands: Commands,
) {
    if restart.iter().any(|i| *i == UiInteraction::Pressed) {
        commands.insert_resource(renzora_project_api::RequestEditorRestart);
    }
    for (interaction, btn) in &dismiss {
        if *interaction == UiInteraction::Pressed {
            commands.entity(btn.0).despawn();
            commands.remove_resource::<PendingPluginInstall>();
        }
    }

    if !confirm.iter().any(|i| *i == UiInteraction::Pressed) {
        return;
    }
    let (Some(pending), Some(fonts)) = (pending, fonts) else {
        return;
    };
    commands.entity(pending.overlay).despawn();
    commands.remove_resource::<PendingPluginInstall>();

    let everywhere = pending.all_projects.and_then(|e| checks.get(e).ok()).is_none_or(|on| on.0);
    match install(&pending, everywhere) {
        Ok(dest) => {
            renzora_log_api::console_info("Plugins", format!("Installed {}", dest.display()));
            let body = format!("{} was installed. Restart the editor to load it.", pending.name);
            spawn_notice(&mut commands, &fonts, "Plugin Installed", &body, true);
        }
        Err(e) => {
            let body = format!("Couldn't install {}: {e}", pending.name);
            spawn_notice(&mut commands, &fonts, "Install Failed", &body, false);
        }
    }
}

/// Copy the plugin where it was asked to go, and record that the user trusts it:
/// they picked it and confirmed, which is all that opening a project asks for.
#[cfg(not(target_arch = "wasm32"))]
fn install(pending: &PendingPluginInstall, everywhere: bool) -> std::io::Result<PathBuf> {
    use renzora_plugin_build::project;

    // `plugins_dir` rather than `plugins/` beside the executable. Inside a macOS
    // `.app` that folder is sealed by the bundle's signature: a copy into it
    // succeeds and the app is refused the next time it is checked.
    let plugins = pending
        .project_plugins
        .clone()
        .filter(|_| !everywhere)
        .or_else(renzora_platform_api::plugins_dir)
        .ok_or_else(|| std::io::Error::other("the editor's plugins folder could not be found"))?;
    let dest = plugins.join(&pending.name);
    project::copy_source(&pending.source, &dest, true)?;
    project::trust(&dest)?;
    Ok(dest)
}

/// Never reached: the web never opens the dialog that leads here.
#[cfg(target_arch = "wasm32")]
fn install(_: &PendingPluginInstall, _: bool) -> std::io::Result<PathBuf> {
    Err(std::io::ErrorKind::Unsupported.into())
}

// ── Small UI helpers, shared with `new_plugin` ───────────────────────────────

#[cfg(not(target_arch = "wasm32"))]
fn info_row(commands: &mut Commands, fonts: &EmberFonts, label: &str, value: &str) -> Entity {
    let row = commands
        .spawn(Node {
            flex_direction: FlexDirection::Row,
            column_gap: Val::Px(10.0),
            ..default()
        })
        .id();
    let l = commands
        .spawn((
            Text::new(label),
            ui_font(&fonts.ui, 11.0),
            TextColor(rgb(renzora_ui::theme::text_muted())),
            Node {
                width: Val::Px(70.0),
                flex_shrink: 0.0,
                ..default()
            },
        ))
        .id();
    let v = commands
        .spawn((
            Text::new(value),
            ui_font(&fonts.mono, 11.0),
            TextColor(rgb(text_primary())),
        ))
        .id();
    commands.entity(row).add_children(&[l, v]);
    row
}

/// A checkbox with its label beside it. Returns `(row, checkbox)`.
#[cfg(not(target_arch = "wasm32"))]
fn check_row(commands: &mut Commands, fonts: &EmberFonts, text: &str, on: bool) -> (Entity, Entity) {
    let row = commands
        .spawn(Node {
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: Val::Px(8.0),
            margin: UiRect::top(Val::Px(6.0)),
            ..default()
        })
        .id();
    let check = renzora_ui::widgets::checkbox(commands, on);
    let label = commands
        .spawn((Text::new(text), ui_font(&fonts.ui, 11.0), TextColor(rgb(text_primary()))))
        .id();
    commands.entity(row).add_children(&[check, label]);
    (row, check)
}

pub(crate) fn paragraph(commands: &mut Commands, fonts: &EmberFonts, text: &str, color: Color) -> Entity {
    commands
        .spawn((
            Text::new(text),
            ui_font(&fonts.ui, 11.0),
            TextColor(color),
            Node {
                margin: UiRect::top(Val::Px(6.0)),
                ..default()
            },
        ))
        .id()
}

/// Buttons at the right-hand end of an overlay.
pub(crate) fn button_row(commands: &mut Commands, buttons: &[Entity]) -> Entity {
    let row = commands
        .spawn(Node {
            flex_direction: FlexDirection::Row,
            justify_content: JustifyContent::FlexEnd,
            column_gap: Val::Px(8.0),
            margin: UiRect::top(Val::Px(8.0)),
            ..default()
        })
        .id();
    commands.entity(row).add_children(buttons);
    row
}

/// A small info/error overlay with an OK button (exclusive-world entry).
pub(crate) fn notice_overlay(world: &mut World, title: &str, body: &str, offer_restart: bool) {
    let Some(fonts) = world.get_resource::<EmberFonts>().cloned() else {
        return;
    };
    let mut queue = CommandQueue::default();
    let mut commands = Commands::new(&mut queue, world);
    spawn_notice(&mut commands, &fonts, title, body, offer_restart);
    queue.apply(world);
}

fn spawn_notice(commands: &mut Commands, fonts: &EmberFonts, title: &str, body: &str, offer_restart: bool) {
    let (root, content) = overlay_sized(commands, fonts, title, 460.0, 170.0, true);
    let text = paragraph(commands, fonts, body, rgb(text_primary()));
    let ok = button(commands, &fonts.ui, if offer_restart { "Later" } else { "OK" });
    commands.entity(ok).insert(DismissOverlayBtn(root));
    let mut buttons = vec![ok];
    if offer_restart {
        let restart = button(commands, &fonts.ui, "Restart Now");
        commands.entity(restart).insert((RestartBtn, DismissOverlayBtn(root)));
        buttons.push(restart);
    }
    let row = button_row(commands, &buttons);
    commands.entity(content).add_children(&[text, row]);
}
