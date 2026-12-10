#![allow(unused_variables, unused_assignments, dead_code)]

//! Renzora Game UI — bevy_ui game interface components.
//!
//! **Runtime** (this crate, always lean):
//! - `UiCanvas`, `UiWidget`, `UiWidgetType` — serializable marker components
//! - Widget data components (`ProgressBarData`, `SliderData`, etc.)
//! - Runtime systems that drive widget behavior
//! - `GameUiPlugin` — registers types for reflection + runtime systems
//!
//! All editor-only code (inspector registrations, the WYSIWYG canvas, the
//! render target, presets, view auto-switching, debug logging) lives in the
//! separate `renzora_game_ui_editor` crate, which depends on this one.

pub mod components;
pub mod draw2d;
pub mod element_shape;
pub mod script_extension;
pub mod shapes;
pub mod spawn;
pub mod systems;
pub mod script_canvas;
// World-space UI is 3D geometry (`Mesh3d` + `StandardMaterial` + the SDF text
// material), so it only exists in a build that has `bevy_pbr`. See the feature's
// note in Cargo.toml.
#[cfg(feature = "render_3d")]
pub mod world_panel;
#[cfg(feature = "render_3d")]
pub mod world_ui_mesh;

use bevy::prelude::*;

pub use components::{
    HtmlTemplatePath, HuiBuildOnSelf, UiCanvas, UiTheme, UiThemed, UiWidget, UiWidgetType,
};

#[derive(Default)]
pub struct GameUiPlugin;

