//! What the editor remembers about a document it is not showing.
//!
//! One widget shows every open file in turn, so switching tabs replaces the
//! buffer. The caret, scroll, folds and undo history used to be thrown away
//! with it: a glance at another file and back meant starting at line 1 with
//! nothing left to undo. They are set aside here instead, and picked up again
//! when the document returns.

use super::history::History;
use super::{layout, CodeEditor, Fold};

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
pub(crate) fn park(ed: &mut CodeEditor) {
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
    ed.parked.retain(|p| p.key != key);
    ed.parked.push(view);
    if ed.parked.len() > MAX_PARKED {
        ed.parked.remove(0);
    }
}

/// Put back what was parked for `key`, if the document just loaded into
/// `ed.text` is still the one it was recorded against. A file that changed in
/// the meantime starts fresh: its old snapshots would undo to text that has
/// nothing to do with what is on screen.
pub(crate) fn unpark(ed: &mut CodeEditor, key: u64) {
    let Some(at) = ed.parked.iter().position(|p| p.key == key) else { return };
    let view = ed.parked.remove(at);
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
