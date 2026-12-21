//! The Code Editor's dialogs: saving a tab before it closes, and Go to Line.

use std::path::PathBuf;

use bevy::prelude::*;

use renzora_editor_framework::SplashState;
use renzora_lang_api::t_or;
use renzora_shell_api::keybindings::{EditorAction, KeyBindings};
use renzora_ui::dock::panel_active;
use renzora_ui::font::EmberFonts;
use renzora_ui::widgets::{
    blur_code_editors, confirm_dialog, focus_code_editor, text_input, AnyCodeEditorFocused, EmberForm,
    EmberTextInput,
};
use renzora_ui::UiInteraction;

use crate::state::CodeEditorState;

pub(crate) fn register(app: &mut App) {
    app.add_systems(
        Update,
        (
            close_prompt_buttons.run_if(any_with_component::<ClosePrompt>),
            open_goto_line.run_if(panel_active("code_editor")),
            drive_goto_line.run_if(resource_exists::<GotoLineDialog>),
        )
            .run_if(in_state(SplashState::Editor)),
    );
}

// ---------------------------------------------------------------------------
// Closing a tab with unsaved changes
// ---------------------------------------------------------------------------

/// Root of the prompt, holding the file it is about. The path rather than the
/// tab index: tabs can open and close behind the prompt, and an index would
/// then close somebody else's.
#[derive(Component)]
pub(crate) struct ClosePrompt(PathBuf);

#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CloseChoice {
    Cancel,
    Discard,
    Save,
}

/// Ask before closing the tab at `path`, whose changes are not on disk.
pub(crate) fn spawn_close_prompt(commands: &mut Commands, fonts: &EmberFonts, path: PathBuf, name: &str) {
    let body = t_or("code.close_unsaved", "\"{name}\" has unsaved changes. Save before closing?").replace("{name}", name);
    let (root, buttons) = confirm_dialog(
        commands,
        fonts,
        &t_or("code.close_unsaved_title", "Unsaved Changes"),
        body,
        440.0,
        188.0,
        &[
            &t_or("code.close_cancel", "Cancel"),
            &t_or("code.close_discard", "Don't Save"),
            &t_or("code.close_save", "Save & Close"),
        ],
    );
    commands.entity(root).insert(ClosePrompt(path));
    for (button, choice) in buttons.into_iter().zip([CloseChoice::Cancel, CloseChoice::Discard, CloseChoice::Save]) {
        commands.entity(button).insert(choice);
    }
}

/// Act on the prompt. Escape, the title bar's × and a click outside close it
/// through the overlay itself, which keeps the tab, the same as Cancel.
fn close_prompt_buttons(
    buttons: Query<(&UiInteraction, &CloseChoice), Changed<UiInteraction>>,
    prompts: Query<(Entity, &ClosePrompt)>,
    mut state: ResMut<CodeEditorState>,
    mut commands: Commands,
) {
    let Some(choice) = buttons.iter().find(|(i, _)| **i == UiInteraction::Pressed).map(|(_, c)| *c) else {
        return;
    };
    for (root, prompt) in &prompts {
        commands.entity(root).despawn();
        resolve_close(&mut state, &prompt.0, choice);
    }
}

fn resolve_close(state: &mut CodeEditorState, path: &std::path::Path, choice: CloseChoice) {
    let Some(idx) = state.open_files.iter().position(|f| f.path == path) else { return };
    match choice {
        CloseChoice::Cancel => return,
        CloseChoice::Discard => {}
        CloseChoice::Save => {
            state.save_file(idx);
            // The write failed (a read-only file, a full disk). Closing now
            // would lose the very changes that were asked to be kept.
            if state.open_files[idx].is_modified {
                return;
            }
        }
    }
    state.close_tab(idx);
}

// ---------------------------------------------------------------------------
// Go to Line
// ---------------------------------------------------------------------------

#[derive(Resource)]
struct GotoLineDialog {
    root: Entity,
    input: Entity,
    cancel: Entity,
    submit: Entity,
    /// The editor that was being typed in, which gets the keyboard back.
    editor: Option<Entity>,
    focused: bool,
}