impl Plugin for GameUiPlugin {
    fn build(&self, app: &mut App) {
        // ── Reflection registration ─────────────────────────────────────
        app.register_type::<components::UiCanvas>();
        app.register_type::<components::UiWidget>();
        app.register_type::<components::HtmlTemplatePath>();
        app.register_type::<components::UiMarkup>();
        app.register_type::<components::UiAttr>();
        app.register_type::<components::HuiBuildOnSelf>();
        app.register_type::<components::UiWidgetPart>();
        app.register_type::<components::UiButton>();
        // Single-entity primitive (replaces ProgressBar / HealthBar / LoadingScreen)
        app.register_type::<components::UiBarFill>();
        // The textured counterpart — crops its image instead of resizing it.
        app.register_type::<components::UiImageFill>();
        app.register_type::<components::ProgressDirection>();
        // Form inputs
        app.register_type::<components::SliderData>();
        app.register_type::<components::CheckboxData>();
        app.register_type::<components::ToggleData>();
        app.register_type::<components::RadioButtonData>();
        app.register_type::<components::DropdownData>();
        app.register_type::<components::TextInputData>();
        app.register_type::<components::NumberInputData>();
        // Layout / overlay primitives
        app.register_type::<components::ScrollViewData>();
        app.register_type::<components::TooltipData>();
        app.register_type::<components::ModalData>();
        app.register_type::<components::DraggableWindowData>();
        app.register_type::<components::SeparatorData>();
        app.register_type::<components::SeparatorDirection>();
        app.register_type::<components::ScrollbarData>();
        app.register_type::<components::ScrollbarOrientation>();
        app.register_type::<components::UiImagePath>();
        // Settings UI rows (used by editor settings panel)
        app.register_type::<components::KeybindRowData>();
        app.register_type::<components::SettingsRowData>();
        app.register_type::<components::SettingsControlType>();
        // Widget style components
        app.register_type::<components::UiFill>();
        app.register_type::<components::UiStroke>();
        app.register_type::<components::UiBorderRadius>();
        app.register_type::<components::UiBoxShadow>();
        app.register_type::<components::UiOpacity>();
        app.register_type::<components::UiClipContent>();
        app.register_type::<components::UiCursor>();
        app.register_type::<components::UiTextStyle>();
        app.register_type::<components::UiPadding>();
        // Interaction & animation
        app.register_type::<components::UiInteractionStyle>();
        app.register_type::<components::UiTransition>();
        app.register_type::<components::UiTween>();
        // Theming
        app.register_type::<components::UiTheme>();
        app.register_type::<components::UiThemed>();

        // ── Default theme resource ────────────────────────────────────
        app.init_resource::<components::UiTheme>();

        // ── Script actions (decoupled — observes ScriptAction events) ──
        app.add_observer(script_extension::handle_ui_script_actions);

        // ── Auto-layout on reparent ────────────────────────────────────
        // When a UI widget is dragged to a new parent in the hierarchy,
        // re-apply parent-aware positioning: Container parent → Relative
        // (flex flow), Canvas parent → Absolute (free placement). The
        // Changed-filtered system covers runtime drag-reparents; the
        // Insert observer covers the scene-load case (reflection inserts
        // bypass change detection).
        //
        // Every always-on system in this plugin works on game UI canvases and
        // widgets, which most scenes (and the editor itself) have none of, so
        // they share one gate; ungated, each was a dispatch per frame that found
        // nothing. The ones that react to `Changed`/`Added` still see a change
        // made while the gate was shut, since it is newer than their last run.
        let any_game_ui = any_match_filter::<Or<(With<UiCanvas>, With<UiWidget>)>>;
        app.add_systems(Update, on_widget_reparented.run_if(any_game_ui));
        app.add_observer(on_childof_inserted);

        // ── UI canvas invariant ────────────────────────────────────────
        // Widgets must stay under a `UiCanvas` (their scoping camera) and a
        // canvas must never nest under a widget. These healers re-establish
        // that after any reparent — drag, undo-restore, scene load, or script.
        // See the systems below for why the leak is otherwise invisible-yet-
        // destructive (an orphaned widget renders into the editor's own UI).
        // …and a canvas root must keep the geometry of the surface it *is* —
        // see `heal_canvas_root_geometry`, which is what repairs a scene that
        // already has a collapsed canvas saved in it.
        app.add_systems(
            Update,
            (
                heal_orphaned_ui_widgets,
                heal_nested_ui_canvases,
                // Before the geometry healer: that one needs a `Node` to exist.
                heal_canvas_missing_node,
                heal_canvas_root_geometry,
                heal_canvas_root_transform,
            )
                .run_if(any_game_ui),
        );

        // Visibility-mode binding: same dual-path setup as the reparent
        // logic. The Changed system handles inspector edits to the
        // mode dropdown; the observer applies the saved mode on scene
        // load when reflection inserts skip change-tick propagation.
        app.add_observer(on_canvas_inserted);
        app.add_observer(on_game_ui_node_inserted);

        // ── Shape primitives ────────────────────────────────────────────
        app.add_plugins(shapes::ShapesPlugin);

        // ── Drawn as 2D ─────────────────────────────────────────────────
        // Screen canvases drawn by the 2D shape renderer instead of bevy_ui,
        // where the shape renderer is installed. See `draw2d`.
        draw2d::register(app);
        // A UI element's outline as a `Shape2d` the 2D view edits.
        element_shape::register(app);

        // ── World-space panels ──────────────────────────────────────────
        // Templates rendered onto a quad in the 3D scene, clickable from a VR
        // wand or the mouse. Owns the `WorldUiPointers` consumer, so it's also
        // the one place that orders the contract's two sets.
        #[cfg(feature = "render_3d")]
        {
            world_panel::register(app);
            world_ui_mesh::register(app);
        }
        // Script drawing (`on_draw` onto a `canvas` node). Its own feature, which
        // brings the five shapes it draws with; without it a `canvas` node is an
        // ordinary empty node.
        #[cfg(feature = "canvas")]
        script_canvas::register(app);

        // ── Canvas scaler & visibility-mode ──────────────────────────────
        //
        // `update_ui_scale` adjusts the global `UiScale` to fit the 3D
        // viewport's render target. Useful in the shipped game (UI scales with
        // the window), but in the editor it would also scale the UI rendered to
        // our fixed 1280×720 editor render target — making a Node with
        // `width: Px(100)` show up as some other pixel count depending on the
        // editor window size. So we skip it in an editor session; UiScale stays
        // at the default 1.0 and the canvas tab renders 1:1 with what the user
        // authors.
        //
        // Runtime-gated on `EditorSession` (NOT `#[cfg]`): under the single
        // `--workspace` editor build the old `#[cfg(not(editor))]` compiled this
        // OUT of the shipped game too, so exported games never scaled their UI.
        let is_editor = app
            .world()
            .get_resource::<renzora_project_api::EditorSession>()
            .map(|s| s.0)
            .unwrap_or(false);
        // The player's multiplier on that fit. Initialised in every session so
        // a script can always write it; only the game's scaler reads it.
        app.register_type::<renzora_viewport_api::GameUiScale>()
            .init_resource::<renzora_viewport_api::GameUiScale>();
        if !is_editor {
            app.add_systems(Update, update_ui_scale);
        }
        app.add_systems(
            Update,
            (
                rehydrate_ui_images.run_if(any_with_component::<components::UiImagePath>),
                (sync_ui_zindex, apply_canvas_visibility_mode).run_if(any_game_ui),
            ),
        );

        // ── Runtime widget systems ──────────────────────────────────────
        //
        // Split across two calls only because a system tuple maxes out at 20
        // elements; there is no ordering relationship between the groups.
        //
        // Behind the same `any_game_ui` gate as the healers: every one of these
        // works on game UI widgets. None keeps a `Local` or reads a message
        // stream, and a theme or tween change made while the gate was shut is
        // still newer than their last run when it opens.
        app.add_systems(
            Update,
            (systems::apply_bar_fill, systems::apply_image_fill).run_if(any_game_ui),
        );
        app.add_systems(
            Update,
            (
                systems::slider_system,
                systems::checkbox_system,
                systems::toggle_system,
                systems::radio_button_system,
                systems::tooltip_system,
                systems::dropdown_system,
                systems::dropdown_option_system,
                systems::modal_system,
                systems::draggable_window_system,
                systems::separator_system,
                systems::number_input_system,
                systems::scrollbar_system,
                systems::keybind_row_system,
                systems::settings_row_system,
                systems::interaction_style_system,
                systems::ui_theme_system,
                systems::ui_tween_system,
                systems::ensure_style_components,
                systems::apply_widget_style_system,
            )
                .run_if(any_game_ui),
        );

        info!("[runtime] GameUiPlugin");
    }
}

// ── Canvas visibility_mode → Visibility ──────────────────────────────────
//
// `UiCanvas.visibility_mode` is the user-facing dropdown ("always",
// "play_only", "editor_only"). Until now it was a hint nothing read.
// This system writes the actual Bevy `Visibility` component from it
// whenever the canvas is freshly added or the dropdown changes.
//
// Runs in both editor and runtime — `PlayModeState` is optional, so in
// runtime builds (no PlayModeState resource) `in_play` defaults to true,
// making "play_only" canvases visible at runtime, "editor_only" hidden,
// and "always" always visible. Scripts can still override via
// `ui_show` / `ui_hide` afterward; the system only fires when the
// canvas component itself changes (`Changed<UiCanvas>`), not every frame.

