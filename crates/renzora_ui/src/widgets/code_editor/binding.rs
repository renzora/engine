//! Two-way binding that drives a [`CodeEditor`] from host state (open files,
//! the active tab, save flags). Ember owns no document model — the host crate
//! supplies four closures and ember shuttles text in/out of the buffer:
//!
//! - `doc_key` identifies the visible document. When it changes, ember reloads
//!   the buffer from `load` and rebuilds the highlighter. A document shown
//!   before gets its cursor, scroll, folds and undo history back.
//! - `load` returns the current document's full text.
//! - `store` writes the edited buffer back (called the frame after an edit).
//! - `make_highlighter` builds the per-language highlighter for the current doc.
//!
//! [`code_sync`] is an exclusive system so the closures get free `&World` /
//! `&mut World` access; the [`CodeBinding`] component is taken out for the call
//! and re-inserted, avoiding aliasing with the `CodeEditor` it mutates.

use bevy::prelude::*;

use super::errors::LineErrors;
use super::{parked, CodeEditor, Highlighter};
use crate::reactive::Rx;

/// The host-supplied closures driving one bound [`CodeEditor`]. See the module
/// docs for the contract. `doc_key` must NOT depend on the document *content*
/// (only its identity, e.g. tab index + path) or every edit would reload.
pub struct CodeBindingSpec {
    pub doc_key: Box<dyn Fn(&Rx) -> u64 + Send + Sync>,
    pub load: Box<dyn Fn(&Rx) -> String + Send + Sync>,
    pub store: Box<dyn Fn(&mut World, &str) + Send + Sync>,
    pub make_highlighter: Box<dyn Fn(&Rx) -> Highlighter + Send + Sync>,
    /// Optional live code-font size (logical px), e.g. the host's zoom level. Read
    /// every sync and pushed onto the editor; `None` keeps the widget default.
    pub font_size: Option<Box<dyn Fn(&Rx) -> f32 + Send + Sync>>,
    /// Live word-wrap toggle (host setting). `None` leaves wrap off.
    pub word_wrap: Option<Box<dyn Fn(&Rx) -> bool + Send + Sync>>,
    /// Live whitespace-marker toggle (host setting).
    pub show_whitespace: Option<Box<dyn Fn(&Rx) -> bool + Send + Sync>>,
    /// Live minimap toggle (host setting). `None` leaves the minimap off.
    pub show_minimap: Option<Box<dyn Fn(&Rx) -> bool + Send + Sync>>,
    /// Live auto-close-pairs toggle (host setting). `None` keeps the default on.
    pub auto_close: Option<Box<dyn Fn(&Rx) -> bool + Send + Sync>>,
    /// The active document's line-comment token (`"//"`, `"--"`, `"#"`, …) for
    /// the Ctrl+/ toggle. `None` disables comment toggling.
    pub line_comment: Option<Box<dyn Fn(&Rx) -> Option<String> + Send + Sync>>,
    /// Takes a pending jump: the 1-based line to put the caret on, handed over
    /// once. Asked every sync, after the document has been loaded, so a host can
    /// switch document and jump within it in one step.
    pub take_goto_line: Option<Box<dyn Fn(&mut World) -> Option<usize> + Send + Sync>>,
    /// The lines of the active document that have an error, 1-based, with what
    /// to write after each. `None` marks nothing.
    pub line_errors: Option<Box<dyn Fn(&Rx) -> Vec<(usize, String)> + Send + Sync>>,
}

#[derive(Component)]
pub(crate) struct CodeBinding(pub CodeBindingSpec);

/// Attach a host-driven binding to an existing code editor (from
/// [`super::code_editor`]).
pub fn bind_code(commands: &mut Commands, editor: Entity, spec: CodeBindingSpec) {
    commands.entity(editor).insert(CodeBinding(spec));
}

