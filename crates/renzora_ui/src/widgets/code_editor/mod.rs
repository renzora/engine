//! Code editor — a monospace, syntax-highlighted, editable text view with the
//! editing features you expect from a real editor (VSCode-style): undo/redo,
//! multi-line indent, auto-close pairs, auto-indent, line move/duplicate,
//! comment toggle, word-wise motion, clipboard, **code folding**, and **word
//! wrap**.
//!
//! Monospace makes caret/scroll math trivial: column → pixel is `col * char_w`,
//! except for the wide scripts (Hangul, CJK), which a fallback font draws at a
//! measured `wide_w` (see [`layout::is_wide`]). IME composition is drawn at the
//! caret but kept out of the buffer until the IME commits it.
//! Every metric (line height, gutter width, caret height, char advance) is
//! *derived from the live font size* ([`CodeEditor::font_size`]), so the editor
//! honors the zoom level (Ctrl +/-) and the Settings code-font size instead of a
//! hardcoded 13px. The per-font advance ratio is measured from the actual font
//! (see [`systems::code_probe`]) rather than assuming 0.6em, so non-default mono
//! fonts (Fira Code, Source Code Pro, …) still get pixel-correct carets.
//!
//! Monospace is intentional and matches every real code editor: Bevy's
//! `PositionedGlyph` exposes a glyph's pixel position but not its source
//! character/cluster index, so mapping an arbitrary glyph back to a column (what
//! proportional click/caret hit-testing needs) isn't available for our
//! multi-token text. Ligature mono fonts still work — a ligature keeps the
//! combined cell advance, so per-character column math stays exact.
//!
//! The doc is a `Vec<String>`; folding/wrapping don't touch it — instead a
//! **visual-row model** ([`layout`]) maps the buffer to the flat list of rows
//! actually drawn (fold bodies removed, long lines split). Caret, selection,
//! scrolling and hit-testing are all expressed in visual rows, so folding and
//! wrapping compose for free. [`systems::code_input`] edits the buffer,
//! [`systems::code_render`] reconciles the visible rows (gutter + colored token
//! spans + overlays) — hashing what each row draws so a keystroke only rebuilds
//! the row it changed — and [`systems::code_caret`] positions the blinking
//! cursor.
//!
//! Submodules: [`layout`] (visual rows), [`folding`] (fold detection),
//! [`history`] (undo/redo), [`highlight`] (fallback tokenizer), [`edit`]
//! (document ops), [`systems`].

use bevy::prelude::*;
use crate::UiCursor;
use bevy::window::SystemCursorIcon;

use crate::interaction::PASS_THROUGH;
use crate::theme::*;
use crate::UiInteraction;

mod binding;
mod edit;
mod folding;
mod errors;
mod history;
pub(crate) mod highlight;
mod layout;
mod minimap;
mod parked;
mod systems;

pub use binding::{bind_code, blur_code_editors, focus_code_editor, rewrite_code_lines, CodeBindingSpec};

use history::History;

/// Default code-font size (logical px) until the host pushes one via the
/// binding's `font_size` closure.
const DEFAULT_FONT_SIZE: f32 = 14.0;
/// Gutter line-number size relative to the code font (was 11/13).
const GUTTER_SIZE_RATIO: f32 = 11.0 / 13.0;
/// Line height relative to the code font (was 18/13 ≈ 1.385).
const LINE_H_RATIO: f32 = 18.0 / 13.0;
/// Caret height relative to the code font (was 16/13).
const CARET_H_RATIO: f32 = 16.0 / 13.0;
/// Fallback monospace advance (em) before [`systems::code_probe`] measures the
/// real one for the active font. 0.6 is exact for the bundled mono fonts.
const DEFAULT_ADVANCE: f32 = 0.6;
/// Horizontal padding between the gutter edge and the code text (logical px).
const PAD: f32 = 8.0;
/// Left+right breathing room added to the gutter around the digits (logical px).
const GUTTER_PAD: f32 = 14.0;
/// Extra gutter width reserved for the fold chevron column (logical px).
const FOLD_COL_W: f32 = 14.0;
/// Columns per indent level — matches the Tab key's 4-space insert (see
/// [`edit`]). Used for indent guides, block indent, and fold detection.
pub(crate) const TAB_WIDTH: usize = 4;