fn apply_canvas_visibility_mode(
    play_mode: Option<Res<renzora_project_api::PlayModeState>>,
    mut canvases: Query<(&UiCanvas, &mut Visibility), Changed<UiCanvas>>,
) {
    let in_play = play_mode.is_none_or(|p| p.is_in_play_mode());
    for (canvas, mut vis) in &mut canvases {
        apply_canvas_visibility_to(in_play, canvas, &mut vis);
    }
}

fn apply_canvas_visibility_to(in_play: bool, canvas: &UiCanvas, vis: &mut Visibility) {
    let visible = match canvas.visibility_mode.as_str() {
        "always" => true,
        "play_only" => in_play,
        "editor_only" => !in_play,
        _ => true,
    };
    let target = if visible {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    };
    if *vis != target {
        *vis = target;
    }
}

/// Lifecycle observer covering the scene-load case the `Changed`-filtered
/// system above misses. Reflection inserts (used by `DynamicScene::write_to_world`)
/// don't propagate Bevy's change ticks, so a saved canvas with
/// `visibility_mode: "play_only"` would render incorrectly in the editor
/// until the user touched it. The observer fires on insert and applies
/// the same logic.
fn on_canvas_inserted(
    trigger: On<Insert<UiCanvas>>,
    play_mode: Option<Res<renzora_project_api::PlayModeState>>,
    mut canvases: Query<(&UiCanvas, &mut Visibility)>,
) {
    let entity = trigger.entity;
    let in_play = play_mode.is_none_or(|p| p.is_in_play_mode());
    if let Ok((canvas, mut vis)) = canvases.get_mut(entity) {
        apply_canvas_visibility_to(in_play, canvas, &mut vis);
    }
}

/// Give authored game-UI nodes a `ScriptComponent`, so `<input bind="Entity.var">`
/// has one to resolve to (see `markup::input_field::sync_inputs`).
///
/// This exists because nothing inserts a `ScriptComponent` automatically any
/// more. `renzora_scripting` used to blanket-apply it to every named entity, and
/// the editor's own chrome is by far the largest population of those — ~955 on
/// an empty scene — with each insert costing an archetype move; the observer was
/// first narrowed to skip `bevy_ui` nodes and then dropped entirely. Game UI is
/// the small, controlled population that actually wants the component, so it
/// opts in here rather than waiting for a blanket insert that no longer comes.
fn on_game_ui_node_inserted(
    trigger: On<Insert<(UiWidget, UiCanvas)>>,
    mut commands: Commands,
    missing: Query<(), Without<renzora_scripting::ScriptComponent>>,
) {
    let entity = trigger.entity;
    if missing.get(entity).is_ok() {
        commands
            .entity(entity)
            .insert(renzora_scripting::ScriptComponent::new());
    }
}

// ── Reparent system ────────────────────────────────────────────────────────
//
// Fires when a `ChildOf` is inserted *or* replaced on a UI widget entity
// (drag in hierarchy → Replace; spawn → Insert; both surface as
// `Changed<ChildOf>`). Re-runs the parent-aware layout logic so the moved
// widget switches between Absolute (canvas root) and Relative (Container)
// automatically.
//
// Originally written as an `On<Insert<ChildOf>>` observer, which missed
// the drag-in-hierarchy case because that fires `Replace` not `Insert`.
// `Changed` filter catches both.

fn on_widget_reparented(
    mut commands: Commands,
    changed: Query<Entity, (With<UiWidget>, Changed<ChildOf>)>,
) {
    for entity in &changed {
        commands.queue(move |world: &mut World| {
            crate::game_ui::spawn::reapply_layout_from_parent(world, entity);
        });
    }
}

/// Lifecycle observer covering the scene-load case the `Changed`-filtered
/// system above misses. `DynamicScene::write_to_world` inserts `ChildOf`
/// via reflection without propagating change ticks, so widgets loaded
/// from a saved scene wouldn't have their parent-aware layout applied
/// (Container parent → Relative, Canvas root → Absolute) until the user
/// touched them.
fn on_childof_inserted(
    trigger: On<Insert<ChildOf>>,
    mut commands: Commands,
    widgets: Query<(), With<UiWidget>>,
) {
    let entity = trigger.entity;
    if widgets.get(entity).is_err() {
        return;
    }
    commands.queue(move |world: &mut World| {
        crate::game_ui::spawn::reapply_layout_from_parent(world, entity);
    });
}

// ── UI canvas invariant healers ─────────────────────────────────────────────
//
// A `UiWidget` renders on the right camera *only* because a `UiCanvas` ancestor
// carries `UiTargetCamera` (Bevy propagates it down the child chain). Break that
// chain — drag the widget to the scene root, or under a non-UI entity — and the
// widget becomes a bare root `Node` with no target camera, which Bevy hands to
// the `IsDefaultUiCamera` camera: in the editor that is the *chrome* camera, so
// the widget renders straight into the editor's own UI ("merges into the
// editor"). Worse, a bare root `Node` is indistinguishable from editor chrome,
// so it drops out of the hierarchy panel and can no longer be selected to
// delete — which is why deleting "doesn't work" once a widget has escaped.
//
// Rather than forbid the move, we restore the invariant: an orphaned widget is
// wrapped in a fresh root canvas (having a second canvas is fine), and a canvas
// that got nested under a widget is popped back to the root.
//
// These run as deferred systems, NOT `On<Remove<ChildOf>>` observers: recursive
// despawn removes `ChildOf` from every child in a deleted subtree, and an
// observer would try to re-home entities that are about to vanish. A system sees
// the world only after despawn commands have flushed, so doomed widgets are
// already gone and never spuriously healed.

