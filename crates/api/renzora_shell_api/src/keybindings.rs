//! Editor keybinding types — shared between editor plugins via renzora.
//!
//! Moved here from `renzora_keybindings` so that camera, gizmo, and other
//! editor plugin DLLs can use these types without depending on each other.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

/// Actions that can be bound to keys
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum EditorAction {
    // Camera movement
    CameraMoveForward,
    CameraMoveBackward,
    CameraMoveLeft,
    CameraMoveRight,
    CameraMoveUp,
    CameraMoveDown,
    CameraMoveFaster,
    FocusSelected,

    // Tool modes
    ToolSelect,
    GizmoTranslate,
    GizmoRotate,
    GizmoScale,

    // Modal transforms (Blender-style)
    ModalGrab,
    ModalRotate,
    ModalScale,

    // Selection
    SelectUnderCursor,
    Delete,
    Duplicate,
    DuplicateAndMove,
    Deselect,
    /// Teleport the selected entity to the point under the mouse cursor.
    MoveSelectionToCursor,
    /// Lower each selected entity onto the surface beneath it.
    DropToSurface,

    // Edit operations
    Undo,
    Redo,
    CreateNode,
    Copy,
    Paste,

    // File operations
    SaveScene,
    SaveSceneAs,
    OpenScene,
    NewScene,
    OpenSettings,

    // View operations
    ToggleBottomPanel,
    ToggleWireframe,
    ToggleLighting,
    ToggleGrid,
    /// Show or hide the game's UI over the viewport, in 2D and 3D alike.
    ToggleGameUi,
    /// Reset the editor UI scale (DPI) back to 100%.
    ResetUiScale,

    // Play mode
    PlayStop,

    // Camera view angles
    ViewFront,
    ViewBack,
    ViewLeft,
    ViewRight,
    ViewTop,
    ViewBottom,
    ToggleProjection,

    // New camera/editing helpers
    ResetCamera,
    FrameAll,
    CameraToCursor,
    CameraSpeedUp,
    CameraSpeedDown,
    SelectAll,
    Rename,
    HideSelected,
    IsolateSelected,
    ToggleSnap,
    ToggleEdgeSnap,
    ToggleScaleBottom,
    TogglePivotLock,

    // Code editor
    CodeSaveFile,
    CodeSaveAll,
    CodeCloseTab,
    CodeNextTab,
    CodePrevTab,
    CodeFind,
    CodeReplace,
    CodeGotoLine,
    CodeToggleLineComment,
    CodeToggleBlockComment,
    CodeTriggerAutocomplete,
    CodeSelectNextMatch,
    CodeDuplicateLine,
    CodeDeleteLine,
    CodeMoveLineUp,
    CodeMoveLineDown,
    CodeGoToDefinition,
    CodeFormat,
    CodeShowDiff,
    CodeToggleFold,
    CodeAddCursorAbove,
    CodeAddCursorBelow,
    CodeClearExtraCursors,
    CodeSplitRight,
}