/// Open Go to Line on its shortcut, or when the command palette asks for it.
///
/// The shortcut counts only while the editor has the keyboard: by default it is
/// Ctrl+G, which toggles the grid everywhere else.
fn open_goto_line(
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Res<KeyBindings>,
    typing: Res<AnyCodeEditorFocused>,
    state: Res<CodeEditorState>,
    open: Option<Res<GotoLineDialog>>,
    fonts: Option<Res<EmberFonts>>,
    mut commands: Commands,
) {
    let asked = bindings.dispatched.lock().is_ok_and(|set| set.contains(&EditorAction::CodeGotoLine));
    if !(typing.0 || asked) || !bindings.just_pressed(EditorAction::CodeGotoLine, &keys) {
        return;
    }
    let Some(file) = state.active_tab.and_then(|i| state.open_files.get(i)) else { return };
    let Some(fonts) = fonts else { return };
    if open.is_some() {
        return;
    }

    let last = file.content.split('\n').count();
    let (root, buttons) = confirm_dialog(
        &mut commands,
        &fonts,
        &t_or("code.goto_title", "Go to Line"),
        t_or("code.goto_hint", "Type a line number from 1 to {last}.").replace("{last}", &last.to_string()),
        360.0,
        190.0,
        &[&t_or("code.goto_cancel", "Cancel"), &t_or("code.goto_go", "Go")],
    );
    let [cancel, submit] = buttons[..] else {
        unreachable!("confirm_dialog returns one entity per label");
    };
    let input = text_input(&mut commands, &fonts.ui, "", "");
    // Between the hint and the button row, where the reading order puts it.
    // Enter in the field presses Go.
    commands.queue(move |world: &mut World| {
        let row = world.get::<ChildOf>(submit).map(|c| c.parent());
        let Some(content) = row.and_then(|r| world.get::<ChildOf>(r)).map(|c| c.parent()) else { return };
        world.entity_mut(content).insert(EmberForm { submit }).insert_children(1, &[input]);
        let editor = blur_code_editors(world);
        world.insert_resource(GotoLineDialog { root, input, cancel, submit, editor, focused: false });
    });
}

fn drive_goto_line(world: &mut World) {
    let Some(dialog) = world.get_resource::<GotoLineDialog>() else { return };
    let (root, input, cancel, submit) = (dialog.root, dialog.input, dialog.cancel, dialog.submit);
    let (editor, focused) = (dialog.editor, dialog.focused);

    if !focused {
        if let Some(mut field) = world.get_mut::<EmberTextInput>(input) {
            field.focused = true;
        }
        world.resource_mut::<GotoLineDialog>().focused = true;
        return;
    }

    let pressed = |world: &World, e: Entity| world.get::<UiInteraction>(e).is_some_and(|i| *i == UiInteraction::Pressed);
    // Escape and a click outside despawn the dialog from under us.
    let gone = world.get_entity(root).is_err();
    let line = if !gone && pressed(world, submit) {
        let typed = world.get::<EmberTextInput>(input).map(|i| i.value.clone()).unwrap_or_default();
        // Not a number: leave the dialog up to be corrected.
        let Some(line) = parse_line(&typed) else { return };
        Some(line)
    } else if gone || pressed(world, cancel) {
        None
    } else {
        return;
    };

    world.remove_resource::<GotoLineDialog>();
    if !gone {
        world.entity_mut(root).despawn();
    }
    if let Some(line) = line {
        world.resource_mut::<CodeEditorState>().pending_goto_line = Some(line);
    }
    if let Some(editor) = editor {
        focus_code_editor(world, editor);
    }
}

/// The line in what was typed. Compiler messages say `12:5`, so a pasted column
/// is accepted and ignored.
fn parse_line(typed: &str) -> Option<usize> {
    typed.trim().split(':').next()?.trim().parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_with(path: PathBuf, content: &str) -> CodeEditorState {
        std::fs::write(&path, "on disk").unwrap();
        let mut state = CodeEditorState::default();
        state.open_file(path);
        state.open_files[0].content = content.into();
        state.open_files[0].is_modified = true;
        state
    }

    fn temp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("renzora_close_{}_{name}", std::process::id()))
    }

    #[test]
    fn cancel_keeps_the_tab_and_its_changes() {
        let path = temp("cancel.rs");
        let mut state = state_with(path.clone(), "edited");
        resolve_close(&mut state, &path, CloseChoice::Cancel);
        assert_eq!(state.open_files[0].content, "edited");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn discard_closes_without_writing() {
        let path = temp("discard.rs");
        let mut state = state_with(path.clone(), "edited");
        resolve_close(&mut state, &path, CloseChoice::Discard);
        assert!(state.open_files.is_empty());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "on disk");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn save_writes_then_closes() {
        let path = temp("save.rs");
        let mut state = state_with(path.clone(), "edited");
        resolve_close(&mut state, &path, CloseChoice::Save);
        assert!(state.open_files.is_empty());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "edited");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_failed_save_keeps_the_tab() {
        let path = temp("failed.rs");
        let mut state = state_with(path.clone(), "edited");
        // A folder in the file's place is a write that cannot succeed.
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        resolve_close(&mut state, &path, CloseChoice::Save);
        assert_eq!(state.open_files[0].content, "edited");
        std::fs::remove_dir(path).unwrap();
    }

    #[test]
    fn a_line_number_is_read_with_or_without_a_column() {
        assert_eq!(parse_line(" 12 "), Some(12));
        assert_eq!(parse_line("12:5"), Some(12));
        assert_eq!(parse_line("abc"), None);
        assert_eq!(parse_line(""), None);
    }
}