/// Wrap any `UiWidget` that has lost its `UiCanvas` ancestor in a fresh root
/// canvas. Covers a widget dragged to the root (no `ChildOf`) and a widget
/// reparented under a non-UI / non-canvas entity (`ChildOf` changed to a parent
/// whose chain has no canvas).
fn heal_orphaned_ui_widgets(
    mut commands: Commands,
    roots: Query<Entity, (With<UiWidget>, Without<ChildOf>)>,
    moved: Query<Entity, (With<UiWidget>, Changed<ChildOf>)>,
    child_of: Query<&ChildOf>,
    canvases: Query<(), With<UiCanvas>>,
    #[cfg(feature = "render_3d")] world_roots: Query<(), With<world_panel::WorldUiRoot>>,
) {
    // A widget is in-scope if it reaches either a `UiCanvas` OR a
    // `WorldUiRoot` — the latter is a world panel's camera-routed subtree, a
    // legitimate scope with no canvas above it. Missing the world-root case is
    // what made a panel spawn a stray `UiCanvas` around its built markup.
    //
    // Without `render_3d` there are no world panels to reach, so the second test
    // is compiled out rather than answered `false` at runtime.
    let is_world_root = |e: Entity| -> bool {
        #[cfg(feature = "render_3d")]
        {
            world_roots.get(e).is_ok()
        }
        #[cfg(not(feature = "render_3d"))]
        {
            let _ = e;
            false
        }
    };
    let has_ui_scope_ancestor = |start: Entity| -> bool {
        let mut e = start;
        loop {
            if canvases.get(e).is_ok() || is_world_root(e) {
                return true;
            }
            match child_of.get(e) {
                Ok(c) => e = c.parent(),
                Err(_) => return false,
            }
        }
    };

    // Root widgets are always orphans; reparented widgets only when their new
    // chain reaches no scope. Dedup so a widget that is both root and freshly
    // changed isn't healed twice.
    let mut orphans: Vec<Entity> = roots.iter().collect();
    for e in &moved {
        if !has_ui_scope_ancestor(e) {
            orphans.push(e);
        }
    }
    orphans.sort();
    orphans.dedup();

    for widget in orphans {
        commands.queue(move |world: &mut World| {
            // Re-check against the live world: a despawn or an earlier heal this
            // frame may have already resolved (or removed) the widget.
            if world.get::<UiWidget>(widget).is_none() {
                return;
            }
            if crate::game_ui::spawn::find_ancestor_canvas(world, widget).is_some()
                || crate::game_ui::spawn::is_within_world_ui_root(world, widget)
            {
                return;
            }
            let canvas = crate::game_ui::spawn::spawn_root_canvas(world);
            world.entity_mut(widget).set_parent_in_place(canvas);
        });
    }
}

/// Pop any `UiCanvas` that got nested under a `UiWidget` back to the scene root.
/// Widgets belong to canvases, never the reverse; a canvas dragged onto a widget
/// inverts the model and re-scopes the canvas inside the widget's layout.
fn heal_nested_ui_canvases(
    mut commands: Commands,
    moved: Query<Entity, (With<UiCanvas>, Changed<ChildOf>)>,
    child_of: Query<&ChildOf>,
    widgets: Query<(), With<UiWidget>>,
) {
    for canvas in &moved {
        let mut cur = canvas;
        let mut nested_under_widget = false;
        while let Ok(c) = child_of.get(cur) {
            cur = c.parent();
            if widgets.get(cur).is_ok() {
                nested_under_widget = true;
                break;
            }
        }
        if nested_under_widget {
            commands.queue(move |world: &mut World| {
                if let Ok(mut em) = world.get_entity_mut(canvas) {
                    em.remove_parent_in_place();
                }
            });
        }
    }
}

/// Give a canvas that has no `Node` one, so it can be authored in a scene.
///
/// A `UiCanvas` without a `Node` is not a canvas — it lays nothing out and
/// renders nothing. Code paths that spawn one always include the `Node`, but a
/// canvas that arrives by **scene load** does not: a reflection-driven load
/// inserts exactly the components the file lists and skips required components,
/// so a hand-authored or editor-saved canvas came back inert. Every downstream
/// system, [`heal_canvas_root_geometry`] included, queries `&mut Node` and so
/// silently skipped it — the canvas existed in the hierarchy, its template
/// loaded, and nothing appeared.
///
/// Inserting rather than warning, because there is exactly one correct answer:
/// the geometry healer below overwrites the rect on the same frame anyway, so
/// what goes in here only has to exist.
///
/// Never a world canvas. Having no `Node` is what a world canvas is meant to
/// be (it is a 3D object; `world_panel` strips the `Node` on purpose), and
/// giving it one back made bevy_ui lay it out as a full-screen root: signs on
/// a street drew as overlays across the game window. It also undid itself
/// worse on load, where the `Node` arrived before the world sync ran, which
/// read it as a screen canvas just switched to world and reset the sign's
/// Transform to the origin.
fn heal_canvas_missing_node(
    mut commands: Commands,
    canvases: Query<(Entity, &UiCanvas), Without<Node>>,
) {
    for (entity, canvas) in &canvases {
        if canvas.is_world() {
            continue;
        }
        commands
            .entity(entity)
            .try_insert(components::canvas_root_node(canvas));
    }
}