/// An active fold over buffer lines `start..=end`. The header (`start`) stays
/// visible; the body (`start+1..=end`) is hidden. Display-only — the buffer text
/// is never mutated by folding, so a fold can't corrupt what gets saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Fold {
    pub start: usize,
    pub end: usize,
}

/// Per-editor derived metrics, all logical px (except `font_size` which is the
/// source). Recomputed from [`CodeEditor::font_size`] / `advance_ratio` /
/// line-count by [`CodeEditor::recompute_metrics`].
#[derive(Clone, Copy)]
pub(crate) struct Metrics {
    pub font_size: f32,
    pub gutter_size: f32,
    pub line_h: f32,
    pub caret_h: f32,
    pub char_w: f32,
    /// Advance of a wide character (see [`layout::is_wide`]).
    pub wide_w: f32,
    pub gutter_w: f32,
    pub pad: f32,
}

/// The pass that gives an editor typing focus when it is clicked and takes it
/// away on a click anywhere else.
///
/// A host whose own control hands focus to the editor (a file tab, an error row)
/// runs after this. Its click is outside the editor, so running before would
/// have the focus taken straight back in the same frame.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct CodeEditorPointer;

/// Registers the code-editor systems.
pub(crate) struct CodeEditorPlugin;

/// True while any [`CodeEditor`] widget has keyboard focus. The viewport's focus
/// tracker reads this so global editor shortcuts stand down while you're typing in
/// a code panel — most importantly Ctrl+Z, which would otherwise fire the scene /
/// hierarchy undo *at the same time* as the code editor's own undo.
#[derive(Resource, Default)]
pub struct AnyCodeEditorFocused(pub bool);

/// Keep [`AnyCodeEditorFocused`] in sync with whether any code editor is focused.
pub(crate) fn track_code_editor_focus(
    editors: Query<&CodeEditor>,
    mut focused: ResMut<AnyCodeEditorFocused>,
) {
    let any = editors.iter().any(|e| e.focused);
    if focused.0 != any {
        focused.0 = any;
    }
}

impl Plugin for CodeEditorPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AnyCodeEditorFocused>();
        app.add_systems(
            Update,
            (
                // Runs first so a doc switch reloads the buffer (and stores the
                // previous frame's edits) before input/render see it.
                //
                // Exclusive, so a sync point for the schedule even when it walks
                // nothing; it touches only bound editors, so it waits for one.
                binding::code_sync.run_if(any_with_component::<binding::CodeBinding>),
                // Gated on an editor existing, so an editor with no code panel
                // open pays nothing for them.
                (
                    // Recompute derived metrics (and measure the font advance)
                    // before anything reads char_w / line_h this frame.
                    systems::code_metrics,
                    systems::code_probe,
                    systems::code_measure,
                    // Fold-chevron clicks before the text click handler so a
                    // chevron press doesn't also move the caret.
                    systems::code_fold_click,
                    systems::code_pointer.in_set(CodeEditorPointer),
                    systems::code_theme_watch,
                    systems::code_render,
                    // After the render so it sees this frame's scroll.
                    minimap::code_minimap,
                    systems::code_caret,
                    systems::code_ime_position,
                    // After the wheel and after `code_measure`, so the thumb is
                    // placed from this frame's scroll index and row count.
                    systems::code_scrollbar_sync,
                )
                    .run_if(any_with_component::<CodeEditor>),
                // Not gated on an editor existing: a reader that resumes when
                // an editor opens would replay the keys from before it existed.
                // (It also acts on held chord keys without a message, so it is
                // not gated on its message either.)
                systems::code_input,
                // Gated on exactly the message it reads, which never leaves a
                // stale one unread for later.
                systems::code_scroll.run_if(on_message::<bevy::input::mouse::MouseWheel>),
                // Runs every frame while the flag is up, so it is lowered when
                // the last editor goes; while down, only an editor changing
                // (taking focus) can raise it.
                track_code_editor_focus.run_if(
                    |focused: Res<AnyCodeEditorFocused>, changed: Query<(), Changed<CodeEditor>>| {
                        focused.0 || !changed.is_empty()
                    },
                ),
            ),
        );
    }
}

