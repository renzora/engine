//! Editing game UI: the inspectors, the UI Widgets palette, and the layer the
//! Scene viewport lays over the UI its camera draws.
//!
//! Game UI is drawn by the viewport's own camera, over the scene, and edited
//! right there (`scene_view.rs`). It used to have a panel of its own, the UI
//! Editor, showing an offscreen render of the canvas in a frame with rulers,
//! scrollbars and a zoom; with UI nodes being ordinary scene entities that was
//! a second, partial copy of the viewport, and it went.
//!
//! Files:
//! - `scene_view.rs`   the viewport layer, and how it fits the picture
//! - `geometry.rs`     each node's box in the picture, per frame
//! - `overlay.rs`      selection boxes, handles, hover and drop feedback
//! - `interaction.rs`  click, drag, resize and turn
//! - `scene_ui.rs`     inserting, moving and committing scene UI nodes
//! - `palette.rs`      the UI Widgets panel
//! - `toolbar.rs`      align and distribute, waiting for a home in the
//!   viewport's toolbar

#![allow(dead_code)]

use bevy::prelude::*;

use renzora_project_api::SplashState;
use renzora_ember::font::EmberFonts;
use renzora_ember::game_ui::UiCanvas;

mod align;
pub mod canvas;
pub mod canvas_render;
mod geometry;
pub(crate) mod html_view;
mod inspectors;
mod interaction;
mod overlay;
mod palette;
mod particle_drop;
mod register;
pub(crate) mod scene_ui;
mod scene_view;
pub mod spawn_ext;
mod toolbar;
mod ui_inspector;

use overlay::CanvasHitLayer;

/// Persistent native-canvas editor state (mirrors the egui `CanvasState`'s
/// non-interaction fields). Interaction state (drag/resize/rotate/marquee) will
/// live alongside the interaction systems in follow-up files.
#[derive(Resource)]
pub(crate) struct NativeCanvasState {
    pub zoom: f32,
    pub pan: Vec2,
    pub grid_size: f32,
    pub show_grid: bool,
    pub snap_enabled: bool,
    pub active_canvas: Option<Entity>,
    pub canvas_width: f32,
    pub canvas_height: f32,
    /// Per-frame design-space geometry of every widget under the active canvas.
    pub widgets: Vec<geometry::WidgetGeom>,
    /// Active marquee (rubber-band) selection rectangle in design space, as
    /// `(press, current)` corners. `None` when not box-selecting. The overlay
    /// draws it; release selects the widgets it fully encloses.
    pub marquee: Option<(Vec2, Vec2)>,
    /// Where a flow drag would drop, recomputed each frame while one is in
    /// progress. The overlay outlines `parent` and draws the insertion line;
    /// releasing applies it. `None` whenever no flow drag is running.
    pub drop: Option<geometry::DropTarget>,
    /// Every slot in the drop target's container, drawn faintly beside the
    /// active one. Cleared with `drop`.
    pub drop_slots: geometry::DropSlots,
    /// The widget under the cursor, recomputed every frame. Only needed for the
    /// hover name badge — the click path does its own hit-test at press time,
    /// because what a press hits depends on the current selection.
    pub hovered: Option<Entity>,
    /// Outline the node under the cursor, without needing a click.
    pub hover_outline: bool,
    /// Also outline the container the cursor is inside — the node's parent.
    /// Reading which group you are in is most of what is hard about a nested
    /// template, and it is the same box the drop target draws during a drag.
    pub hover_group: bool,
    /// Put a node's name on the boxes above. Off leaves the outlines, which are
    /// still useful once you know the tree.
    pub show_names: bool,
    /// Design-space rulers along the top and left of the canvas.
    pub show_rulers: bool,
    /// Each canvas root's design-space box, `(x, y, w, h)`. A node directly
    /// under a canvas measures its percentages against this; the canvas is not
    /// in `widgets`, and with `Fit` it is smaller than the viewport.
    pub canvas_boxes: Vec<(Entity, (f32, f32, f32, f32))>,
    /// A press on the UI is being handled: a click, drag, resize or turn is
    /// under way. The viewport's own picking stands aside while it is.
    pub busy: bool,
}

impl Default for NativeCanvasState {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            pan: Vec2::ZERO,
            grid_size: 10.0,
            show_grid: true,
            snap_enabled: true,
            active_canvas: None,
            canvas_width: 1280.0,
            canvas_height: 720.0,
            widgets: Vec::new(),
            marquee: None,
            drop: None,
            drop_slots: geometry::DropSlots::default(),
            hovered: None,
            hover_outline: true,
            hover_group: true,
            show_names: true,
            show_rulers: true,
            canvas_boxes: Vec::new(),
            busy: false,
        }
    }
}

