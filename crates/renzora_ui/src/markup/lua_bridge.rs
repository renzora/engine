//! Script actions that open, close, hide and show UI, as `ScriptAction`
//! observers.
//!
//! Any script sends these (`ScriptAction::new("ui_show", me)` from Rust,
//! `action("ui_show", { ... })` from a language plugin); each observer below
//! filters by `name`.
//!
//! Verbs:
//! - `ui_spawn   { template = "prefabs/foo.bsn" }`: open a UI prefab, or a
//!   `.html` template on a new canvas.
//! - `ui_despawn { template = "prefabs/foo.bsn" }`: despawn every UI opened
//!   from that prefab or template. Also accepts `name = "..."` to despawn by
//!   entity Name (markup `name="..."` attribute).
//! - `ui_hide    { name = "..." }`: `Visibility::Hidden` on the named entity.
//! - `ui_show    { name = "..." }`: `Visibility::Inherited` on the named entity.
//! - `ui_toggle  { name = "..." }`: hides it if showing, shows it if hidden.
//! - `ui_set_text { name = "...", text = "..." }`: rewrites the named label.
//! - `quit`: send `AppExit::Success`.
//!
//! The verbs were once `hui_*`, after a UI library that is gone. A script
//! still sending an old name gets a warning naming the new one (see
//! [`warn_retired_names`]) rather than an action that silently does nothing.

use std::collections::HashSet;

use bevy::app::AppExit;
use bevy::prelude::*;
use renzora_scripting_api::{ScriptAction, ScriptActionValue};
use crate::game_ui::{HtmlTemplatePath, UiCanvas};

