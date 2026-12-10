//! Lua → engine actions implemented as `ScriptAction` observers.
//!
//! Scripts call these via `action("name", { ... })`. Each `action(...)` from
//! Lua fires a `ScriptAction` event; the observers below filter by `name`.
//!
//! Verbs:
//! - `hui_spawn   { template = "prefabs/foo.bsn" }`: open a UI prefab, or a
//!   `.html` template on a new canvas.
//! - `hui_despawn { template = "prefabs/foo.bsn" }`: despawn every UI opened
//!   from that prefab or template. Also accepts `name = "..."` to despawn by
//!   entity Name (markup `name="..."` attribute).
//! - `hui_hide    { name = "..." }` — `Visibility::Hidden` on the named entity.
//! - `hui_show    { name = "..." }` — `Visibility::Inherited` on the named entity.
//! - `quit` — send `AppExit::Success`.

use bevy::app::AppExit;
use bevy::prelude::*;
use renzora_scripting_api::{ScriptAction, ScriptActionValue};
use crate::game_ui::{HtmlTemplatePath, UiCanvas};

/// `action("hui_spawn", { template = "prefabs/pause_menu.bsn" })` opens a UI.
///
/// A `.bsn` is a prefab, which is how UI built in the scene is reused: make a
/// prefab of the canvas, and this spawns an instance of it, expanded by the
/// engine like any prefab a game adds. A `.html` is a template: a new
/// `UiCanvas` carrying the path, whose elements are imported into it once the
/// file loads (`template::import_pending_templates`). Either way
/// the root is a canvas, so the menu or HUD renders and is camera-targeted
/// like any other.
pub fn handle_hui_spawn(trigger: On<ScriptAction>, mut cmd: Commands) {
    let action = trigger.event();
    if action.name != "hui_spawn" {
        return;
    }
    let Some(ScriptActionValue::String(path)) = action.args.get("template") else {
        warn!("hui_spawn: missing string arg `template`");
        return;
    };
    if is_prefab(path) {
        let name = std::path::Path::new(path).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        cmd.spawn((
            Name::new(name),
            renzora_scene_api::SceneInstance { source: path.clone(), ..Default::default() },
        ));
        return;
    }
    cmd.spawn((
        Name::new("UI Canvas"),
        UiCanvas::default(),
        HtmlTemplatePath(path.clone()),
        OpenedTemplate(path.clone()),
        Node {
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            position_type: PositionType::Absolute,
            ..default()
        },
    ));
}

/// The `.html` a `hui_spawn` canvas was opened from, for `hui_despawn`.
///
/// The canvas's `HtmlTemplatePath` cannot answer that: the template is
/// imported as elements once it loads and the path goes with it. Not saved
/// with the scene: it describes a UI a script opened while the game runs.
#[derive(Component)]
pub struct OpenedTemplate(pub String);

/// Whether `hui_spawn` was handed a prefab rather than a template.
fn is_prefab(path: &str) -> bool {
    std::path::Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("bsn"))
}

/// `action("hui_despawn", { template = "prefabs/pause_menu.bsn" })` closes
/// every UI opened from that prefab or template;
/// `action("hui_despawn", { name = "main_menu_root" })` closes by name.
pub fn handle_hui_despawn(
    trigger: On<ScriptAction>,
    paths: Query<(Entity, &OpenedTemplate)>,
    instances: Query<(Entity, &renzora_scene_api::SceneInstance)>,
    names: Query<(Entity, &Name)>,
    mut commands: Commands,
) {
    let action = trigger.event();
    if action.name != "hui_despawn" {
        return;
    }
    if let Some(ScriptActionValue::String(template)) = action.args.get("template") {
        if is_prefab(template) {
            for (entity, instance) in &instances {
                if instance.source.replace('\\', "/") == template.replace('\\', "/") {
                    commands.entity(entity).despawn();
                }
            }
            return;
        }
        for (entity, path) in &paths {
            if path.0 == *template {
                commands.entity(entity).despawn();
            }
        }
        return;
    }
    if let Some(ScriptActionValue::String(name)) = action.args.get("name") {
        for (entity, en) in &names {
            if en.as_str() == name {
                commands.entity(entity).despawn();
            }
        }
        return;
    }
    warn!("hui_despawn: needs either `template` or `name` arg");
}

/// `action("hui_hide", { name = "main_menu_root" })` — hide the markup
/// subtree rooted at the entity with that `Name`. Set `Visibility::Hidden`
/// rather than despawn so a later `hui_show` can flip it back without
/// triggering a rebuild.
pub fn handle_hui_hide(
    trigger: On<ScriptAction>,
    names: Query<(Entity, &Name)>,
    mut commands: Commands,
) {
    let action = trigger.event();
    if action.name != "hui_hide" {
        return;
    }
    let Some(ScriptActionValue::String(name)) = action.args.get("name") else {
        warn!("hui_hide: missing string arg `name`");
        return;
    };
    for (entity, en) in &names {
        if en.as_str() == name {
            commands.entity(entity).insert(Visibility::Hidden);
        }
    }
}

/// `action("hui_show", { name = "main_menu_root" })` — counterpart to
/// `hui_hide`. Sets `Visibility::Inherited` so the entity follows its parent
/// (or `Visibility::Visible` if it has no parent — bevy_ui treats root
/// `Inherited` as visible).
pub fn handle_hui_show(
    trigger: On<ScriptAction>,
    names: Query<(Entity, &Name)>,
    mut commands: Commands,
) {
    let action = trigger.event();
    if action.name != "hui_show" {
        return;
    }
    let Some(ScriptActionValue::String(name)) = action.args.get("name") else {
        warn!("hui_show: missing string arg `name`");
        return;
    };
    for (entity, en) in &names {
        if en.as_str() == name {
            commands.entity(entity).insert(Visibility::Inherited);
        }
    }
}

/// `action("quit")` — send `AppExit::Success`. The Bevy main loop catches it
/// next tick and closes the window / ends the process.
pub fn handle_quit(trigger: On<ScriptAction>, mut exit: MessageWriter<AppExit>) {
    if trigger.event().name != "quit" {
        return;
    }
    exit.write(AppExit::Success);
}