#[derive(Default)]
pub struct GameUiEditorPlugin;

impl Plugin for GameUiEditorPlugin {
    fn build(&self, app: &mut App) {
        info!("[editor] GameUiEditorPlugin");
        // Editor inspector entries, hierarchy icons, presets, UI render target,
        // and editor-only sync/debug systems — relocated verbatim from
        // `renzora_game_ui`'s old `#[cfg(feature = "editor")]` block.
        register::register_game_ui_editor(app);
        app.init_resource::<NativeCanvasState>();
        // panel-systems-ungated: game-UI runtime, not editor chrome — not tied to a panel's visibility
        // With no canvas it only has a stale active canvas to forget.
        app.add_systems(
            Update,
            sync_active_canvas.run_if(in_state(SplashState::Editor)).run_if(
                |state: Res<NativeCanvasState>, canvases: Query<(), With<UiCanvas>>| {
                    !canvases.is_empty() || state.active_canvas.is_some()
                },
            ),
        );
        // The canvas geometry snapshot only runs while the panel is actually
        // mounted (the hit layer exists), so it costs nothing when closed/unwired.
        // panel-systems-ungated: game-UI runtime, not editor chrome — not tied to a panel's visibility
        app.add_systems(
            Update,
            // Chained: `track_hover` hit-tests the snapshot, so it has to read
            // the one taken this frame rather than last frame's.
            // After `sync_active_canvas`: the snapshot only collects widgets
            // under the active canvas, so it has to read this frame's answer or
            // switching canvases lags a frame behind the selection.
            (geometry::snapshot_widgets, geometry::track_hover).chain().after(sync_active_canvas).run_if(in_state(SplashState::Editor)).run_if(any_with_component::<CanvasHitLayer>),
        );
        toolbar::register(app);
        overlay::register(app);
        interaction::register(app);
        palette::register(app);
        particle_drop::register(app);
        inspectors::register(app);
        scene_view::register(app);
        html_view::register(app);
        // panel-systems-ungated: reads the scene as it arrives, whatever is on screen
        app.init_resource::<scene_ui::PendingConversions>().add_systems(
            Update,
            (
                scene_ui::queue_arrived_canvases,
                scene_ui::convert_loaded_templates
                    .run_if(|p: Res<scene_ui::PendingConversions>| !p.0.is_empty()),
            )
                .chain(),
        );
    }
}

/// The UI editing layer the Scene viewport lays over its picture: selection
/// boxes, handles, hover outlines and drop feedback for the game UI it draws.
/// See [`scene_view`].
pub fn build_viewport_ui_layer(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    scene_view::build(commands, fonts)
}

/// Track the active canvas + mirror its reference resolution, like the egui
/// panel did at the top of `ui()`.
fn sync_active_canvas(
    mut state: ResMut<NativeCanvasState>,
    canvases: Query<(Entity, &UiCanvas)>,
    selection: Option<Res<renzora_editor_api::EditorSelection>>,
    parents: Query<&ChildOf>,
) {
    // The selection decides which canvas is being edited.
    //
    // Without this the editor picked the first canvas it found and kept it,
    // which is fine until a scene has two — drop a second template and you get a
    // second canvas, whose nodes are then invisible to `snapshot_widgets`. They
    // rendered, but nothing could select, drag, align or delete them, because
    // every one of those reads a snapshot taken under the *active* canvas only.
    //
    // Selecting anything under a canvas — the canvas itself, or a node inside
    // its template — makes that canvas active, so "the one I am working on" and
    // "the one the tools act on" cannot disagree.
    let selected_canvas = selection.and_then(|s| s.get()).and_then(|mut e| {
        for _ in 0..256 {
            if canvases.get(e).is_ok() {
                return Some(e);
            }
            e = parents.get(e).ok()?.parent();
        }
        None
    });
    if let Some(canvas) = selected_canvas {
        if state.active_canvas != Some(canvas) {
            state.active_canvas = Some(canvas);
        }
    }
    let still_valid = state.active_canvas.is_some_and(|a| canvases.get(a).is_ok());
    if !still_valid {
        state.active_canvas = canvases.iter().next().map(|(e, _)| e);
    }
    // The canvas size is not the active canvas's reference any more: design
    // space is the viewport's picture, which every canvas is drawn into, and
    // `scene_view::fit_to_viewport` keeps it.
}