impl EditorAction {
    pub fn display_name(&self) -> &'static str {
        match self {
            EditorAction::CameraMoveForward => "Move Forward",
            EditorAction::CameraMoveBackward => "Move Backward",
            EditorAction::CameraMoveLeft => "Move Left",
            EditorAction::CameraMoveRight => "Move Right",
            EditorAction::CameraMoveUp => "Move Up",
            EditorAction::CameraMoveDown => "Move Down",
            EditorAction::CameraMoveFaster => "Move Faster (Hold)",
            EditorAction::FocusSelected => "Focus Selected",
            EditorAction::ToolSelect => "Select Mode",
            EditorAction::GizmoTranslate => "Translate Mode",
            EditorAction::GizmoRotate => "Rotate Mode",
            EditorAction::GizmoScale => "Scale Mode",
            EditorAction::ModalGrab => "Grab (Move)",
            EditorAction::ModalRotate => "Rotate",
            EditorAction::ModalScale => "Scale",
            EditorAction::SelectUnderCursor => "Select Under Cursor",
            EditorAction::Delete => "Delete",
            EditorAction::Duplicate => "Duplicate",
            EditorAction::DuplicateAndMove => "Duplicate & Move",
            EditorAction::Deselect => "Deselect",
            EditorAction::MoveSelectionToCursor => "Move Selection to Cursor",
            EditorAction::DropToSurface => "Drop to Surface",
            EditorAction::Undo => "Undo",
            EditorAction::Redo => "Redo",
            EditorAction::CreateNode => "Create Node",
            EditorAction::Copy => "Copy",
            EditorAction::Paste => "Paste",
            EditorAction::SaveScene => "Save Scene",
            EditorAction::SaveSceneAs => "Save Scene As",
            EditorAction::OpenScene => "Open Scene",
            EditorAction::NewScene => "New Scene",
            EditorAction::OpenSettings => "Settings",
            EditorAction::ToggleBottomPanel => "Toggle Bottom Panel",
            EditorAction::ToggleWireframe => "Toggle Wireframe",
            EditorAction::ToggleLighting => "Toggle Lighting",
            EditorAction::ToggleGrid => "Toggle Grid",
            EditorAction::ToggleGameUi => "Toggle Game UI",
            EditorAction::ResetUiScale => "Reset UI Scale",
            EditorAction::PlayStop => "Play/Stop",
            EditorAction::ViewFront => "View Front",
            EditorAction::ViewBack => "View Back",
            EditorAction::ViewLeft => "View Left",
            EditorAction::ViewRight => "View Right",
            EditorAction::ViewTop => "View Top",
            EditorAction::ViewBottom => "View Bottom",
            EditorAction::ToggleProjection => "Toggle Ortho/Persp",
            EditorAction::ResetCamera => "Reset Camera",
            EditorAction::FrameAll => "Frame All",
            EditorAction::CameraToCursor => "Camera to Cursor",
            EditorAction::CameraSpeedUp => "Camera Speed +",
            EditorAction::CameraSpeedDown => "Camera Speed -",
            EditorAction::SelectAll => "Select All",
            EditorAction::Rename => "Rename",
            EditorAction::HideSelected => "Hide Selected",
            EditorAction::IsolateSelected => "Isolate Selected",
            EditorAction::ToggleSnap => "Toggle Snap",
            EditorAction::ToggleEdgeSnap => "Toggle Edge Snap",
            EditorAction::ToggleScaleBottom => "Toggle Scale From Bottom",
            EditorAction::TogglePivotLock => "Toggle Pivot Lock",
            EditorAction::CodeSaveFile => "Save File",
            EditorAction::CodeSaveAll => "Save All Files",
            EditorAction::CodeCloseTab => "Close Tab",
            EditorAction::CodeNextTab => "Next Tab",
            EditorAction::CodePrevTab => "Previous Tab",
            EditorAction::CodeFind => "Find",
            EditorAction::CodeReplace => "Replace",
            EditorAction::CodeGotoLine => "Go to Line",
            EditorAction::CodeToggleLineComment => "Toggle Line Comment",
            EditorAction::CodeToggleBlockComment => "Toggle Block Comment",
            EditorAction::CodeTriggerAutocomplete => "Autocomplete",
            EditorAction::CodeSelectNextMatch => "Select Next Occurrence",
            EditorAction::CodeDuplicateLine => "Duplicate Line",
            EditorAction::CodeDeleteLine => "Delete Line",
            EditorAction::CodeMoveLineUp => "Move Line Up",
            EditorAction::CodeMoveLineDown => "Move Line Down",
            EditorAction::CodeGoToDefinition => "Go to Definition",
            EditorAction::CodeFormat => "Format Document",
            EditorAction::CodeShowDiff => "Show Diff vs Saved",
            EditorAction::CodeToggleFold => "Toggle Fold",
            EditorAction::CodeAddCursorAbove => "Add Cursor Above",
            EditorAction::CodeAddCursorBelow => "Add Cursor Below",
            EditorAction::CodeClearExtraCursors => "Clear Extra Cursors",
            EditorAction::CodeSplitRight => "Split Editor Right",
        }
    }

    pub fn category(&self) -> &'static str {
        match self {
            EditorAction::CameraMoveForward
            | EditorAction::CameraMoveBackward
            | EditorAction::CameraMoveLeft
            | EditorAction::CameraMoveRight
            | EditorAction::CameraMoveUp
            | EditorAction::CameraMoveDown
            | EditorAction::CameraMoveFaster
            | EditorAction::FocusSelected
            | EditorAction::ResetCamera
            | EditorAction::FrameAll
            | EditorAction::CameraToCursor
            | EditorAction::CameraSpeedUp
            | EditorAction::CameraSpeedDown
            | EditorAction::TogglePivotLock => "Camera",

            EditorAction::ToolSelect
            | EditorAction::GizmoTranslate
            | EditorAction::GizmoRotate
            | EditorAction::GizmoScale => "Tools",

            EditorAction::ModalGrab | EditorAction::ModalRotate | EditorAction::ModalScale => {
                "Transform"
            }

            EditorAction::SelectUnderCursor
            | EditorAction::Delete
            | EditorAction::Duplicate
            | EditorAction::DuplicateAndMove
            | EditorAction::Deselect
            | EditorAction::MoveSelectionToCursor
            | EditorAction::DropToSurface
            | EditorAction::SelectAll
            | EditorAction::Rename
            | EditorAction::HideSelected
            | EditorAction::IsolateSelected => "Selection",

            EditorAction::Undo
            | EditorAction::Redo
            | EditorAction::CreateNode
            | EditorAction::Copy
            | EditorAction::Paste => "Edit",

            EditorAction::SaveScene
            | EditorAction::SaveSceneAs
            | EditorAction::OpenScene
            | EditorAction::NewScene
            | EditorAction::OpenSettings => "File",

            EditorAction::ToggleBottomPanel
            | EditorAction::ToggleWireframe
            | EditorAction::ToggleLighting
            | EditorAction::ToggleGrid
            | EditorAction::ToggleGameUi
            | EditorAction::ResetUiScale
            | EditorAction::ViewFront
            | EditorAction::ViewBack
            | EditorAction::ViewLeft
            | EditorAction::ViewRight
            | EditorAction::ViewTop
            | EditorAction::ViewBottom
            | EditorAction::ToggleProjection
            | EditorAction::ToggleSnap
            | EditorAction::ToggleEdgeSnap
            | EditorAction::ToggleScaleBottom => "View",

            EditorAction::PlayStop => "Play",

            EditorAction::CodeSaveFile
            | EditorAction::CodeSaveAll
            | EditorAction::CodeCloseTab
            | EditorAction::CodeNextTab
            | EditorAction::CodePrevTab
            | EditorAction::CodeFind
            | EditorAction::CodeReplace
            | EditorAction::CodeGotoLine
            | EditorAction::CodeToggleLineComment
            | EditorAction::CodeToggleBlockComment
            | EditorAction::CodeTriggerAutocomplete
            | EditorAction::CodeSelectNextMatch
            | EditorAction::CodeDuplicateLine
            | EditorAction::CodeDeleteLine
            | EditorAction::CodeMoveLineUp
            | EditorAction::CodeMoveLineDown
            | EditorAction::CodeGoToDefinition
            | EditorAction::CodeFormat
            | EditorAction::CodeShowDiff
            | EditorAction::CodeToggleFold
            | EditorAction::CodeAddCursorAbove
            | EditorAction::CodeAddCursorBelow
            | EditorAction::CodeClearExtraCursors
            | EditorAction::CodeSplitRight => "Code Editor",
        }
    }

    /// Get all actions in order for display
    pub fn all() -> Vec<EditorAction> {
        vec![
            EditorAction::CameraMoveForward,
            EditorAction::CameraMoveBackward,
            EditorAction::CameraMoveLeft,
            EditorAction::CameraMoveRight,
            EditorAction::CameraMoveUp,
            EditorAction::CameraMoveDown,
            EditorAction::CameraMoveFaster,
            EditorAction::FocusSelected,
            EditorAction::ToolSelect,
            EditorAction::GizmoTranslate,
            EditorAction::GizmoRotate,
            EditorAction::GizmoScale,
            EditorAction::ModalGrab,
            EditorAction::ModalRotate,
            EditorAction::ModalScale,
            EditorAction::SelectUnderCursor,
            EditorAction::Delete,
            EditorAction::Duplicate,
            EditorAction::DuplicateAndMove,
            EditorAction::Deselect,
            EditorAction::MoveSelectionToCursor,
            EditorAction::DropToSurface,
            EditorAction::Undo,
            EditorAction::Redo,
            EditorAction::CreateNode,
            EditorAction::Copy,
            EditorAction::Paste,
            EditorAction::SaveScene,
            EditorAction::SaveSceneAs,
            EditorAction::OpenScene,
            EditorAction::NewScene,
            EditorAction::OpenSettings,
            EditorAction::ToggleBottomPanel,
            EditorAction::ToggleWireframe,
            EditorAction::ToggleLighting,
            EditorAction::ToggleGrid,
            EditorAction::ToggleGameUi,
            EditorAction::ResetUiScale,
            EditorAction::ViewFront,
            EditorAction::ViewBack,
            EditorAction::ViewLeft,
            EditorAction::ViewRight,
            EditorAction::ViewTop,
            EditorAction::ViewBottom,
            EditorAction::ToggleProjection,
            EditorAction::PlayStop,
            EditorAction::ResetCamera,
            EditorAction::FrameAll,
            EditorAction::CameraToCursor,
            EditorAction::CameraSpeedUp,
            EditorAction::CameraSpeedDown,
            EditorAction::SelectAll,
            EditorAction::Rename,
            EditorAction::HideSelected,
            EditorAction::IsolateSelected,
            EditorAction::ToggleSnap,
            EditorAction::ToggleEdgeSnap,
            EditorAction::ToggleScaleBottom,
            EditorAction::TogglePivotLock,
            EditorAction::CodeSaveFile,
            EditorAction::CodeSaveAll,
            EditorAction::CodeCloseTab,
            EditorAction::CodeNextTab,
            EditorAction::CodePrevTab,
            EditorAction::CodeFind,
            EditorAction::CodeReplace,
            EditorAction::CodeGotoLine,
            EditorAction::CodeToggleLineComment,
            EditorAction::CodeToggleBlockComment,
            EditorAction::CodeTriggerAutocomplete,
            EditorAction::CodeSelectNextMatch,
            EditorAction::CodeDuplicateLine,
            EditorAction::CodeDeleteLine,
            EditorAction::CodeMoveLineUp,
            EditorAction::CodeMoveLineDown,
            EditorAction::CodeGoToDefinition,
            EditorAction::CodeFormat,
            EditorAction::CodeShowDiff,
            EditorAction::CodeToggleFold,
            EditorAction::CodeAddCursorAbove,
            EditorAction::CodeAddCursorBelow,
            EditorAction::CodeClearExtraCursors,
            EditorAction::CodeSplitRight,
        ]
    }
}