/// Force every canvas root back to full-target geometry.
///
/// The canvas root's rect is not authorable — see [`canvas_root_node`] — but it
/// is an ordinary `Node`, so every tool that writes a `Node` could reach it. The
/// UI editor's move/resize did: the canvas root carries `UiWidget` once its
/// template has built, which put it in the canvas editor's hit-test alongside the
/// markup nodes it contains, and one drag rewrote it to
/// `left: 107.8%, top: 29.2%, width: 0%, height: 0%`.
///
/// A canvas at zero size is not a visible mistake. It has no border and no
/// background, so there is nothing on screen to look wrong — the template
/// underneath still loads, still builds its children, still reports a sensible
/// `content_size`, and simply lays all of it out inside a zero-by-zero box. The
/// UI editor renders an empty black rectangle and the file looks broken. That is
/// the whole reason this is an invariant re-established every frame rather than a
/// guard at the one call site that happened to violate it: an error you cannot
/// see is one you cannot be trusted to avoid.
///
/// Writing only on a mismatch matters — an unconditional assignment would dirty
/// `Node` every frame and re-run layout for the whole UI tree.
fn heal_canvas_root_geometry(
    mut canvases: Query<
        (Entity, &UiCanvas, &mut Node),
        Without<components::CanvasPreviewSized>,
    >,
    mut corrected: Local<bevy::platform::collections::HashSet<Entity>>,
) {
    for (entity, canvas, mut node) in &mut canvases {
        // Per-canvas, not one constant: in `Fit` the correct rect *is* that
        // canvas's reference resolution, so editing Ref Width in the inspector
        // has to move the box with it.
        let want = components::canvas_root_node(canvas);
        if node.position_type != want.position_type
            || node.left != want.left
            || node.top != want.top
            || node.width != want.width
            || node.height != want.height
            || node.margin != want.margin
        {
            // Said once per canvas. A canvas that settles corrects at most once
            // (on load, from a saved `Node`); one that keeps reappearing here is
            // being fought by something else every frame, and that is worth
            // seeing rather than silently winning the race half the time.
            if corrected.insert(entity) {
                debug!(
                    "canvas {entity}: corrected root geometry from {:?} {:?}x{:?}",
                    node.position_type, node.width, node.height
                );
            }
            node.position_type = want.position_type;
            node.left = want.left;
            node.top = want.top;
            node.width = want.width;
            node.height = want.height;
            node.margin = want.margin;
        }
    }
}

/// Force every canvas root's `UiTransform` back to the identity.
///
/// A canvas root's transform is not authorable for the same reason its rect is
/// not: the canvas is the surface, and how it maps onto the window is
/// [`UiScale`](bevy::ui::UiScale)'s job, not a per-entity transform's. The
/// runtime therefore always wants the identity here.
///
/// This exists because the editor used to write its preview scale onto exactly
/// this component, and scene save serializes reflected components on any named
/// entity. So the preview factor was baked into `.bsn` files: a scene saved at
/// one viewport size came back carrying, say,
/// `UiTransform: (scale: (0.6166667, 0.6166667))`, and a shipped game then
/// applied that on top of its own `UiScale`, shrinking the whole UI by a factor
/// nobody could see the source of. Healing it means an already-poisoned scene
/// repairs itself on load rather than needing a migration.
///
/// The preview is exempt while it owns the root, which is what
/// [`components::CanvasPreviewSized`] marks. That marker cannot be saved, so a
/// loaded scene is never exempt.
///
/// Writes only on a mismatch: an unconditional assignment would dirty
/// `UiTransform` every frame and re-run layout for the whole tree.
fn heal_canvas_root_transform(
    mut canvases: Query<
        &mut bevy::ui::UiTransform,
        (With<UiCanvas>, Without<components::CanvasPreviewSized>),
    >,
) {
    for mut transform in &mut canvases {
        if *transform != bevy::ui::UiTransform::IDENTITY {
            *transform = bevy::ui::UiTransform::IDENTITY;
        }
    }
}

// The "Game UI" switch is implemented by *routing*, not by visibility — see
// `sync_ui_canvas_target_camera` in the editor crate. A version of it here set
// `Visibility::Hidden` on every canvas when the switch was off, which is the
// mistake that system's own doc warns about: force-hiding canvases pollutes
// saved scenes and breaks shipped runtime visibility, and it would have blanked
// the UI editor panel along with the viewport.

// ── Canvas scaler ───────────────────────────────────────────────────────────