/// Apply an edit made outside the editor to the document every code editor is
/// showing, line by line: `edit` returns a line's replacement, or `None` to
/// leave it.
///
/// For a change the host has already made to its own copy, such as a moved
/// asset's path being rewritten in an open script. The widget holds its own
/// buffer and reloads from the host only when the document changes, so without
/// this the next keystroke would push the old text back. Reloading instead
/// would throw away the caret, the folds and the undo history; editing in
/// place keeps all three, and the history is rewritten with the text so that
/// Ctrl+Z cannot restore what the edit replaced.
///
/// Not an edit as far as the host is concerned: the host's copy already agrees,
/// so nothing is pushed back and the document is not marked modified by it.
pub fn rewrite_code_lines(world: &mut World, edit: &dyn Fn(&str) -> Option<String>) {
    let mut editors = world.query::<&mut CodeEditor>();
    for mut ed in editors.iter_mut(world) {
        let mut changed = false;
        for line in &mut ed.text {
            if let Some(new) = edit(line) {
                *line = new;
                changed = true;
            }
        }
        ed.history.rewrite_lines(edit);
        if !changed {
            continue;
        }
        // A replacement can be shorter than what it replaced, so a caret past
        // the new end of its line would point at nothing.
        let cursor = super::edit::line_len(&ed, ed.cursor_line);
        let anchor = super::edit::line_len(&ed, ed.anchor_line);
        ed.cursor_col = ed.cursor_col.min(cursor);
        ed.anchor_col = ed.anchor_col.min(anchor);
        ed.dirty = true;
    }
    // Parked documents too, including those of a code panel that is closed
    // right now: reopening it must not bring back the text the edit replaced.
    if let Some(mut store) = world.get_resource_mut::<parked::ParkedViews>() {
        for view in &mut store.0 {
            view.rewrite_lines(edit);
        }
    }
}

/// Take typing focus from every code editor, returning the one that had it so
/// it can be handed back with [`focus_code_editor`].
///
/// For a dialog opened from the keyboard. A click on a dialog already takes
/// focus from the editor under it, but with no click the editor would go on
/// typing whatever is entered in the dialog's own field.
pub fn blur_code_editors(world: &mut World) -> Option<Entity> {
    let mut had = None;
    for (e, mut ed) in world.query::<(Entity, &mut CodeEditor)>().iter_mut(world) {
        if ed.focused {
            ed.focused = false;
            had = Some(e);
        }
    }
    had
}

/// Give one code editor typing focus, taking it from any other. Does nothing if
/// the editor is gone.
pub fn focus_code_editor(world: &mut World, editor: Entity) {
    if world.get::<CodeEditor>(editor).is_none() {
        return;
    }
    for (e, mut ed) in world.query::<(Entity, &mut CodeEditor)>().iter_mut(world) {
        let focus = e == editor;
        if ed.focused != focus {
            ed.focused = focus;
        }
    }
}

/// Split a document into lines, keeping a final line break as an empty last
/// line so [`join`] can write it back. `str::lines` drops it, which removed the
/// line break at the end of every file the editor touched.
fn split(text: &str) -> Vec<String> {
    text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_string()).collect()
}

/// The buffer as the host stores it, in the line endings it came in with.
fn join(ed: &CodeEditor) -> String {
    ed.text.join(if ed.crlf { "\r\n" } else { "\n" })
}

