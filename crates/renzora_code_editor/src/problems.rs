//! Bevy-native (ember) Problems panel — `ScriptError`s from every open editor
//! tab, plus [`ContentProblems`], which files nobody has open report into.
//! Clicking a row jumps to its line, opening the file if need be.

use std::hash::{Hash, Hasher};
use std::path::Path;

use bevy::prelude::*;

use renzora_editor_framework::SplashState;
use renzora_ui::font::{icon_text, ui_font, EmberFonts};
use renzora_ui::panel::RegisterPanelContent;
use renzora_ui::reactive::{KeyedSnapshot};
use renzora_ui::reactive::Rx;
use renzora_ui::reactive::tracked::{bind_display, keyed_list};
use renzora_ui::theme::*;
use renzora_ui::widgets::CodeEditorPointer;
use renzora_ui::UiInteraction;

use renzora_diagnostics_api::content_problems::{ContentProblems, ProblemSeverity};
use renzora_project_api::CurrentProject;

use crate::editor::CODE_EXTENSIONS;
use crate::state::CodeEditorState;

#[derive(Component)]
struct ProblemRow {
    /// `None` when the reporting file is not open in a tab.
    file_idx: Option<usize>,
    /// Project-relative path, which is what an unopened file is opened by.
    location: String,
    line: usize,
}

/// One panel row, from either source.
#[derive(Clone, Hash)]
struct Row {
    file_idx: Option<usize>,
    /// Shown under the message; a file name for a tab, a project-relative path
    /// for a content problem.
    location: String,
    message: String,
    line: Option<usize>,
    column: Option<usize>,
    is_error: bool,
}

pub fn register(app: &mut App) {
    app.register_panel_content("problems", true, build)
        .systems(
            Update,
            problems_goto_click.after(CodeEditorPointer).run_if(in_state(SplashState::Editor)),
        );
}

fn has_problems(w: &Rx) -> bool {
    w.get_resource::<CodeEditorState>().is_some_and(|s| s.open_files.iter().any(|f| f.error.is_some()))
        || w.get_resource::<ContentProblems>().is_some_and(|p| !p.is_empty())
}

/// Which open tab, if any, a content problem's project-relative path belongs to.
///
/// `Path::ends_with` matches whole components, so `mat.material` cannot claim
/// `other_mat.material`.
fn open_tab_for(state: Option<&CodeEditorState>, rel: &str) -> Option<usize> {
    state?
        .open_files
        .iter()
        .position(|f| f.path.ends_with(rel))
}

fn build(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let root = commands
        .spawn((
            Node { width: Val::Percent(100.0), flex_direction: FlexDirection::Column, ..default() },
            Name::new("native-problems"),
        ))
        .id();

    // Empty state.
    let note = commands
        .spawn(Node { width: Val::Percent(100.0), flex_direction: FlexDirection::Column, align_items: AlignItems::Center, row_gap: Val::Px(4.0), padding: UiRect::vertical(Val::Px(14.0)), ..default() })
        .id();
    let check = icon_text(commands, &fonts.phosphor, "check-circle", play_green(), 20.0);
    let note_lbl = commands.spawn((Text::new(renzora_lang_api::t("code.no_problems")), ui_font(&fonts.ui, 11.0), TextColor(rgb(text_muted())))).id();
    commands.entity(note).add_children(&[check, note_lbl]);
    bind_display(commands, note, |w| !has_problems(w));

    let list = commands.spawn(Node { width: Val::Percent(100.0), flex_direction: FlexDirection::Column, ..default() }).id();
    keyed_list(commands, list, problems_snapshot);

    commands.entity(root).add_children(&[note, list]);
    root
}

fn problems_snapshot(world: &Rx) -> KeyedSnapshot {
    let state = world.get_resource::<CodeEditorState>();
    let mut rows: Vec<Row> = Vec::new();

    if let Some(state) = state.as_ref() {
        for (idx, file) in state.open_files.iter().enumerate() {
            let Some(error) = file.error.as_ref() else { continue };
            rows.push(Row {
                file_idx: Some(idx),
                location: file.name.clone(),
                message: error.message.lines().next().unwrap_or_default().to_string(),
                line: error.line,
                column: error.column,
                is_error: true,
            });
        }
    }

    if let Some(problems) = world.get_resource::<ContentProblems>() {
        for (path, problem) in problems.iter() {
            rows.push(Row {
                file_idx: open_tab_for(state, path),
                location: path.to_string(),
                message: problem.message.lines().next().unwrap_or_default().to_string(),
                line: problem.line,
                column: None,
                is_error: problem.severity == ProblemSeverity::Error,
            });
        }
    }

    if rows.is_empty() {
        return empty();
    }

    let items: Vec<(u64, u64)> = rows
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let mut k = hasher();
            (i, &row.location).hash(&mut k);
            let mut h = hasher();
            row.hash(&mut h);
            (k.finish(), h.finish())
        })
        .collect();
    KeyedSnapshot {
        items,
        build: Box::new(move |c, f, i| problem_row(c, f, &rows[i])),
    }
}

