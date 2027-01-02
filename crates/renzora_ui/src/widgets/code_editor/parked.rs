//! What the editor remembers about a document it is not showing.
//!
//! One widget shows every open file in turn, so switching tabs replaces the
//! buffer. The caret, scroll, folds and undo history used to be thrown away
//! with it: a glance at another file and back meant starting at line 1 with
//! nothing left to undo. They are set aside here instead, and picked up again
//! when the document returns.
//!
//! They live in a resource, not on the widget. The dock despawns a panel's
//! content whenever that panel stops being the active tab of its leaf (another
//! tab clicked, the viewport maximized), and the next look at the code editor
//! builds a new widget. Kept on the widget, every file's undo went with the old
//! one; here the widget's own document is parked as it goes (see
//! [`park_on_remove`]) and picked up by the new widget's first sync.

use bevy::prelude::*;

use super::history::History;
use super::{layout, CodeEditor, Fold};

/// Every parked document, across all code editor widgets, oldest first.
///
/// One list for all widgets is safe: a key is the host's identity for a
/// document (for the script editor, a hash of the file path), and
/// [`unpark`] also checks that the text still matches before restoring.
#[derive(Resource, Default)]
pub(crate) struct ParkedViews(pub(crate) Vec<ParkedView>);

/// Park a code editor's shown document as the widget is despawned, so a
/// rebuilt panel gets its undo history and caret back.
pub(crate) fn park_on_remove(
    trigger: On<Remove<CodeEditor>>,
    mut editors: Query<&mut CodeEditor>,
    store: Option<ResMut<ParkedViews>>,
) {
    let (Some(mut store), Ok(mut ed)) = (store, editors.get_mut(trigger.entity)) else { return };
    park(&mut ed, &mut store.0);
}

/// How many documents are remembered. Each holds whole-buffer undo snapshots,
/// so an unbounded list would grow with every file opened in a session.
const MAX_PARKED: usize = 24;

/// The state of one document at the moment it stopped being shown.
pub(crate) struct ParkedView {
    key: u64,
    /// The text the state below was recorded against.
    text: Vec<String>,
    cursor: (usize, usize),
    anchor: (usize, usize),
    scroll: usize,
    folds: Vec<Fold>,
    history: History,
}

impl ParkedView {
    /// Follow an outside edit, as [`super::rewrite_code_lines`] does for the
    /// document on screen. Without it the text would no longer match the host's
    /// copy and the whole view would be dropped on return.
    pub(crate) fn rewrite_lines(&mut self, edit: &dyn Fn(&str) -> Option<String>) {
        for line in &mut self.text {
            if let Some(new) = edit(line) {
                *line = new;
            }
        }
        self.history.rewrite_lines(edit);
    }
}

/// Set the shown document's state aside. Takes the buffer, folds and history
/// out of `ed`, which the caller is about to load another document into.
pub(crate) fn park(ed: &mut CodeEditor, parked: &mut Vec<ParkedView>) {
    let Some(key) = ed.last_key else { return };
    let view = ParkedView {
        key,
        text: std::mem::take(&mut ed.text),
        cursor: (ed.cursor_line, ed.cursor_col),
        anchor: (ed.anchor_line, ed.anchor_col),
        scroll: ed.scroll,
        folds: std::mem::take(&mut ed.folds),
        history: std::mem::take(&mut ed.history),
    };
    parked.retain(|p| p.key != key);
    parked.push(view);
    if parked.len() > MAX_PARKED {
        parked.remove(0);
    }
}

/// Put back what was parked for `key`, if the document just loaded into
/// `ed.text` is still the one it was recorded against. A file that changed in
/// the meantime starts fresh: its old snapshots would undo to text that has
/// nothing to do with what is on screen.
pub(crate) fn unpark(ed: &mut CodeEditor, key: u64, parked: &mut Vec<ParkedView>) {
    let Some(at) = parked.iter().position(|p| p.key == key) else { return };
    let view = parked.remove(at);
    if !same_text(&view.text, &ed.text) {
        return;
    }
    let clamp = |(line, col): (usize, usize)| {
        let line = line.min(ed.text.len().saturating_sub(1));
        (line, col.min(layout::char_len(&ed.text, line)))
    };
    let (cursor, anchor) = (clamp(view.cursor), clamp(view.anchor));
    (ed.cursor_line, ed.cursor_col) = cursor;
    (ed.anchor_line, ed.anchor_col) = anchor;
    ed.scroll = view.scroll;
    ed.folds = view.folds;
    ed.history = view.history;
    ed.history.seal();
}

/// Trailing spaces do not count: saving trims them from the host's copy while
/// the buffer keeps them, and a save must not cost the undo history.
fn same_text(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.trim_end() == b.trim_end())
}