/// One colored run within a code line, produced by an injected [`Highlighter`].
/// `len` is the run length in **bytes** (the runs must exactly cover the line,
/// matching the host tokenizer's byte spans).
pub struct CodeToken {
    pub len: usize,
    pub color: Color,
}

/// A per-line tokenizer injected by the host crate (which owns the language
/// grammars). Given a line (no trailing `\n`) and the incoming cross-line state
/// (an opaque `u32`, e.g. `0` = normal, `1` = inside a block comment), it
/// returns the colored runs covering the line plus the outgoing state for the
/// next line. Lets ember stay language-agnostic without depending back on the
/// code-editor crate.
pub type Highlighter = Box<dyn Fn(&str, u32) -> (Vec<CodeToken>, u32) + Send + Sync>;

#[derive(Component)]
pub(crate) struct CodeEditor {
    text: Vec<String>,
    cursor_line: usize,
    cursor_col: usize,
    anchor_line: usize,
    anchor_col: usize,
    /// Sticky target column for vertical movement (Up/Down keep the visual x
    /// even across shorter lines), VSCode-style. Reset on horizontal edits.
    goal_col: Option<usize>,
    /// Scroll position as a **visual-row** offset (not a buffer line), so it
    /// stays correct with folds and wrap.
    scroll: usize,
    /// Live code-font size (logical px); driven by the host zoom / settings.
    font_size: f32,
    /// Measured monospace advance as a fraction of `font_size` (the probe
    /// updates this; [`DEFAULT_ADVANCE`] until then).
    advance_ratio: f32,
    /// Derived: `font_size * advance_ratio`.
    char_w: f32,
    /// Measured advance of a wide character (Hangul, CJK) as a fraction of
    /// `font_size`; [`DEFAULT_WIDE_ADVANCE`] until the wide probe reports.
    wide_ratio: f32,
    /// Derived: `font_size * wide_ratio`.
    wide_w: f32,
    /// The IME preedit (a Hangul syllable being composed), drawn at the caret
    /// but not part of `text` until the IME commits it, so it never reaches the
    /// undo history or the bound document half-built.
    preedit: String,
    /// Drop IME commits until the IME reports the composition over: focus left
    /// an input mid-composition, its syllable was committed there, and the IME
    /// may still flush the same syllable. See `widgets::ime::ime_focus_sync`.
    ime_discard: bool,
    /// Derived line height.
    line_h: f32,
    /// Derived gutter width (grows with the digit count; includes the fold col).
    gutter_w: f32,
    /// Viewport width (logical px), tracked by `code_measure`; used to size
    /// full-width overlays and to compute the wrap column count.
    view_w: f32,
    /// Number of visual rows that fit in the viewport height.
    visible: usize,
    /// Active folds. Display-only; kept anchored across edits by [`folding`].
    folds: Vec<Fold>,
    /// Word wrap on/off (host-driven via the binding).
    wrap: bool,
    /// Derived wrap width in columns (0 = no wrap); set by `code_measure`.
    wrap_cols: usize,
    /// Draw whitespace markers (host-driven).
    show_whitespace: bool,
    /// Draw the minimap down the right edge (host-driven).
    show_minimap: bool,
    /// The current press started on the minimap, so dragging scrolls the view
    /// instead of selecting text, even when the pointer strays left of it.
    minimap_drag: bool,
    /// Insert the closing half of `()[]{}""''` when typing the opener.
    auto_close: bool,
    /// Line-comment token for the active language (`"//"`, `"--"`, `"#"`, …),
    /// used by the toggle-comment command. `None` disables it.
    line_comment: Option<String>,
    /// Undo/redo history.
    history: History,
    focused: bool,
    dirty: bool,
    /// Set whenever the document text is mutated (not on caret moves). Watched
    /// by [`binding::code_sync`] to push the buffer back to the host store.
    content_dirty: bool,
    /// Identity of the currently loaded document; a change triggers a reload.
    last_key: Option<u64>,
    /// The caret, scroll, folds and undo history of documents shown earlier,
    /// put back when one of them is shown again (see [`parked`]).
    parked: Vec<parked::ParkedView>,
    /// The document came in with Windows line endings, so it goes back out with
    /// them. The buffer itself holds bare lines either way.
    crlf: bool,
    /// Scroll the caret into the middle of the view once the viewport has been
    /// measured. A jump can arrive with the document it lands in, before the
    /// row count or wrap width for it is known.
    reveal: bool,
    /// Host-injected per-line highlighter; falls back to the built-in Rust-ish
    /// tokenizer when `None`.
    highlighter: Option<Highlighter>,
    /// The errors to mark on their lines (host-driven).
    errors: errors::LineErrors,
    /// Multi-click tracking (double = word, triple = line select). `(time,
    /// line, col, count)`.
    last_click: Option<(f32, usize, usize, u8)>,
    /// The row entities currently drawn under [`Self::body`], in visual order,
    /// each with the signature it was built from. `code_render` reconciles
    /// against this instead of rebuilding every row (see its docs).
    rendered: Vec<RenderedRow>,
    body: Entity,
    caret: Entity,
}