fn problem_row(commands: &mut Commands, fonts: &EmberFonts, item: &Row) -> Entity {
    let Row { file_idx, location: name, message: msg, line, column: col, is_error } = item;
    let (line, col) = (*line, *col);
    let row = commands
        .spawn((
            Node { width: Val::Percent(100.0), min_height: Val::Px(32.0), flex_direction: FlexDirection::Row, align_items: AlignItems::Center, column_gap: Val::Px(8.0), padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)), ..default() },
            BackgroundColor(Color::NONE),
            UiInteraction::default(),
            ProblemRow { file_idx: *file_idx, location: name.clone(), line: line.unwrap_or(1).max(1) },
        ))
        .id();
    let (glyph, tint) = if *is_error { ("warning", close_red()) } else { ("warning-circle", warn_amber()) };
    let icon = icon_text(commands, &fonts.phosphor, glyph, tint, 14.0);
    let text_col = commands.spawn(Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(2.0), flex_grow: 1.0, min_width: Val::Px(0.0), overflow: Overflow::clip(), ..default() }).id();
    let msg_lbl = commands.spawn((Text::new(msg.to_string()), ui_font(&fonts.mono, 11.5), TextColor(rgb(text_primary())), bevy::text::TextLayout::no_wrap())).id();
    let location = match (line, col) {
        (Some(l), Some(c)) => format!("{}:{}:{}", name, l, c),
        (Some(l), None) => format!("{}:{}", name, l),
        _ => name.to_string(),
    };
    let loc_lbl = commands.spawn((Text::new(location), ui_font(&fonts.ui, 10.0), TextColor(rgb(text_muted())))).id();
    commands.entity(text_col).add_children(&[msg_lbl, loc_lbl]);
    commands.entity(row).add_children(&[icon, text_col]);
    row
}

fn problems_goto_click(
    q: Query<(&UiInteraction, &ProblemRow), Changed<UiInteraction>>,
    project: Option<Res<CurrentProject>>,
    state: Option<ResMut<CodeEditorState>>,
) {
    let Some(mut state) = state else { return };
    for (interaction, row) in &q {
        if *interaction == UiInteraction::Pressed {
            go_to_problem(&mut state, project.as_ref().map(|p| p.path.as_path()), row);
        }
    }
}

/// Show the line a problem is on, opening its file if no tab has it.
///
/// Only files the code editor edits are opened: a material or a scene reports
/// here too, and its raw text is not where anyone fixes it.
fn go_to_problem(state: &mut CodeEditorState, project: Option<&Path>, row: &ProblemRow) {
    if let Some(idx) = row.file_idx {
        state.active_tab = Some(idx);
    } else {
        let Some(path) = project.map(|root| root.join(&row.location)) else { return };
        let editable = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| CODE_EXTENSIONS.contains(&e.to_lowercase().as_str()));
        if !editable {
            return;
        }
        state.open_file(path.clone());
        // The file may be gone since it was reported. The jump would then land
        // in whichever file happens to be showing.
        let shown = state.active_tab.and_then(|i| state.open_files.get(i));
        if shown.is_none_or(|f| f.path != path) {
            return;
        }
    }
    state.pending_goto_line = Some(row.line);
}

fn empty() -> KeyedSnapshot {
    KeyedSnapshot { items: Vec::new(), build: Box::new(|c, _, _| c.spawn(Node::default()).id()) }
}
fn hasher() -> std::collections::hash_map::DefaultHasher {
    std::collections::hash_map::DefaultHasher::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unopened(location: &str) -> ProblemRow {
        ProblemRow { file_idx: None, location: location.into(), line: 13 }
    }

    #[test]
    fn a_problem_opens_its_file_only_when_the_code_editor_edits_it() {
        let root = std::env::temp_dir().join(format!("renzora_problems_{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.rs"), "fn a() {}").unwrap();
        std::fs::write(root.join("a.material"), "{}").unwrap();
        let mut state = CodeEditorState::default();

        go_to_problem(&mut state, Some(&root), &unopened("a.material"));
        go_to_problem(&mut state, Some(&root), &unopened("gone.rs"));
        assert!(state.open_files.is_empty());
        assert_eq!(state.pending_goto_line, None);

        go_to_problem(&mut state, Some(&root), &unopened("a.rs"));
        assert_eq!(state.open_files[0].path, root.join("a.rs"));
        assert_eq!(state.pending_goto_line, Some(13));

        // A vanished file must not send the jump into the one now showing.
        state.pending_goto_line = None;
        go_to_problem(&mut state, Some(&root), &unopened("gone.rs"));
        assert_eq!(state.pending_goto_line, None);

        std::fs::remove_dir_all(root).unwrap();
    }
}
