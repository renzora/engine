//! "File > New Plugin", also in the Assets panel's create menu: name a plugin,
//! pick a template, and it is written to `<project>/plugins/<name>/` and opened
//! in the code editor. The templates and the writing are
//! `renzora_plugin_build::templates`.

use bevy::prelude::*;

use renzora_plugin_build::templates::{create, refuse, TEMPLATES};
use renzora_shell_api::create_menu::{CreateMenuItem, RegisterCreateMenuItem};
use renzora_ui::font::{ui_font, EmberFonts};
use renzora_ui::reactive::Bound;
use renzora_ui::theme::{rgb, text_muted, text_primary, warn_amber};
use renzora_ui::widgets::{button, overlay_sized, radio_group, text_input, EmberTextInput};
use renzora_ui::UiInteraction;

use crate::plugin_install::{button_row, notice_overlay, paragraph, DismissOverlayBtn};

/// Asks for the dialog next frame. Both ways in are a click on a menu, and an
/// overlay spawned on the frame of a press is closed by the rule that a click
/// outside one dismisses it.
#[derive(Resource)]
struct OpenRequest;

/// The open dialog. Forgotten once its overlay is gone.
#[derive(Resource)]
struct Dialog {
    root: Entity,
    name: Entity,
    template: Entity,
    note: Entity,
}

#[derive(Component)]
struct CreateBtn;

pub(crate) fn register(app: &mut App) {
    app.register_create_menu_item(
        // No starter: a plugin is a folder, so this only ever opens the dialog.
        CreateMenuItem::new("plugin", "my_plugin", "rs", |_| String::new())
            .label("assets.new.plugin", "Plugin")
            .subtitle("assets.new.plugin_sub", "Rust code that extends the engine or the editor")
            .icon("plug")
            .folder("plugins")
            .opens(request),
    );
    app.add_systems(
        Update,
        (
            open_dialog.run_if(resource_exists::<OpenRequest>),
            drive_dialog.run_if(resource_exists::<Dialog>),
        ),
    );
}

pub(crate) fn request(world: &mut World) {
    if world.contains_resource::<renzora_project_api::CurrentProject>() {
        world.insert_resource(OpenRequest);
    } else {
        notice_overlay(world, "No Project Open", "A plugin is made in a project. Open one first.", false);
    }
}

fn open_dialog(mouse: Res<ButtonInput<MouseButton>>, fonts: Option<Res<EmberFonts>>, mut commands: Commands) {
    if mouse.just_pressed(MouseButton::Left) {
        return;
    }
    commands.remove_resource::<OpenRequest>();
    let Some(fonts) = fonts else { return };

    let (root, content) = overlay_sized(&mut commands, &fonts, "New Plugin", 560.0, 340.0, true);
    let name = text_input(&mut commands, &fonts.ui, "Name", "my_plugin");
    let note = paragraph(&mut commands, &fonts, "", rgb(text_muted()));
    let heading = commands
        .spawn((
            Text::new("Start from"),
            ui_font(&fonts.ui, 11.0),
            TextColor(rgb(text_primary())),
            Node { margin: UiRect::vertical(Val::Px(8.0)), ..default() },
        ))
        .id();
    let labels: Vec<&str> = TEMPLATES.iter().map(|t| t.label).collect();
    let template = radio_group(&mut commands, &fonts.ui, &labels, 0);
    // One per line: the widget lays its options out in a row.
    commands.entity(template).insert((
        Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(8.0), ..default() },
        Bound(0usize),
    ));

    let cancel = button(&mut commands, &fonts.ui, "Cancel");
    commands.entity(cancel).insert(DismissOverlayBtn(root));
    let create = button(&mut commands, &fonts.ui, "Create Plugin");
    commands.entity(create).insert(CreateBtn);
    let buttons = button_row(&mut commands, &[cancel, create]);
    commands.entity(content).add_children(&[name, note, heading, template, buttons]);

    // Ready to type over: the name in it is only an example.
    commands.queue(move |world: &mut World| {
        if let Some(mut input) = world.get_mut::<EmberTextInput>(name) {
            input.focused = true;
            input.select_all = true;
        }
    });
    commands.insert_resource(Dialog { root, name, template, note });
}

/// Say under the field where the plugin will go or why it cannot be called that,
/// and create it when asked.
#[allow(clippy::too_many_arguments)]
fn drive_dialog(
    dialog: Res<Dialog>,
    project: Option<Res<renzora_project_api::CurrentProject>>,
    inputs: Query<&EmberTextInput>,
    choices: Query<&Bound<usize>>,
    pressed: Query<&UiInteraction, (With<CreateBtn>, Changed<UiInteraction>)>,
    keys: Res<ButtonInput<KeyCode>>,
    mut notes: Query<(&mut Text, &mut TextColor)>,
    mut commands: Commands,
) {
    let (Ok(input), Some(project)) = (inputs.get(dialog.name), project) else {
        commands.remove_resource::<Dialog>();
        return;
    };
    let plugins = renzora_plugin_build::project::plugins_dir(&project.path);
    let name = input.value.trim().to_string();
    let problem = refuse(&plugins, &name);
    if let Ok((mut text, mut color)) = notes.get_mut(dialog.note) {
        let (line, tint) = match problem {
            Some(why) => (why.to_string(), rgb(warn_amber())),
            None => (format!("Goes into this project, at plugins/{name}"), rgb(text_muted())),
        };
        if text.0 != line {
            text.0 = line;
            color.0 = tint;
        }
    }

    let asked = pressed.iter().any(|i| *i == UiInteraction::Pressed) || keys.just_pressed(KeyCode::Enter);
    if !asked || problem.is_some() {
        return;
    }
    let template = &TEMPLATES[choices.get(dialog.template).map_or(0, |c| c.0).min(TEMPLATES.len() - 1)];
    commands.entity(dialog.root).despawn();
    commands.remove_resource::<Dialog>();
    commands.queue(move |world: &mut World| match create(&plugins, &name, template) {
        Ok(dir) => {
            renzora_log_api::console_info("Plugins", format!("Created {}", dir.display()));
            renzora_editor_framework::open_asset_tab(
                world,
                &dir.join("src").join("lib.rs"),
                renzora_shell_api::DocTabKind::Script,
            );
        }
        Err(e) => notice_overlay(world, "Plugin Not Created", &format!("Couldn't create {name}: {e}"), false),
    });
}