pub(crate) fn code_sync(world: &mut World) {
    let mut q = world.query_filtered::<Entity, (With<CodeBinding>, With<CodeEditor>)>();
    let ents: Vec<Entity> = q.iter(world).collect();
    for e in ents {
        // Take the binding so its closures can borrow the world without
        // aliasing the CodeEditor we mutate below; re-inserted before moving on.
        let Some(binding) = world.entity_mut(e).take::<CodeBinding>() else {
            continue;
        };
        let spec = &binding.0;

        let key = (spec.doc_key)(&Rx::new(&*world));
        let last = world.get::<CodeEditor>(e).and_then(|c| c.last_key);

        if last != Some(key) {
            // Document switched (or first mount): reload the buffer.
            let text = (spec.load)(&Rx::new(&*world));
            let hl = (spec.make_highlighter)(&Rx::new(&*world));
            // Taken out for the swap so the editor can be borrowed beside it.
            let mut store = std::mem::take(&mut world.get_resource_or_init::<parked::ParkedViews>().0);
            if let Some(mut ed) = world.get_mut::<CodeEditor>(e) {
                parked::park(&mut ed, &mut store);
                ed.text = split(&text);
                ed.crlf = text.contains("\r\n");
                ed.cursor_line = 0;
                ed.cursor_col = 0;
                ed.anchor_line = 0;
                ed.anchor_col = 0;
                ed.scroll = 0;
                ed.goal_col = None;
                ed.last_key = Some(key);
                ed.content_dirty = false;
                ed.dirty = true;
                ed.highlighter = Some(hl);
                // A different document starts with a clean history and no folds
                // (fold anchors are line indices into the previous buffer),
                // unless it was open before and its own were kept.
                ed.reset_view_state();
                parked::unpark(&mut ed, key, &mut store);
            }
            world.resource_mut::<parked::ParkedViews>().0 = store;
        } else if world.get::<CodeEditor>(e).is_some_and(|c| c.content_dirty) {
            // Same document, edited since last sync: push the buffer back.
            let joined = world.get::<CodeEditor>(e).map(join).unwrap_or_default();
            (spec.store)(world, &joined);
            if let Some(mut ed) = world.get_mut::<CodeEditor>(e) {
                ed.content_dirty = false;
            }
        }

        if let Some(line) = spec.take_goto_line.as_ref().and_then(|take| take(world)) {
            if let Some(mut ed) = world.get_mut::<CodeEditor>(e) {
                super::edit::goto_line(&mut ed, line.saturating_sub(1));
            }
            // You jumped there to work on it, so the next key belongs to it.
            focus_code_editor(world, e);
        }

        // Push the host's live font size (zoom). `code_metrics` picks up the
        // change next and recomputes the derived metrics + flags a re-render.
        if let Some(fs) = spec.font_size.as_ref() {
            let size = fs(&Rx::new(&*world)).clamp(6.0, 48.0);
            if let Some(mut ed) = world.get_mut::<CodeEditor>(e) {
                if (ed.font_size - size).abs() > f32::EPSILON {
                    ed.font_size = size;
                }
            }
        }

        // Push the live view preferences (each read is a cheap resource lookup).
        let wrap = spec.word_wrap.as_ref().map(|f| f(&Rx::new(&*world)));
        let ws = spec.show_whitespace.as_ref().map(|f| f(&Rx::new(&*world)));
        let mini = spec.show_minimap.as_ref().map(|f| f(&Rx::new(&*world)));
        let ac = spec.auto_close.as_ref().map(|f| f(&Rx::new(&*world)));
        let comment = spec.line_comment.as_ref().map(|f| f(&Rx::new(&*world)));
        let errors = spec.line_errors.as_ref().map(|f| f(&Rx::new(&*world))).unwrap_or_default();
        if let Some(mut ed) = world.get_mut::<CodeEditor>(e) {
            // Placed again for another document as well as for other errors: two
            // files can have the same error on the same line.
            if ed.errors.reported != errors || ed.errors.document != Some(key) {
                ed.errors = LineErrors::new(errors, key, &ed.text);
                ed.dirty = true;
            }
            if let Some(w) = wrap {
                if ed.wrap != w {
                    ed.wrap = w;
                    ed.dirty = true;
                }
            }
            if let Some(w) = ws {
                if ed.show_whitespace != w {
                    ed.show_whitespace = w;
                    ed.dirty = true;
                }
            }
            if let Some(m) = mini {
                if ed.show_minimap != m {
                    ed.show_minimap = m;
                    // The text area narrows or widens, so wrapping and the
                    // current-line band have to be laid out again.
                    ed.dirty = true;
                }
            }
            if let Some(a) = ac {
                ed.auto_close = a;
            }
            if let Some(c) = comment {
                ed.line_comment = c;
            }
        }

        world.entity_mut(e).insert(binding);
    }
}