/// A key combination (key + modifiers)
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct KeyBinding {
    pub key: KeyCode,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl KeyBinding {
    pub fn new(key: KeyCode) -> Self {
        Self {
            key,
            ctrl: false,
            shift: false,
            alt: false,
        }
    }

    pub fn ctrl(mut self) -> Self {
        self.ctrl = true;
        self
    }

    pub fn shift(mut self) -> Self {
        self.shift = true;
        self
    }

    pub fn alt(mut self) -> Self {
        self.alt = true;
        self
    }

    pub fn display(&self) -> String {
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push("Ctrl");
        }
        if self.alt {
            parts.push("Alt");
        }
        if self.shift {
            parts.push("Shift");
        }
        parts.push(key_name(self.key));
        parts.join(" + ")
    }
}

/// Resource storing all keybindings
#[derive(Resource, Clone)]
pub struct KeyBindings {
    pub bindings: HashMap<EditorAction, KeyBinding>,
    /// Action currently being rebound (if any)
    pub rebinding: Option<EditorAction>,
    /// Plugin-registered shortcuts, keyed by stable id (e.g. `"mesh_draw.box"`).
    /// Populated when plugins call `App::register_shortcut`. Stored here so
    /// the Settings → Shortcuts UI can display + rebind them the same way
    /// as built-in actions.
    pub plugin_bindings: HashMap<&'static str, KeyBinding>,
    /// Plugin shortcut currently being rebound (if any).
    pub plugin_rebinding: Option<&'static str>,
    /// Actions dispatched programmatically this frame (e.g. by the command
    /// palette). Consumers see them via [`Self::just_pressed`] alongside
    /// real keyboard presses; a clear system drains the set each frame.
    /// `Arc<Mutex>` so callers can dispatch through a shared `Res<>` rather
    /// than needing `ResMut<>`.
    #[doc(hidden)]
    pub dispatched: Arc<Mutex<HashSet<EditorAction>>>,
    /// Mirror of `dispatched` for plugin shortcuts, keyed by id.
    #[doc(hidden)]
    pub dispatched_plugin: Arc<Mutex<HashSet<&'static str>>>,
}