/// Scales `Val::Px` values (text size, padding, border-radius) uniformly so
/// they stay proportional to the viewport.
///
/// This is the half of canvas scaling that makes text crisp: shrinking the
/// design box with a transform would resample glyphs, whereas moving
/// [`UiScale`](bevy::ui::UiScale) re-rasterizes them at their true size. The
/// other half — whether the canvas *is* the reference box or fills the window —
/// is [`components::canvas_root_node`].
///
/// `UiScale` is one global for the whole app, so with several screen canvases
/// at different reference resolutions only one of them can be honoured. We take
/// the highest `sort_order` (the author's own statement of which canvas is on
/// top), tie-broken by entity so it doesn't flip between frames on archetype
/// order. World canvases are excluded outright: their reference resolution is
/// an offscreen target size, and letting one set the screen's scale meant a
/// 512×512 wall panel could shrink the entire HUD.
///
/// The fit is then multiplied by [`GameUiScale`](renzora_viewport_api::GameUiScale),
/// the player's own UI size. This system owns `UiScale` outright (it rewrites
/// it whenever the fit moves), so a multiplier has to be applied here: a script
/// writing `UiScale` itself would be undone on the next resize.
fn update_ui_scale(
    canvases: Query<(Entity, &UiCanvas)>,
    render_target: Option<Res<renzora_project_api::ViewportRenderTarget>>,
    images: Res<Assets<Image>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    player_scale: Option<Res<renzora_viewport_api::GameUiScale>>,
    mut ui_scale: ResMut<bevy::ui::UiScale>,
) {
    let primary = canvases
        .iter()
        .filter(|(_, c)| !c.is_world())
        .max_by_key(|(e, c)| (c.sort_order, std::cmp::Reverse(*e)));

    let Some((_, canvas)) = primary else {
        // No screen canvas — leave the scale alone rather than snapping it,
        // so a scene that has yet to spawn its UI doesn't flash at 1.0.
        return;
    };
    let (ref_w, ref_h) = (canvas.reference_width, canvas.reference_height);

    if ref_w <= 0.0 || ref_h <= 0.0 {
        return;
    }

    let actual = render_target
        .as_ref()
        .and_then(|rt| rt.image.as_ref())
        .and_then(|h| images.get(h))
        .map(|img| {
            let s = img.size();
            (s.x as f32, s.y as f32)
        });

    let (actual_w, actual_h) = match actual {
        Some(size) => size,
        None => {
            if let Ok(window) = windows.single() {
                (window.width(), window.height())
            } else {
                return;
            }
        }
    };

    if actual_w <= 0.0 || actual_h <= 0.0 {
        return;
    }

    let fit = canvas.scale_mode().scale_for(ref_w, ref_h, actual_w, actual_h);
    let scale = player_scale.map_or(fit, |p| p.apply(fit));
    // Guard the write: `UiScale` is change-detected and a dirty one re-lays out
    // the whole tree, which on a still window is every frame for nothing.
    if (ui_scale.0 - scale).abs() > f32::EPSILON {
        ui_scale.0 = scale;
    }
}

// ── Image rehydration ───────────────────────────────────────────────────────

/// Rehydrates `ImageNode` for UI image widgets after scene deserialization.
///
/// `ImageNode` contains a `Handle<Image>` which fails serialization and gets
/// stripped on save. `UiImagePath` stores the asset-relative path and survives.
/// This system re-loads the image and inserts `ImageNode` on any entity that
/// has `UiImagePath` but no `ImageNode`.
fn rehydrate_ui_images(
    mut commands: Commands,
    query: Query<
        (Entity, &components::UiImagePath),
        (Without<ImageNode>, Added<components::UiImagePath>),
    >,
    asset_server: Res<AssetServer>,
) {
    for (entity, img_path) in &query {
        let path = img_path.path.clone();
        let handle: Handle<Image> = asset_server.load(path);
        commands.entity(entity).try_insert(ImageNode::new(handle));
    }
}

// ── Z-index sync ────────────────────────────────────────────────────────────

/// Syncs `ZIndex` on UI canvas and widget entities so that items higher in the
/// hierarchy (top of the list) render on top — matching the layer order convention
/// used by most editors (Photoshop, Unity, etc.).
///
/// # Why markup nodes are excluded
///
/// That convention belongs to a **layers list**: widgets dragged into a scene
/// and shown in a panel where the top row is the front-most. It is the opposite
/// of how a *document* paints, where later siblings go on top — which is what
/// every `.html` template is, and what anyone writing one expects, because it is
/// what HTML does.
///
/// The two collided because `markup/loader/apply.rs` gives every markup node a [`UiWidget`]
/// so the canvas editor can hit-test individual elements. That made this system
/// reverse the draw order of every template: the near-universal idiom of a
/// background `<image>` declared before the content it sits behind painted
/// *over* that content, hiding it completely. A panel with a label on it showed
/// a panel; a bar with a fill showed an empty bar.
///
/// `MarkupSource` is the discriminator — it is stamped on exactly the entities
/// the markup loader spawned. They are left with no `ZIndex` at all, so they
/// paint in document order.
///
/// Scene UI nodes ([`components::UiMarkup`]) are a document too, and they carry
/// `UiWidget` without `MarkupSource`: they are built with no template handle,
/// so nothing stamps provenance on them. Left in, they had their order reversed
/// exactly as above, and a full-screen backdrop written first covered the
/// whole screen.
fn sync_ui_zindex(
    canvas_entities: Query<Entity, With<UiCanvas>>,
    canvas_data: Query<(&UiCanvas, Option<&GlobalZIndex>)>,
    widgets: Query<
        Entity,
        (
            With<UiWidget>,
            Without<crate::markup::provenance::MarkupSource>,
            Without<components::UiMarkup>,
        ),
    >,
    zindex_query: Query<Option<&ZIndex>>,
    children_query: Query<&Children>,
    child_of_query: Query<&ChildOf>,
    mut commands: Commands,
) {
    let mut processed_parents = std::collections::HashSet::new();

    for entity in canvas_entities.iter().chain(widgets.iter()) {
        let parent = match child_of_query.get(entity) {
            Ok(c) => c.parent(),
            Err(_) => continue,
        };

        if !processed_parents.insert(parent) {
            continue;
        }

        let Ok(children) = children_query.get(parent) else {
            continue;
        };

        // Count only UI entities among siblings for correct reverse indexing.
        let ui_count = children
            .iter()
            .filter(|c| canvas_entities.contains(*c) || widgets.contains(*c))
            .count() as i32;

        let mut ui_idx = 0i32;
        for child in children.iter() {
            if canvas_entities.contains(child) || widgets.contains(child) {
                // First child (top of hierarchy) gets highest ZIndex → renders on top.
                let desired = ZIndex(ui_count - 1 - ui_idx);
                let current = zindex_query.get(child).ok().flatten().copied();
                if current != Some(desired) {
                    commands.entity(child).try_insert(desired);
                }
                ui_idx += 1;
            }
        }
    }

    // Root-level canvases (no parent) use GlobalZIndex from sort_order.
    for entity in &canvas_entities {
        if child_of_query.contains(entity) {
            continue;
        }
        if let Ok((canvas, current_gz)) = canvas_data.get(entity) {
            let desired = GlobalZIndex(canvas.sort_order);
            if current_gz.copied() != Some(desired) {
                commands.entity(entity).try_insert(desired);
            }
        }
    }
}