#[cfg(test)]
mod tests {
    use super::super::code_editor_for_test as mk;
    use super::super::history::Snapshot;
    use super::*;

    fn rename(line: &str) -> Option<String> {
        line.contains("\"a.mp3\"").then(|| line.replace("\"a.mp3\"", "\"sfx/a.mp3\""))
    }

    /// A host with several documents, one of them showing.
    #[derive(Resource)]
    struct Docs {
        active: usize,
        files: Vec<String>,
        goto: Option<usize>,
    }

    fn host(files: &[&str]) -> (World, Entity) {
        let mut world = World::new();
        world.insert_resource(Docs {
            active: 0,
            files: files.iter().map(|f| f.to_string()).collect(),
            goto: None,
        });
        let spec = CodeBindingSpec {
            doc_key: Box::new(|w| w.get_resource::<Docs>().unwrap().active as u64),
            load: Box::new(|w| {
                let docs = w.get_resource::<Docs>().unwrap();
                docs.files[docs.active].clone()
            }),
            store: Box::new(|w, text| {
                let mut docs = w.resource_mut::<Docs>();
                let active = docs.active;
                docs.files[active] = text.to_string();
            }),
            make_highlighter: Box::new(|_| Box::new(|_, st| (Vec::new(), st))),
            font_size: None,
            word_wrap: None,
            show_whitespace: None,
            show_minimap: None,
            auto_close: None,
            line_comment: None,
            take_goto_line: Some(Box::new(|w| w.resource_mut::<Docs>().goto.take())),
            line_errors: None,
        };
        let e = world.spawn((mk(""), CodeBinding(spec))).id();
        code_sync(&mut world);
        (world, e)
    }

    fn show(world: &mut World, doc: usize) {
        world.resource_mut::<Docs>().active = doc;
        code_sync(world);
    }

    fn paste(world: &mut World, e: Entity, text: &str) {
        super::super::edit::paste(&mut world.get_mut::<CodeEditor>(e).unwrap(), text);
        code_sync(world);
    }

    #[test]
    fn an_edit_keeps_the_final_line_break() {
        let (mut world, e) = host(&["a\nb\n"]);
        paste(&mut world, e, "x");
        assert_eq!(world.resource::<Docs>().files[0], "xa\nb\n");
    }

    #[test]
    fn an_edit_adds_no_final_line_break() {
        let (mut world, e) = host(&["a\nb"]);
        paste(&mut world, e, "x");
        assert_eq!(world.resource::<Docs>().files[0], "xa\nb");
    }

    #[test]
    fn an_edit_keeps_windows_line_endings() {
        let (mut world, e) = host(&["a\r\nb\r\n"]);
        paste(&mut world, e, "x");
        assert_eq!(world.resource::<Docs>().files[0], "xa\r\nb\r\n");
    }

    #[test]
    fn a_document_shown_again_keeps_its_place_and_its_undo() {
        let (mut world, e) = host(&["one\ntwo\nthree", "other"]);
        super::super::edit::goto_line(&mut world.get_mut::<CodeEditor>(e).unwrap(), 2);
        paste(&mut world, e, "x");

        show(&mut world, 1);
        let ed = world.get::<CodeEditor>(e).unwrap();
        assert_eq!((ed.cursor_line, ed.cursor_col), (0, 0), "a new document starts at the top");
        super::super::edit::undo(&mut world.get_mut::<CodeEditor>(e).unwrap());
        assert_eq!(world.get::<CodeEditor>(e).unwrap().text, ["other"], "undo must not cross documents");

        show(&mut world, 0);
        let mut ed = world.get_mut::<CodeEditor>(e).unwrap();
        assert_eq!((ed.cursor_line, ed.cursor_col), (2, 1));
        super::super::edit::undo(&mut ed);
        assert_eq!(ed.text, ["one", "two", "three"]);
    }