impl Default for KeyBindings {
    fn default() -> Self {
        let mut bindings = HashMap::new();

        // Camera defaults
        bindings.insert(
            EditorAction::CameraMoveForward,
            KeyBinding::new(KeyCode::KeyW),
        );
        bindings.insert(
            EditorAction::CameraMoveBackward,
            KeyBinding::new(KeyCode::KeyS),
        );
        bindings.insert(EditorAction::CameraMoveLeft, KeyBinding::new(KeyCode::KeyA));
        bindings.insert(
            EditorAction::CameraMoveRight,
            KeyBinding::new(KeyCode::KeyD),
        );
        bindings.insert(EditorAction::CameraMoveUp, KeyBinding::new(KeyCode::KeyE));
        bindings.insert(EditorAction::CameraMoveDown, KeyBinding::new(KeyCode::KeyQ));
        bindings.insert(
            EditorAction::CameraMoveFaster,
            KeyBinding::new(KeyCode::ShiftLeft),
        );
        bindings.insert(EditorAction::FocusSelected, KeyBinding::new(KeyCode::KeyF));

        // Tool defaults
        bindings.insert(EditorAction::ToolSelect, KeyBinding::new(KeyCode::KeyQ));
        bindings.insert(EditorAction::GizmoTranslate, KeyBinding::new(KeyCode::KeyW));
        bindings.insert(EditorAction::GizmoRotate, KeyBinding::new(KeyCode::KeyE));
        bindings.insert(EditorAction::GizmoScale, KeyBinding::new(KeyCode::KeyR));

        // Modal transform defaults (Blender-style)
        bindings.insert(EditorAction::ModalGrab, KeyBinding::new(KeyCode::KeyG));
        bindings.insert(EditorAction::ModalRotate, KeyBinding::new(KeyCode::KeyR));
        bindings.insert(EditorAction::ModalScale, KeyBinding::new(KeyCode::KeyS));

        // Selection defaults
        bindings.insert(
            EditorAction::SelectUnderCursor,
            KeyBinding::new(KeyCode::KeyX),
        );
        bindings.insert(EditorAction::Delete, KeyBinding::new(KeyCode::Delete));
        bindings.insert(
            EditorAction::Duplicate,
            KeyBinding::new(KeyCode::KeyD).ctrl(),
        );
        bindings.insert(
            EditorAction::DuplicateAndMove,
            KeyBinding::new(KeyCode::KeyD).alt(),
        );
        bindings.insert(EditorAction::Deselect, KeyBinding::new(KeyCode::Escape));

        // Edit defaults
        bindings.insert(EditorAction::Undo, KeyBinding::new(KeyCode::KeyZ).ctrl());
        bindings.insert(EditorAction::Redo, KeyBinding::new(KeyCode::KeyY).ctrl());
        bindings.insert(
            EditorAction::CreateNode,
            KeyBinding::new(KeyCode::KeyA).ctrl(),
        );
        bindings.insert(EditorAction::Copy, KeyBinding::new(KeyCode::KeyC).ctrl());
        bindings.insert(EditorAction::Paste, KeyBinding::new(KeyCode::KeyV).ctrl());

        // File defaults
        bindings.insert(
            EditorAction::SaveScene,
            KeyBinding::new(KeyCode::KeyS).ctrl(),
        );
        bindings.insert(
            EditorAction::SaveSceneAs,
            KeyBinding::new(KeyCode::KeyS).ctrl().shift(),
        );
        bindings.insert(
            EditorAction::OpenScene,
            KeyBinding::new(KeyCode::KeyO).ctrl(),
        );
        bindings.insert(
            EditorAction::NewScene,
            KeyBinding::new(KeyCode::KeyN).ctrl(),
        );
        bindings.insert(
            EditorAction::OpenSettings,
            KeyBinding::new(KeyCode::Comma).ctrl(),
        );

        // View defaults
        // Ctrl+Space is also CodeTriggerAutocomplete, but the two never fire
        // together: autocomplete only acts while the code editor is focused,
        // and the bottom-panel toggle stands down whenever a text field holds
        // keyboard focus (`InputFocusState::ui_wants_keyboard`).
        bindings.insert(
            EditorAction::ToggleBottomPanel,
            KeyBinding::new(KeyCode::Space).ctrl(),
        );
        // Z alone used to toggle wireframe but clashed with stray Z presses
        // near Ctrl+Z (undo) and the gizmo tools. Use Alt-modified forms.
        bindings.insert(
            EditorAction::ToggleWireframe,
            KeyBinding::new(KeyCode::KeyZ).alt(),
        );
        bindings.insert(
            EditorAction::ToggleLighting,
            KeyBinding::new(KeyCode::KeyZ).alt().shift(),
        );
        bindings.insert(
            EditorAction::ToggleGrid,
            KeyBinding::new(KeyCode::KeyG).ctrl(),
        );
        bindings.insert(EditorAction::ToggleGameUi, KeyBinding::new(KeyCode::KeyU).ctrl());
        bindings.insert(
            EditorAction::ResetUiScale,
            KeyBinding::new(KeyCode::Digit0).ctrl(),
        );

        // Play mode
        bindings.insert(EditorAction::PlayStop, KeyBinding::new(KeyCode::F5));

        // View angle defaults (Blender-style numpad)
        bindings.insert(EditorAction::ViewFront, KeyBinding::new(KeyCode::Numpad1));
        bindings.insert(
            EditorAction::ViewBack,
            KeyBinding::new(KeyCode::Numpad1).ctrl(),
        );
        bindings.insert(EditorAction::ViewRight, KeyBinding::new(KeyCode::Numpad3));
        bindings.insert(
            EditorAction::ViewLeft,
            KeyBinding::new(KeyCode::Numpad3).ctrl(),
        );
        bindings.insert(EditorAction::ViewTop, KeyBinding::new(KeyCode::Numpad7));
        bindings.insert(
            EditorAction::ViewBottom,
            KeyBinding::new(KeyCode::Numpad7).ctrl(),
        );
        bindings.insert(
            EditorAction::ToggleProjection,
            KeyBinding::new(KeyCode::Numpad5),
        );
        bindings.insert(
            EditorAction::MoveSelectionToCursor,
            KeyBinding::new(KeyCode::KeyV),
        );
        bindings.insert(
            EditorAction::DropToSurface,
            KeyBinding::new(KeyCode::PageDown),
        );
        bindings.insert(EditorAction::ResetCamera, KeyBinding::new(KeyCode::Home));
        bindings.insert(EditorAction::FrameAll, KeyBinding::new(KeyCode::KeyA));
        bindings.insert(EditorAction::CameraToCursor, KeyBinding::new(KeyCode::End));
        bindings.insert(
            EditorAction::SelectAll,
            KeyBinding::new(KeyCode::KeyA).ctrl(),
        );
        bindings.insert(EditorAction::Rename, KeyBinding::new(KeyCode::F2));
        bindings.insert(EditorAction::HideSelected, KeyBinding::new(KeyCode::KeyH));
        bindings.insert(
            EditorAction::IsolateSelected,
            KeyBinding::new(KeyCode::KeyH).shift(),
        );
        bindings.insert(
            EditorAction::CameraSpeedUp,
            KeyBinding::new(KeyCode::BracketRight),
        );
        bindings.insert(
            EditorAction::CameraSpeedDown,
            KeyBinding::new(KeyCode::BracketLeft),
        );
        bindings.insert(EditorAction::ToggleSnap, KeyBinding::new(KeyCode::KeyT));
        bindings.insert(
            EditorAction::ToggleEdgeSnap,
            KeyBinding::new(KeyCode::KeyT).shift(),
        );
        bindings.insert(
            EditorAction::ToggleScaleBottom,
            KeyBinding::new(KeyCode::KeyT).alt(),
        );
        bindings.insert(
            EditorAction::TogglePivotLock,
            KeyBinding::new(KeyCode::KeyL),
        );

        // Code editor defaults
        bindings.insert(
            EditorAction::CodeSaveFile,
            KeyBinding::new(KeyCode::KeyS).ctrl(),
        );
        bindings.insert(
            EditorAction::CodeSaveAll,
            KeyBinding::new(KeyCode::KeyS).ctrl().shift(),
        );
        bindings.insert(
            EditorAction::CodeCloseTab,
            KeyBinding::new(KeyCode::KeyW).ctrl(),
        );
        bindings.insert(
            EditorAction::CodeNextTab,
            KeyBinding::new(KeyCode::Tab).ctrl(),
        );
        bindings.insert(
            EditorAction::CodePrevTab,
            KeyBinding::new(KeyCode::Tab).ctrl().shift(),
        );
        bindings.insert(
            EditorAction::CodeFind,
            KeyBinding::new(KeyCode::KeyF).ctrl(),
        );
        bindings.insert(
            EditorAction::CodeReplace,
            KeyBinding::new(KeyCode::KeyH).ctrl(),
        );
        bindings.insert(
            EditorAction::CodeGotoLine,
            KeyBinding::new(KeyCode::KeyG).ctrl(),
        );
        bindings.insert(
            EditorAction::CodeToggleLineComment,
            KeyBinding::new(KeyCode::Slash).ctrl(),
        );
        bindings.insert(
            EditorAction::CodeToggleBlockComment,
            KeyBinding::new(KeyCode::Slash).ctrl().shift(),
        );
        bindings.insert(
            EditorAction::CodeTriggerAutocomplete,
            KeyBinding::new(KeyCode::Space).ctrl(),
        );
        bindings.insert(
            EditorAction::CodeSelectNextMatch,
            KeyBinding::new(KeyCode::KeyD).ctrl(),
        );
        bindings.insert(
            EditorAction::CodeDuplicateLine,
            KeyBinding::new(KeyCode::KeyD).ctrl().shift(),
        );
        bindings.insert(
            EditorAction::CodeDeleteLine,
            KeyBinding::new(KeyCode::KeyK).ctrl().shift(),
        );
        bindings.insert(
            EditorAction::CodeMoveLineUp,
            KeyBinding::new(KeyCode::ArrowUp).alt(),
        );
        bindings.insert(
            EditorAction::CodeMoveLineDown,
            KeyBinding::new(KeyCode::ArrowDown).alt(),
        );
        bindings.insert(
            EditorAction::CodeGoToDefinition,
            KeyBinding::new(KeyCode::F12),
        );
        bindings.insert(
            EditorAction::CodeFormat,
            KeyBinding::new(KeyCode::KeyF).ctrl().shift(),
        );
        bindings.insert(
            EditorAction::CodeShowDiff,
            KeyBinding::new(KeyCode::KeyD).ctrl().alt(),
        );
        bindings.insert(
            EditorAction::CodeToggleFold,
            KeyBinding::new(KeyCode::BracketLeft).ctrl().shift(),
        );
        bindings.insert(
            EditorAction::CodeAddCursorAbove,
            KeyBinding::new(KeyCode::ArrowUp).ctrl().alt(),
        );
        bindings.insert(
            EditorAction::CodeAddCursorBelow,
            KeyBinding::new(KeyCode::ArrowDown).ctrl().alt(),
        );
        bindings.insert(
            EditorAction::CodeClearExtraCursors,
            KeyBinding::new(KeyCode::Escape).shift(),
        );
        bindings.insert(
            EditorAction::CodeSplitRight,
            KeyBinding::new(KeyCode::Backslash).ctrl(),
        );

        Self {
            bindings,
            rebinding: None,
            plugin_bindings: HashMap::new(),
            plugin_rebinding: None,
            dispatched: Arc::new(Mutex::new(HashSet::new())),
            dispatched_plugin: Arc::new(Mutex::new(HashSet::new())),
        }
    }
}