#[cfg(test)]
mod invariant_tests {
    use super::*;
    use crate::game_ui::components::UiCanvas;

    /// Drive the two healers over a bare world once. `Schedule::run` applies the
    /// systems' deferred commands at the end, so a single call is enough to both
    /// detect the violation and repair it.
    fn run_healers(world: &mut World) {
        let mut schedule = Schedule::default();
        schedule.add_systems((heal_orphaned_ui_widgets, heal_nested_ui_canvases));
        schedule.run(world);
    }

    fn run_zindex(world: &mut World) {
        let mut schedule = Schedule::default();
        schedule.add_systems(sync_ui_zindex);
        schedule.run(world);
    }

    /// A screen canvas loaded without its `Node` gets one; a world canvas never
    /// does, since a `Node` turns it into a full-screen overlay.
    #[test]
    fn only_screen_canvases_are_given_a_missing_node() {
        let mut world = World::new();
        let screen = world.spawn(UiCanvas::default()).id();
        let sign = world
            .spawn(UiCanvas { render_space: "world".into(), ..Default::default() })
            .id();
        let mut schedule = Schedule::default();
        schedule.add_systems(heal_canvas_missing_node);
        schedule.run(&mut world);
        assert!(world.get::<Node>(screen).is_some(), "a screen canvas stayed without a Node");
        assert!(world.get::<Node>(sign).is_none(), "a world canvas was made a screen root");
    }

    /// Scene-authored widgets keep the layers-list convention: the first child
    /// is the front-most, so it gets the highest `ZIndex`.
    #[test]
    fn scene_widgets_keep_the_layers_list_order() {
        let mut world = World::new();
        let canvas = world.spawn((UiCanvas::default(), Node::default())).id();
        let first = world
            .spawn((UiWidget::default(), Node::default(), ChildOf(canvas)))
            .id();
        let second = world
            .spawn((UiWidget::default(), Node::default(), ChildOf(canvas)))
            .id();

        run_zindex(&mut world);

        assert_eq!(world.get::<ZIndex>(first).map(|z| z.0), Some(1));
        assert_eq!(world.get::<ZIndex>(second).map(|z| z.0), Some(0));
    }

    /// Markup nodes must be left alone, so a template paints in document order
    /// like the HTML it is written as.
    ///
    /// They carry `UiWidget` (the canvas editor hit-tests it to select single
    /// elements), so without the `MarkupSource` exclusion they were swept into
    /// the layers-list convention and every template rendered back-to-front — a
    /// background image declared before its content covered that content up.
    #[test]
    fn markup_nodes_are_left_in_document_order() {
        use crate::markup::provenance::MarkupSource;

        let mut world = World::new();
        let canvas = world.spawn((UiCanvas::default(), Node::default())).id();
        let markup = |world: &mut World, path: Vec<u32>| {
            world
                .spawn((
                    UiWidget::default(),
                    Node::default(),
                    ChildOf(canvas),
                    MarkupSource {
                        template_handle: Default::default(),
                        node_path: path,
                    },
                ))
                .id()
        };
        let background = markup(&mut world, vec![0]);
        let content = markup(&mut world, vec![1]);

        run_zindex(&mut world);

        // `Node` no longer requires `ZIndex` (Bevy treats a missing one as
        // `ZIndex(0)`), so a node this system leaves alone has none at all, and
        // siblings with none fall back to document order.
        assert_eq!(
            world.get::<ZIndex>(background).map(|z| z.0),
            None,
            "a markup node must be left without a ZIndex"
        );
        assert_eq!(world.get::<ZIndex>(content).map(|z| z.0), None);
    }

    /// Scene UI nodes paint in document order too. They have no
    /// `MarkupSource`, so before they were excluded by `UiMarkup` a backdrop
    /// written first was given the highest `ZIndex` and hid everything after it.
    #[test]
    fn scene_ui_nodes_are_left_in_document_order() {
        use crate::game_ui::components::UiMarkup;

        let mut world = World::new();
        let canvas = world.spawn((UiCanvas::default(), Node::default())).id();
        let node = |world: &mut World| {
            world
                .spawn((
                    UiWidget::default(),
                    Node::default(),
                    ChildOf(canvas),
                    UiMarkup { tag: "node".into(), ..Default::default() },
                ))
                .id()
        };
        let backdrop = node(&mut world);
        let content = node(&mut world);

        run_zindex(&mut world);

        assert_eq!(world.get::<ZIndex>(backdrop).map(|z| z.0), None);
        assert_eq!(world.get::<ZIndex>(content).map(|z| z.0), None);
    }