    /// The dock despawns the code panel when another tab in its leaf is picked,
    /// and builds a fresh widget when it comes back.
    fn remount(world: &mut World, old: Entity) -> Entity {
        world.init_resource::<parked::ParkedViews>();
        world.add_observer(parked::park_on_remove);
        world.flush();
        let spec = world.entity_mut(old).take::<CodeBinding>().unwrap();
        world.despawn(old);
        let e = world.spawn((super::super::code_editor_for_test(""), spec)).id();
        code_sync(world);
        e
    }

    #[test]
    fn every_file_keeps_its_undo_when_the_panel_is_rebuilt() {
        let (mut world, e) = host(&["one", "other"]);
        paste(&mut world, e, "x");
        show(&mut world, 1);
        paste(&mut world, e, "y");

        let e = remount(&mut world, e);
        let mut ed = world.get_mut::<CodeEditor>(e).unwrap();
        assert_eq!(ed.text, ["yother"]);
        super::super::edit::undo(&mut ed);
        assert_eq!(ed.text, ["other"], "the shown file's undo survives the rebuild");

        show(&mut world, 0);
        let mut ed = world.get_mut::<CodeEditor>(e).unwrap();
        super::super::edit::undo(&mut ed);
        assert_eq!(ed.text, ["one"], "so does the undo of a file that was parked");
    }

    #[test]
    fn a_document_changed_while_away_starts_fresh() {
        let (mut world, e) = host(&["one", "other"]);
        paste(&mut world, e, "x");
        show(&mut world, 1);
        world.resource_mut::<Docs>().files[0] = "rewritten".into();
        show(&mut world, 0);

        let mut ed = world.get_mut::<CodeEditor>(e).unwrap();
        super::super::edit::undo(&mut ed);
        assert_eq!(ed.text, ["rewritten"]);
    }

    #[test]
    fn a_jump_lands_in_the_document_switched_to() {
        let (mut world, e) = host(&["one", "a\nb\nc"]);
        world.resource_mut::<Docs>().goto = Some(3);
        show(&mut world, 1);
        let ed = world.get::<CodeEditor>(e).unwrap();
        assert_eq!(ed.cursor_line, 2);
        assert!(ed.focused);
        assert!(world.resource::<Docs>().goto.is_none(), "a jump happens once");
    }

    #[test]
    fn the_text_and_its_history_both_follow() {
        let mut world = World::new();
        let mut ed = mk("x = 1\nplay(\"a.mp3\")");
        // An earlier state of the buffer, one Ctrl+Z away.
        ed.history.push(Snapshot {
            text: vec!["play(\"a.mp3\")".into()],
            cursor_line: 0,
            cursor_col: 0,
            anchor_line: 0,
            anchor_col: 0,
        });
        let e = world.spawn(ed).id();

        rewrite_code_lines(&mut world, &rename);

        let mut ed = world.get_mut::<CodeEditor>(e).unwrap();
        assert_eq!(ed.text, ["x = 1", "play(\"sfx/a.mp3\")"]);
        assert!(!ed.content_dirty, "the host already has the new text");
        let current = Snapshot {
            text: ed.text.clone(),
            cursor_line: 0,
            cursor_col: 0,
            anchor_line: 0,
            anchor_col: 0,
        };
        let undone = ed.history.undo(current).unwrap();
        assert_eq!(undone.text, ["play(\"sfx/a.mp3\")"], "undo must not bring the old path back");
    }

    #[test]
    fn a_caret_past_a_shortened_line_is_pulled_back() {
        let mut world = World::new();
        let mut ed = mk("play(\"long/path.mp3\")");
        ed.cursor_col = 21;
        ed.anchor_col = 21;
        let e = world.spawn(ed).id();

        rewrite_code_lines(&mut world, &|l| Some(l.replace("long/path.mp3", "p.mp3")));

        let ed = world.get::<CodeEditor>(e).unwrap();
        assert_eq!(ed.text[0], "play(\"p.mp3\")");
        assert_eq!(ed.cursor_col, 13);
        assert_eq!(ed.anchor_col, 13);
    }
}