impl KeyBindings {
    /// Check if an action key is currently pressed (for hold actions like movement)
    pub fn pressed(&self, action: EditorAction, keyboard: &ButtonInput<KeyCode>) -> bool {
        if let Some(binding) = self.bindings.get(&action) {
            keyboard.pressed(binding.key)
        } else {
            false
        }
    }

    /// Check if an action key was just pressed this frame (with exact modifier check).
    /// Also returns true if the action was programmatically dispatched this
    /// frame (e.g. from the command palette) via [`Self::dispatch`].
    ///
    /// Programmatic dispatches are consumed on read (removed from the
    /// pending set) so the action fires exactly once regardless of which
    /// schedule the dispatch originated from. This avoids a frame-timing
    /// issue where dispatches from an Update-schedule system could be
    /// swept out by the `Last`-schedule cleaner before any Update-schedule
    /// consumer ran.
    pub fn just_pressed(&self, action: EditorAction, keyboard: &ButtonInput<KeyCode>) -> bool {
        if let Ok(mut set) = self.dispatched.lock() {
            if set.remove(&action) {
                return true;
            }
        }
        if let Some(binding) = self.bindings.get(&action) {
            let key_just_pressed = keyboard.just_pressed(binding.key);
            let ctrl_pressed =
                keyboard.pressed(KeyCode::ControlLeft) || keyboard.pressed(KeyCode::ControlRight);
            let shift_pressed =
                keyboard.pressed(KeyCode::ShiftLeft) || keyboard.pressed(KeyCode::ShiftRight);
            let alt_pressed =
                keyboard.pressed(KeyCode::AltLeft) || keyboard.pressed(KeyCode::AltRight);

            let ctrl_ok = binding.ctrl == ctrl_pressed;
            let shift_ok = binding.shift == shift_pressed;
            let alt_ok = binding.alt == alt_pressed;

            key_just_pressed && ctrl_ok && shift_ok && alt_ok
        } else {
            false
        }
    }