    /// A canvas that arrives without a `Node` — which is how every scene load
    /// delivers one — must be given one, or it lays nothing out and every
    /// downstream system skips it for want of the component.
    #[test]
    fn a_scene_loaded_canvas_is_given_a_node() {
        let mut world = World::new();
        let canvas = world.spawn(UiCanvas::default()).id();

        let mut schedule = Schedule::default();
        schedule.add_systems(heal_canvas_missing_node);
        schedule.run(&mut world);

        assert!(
            world.get::<Node>(canvas).is_some(),
            "a canvas with no Node must be given one"
        );
    }

    /// A widget dragged to the scene root (no parent) must be re-homed under a
    /// freshly spawned canvas — otherwise it renders into the editor's own UI.
    #[test]
    fn orphan_widget_at_root_is_wrapped_in_a_canvas() {
        let mut world = World::new();
        let widget = world.spawn((UiWidget::default(), Node::default())).id();

        run_healers(&mut world);

        let parent = world
            .get::<ChildOf>(widget)
            .map(|c| c.parent())
            .expect("orphaned widget must be reparented");
        assert!(
            world.get::<UiCanvas>(parent).is_some(),
            "the widget's new parent must be a UiCanvas"
        );
    }

    /// A widget reparented under a non-UI entity (a parent whose chain reaches
    /// no canvas) is just as orphaned as one at the root, and must be healed.
    #[test]
    fn widget_under_a_non_canvas_parent_is_rehomed() {
        let mut world = World::new();
        let empty = world.spawn(Name::new("Empty")).id();
        let widget = world
            .spawn((UiWidget::default(), Node::default(), ChildOf(empty)))
            .id();

        run_healers(&mut world);

        let parent = world
            .get::<ChildOf>(widget)
            .map(|c| c.parent())
            .expect("widget must have a parent");
        assert_ne!(parent, empty, "widget must be moved off the non-UI parent");
        assert!(
            world.get::<UiCanvas>(parent).is_some(),
            "widget must land under a UiCanvas"
        );
    }

    /// A widget already correctly under a canvas must be left untouched — the
    /// healer must not spawn spurious canvases for valid hierarchies.
    #[test]
    fn widget_already_under_a_canvas_is_left_alone() {
        let mut world = World::new();
        let canvas = world.spawn((UiCanvas::default(), Node::default())).id();
        let widget = world
            .spawn((UiWidget::default(), Node::default(), ChildOf(canvas)))
            .id();

        run_healers(&mut world);

        assert_eq!(
            world.get::<ChildOf>(widget).map(|c| c.parent()),
            Some(canvas),
            "a validly parented widget must not move"
        );
        let canvas_count = world
            .query_filtered::<Entity, With<UiCanvas>>()
            .iter(&world)
            .count();
        assert_eq!(canvas_count, 1, "no extra canvas should be spawned");
    }

    /// A canvas dragged so it becomes a child of a widget inverts the model
    /// (widgets belong to canvases, not the reverse) and must be popped back to
    /// the scene root, while the widget keeps its own canvas parent.
    #[test]
    fn canvas_nested_under_a_widget_is_popped_to_root() {
        let mut world = World::new();
        let root_canvas = world.spawn((UiCanvas::default(), Node::default())).id();
        let widget = world
            .spawn((UiWidget::default(), Node::default(), ChildOf(root_canvas)))
            .id();
        let nested_canvas = world
            .spawn((UiCanvas::default(), Node::default(), ChildOf(widget)))
            .id();

        run_healers(&mut world);

        assert!(
            world.get::<ChildOf>(nested_canvas).is_none(),
            "a canvas nested under a widget must be popped to the root"
        );
        assert_eq!(
            world.get::<ChildOf>(widget).map(|c| c.parent()),
            Some(root_canvas),
            "the widget must keep its own canvas parent"
        );
    }
}

#[cfg(test)]
mod scale_tests {
    use super::*;
    use crate::game_ui::components::UiCanvas;
    use renzora_viewport_api::GameUiScale;

    /// A 1280x720 Fit canvas in a 1920x1080 window: the fit alone is 1.5.
    fn world_with_canvas_in_1080p() -> World {
        let mut world = World::new();
        world.init_resource::<Assets<Image>>();
        world.init_resource::<bevy::ui::UiScale>();
        world.spawn((
            Window {
                resolution: (1920u32, 1080u32).into(),
                ..default()
            },
            bevy::window::PrimaryWindow,
        ));
        world.spawn(UiCanvas::default());
        world
    }

    fn run_scaler(world: &mut World) -> f32 {
        let mut schedule = Schedule::default();
        schedule.add_systems(update_ui_scale);
        schedule.run(world);
        world.resource::<bevy::ui::UiScale>().0
    }

    #[test]
    fn without_a_player_scale_the_fit_is_applied_as_is() {
        let mut world = world_with_canvas_in_1080p();
        assert!((run_scaler(&mut world) - 1.5).abs() < 1e-5);
    }

    /// The player's factor multiplies the fit, and a change to it is picked up
    /// on the next pass rather than waiting for the window to move.
    #[test]
    fn the_player_scale_multiplies_the_fit_live() {
        let mut world = world_with_canvas_in_1080p();
        world.insert_resource(GameUiScale::default());
        assert!((run_scaler(&mut world) - 1.5).abs() < 1e-5);

        world.resource_mut::<GameUiScale>().set(1.2);
        assert!((run_scaler(&mut world) - 1.8).abs() < 1e-5);
    }
}