/// One drawn row: the entity rendering it and a hash of everything it draws.
/// A render pass that produces the same hash leaves the entity alone.
#[derive(Clone, Copy)]
pub(crate) struct RenderedRow {
    pub entity: Entity,
    pub sig: u64,
}

impl CodeEditor {
    /// Whether this editor has keyboard focus (arrow keys move its caret) —
    /// read by the scroll-area arrow-key scroll to stand down while typing.
    pub(crate) fn is_focused(&self) -> bool {
        self.focused
    }

    /// Recompute the derived metrics from the live font size / advance / line
    /// count. Returns `true` if any visible-affecting metric changed (so callers
    /// can flag a re-render).
    fn recompute_metrics(&mut self) -> bool {
        let char_w = self.font_size * self.advance_ratio;
        let wide_w = self.font_size * self.wide_ratio;
        let line_h = (self.font_size * LINE_H_RATIO).round().max(self.font_size + 2.0);
        let digits = self.text.len().max(1).to_string().len().max(2);
        let gutter_w = (digits as f32 * char_w + GUTTER_PAD + FOLD_COL_W).round();
        let changed = char_w != self.char_w
            || wide_w != self.wide_w
            || line_h != self.line_h
            || gutter_w != self.gutter_w;
        self.char_w = char_w;
        self.wide_w = wide_w;
        self.line_h = line_h;
        self.gutter_w = gutter_w;
        changed
    }

    /// Whether the minimap is on screen: switched on, and the view wide enough
    /// that it would not crowd out the code. A narrow docked panel keeps every
    /// column for the text, which is what the strip would be taking.
    fn minimap_visible(&self) -> bool {
        self.show_minimap && self.view_w >= minimap::MIN_VIEW_W
    }

    /// Width of the text area: the view, less the minimap when it is showing.
    /// Wrapping and the current-line band stop here so nothing is drawn under
    /// the strip.
    fn text_w(&self) -> f32 {
        if self.minimap_visible() {
            (self.view_w - minimap::WIDTH - SCROLLBAR_W).max(0.0)
        } else {
            self.view_w
        }
    }

    fn metrics(&self) -> Metrics {
        Metrics {
            font_size: self.font_size,
            gutter_size: self.font_size * GUTTER_SIZE_RATIO,
            line_h: self.line_h,
            caret_h: self.font_size * CARET_H_RATIO,
            char_w: self.char_w,
            wide_w: self.wide_w,
            gutter_w: self.gutter_w,
            pad: PAD,
        }
    }

    /// Drawn width of the characters `[from, to)` of buffer line `line`.
    fn span_w(&self, line: usize, from: usize, to: usize) -> f32 {
        self.text
            .get(line)
            .map_or(0.0, |l| layout::span_w(l, from, to, self.char_w, self.wide_w))
    }

    /// Drawn width of the IME preedit.
    fn preedit_w(&self) -> f32 {
        layout::span_w(&self.preedit, 0, usize::MAX, self.char_w, self.wide_w)
    }