    /// Programmatically dispatch an action as if the bound key was pressed
    /// this frame. Cleared automatically at end of frame by
    /// [`clear_dispatched_actions`].
    pub fn dispatch(&self, action: EditorAction) {
        if let Ok(mut set) = self.dispatched.lock() {
            set.insert(action);
        }
    }

    /// Programmatically dispatch a plugin shortcut by id.
    pub fn dispatch_plugin(&self, id: &'static str) {
        if let Ok(mut set) = self.dispatched_plugin.lock() {
            set.insert(id);
        }
    }

    /// True if a plugin shortcut was dispatched this frame. Used by the
    /// plugin shortcut dispatcher in the editor SDK. Consumes the entry
    /// on read (same reason as [`Self::just_pressed`]).
    pub fn is_plugin_dispatched(&self, id: &'static str) -> bool {
        if let Ok(mut set) = self.dispatched_plugin.lock() {
            return set.remove(id);
        }
        false
    }

    /// Get the binding for an action
    pub fn get(&self, action: EditorAction) -> Option<&KeyBinding> {
        self.bindings.get(&action)
    }

    /// Set the binding for an action
    pub fn set(&mut self, action: EditorAction, binding: KeyBinding) {
        self.bindings.insert(action, binding);
    }

    /// Get the binding for a plugin shortcut by id.
    pub fn get_plugin(&self, id: &'static str) -> Option<&KeyBinding> {
        self.plugin_bindings.get(id)
    }