/// `ui_spawn { template = "prefabs/pause_menu.bsn" }` opens a UI.
///
/// A `.bsn` is a prefab, which is how UI built in the scene is reused: make a
/// prefab of the canvas, and this spawns an instance of it, expanded by the
/// engine like any prefab a game adds. A `.html` is a template: a new
/// `UiCanvas` carrying the path, whose elements are imported into it once the
/// file loads (`template::import_pending_templates`). Either way
/// the root is a canvas, so the menu or HUD renders and is camera-targeted
/// like any other.
pub fn handle_ui_spawn(trigger: On<ScriptAction>, mut cmd: Commands) {
    let action = trigger.event();
    if action.name != "ui_spawn" {
        return;
    }
    let Some(ScriptActionValue::String(path)) = action.args.get("template") else {
        warn!("ui_spawn: missing string arg `template`");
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

/// The `.html` a `ui_spawn` canvas was opened from, for `ui_despawn`.
///
/// The canvas's `HtmlTemplatePath` cannot answer that: the template is
/// imported as elements once it loads and the path goes with it. Not saved
/// with the scene: it describes a UI a script opened while the game runs.
#[derive(Component)]
pub struct OpenedTemplate(pub String);

/// Whether `ui_spawn` was handed a prefab rather than a template.
fn is_prefab(path: &str) -> bool {
    std::path::Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("bsn"))
}

/// `ui_despawn { template = "prefabs/pause_menu.bsn" }` closes every UI
/// opened from that prefab or template; `ui_despawn { name = "main_menu_root" }`
/// closes by name.
pub fn handle_ui_despawn(
    trigger: On<ScriptAction>,
    paths: Query<(Entity, &OpenedTemplate)>,
    instances: Query<(Entity, &renzora_scene_api::SceneInstance)>,
    names: Query<(Entity, &Name)>,
    mut commands: Commands,
) {
    let action = trigger.event();
    if action.name != "ui_despawn" {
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
    warn!("ui_despawn: needs either `template` or `name` arg");
}

/// `ui_hide { name = "main_menu_root" }` hides the UI subtree rooted at the
/// entity with that `Name`. It sets `Visibility::Hidden` rather than
/// despawning, so a later `ui_show` flips it back without a rebuild.
pub fn handle_ui_hide(
    trigger: On<ScriptAction>,
    names: Query<(Entity, &Name)>,
    mut commands: Commands,
) {
    let action = trigger.event();
    if action.name != "ui_hide" {
        return;
    }
    let Some(ScriptActionValue::String(name)) = action.args.get("name") else {
        warn!("ui_hide: missing string arg `name`");
        return;
    };
    for (entity, en) in &names {
        if en.as_str() == name {
            commands.entity(entity).insert(Visibility::Hidden);
        }
    }
}

/// `ui_show { name = "main_menu_root" }`, the counterpart to `ui_hide`. Sets
/// `Visibility::Inherited` so the entity follows its parent (a root with
/// `Inherited` is visible).
pub fn handle_ui_show(
    trigger: On<ScriptAction>,
    names: Query<(Entity, &Name)>,
    mut commands: Commands,
) {
    let action = trigger.event();
    if action.name != "ui_show" {
        return;
    }
    let Some(ScriptActionValue::String(name)) = action.args.get("name") else {
        warn!("ui_show: missing string arg `name`");
        return;
    };
    for (entity, en) in &names {
        if en.as_str() == name {
            commands.entity(entity).insert(Visibility::Inherited);
        }
    }
}

/// `ui_toggle { name = "options_drawer" }` hides the named box when it is
/// showing and shows it when it is hidden, so one button can open and close a
/// drawer without the script keeping track of which it is. The bundled menu
/// example sent this before anything answered it, and its Options button did
/// nothing.
pub fn handle_ui_toggle(
    trigger: On<ScriptAction>,
    names: Query<(Entity, &Name, Option<&Visibility>)>,
    mut commands: Commands,
) {
    let action = trigger.event();
    if action.name != "ui_toggle" {
        return;
    }
    let Some(ScriptActionValue::String(name)) = action.args.get("name") else {
        warn!("ui_toggle: missing string arg `name`");
        return;
    };
    for (entity, en, visibility) in &names {
        if en.as_str() == name {
            let next = toggled(visibility.copied().unwrap_or_default());
            commands.entity(entity).insert(next);
        }
    }
}

/// What `ui_toggle` turns a visibility into: hidden shows (following its
/// parent, as `ui_show` does), anything else hides.
fn toggled(visibility: Visibility) -> Visibility {
    if visibility == Visibility::Hidden { Visibility::Inherited } else { Visibility::Hidden }
}

/// `ui_set_text { name = "score", text = "Score: 12" }` rewrites a label.
///
/// The named entity's own text when it has some (a `<text>` element, an
/// `<input>`, a `Text2d`), otherwise the first text below it, which is where a
/// `<button>` keeps its label. Every entity of that name is updated, as the
/// other verbs here do, so a HUD shown twice (split screen) stays in step.
///
/// Scripts sent this before anything answered it: a score, a prompt or a chat
/// line ran without error and the label never changed.
///
/// Writes only when the text differs. A HUD script sends its label every
/// frame, and an unconditional write would mark the text changed each time and
/// re-lay it out for nothing.
#[allow(clippy::type_complexity)]
pub fn handle_ui_set_text(
    trigger: On<ScriptAction>,
    names: Query<(Entity, &Name)>,
    children: Query<&Children>,
    mut texts: ParamSet<(Query<&mut Text>, Query<&mut Text2d>)>,
) {
    let action = trigger.event();
    if action.name != "ui_set_text" {
        return;
    }
    let Some(ScriptActionValue::String(name)) = action.args.get("name") else {
        warn!("ui_set_text: missing string arg `name`");
        return;
    };
    let text = match action.args.get("text") {
        Some(ScriptActionValue::String(s)) => s.clone(),
        Some(ScriptActionValue::Float(v)) => v.to_string(),
        Some(ScriptActionValue::Int(v)) => v.to_string(),
        Some(ScriptActionValue::Bool(v)) => v.to_string(),
        _ => String::new(),
    };
    for (entity, en) in &names {
        if en.as_str() != name {
            continue;
        }
        let has_text = |e: Entity, texts: &mut ParamSet<(Query<&mut Text>, Query<&mut Text2d>)>| {
            texts.p0().contains(e) || texts.p1().contains(e)
        };
        let target = if has_text(entity, &mut texts) {
            Some(entity)
        } else {
            children.iter_descendants(entity).find(|e| has_text(*e, &mut texts))
        };
        let Some(target) = target else { continue };
        if let Ok(mut label) = texts.p0().get_mut(target) {
            if label.0 != text {
                label.0 = text.clone();
            }
        } else if let Ok(mut label) = texts.p1().get_mut(target) {
            if label.0 != text {
                label.0 = text.clone();
            }
        }
    }
}

/// The new name for a retired `hui_*` verb, if `name` is one.
fn renamed(name: &str) -> Option<&'static str> {
    match name {
        "hui_spawn" => Some("ui_spawn"),
        "hui_despawn" => Some("ui_despawn"),
        "hui_hide" => Some("ui_hide"),
        "hui_show" => Some("ui_show"),
        _ => None,
    }
}

/// Says so, once per name, when a script sends a retired `hui_*` verb.
///
/// The old names are not handled: an action nobody observes is dropped
/// without a word, so a script written for them would show no menu and
/// report nothing. The warning turns that into a line saying what to write.
pub fn warn_retired_names(trigger: On<ScriptAction>, mut warned: Local<HashSet<String>>) {
    let name = trigger.event().name.as_str();
    let Some(new) = renamed(name) else { return };
    if warned.insert(name.to_string()) {
        warn!("script action `{name}` was renamed to `{new}`; the old name does nothing");
    }
}

/// `quit`: send `AppExit::Success`. The Bevy main loop catches it next tick
/// and closes the window / ends the process.
pub fn handle_quit(trigger: On<ScriptAction>, mut exit: MessageWriter<AppExit>) {
    if trigger.event().name != "quit" {
        return;
    }
    exit.write(AppExit::Success);
}

#[cfg(test)]
mod tests {
    use super::{renamed, toggled};
    use bevy::prelude::Visibility;

    #[test]
    fn toggle_flips_hidden_and_shown() {
        assert_eq!(toggled(Visibility::Hidden), Visibility::Inherited);
        assert_eq!(toggled(Visibility::Inherited), Visibility::Hidden);
        assert_eq!(toggled(Visibility::Visible), Visibility::Hidden);
    }

    /// A `<text>` is rewritten in place; a `<button>` has its label on a child.
    #[test]
    fn set_text_rewrites_a_label_or_the_text_below_it() {
        use bevy::prelude::*;
        use renzora_scripting_api::{ScriptAction, ScriptActionValue};

        let mut app = App::new();
        app.add_observer(super::handle_ui_set_text);
        let label = app.world_mut().spawn((Name::new("score"), Text::new("0"))).id();
        let button = app.world_mut().spawn(Name::new("play")).id();
        let caption = app.world_mut().spawn((Text::new("Play"), ChildOf(button))).id();

        let mut send = |name: &str, text: &str| {
            let args = [
                ("name".to_string(), ScriptActionValue::String(name.into())),
                ("text".to_string(), ScriptActionValue::String(text.into())),
            ]
            .into_iter()
            .collect();
            app.world_mut().trigger(ScriptAction { name: "ui_set_text".into(), entity: label, target_entity: None, args });
        };
        send("score", "Score: 12");
        send("play", "Resume");

        assert_eq!(app.world().get::<Text>(label).unwrap().0, "Score: 12");
        assert_eq!(app.world().get::<Text>(caption).unwrap().0, "Resume");
    }

    #[test]
    fn every_retired_verb_names_its_replacement() {
        assert_eq!(renamed("hui_spawn"), Some("ui_spawn"));
        assert_eq!(renamed("hui_despawn"), Some("ui_despawn"));
        assert_eq!(renamed("hui_hide"), Some("ui_hide"));
        assert_eq!(renamed("hui_show"), Some("ui_show"));
        assert_eq!(renamed("ui_show"), None);
    }
}