    /// Whether this editor holds focus, so the window should allow the IME.
    pub(crate) fn wants_ime(&self) -> bool {
        self.focused
    }

    /// Whether focus left this editor mid-composition.
    pub(crate) fn has_stranded_preedit(&self) -> bool {
        !self.focused && !self.preedit.is_empty()
    }

    /// Focus left mid-composition: commit the preedit into the buffer, as an
    /// OS text field does. Returns whether there was one, in which case the
    /// IME is still composing it on its side and has to be ended.
    pub(crate) fn finish_composition(&mut self) -> bool {
        if !self.has_stranded_preedit() {
            return false;
        }
        let preedit = std::mem::take(&mut self.preedit);
        edit::commit_ime(self, &preedit);
        true
    }

    /// Drop the IME's flush of a composition another input already committed.
    pub(crate) fn discard_next_commit(&mut self) {
        self.ime_discard = true;
    }

    /// The current visual-row list (fold bodies removed, long lines wrapped).
    fn rows(&self) -> Vec<layout::VisualRow> {
        layout::build_rows(&self.text, &self.folds, self.wrap_cols)
    }

    /// The furthest the view scrolls: the last row sits at the bottom of the
    /// viewport. It used to be `rows - 1`, which let the wheel push the whole
    /// file up and out of view until only its last line was left at the top,
    /// over a panel of empty space.
    fn max_scroll(&self, rows: usize) -> usize {
        rows.saturating_sub(self.visible.max(1))
    }

    /// Reset per-document transient state on a document switch: fold anchors
    /// (they index the old buffer), undo history, and click tracking.
    fn reset_view_state(&mut self) {
        self.folds.clear();
        self.history.clear();
        self.last_click = None;
        self.wrap_cols = 0;
    }

    /// A snapshot of the current buffer/cursor for the undo history.
    fn snapshot(&self) -> history::Snapshot {
        history::Snapshot {
            text: self.text.clone(),
            cursor_line: self.cursor_line,
            cursor_col: self.cursor_col,
            anchor_line: self.anchor_line,
            anchor_col: self.anchor_col,
        }
    }

    /// Restore a history snapshot (used by undo/redo).
    fn restore(&mut self, s: history::Snapshot) {
        self.text = s.text;
        self.cursor_line = s.cursor_line.min(self.text.len().saturating_sub(1));
        self.cursor_col = s.cursor_col.min(layout::char_len(&self.text, self.cursor_line));
        self.anchor_line = s.anchor_line.min(self.text.len().saturating_sub(1));
        self.anchor_col = s.anchor_col.min(layout::char_len(&self.text, self.anchor_line));
        // Folds anchored to lines that no longer exist would be invalid; the
        // simplest correct move on an undo is to drop out-of-range folds.
        let n = self.text.len();
        self.folds.retain(|f| f.end < n);
        self.content_dirty = true;
        self.dirty = true;
    }
}

#[derive(Component)]
pub(crate) struct CodeViewport {
    editor: Entity,
}

/// Width of the code editor's scrollbar, in logical px.
pub(crate) const SCROLLBAR_W: f32 = 8.0;

/// The scrollbar track, which knows which editor it reports on.
#[derive(Component)]
pub(crate) struct CodeScrollTrack {
    pub editor: Entity,
}

/// The moving part, sized and positioned by `code_scrollbar_sync`.
#[derive(Component)]
pub(crate) struct CodeScrollThumb;

/// A clickable gutter fold chevron. Toggles the fold headed by `line` on the
/// editor it points at.
#[derive(Component)]
pub(crate) struct CodeFoldToggle {
    pub editor: Entity,
    pub line: usize,
}

/// A hidden, laid-out probe used to measure the active mono font's real advance
/// (see [`systems::code_probe`]). Holds the editor it feeds.
#[derive(Component)]
pub(crate) struct CodeProbe {
    pub editor: Entity,
    /// Measures the wide-character advance instead of the mono one.
    pub wide: bool,
}