    /// Set the binding for a plugin shortcut by id.
    pub fn set_plugin(&mut self, id: &'static str, binding: KeyBinding) {
        self.plugin_bindings.insert(id, binding);
    }

    /// Insert a default binding only if the id isn't already present. Used at
    /// plugin registration so user-customised bindings aren't overwritten
    /// when a plugin reloads.
    pub fn set_plugin_default(&mut self, id: &'static str, binding: KeyBinding) {
        self.plugin_bindings.entry(id).or_insert(binding);
    }
}

// ── Persistence ─────────────────────────────────────────────────────────────

/// One binding as it is written to `settings.toml`.
///
/// Spelled out rather than serializing [`KeyBinding`] directly, because `key` is
/// Bevy's `KeyCode` and its serialized form is Bevy's business, not a file
/// format worth being pinned to across engine upgrades. [`key_name`] is already
/// the stable name the Settings UI shows, so it is the name on disk too: what
/// you read in the file is what the rebind dialog said.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct PersistedBinding {
    pub key: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ctrl: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shift: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub alt: bool,
}

impl KeyBindings {
    /// The rebound actions, keyed by action name.
    ///
    /// **Only what differs from the shipped default is written.** A file listing
    /// every action would freeze today's defaults into every user's settings:
    /// change a default in a later release and nobody would receive it, because
    /// their file would keep asserting the old one. Recording only the deltas
    /// means an untouched action follows the engine.
    pub fn to_persisted(&self) -> std::collections::BTreeMap<String, PersistedBinding> {
        let defaults = Self::default();
        let mut out = std::collections::BTreeMap::new();
        for action in EditorAction::all() {
            let Some(b) = self.get(action) else { continue };
            if defaults.get(action) == Some(b) {
                continue;
            }
            out.insert(
                format!("{action:?}"),
                PersistedBinding {
                    key: key_name(b.key).to_string(),
                    ctrl: b.ctrl,
                    shift: b.shift,
                    alt: b.alt,
                },
            );
        }
        out
    }

    /// Apply saved bindings over the defaults.
    ///
    /// An entry naming an action or a key this build does not have is skipped: a
    /// settings file outlives the release that wrote it, and one stale line
    /// should cost that line rather than every shortcut in the file.
    pub fn apply_persisted(
        &mut self,
        saved: &std::collections::BTreeMap<String, PersistedBinding>,
    ) {
        for (name, p) in saved {
            let Some(action) = EditorAction::all()
                .into_iter()
                .find(|a| format!("{a:?}") == *name)
            else {
                continue;
            };
            let Some(key) = bindable_keys().into_iter().find(|k| key_name(*k) == p.key) else {
                continue;
            };
            self.set(
                action,
                KeyBinding { key, ctrl: p.ctrl, shift: p.shift, alt: p.alt },
            );
        }
    }
}

/// System that clears the per-frame dispatch sets. Registered by the
/// keybindings plugin in `Last`.
pub fn clear_dispatched_actions(bindings: Res<KeyBindings>) {
    if let Ok(mut set) = bindings.dispatched.lock() {
        set.clear();
    }
    if let Ok(mut set) = bindings.dispatched_plugin.lock() {
        set.clear();
    }
}