fn mono(font: &bevy::text::FontSource, size: f32) -> TextFont {
    TextFont {
        font: font.clone(),
        font_size: bevy::text::FontSize::Px(size),
        ..default()
    }
}

/// Create a code editor showing `text` (highlighted as Rust-like source).
pub fn code_editor(commands: &mut Commands, text: &str) -> Entity {
    let lines: Vec<String> = if text.is_empty() {
        vec![String::new()]
    } else {
        text.lines().map(|l| l.to_string()).collect()
    };
    let root = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(260.0),
                flex_direction: FlexDirection::Column,
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(6.0)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(rgb(window_bg())),
            BorderColor::all(rgb(border())),
            Name::new("code-editor"),
        ))
        .id();
    let viewport = commands
        .spawn((
            Node {
                flex_grow: 1.0,
                position_type: PositionType::Relative,
                overflow: Overflow::clip(),
                ..default()
            },
            UiInteraction::default(),
            UiCursor::default(),
            CodeViewport { editor: root },
            crate::cursor_icon::HoverCursor(SystemCursorIcon::Text),
            Name::new("code-viewport"),
        ))
        .id();
    let body = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                ..default()
            },
            Name::new("code-body"),
        ))
        .id();
    let caret = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                width: Val::Px(2.0),
                height: Val::Px(DEFAULT_FONT_SIZE * CARET_H_RATIO),
                display: Display::None,
                ..default()
            },
            BackgroundColor(rgb(syntax_palette().cursor)),
            PASS_THROUGH,
            Name::new("code-caret"),
        ))
        .id();
    // Hidden probe: laid out (so Bevy computes its `TextLayoutInfo`) but not
    // visible. `code_probe` reads its width to derive the real font advance.
    let probe = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                ..default()
            },
            Text::new(PROBE_TEXT),
            // Seeded with the generic monospace family; `code_probe` swaps in the
            // editor's actual mono font (and size) before reading the advance.
            mono(&bevy::text::FontSource::monospace(), DEFAULT_FONT_SIZE),
            TextLayout::no_wrap(),
            Visibility::Hidden,
            PASS_THROUGH,
            CodeProbe { editor: root, wide: false },
            Name::new("code-probe"),
        ))
        .id();
    // The same for the wide scripts, which the fallback font draws at an
    // advance of its own (see `layout::is_wide`).
    let wide_probe = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                ..default()
            },
            Text::new(PROBE_WIDE_TEXT),
            mono(&bevy::text::FontSource::monospace(), DEFAULT_FONT_SIZE),
            TextLayout::no_wrap(),
            Visibility::Hidden,
            PASS_THROUGH,
            CodeProbe { editor: root, wide: true },
            Name::new("code-probe-wide"),
        ))
        .id();
    // Vertical scrollbar. Drawn rather than delegated to ember's `scroll_view`:
    // this viewport does not scroll a laid-out subtree, it renders a window of
    // rows chosen by `CodeEditor::scroll`, so there is no overflowing content
    // for a generic scroll container to measure. The wheel already moved that
    // index; what was missing was any indication of where in the file you were.
    let track = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(0.0),
                top: Val::Px(0.0),
                bottom: Val::Px(0.0),
                width: Val::Px(SCROLLBAR_W),
                display: Display::None,
                ..default()
            },
            BackgroundColor(Color::NONE),
            // Passive: the wheel and the click-to-place-caret behaviour below it
            // both belong to the viewport, and a track that swallowed presses
            // would put a dead 8px strip down the right of every file.
            PASS_THROUGH,
            CodeScrollTrack { editor: root },
            Name::new("code-scroll-track"),
        ))
        .id();
    let thumb = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(1.0),
                right: Val::Px(1.0),
                top: Val::Px(0.0),
                height: Val::Px(0.0),
                border_radius: BorderRadius::all(Val::Px(3.0)),
                ..default()
            },
            BackgroundColor(rgb(text_muted()).with_alpha(0.45)),
            PASS_THROUGH,
            CodeScrollThumb,
            Name::new("code-scroll-thumb"),
        ))
        .id();
    commands.entity(track).add_child(thumb);
    // After the body so it draws over any long line running underneath it.
    let minimap = minimap::spawn(commands, root);
    commands.entity(viewport).add_children(&[body, caret, probe, wide_probe, minimap, track]);
    commands.entity(root).add_child(viewport);
    let mut ed = CodeEditor {
        text: lines,
        cursor_line: 0,
        cursor_col: 0,
        anchor_line: 0,
        anchor_col: 0,
        goal_col: None,
        scroll: 0,
        font_size: DEFAULT_FONT_SIZE,
        advance_ratio: DEFAULT_ADVANCE,
        char_w: DEFAULT_FONT_SIZE * DEFAULT_ADVANCE,
        wide_ratio: DEFAULT_WIDE_ADVANCE,
        wide_w: DEFAULT_FONT_SIZE * DEFAULT_WIDE_ADVANCE,
        preedit: String::new(),
        ime_discard: false,
        line_h: (DEFAULT_FONT_SIZE * LINE_H_RATIO).round(),
        gutter_w: 0.0,
        view_w: 0.0,
        visible: 1,
        folds: Vec::new(),
        wrap: false,
        wrap_cols: 0,
        show_whitespace: false,
        show_minimap: false,
        minimap_drag: false,
        auto_close: true,
        line_comment: None,
        history: History::default(),
        focused: false,
        dirty: true,
        content_dirty: false,
        last_key: None,
        parked: Vec::new(),
        crlf: false,
        reveal: false,
        highlighter: None,
        errors: errors::LineErrors::default(),
        last_click: None,
        rendered: Vec::new(),
        body,
        caret,
    };
    ed.recompute_metrics();
    commands.entity(root).insert(ed);
    root
}

/// Probe string: many `0`s so a divide gives a stable advance. Mono fonts make
/// every glyph the same width, so the digit choice is arbitrary.
const PROBE_TEXT: &str = "0000000000";
const PROBE_LEN: f32 = 10.0;
/// Wide-character probe, the same length as [`PROBE_TEXT`].
const PROBE_WIDE_TEXT: &str = "가가가가가가가가가가";
/// Fallback wide advance (em) before the wide probe reports: CJK fonts draw
/// Hangul close to a full em.
const DEFAULT_WIDE_ADVANCE: f32 = 1.0;

/// Build a bare [`CodeEditor`] for unit tests (no ECS entities). The editing
/// logic in [`edit`]/[`layout`]/[`folding`] is pure, so tests drive it directly
/// without spinning up an `App`.
#[cfg(test)]
pub(crate) fn code_editor_for_test(text: &str) -> CodeEditor {
    let lines: Vec<String> = if text.is_empty() {
        vec![String::new()]
    } else {
        text.lines().map(|l| l.to_string()).collect()
    };
    let mut ed = CodeEditor {
        text: lines,
        cursor_line: 0,
        cursor_col: 0,
        anchor_line: 0,
        anchor_col: 0,
        goal_col: None,
        scroll: 0,
        font_size: DEFAULT_FONT_SIZE,
        advance_ratio: DEFAULT_ADVANCE,
        char_w: DEFAULT_FONT_SIZE * DEFAULT_ADVANCE,
        wide_ratio: DEFAULT_WIDE_ADVANCE,
        wide_w: DEFAULT_FONT_SIZE * DEFAULT_WIDE_ADVANCE,
        preedit: String::new(),
        ime_discard: false,
        line_h: (DEFAULT_FONT_SIZE * LINE_H_RATIO).round(),
        gutter_w: 0.0,
        view_w: 400.0,
        visible: 50,
        folds: Vec::new(),
        wrap: false,
        wrap_cols: 0,
        show_whitespace: false,
        show_minimap: false,
        minimap_drag: false,
        auto_close: true,
        line_comment: None,
        history: History::default(),
        focused: true,
        dirty: true,
        content_dirty: false,
        last_key: None,
        parked: Vec::new(),
        crlf: false,
        reveal: false,
        highlighter: None,
        errors: errors::LineErrors::default(),
        last_click: None,
        rendered: Vec::new(),
        body: Entity::PLACEHOLDER,
        caret: Entity::PLACEHOLDER,
    };
    ed.recompute_metrics();
    ed
}