/// Convert KeyCode to display name
pub fn key_name(key: KeyCode) -> &'static str {
    match key {
        KeyCode::KeyA => "A",
        KeyCode::KeyB => "B",
        KeyCode::KeyC => "C",
        KeyCode::KeyD => "D",
        KeyCode::KeyE => "E",
        KeyCode::KeyF => "F",
        KeyCode::KeyG => "G",
        KeyCode::KeyH => "H",
        KeyCode::KeyI => "I",
        KeyCode::KeyJ => "J",
        KeyCode::KeyK => "K",
        KeyCode::KeyL => "L",
        KeyCode::KeyM => "M",
        KeyCode::KeyN => "N",
        KeyCode::KeyO => "O",
        KeyCode::KeyP => "P",
        KeyCode::KeyQ => "Q",
        KeyCode::KeyR => "R",
        KeyCode::KeyS => "S",
        KeyCode::KeyT => "T",
        KeyCode::KeyU => "U",
        KeyCode::KeyV => "V",
        KeyCode::KeyW => "W",
        KeyCode::KeyX => "X",
        KeyCode::KeyY => "Y",
        KeyCode::KeyZ => "Z",
        KeyCode::Digit0 => "0",
        KeyCode::Digit1 => "1",
        KeyCode::Digit2 => "2",
        KeyCode::Digit3 => "3",
        KeyCode::Digit4 => "4",
        KeyCode::Digit5 => "5",
        KeyCode::Digit6 => "6",
        KeyCode::Digit7 => "7",
        KeyCode::Digit8 => "8",
        KeyCode::Digit9 => "9",
        KeyCode::Escape => "Esc",
        KeyCode::F1 => "F1",
        KeyCode::F2 => "F2",
        KeyCode::F3 => "F3",
        KeyCode::F4 => "F4",
        KeyCode::F5 => "F5",
        KeyCode::F6 => "F6",
        KeyCode::F7 => "F7",
        KeyCode::F8 => "F8",
        KeyCode::F9 => "F9",
        KeyCode::F10 => "F10",
        KeyCode::F11 => "F11",
        KeyCode::F12 => "F12",
        KeyCode::Space => "Space",
        KeyCode::Tab => "Tab",
        KeyCode::Enter => "Enter",
        KeyCode::Backspace => "Backspace",
        KeyCode::Delete => "Delete",
        KeyCode::Insert => "Insert",
        KeyCode::Home => "Home",
        KeyCode::End => "End",
        KeyCode::PageUp => "PgUp",
        KeyCode::PageDown => "PgDn",
        KeyCode::ArrowUp => "Up",
        KeyCode::ArrowDown => "Down",
        KeyCode::ArrowLeft => "Left",
        KeyCode::ArrowRight => "Right",
        KeyCode::ShiftLeft | KeyCode::ShiftRight => "Shift",
        KeyCode::ControlLeft | KeyCode::ControlRight => "Ctrl",
        KeyCode::AltLeft | KeyCode::AltRight => "Alt",
        KeyCode::Comma => ",",
        KeyCode::Period => ".",
        KeyCode::Slash => "/",
        KeyCode::Backslash => "\\",
        KeyCode::BracketLeft => "[",
        KeyCode::BracketRight => "]",
        KeyCode::Semicolon => ";",
        KeyCode::Quote => "Quote",
        KeyCode::Backquote => "`",
        KeyCode::Minus => "-",
        KeyCode::Equal => "=",
        KeyCode::Numpad0 => "Num0",
        KeyCode::Numpad1 => "Num1",
        KeyCode::Numpad2 => "Num2",
        KeyCode::Numpad3 => "Num3",
        KeyCode::Numpad4 => "Num4",
        KeyCode::Numpad5 => "Num5",
        KeyCode::Numpad6 => "Num6",
        KeyCode::Numpad7 => "Num7",
        KeyCode::Numpad8 => "Num8",
        KeyCode::Numpad9 => "Num9",
        _ => "?",
    }
}

/// Get all available keys for binding
pub fn bindable_keys() -> Vec<KeyCode> {
    vec![
        KeyCode::KeyA,
        KeyCode::KeyB,
        KeyCode::KeyC,
        KeyCode::KeyD,
        KeyCode::KeyE,
        KeyCode::KeyF,
        KeyCode::KeyG,
        KeyCode::KeyH,
        KeyCode::KeyI,
        KeyCode::KeyJ,
        KeyCode::KeyK,
        KeyCode::KeyL,
        KeyCode::KeyM,
        KeyCode::KeyN,
        KeyCode::KeyO,
        KeyCode::KeyP,
        KeyCode::KeyQ,
        KeyCode::KeyR,
        KeyCode::KeyS,
        KeyCode::KeyT,
        KeyCode::KeyU,
        KeyCode::KeyV,
        KeyCode::KeyW,
        KeyCode::KeyX,
        KeyCode::KeyY,
        KeyCode::KeyZ,
        KeyCode::Digit0,
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
        KeyCode::Digit7,
        KeyCode::Digit8,
        KeyCode::Digit9,
        KeyCode::F1,
        KeyCode::F2,
        KeyCode::F3,
        KeyCode::F4,
        KeyCode::F5,
        KeyCode::F6,
        KeyCode::F7,
        KeyCode::F8,
        KeyCode::F9,
        KeyCode::F10,
        KeyCode::F11,
        KeyCode::F12,
        KeyCode::Space,
        KeyCode::Tab,
        KeyCode::Enter,
        KeyCode::Escape,
        KeyCode::Backspace,
        KeyCode::Delete,
        KeyCode::Insert,
        KeyCode::Home,
        KeyCode::End,
        KeyCode::PageUp,
        KeyCode::PageDown,
        KeyCode::ArrowUp,
        KeyCode::ArrowDown,
        KeyCode::ArrowLeft,
        KeyCode::ArrowRight,
        KeyCode::Comma,
        KeyCode::Period,
        KeyCode::Slash,
        KeyCode::Backslash,
        KeyCode::BracketLeft,
        KeyCode::BracketRight,
        KeyCode::Semicolon,
        KeyCode::Quote,
        KeyCode::Backquote,
        KeyCode::Minus,
        KeyCode::Equal,
        KeyCode::Numpad0,
        KeyCode::Numpad1,
        KeyCode::Numpad2,
        KeyCode::Numpad3,
        KeyCode::Numpad4,
        KeyCode::Numpad5,
        KeyCode::Numpad6,
        KeyCode::Numpad7,
        KeyCode::Numpad8,
        KeyCode::Numpad9,
    ]
}
