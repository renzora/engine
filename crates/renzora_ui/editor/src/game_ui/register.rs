//! Editor-side registration + systems relocated from `renzora_game_ui`'s old
//! `#[cfg(feature = "editor")]` block.
//!
//! `register_game_ui_editor(app)` reproduces — verbatim — the per-component
//! inspector entries, hierarchy component icons, entity presets, the UI render
//! target setup/sync, and the editor-only sync/debug systems that used to live
//! inside `GameUiPlugin::build` under the `editor` feature. It runs from
//! `GameUiEditorPlugin::build`.
//!
//! Path note: `components::` → `renzora_ui::game_ui::components::`, the moved canvas
//! modules are now local (`crate::game_ui::canvas` / `crate::game_ui::canvas_render` /
//! `crate::game_ui::ui_inspector`).

use bevy::prelude::*;

use renzora_editor_api::AppEditorExt;
use renzora_ui::game_ui::components::{self};
use renzora_ui::game_ui::{UiCanvas, UiWidget};

use crate::game_ui::{canvas, canvas_render, scene_ui, ui_inspector as inspector};

/// Phosphor icon *name* (kebab-case) for a markup tag, shown on the node's row
/// in the hierarchy. The name is resolved to a glyph downstream via
/// renzora_ui's phosphor map.
///
/// Keyed on the tag because that is what says what a node is. It used to be
/// keyed on the old widget kit's `UiWidgetType`, which markup never set, so
/// every markup node showed the container icon whatever it was.
pub fn widget_icon(tag: &str) -> &'static str {
    match tag {
        "text" | "label" | "heading" => "text-aa",
        "image" => "image",
        "button" | "icon_button" => "cursor-click",
        "input" | "text_input" => "text-t",
        "slider" | "range" => "sliders-horizontal",
        "checkbox" => "check-square",
        "switch" | "toggle" => "toggle-right",
        "radio" => "radio-button",
        "dropdown" | "select" => "caret-circle-down",
        "gauge" | "meter" | "knob" => "gauge",
        "bar" | "progress" => "battery-medium",
        "line_chart" | "sparkline" | "waveform" => "chart-line",
        "canvas" => "paint-brush",
        "card" | "panel" => "rectangle",
        "divider" | "separator" => "minus",
        "slot" => "puzzle-piece",
        _ => "squares-four",
    }
}

/// Register everything the editor build used to wire up inside
/// `GameUiPlugin::build`'s `#[cfg(feature = "editor")]` block.
pub fn register_game_ui_editor(app: &mut App) {
    info!("[editor] GameUiPlugin (editor panels)");

    register_ui_presets(app);
    app.init_resource::<canvas::UiCanvasPreviewEnabled>();
    app.init_resource::<scene_ui::PointsBeforeEditing>()
        .add_observer(scene_ui::note_points_before_editing)
        .add_observer(scene_ui::fit_after_point_editing);

    core_inspectors(app);
    hierarchy_icons(app);
    render_target_and_systems(app);
}

/// The entity-level components: the canvas, the node, the widget.
fn core_inspectors(app: &mut App) {
    // Per-component inspector entries (Phase A of the UI inspector
    // decomposition). Each constituent component gets its own
    // collapsible in the main inspector. Fill/stroke/etc. are still
    // grouped under a "UI Style" lump until Phase B splits them.
    app.register_inspector(renzora_editor_api::InspectorEntry {
        type_id: "ui_canvas",
        display_name: "UI Canvas",
        icon: "frame-corners",
        category: "ui",
        has_fn: |world, entity| world.get::<components::UiCanvas>(entity).is_some(),
        // Addable to any entity: insert the canvas marker plus a
        // full-size root `Node` so it renders / camera-targets like a
        // canvas spawned through the normal path.
        add_fn: Some(|world, entity| {
            world.entity_mut(entity).insert((
                components::UiCanvas::default(),
                bevy::ui::Node {
                    width: bevy::ui::Val::Percent(100.0),
                    height: bevy::ui::Val::Percent(100.0),
                    position_type: bevy::ui::PositionType::Absolute,
                    ..Default::default()
                },
            ));
        }),
        // No trash button. Removing the marker left the full-size `Node` behind
        // — an invisible screen-covering entity that is no longer a canvas, no
        // longer holds a template, and reads in the hierarchy as an ordinary
        // empty. Deleting the entity is what you actually wanted, and the
        // hierarchy already does that.
        remove_fn: None,
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: vec![
            renzora_editor_api::int_field!("Sort Order", components::UiCanvas, sort_order, i32, 1.0, -100.0, 100.0),
            renzora_editor_api::FieldDef {
                name: "Visibility",
                field_type: renzora_editor_api::FieldType::Enum {
                    options: &["always", "play_only", "editor_only"],
                },
                get_fn: |w, e| {
                    w.get::<components::UiCanvas>(e)
                        .map(|c| renzora_editor_api::FieldValue::Enum(c.visibility_mode.clone()))
                },
                set_fn: |w, e, v| {
                    if let (renzora_editor_api::FieldValue::Enum(s), Some(mut c)) =
                        (v, w.get_mut::<components::UiCanvas>(e))
                    {
                        c.visibility_mode = s;
                    }
                },
            },
            renzora_editor_api::float_field!("Ref Width", components::UiCanvas, reference_width, 1.0, 1.0, 7680.0),
            renzora_editor_api::float_field!("Ref Height", components::UiCanvas, reference_height, 1.0, 1.0, 4320.0),
            // How the reference resolution above maps onto a window that isn't
            // that size. `fit` keeps the canvas exactly as composed here and
            // letterboxes it; `expand` lets it re-flow to the window's aspect;
            // `constant` leaves authored pixels alone. See `CanvasScaleMode`.
            renzora_editor_api::FieldDef {
                name: "Scale Mode",
                field_type: renzora_editor_api::FieldType::Enum {
                    options: &["fit", "expand", "constant"],
                },
                get_fn: |w, e| {
                    w.get::<components::UiCanvas>(e)
                        .map(|c| renzora_editor_api::FieldValue::Enum(c.scale_mode.clone()))
                },
                set_fn: |w, e, v| {
                    if let (renzora_editor_api::FieldValue::Enum(s), Some(mut c)) =
                        (v, w.get_mut::<components::UiCanvas>(e))
                    {
                        c.scale_mode = s;
                    }
                },
            },
            // Screen (normal fullscreen UI) vs world (projected onto a plane in
            // the 3D scene, placed by the entity's Transform).
            renzora_editor_api::FieldDef {
                name: "Render Space",
                field_type: renzora_editor_api::FieldType::Enum {
                    options: &["screen", "world"],
                },
                get_fn: |w, e| {
                    w.get::<components::UiCanvas>(e)
                        .map(|c| renzora_editor_api::FieldValue::Enum(c.render_space.clone()))
                },
                set_fn: |w, e, v| {
                    if let (renzora_editor_api::FieldValue::Enum(s), Some(mut c)) =
                        (v, w.get_mut::<components::UiCanvas>(e))
                    {
                        c.render_space = s;
                    }
                },
            },
            // World space only: an image on a quad, or shapes and text lying
            // in the scene.
            renzora_editor_api::FieldDef {
                name: "Render Mode",
                field_type: renzora_editor_api::FieldType::Enum {
                    options: &["texture", "mesh"],
                },
                get_fn: |w, e| {
                    w.get::<components::UiCanvas>(e)
                        .map(|c| renzora_editor_api::FieldValue::Enum(c.render_mode.clone()))
                },
                set_fn: |w, e, v| {
                    if let (renzora_editor_api::FieldValue::Enum(s), Some(mut c)) =
                        (v, w.get_mut::<components::UiCanvas>(e))
                    {
                        c.render_mode = s;
                    }
                },
            },
            // World space only: shaded by the scene's lights.
            renzora_editor_api::FieldDef {
                name: "Lit",
                field_type: renzora_editor_api::FieldType::Bool,
                get_fn: |w, e| {
                    w.get::<components::UiCanvas>(e).map(|c| renzora_editor_api::FieldValue::Bool(c.lit))
                },
                set_fn: |w, e, v| {
                    if let (renzora_editor_api::FieldValue::Bool(b), Some(mut c)) =
                        (v, w.get_mut::<components::UiCanvas>(e))
                    {
                        c.lit = b;
                    }
                },
            },
        ],
    })
    .inspector_reads::<components::UiCanvas>("ui_canvas");
    app.register_inspector(renzora_editor_api::InspectorEntry {
        type_id: "ui_widget",
        display_name: "UI Widget",
        icon: "squares-four",
        category: "ui",
        has_fn: |world, entity| world.get::<components::UiWidget>(entity).is_some(),
        add_fn: None,
        remove_fn: None,
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: inspector::widget_fields(),
    })
    .inspector_reads::<components::UiWidget>("ui_widget");
    app.register_inspector(renzora_editor_api::InspectorEntry {
        type_id: "ui_layout",
        display_name: "Layout",
        icon: "square-half",
        category: "ui",
        has_fn: |world, entity| {
            // Widgets only — never a canvas.
            //
            // A canvas has a `Node`, but it is structural: full-size, absolute,
            // the surface the template's root sizes against. Offering Position /
            // X / Y / Width / Height / Direction / Justify / Align on it invited
            // you to make the canvas not fill the screen, and put a second,
            // competing answer to "what lays this out" next to the template that
            // actually does. The canvas says *how big the design surface is*
            // (Ref Width / Ref Height) and *where it renders* (Render Space);
            // layout belongs to the markup.
            //
            // Restricted to UI entities as well, so Bevy's `Node` on a non-UI
            // usage isn't picked up.
            world.get::<bevy::ui::Node>(entity).is_some()
                && world.get::<components::UiCanvas>(entity).is_none()
                && world.get::<components::UiWidget>(entity).is_some()
        },
        add_fn: None,
        remove_fn: None,
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: inspector::layout_fields(),
    });
    // No `inspector_reads` for "ui_layout": X / Y / Width / Height convert
    // through the reference size of the parent canvas, another entity.
}

/// What a UI entity draws as in the hierarchy.
fn hierarchy_icons(app: &mut App) {
    app.register_component_icon(renzora_editor_api::ComponentIconEntry {
        // Outranks `HtmlTemplatePath` (66): a canvas holding a template is
        // still a canvas, and holding one is the entity's whole purpose — so
        // letting the path win meant every canvas rendered as a template.
        type_id: std::any::TypeId::of::<components::UiCanvas>(),
        name: "UI Canvas",
        icon: "frame-corners",
        color: [130, 200, 255],
        priority: 70,
        dynamic_icon_fn: None,
    });
    app.register_component_icon(renzora_editor_api::ComponentIconEntry {
        type_id: std::any::TypeId::of::<components::UiWidget>(),
        name: "UI Widget",
        icon: "squares-four",
        color: [130, 200, 255],
        priority: 60,
        dynamic_icon_fn: Some(|world, entity| {
            world
                .get::<components::UiMarkup>(entity)
                .map(|m| (widget_icon(&m.tag), [130u8, 200, 255]))
        }),
    });

}

/// The UI viewport's render target, and every system the editor half runs.
fn render_target_and_systems(app: &mut App) {
    // Editor's dedicated bevy_ui render target — what the UI
    // viewport mode displays for the *real* bevy_ui render
    // (not an egui simulation). The scene backdrop behind it is
    // borrowed from `ViewportRenderTarget` (the slot-0 editor
    // camera image — 3D, or 2D when UI view was entered from
    // 2D), so we don't spawn or maintain a second preview camera.
    app.add_systems(Startup, canvas_render::setup_ui_canvas_render);
    app.add_systems(
        Update,
        canvas_render::sync_render_target_to_reference.run_if(canvas_render::render_target_resize_due),
    );
    app.add_systems(
        Update,
        (
            // Only touches canvases and widgets still missing the component.
            ensure_ui_visibility_components.run_if(
                any_match_filter::<(Or<(With<UiCanvas>, With<UiWidget>)>, Without<InheritedVisibility>)>,
            ),
            sync_ui_canvas_target_camera,
            redraw_ui_on_camera_wake.run_if(any_match_filter::<Changed<Camera>>),
            // After the routing decision it reads — a frame behind would show
            // the unscaled canvas for one frame every time the Game UI toggle
            // or the UI editor panel opens.
            // Both only walk canvases.
            scale_canvas_for_viewport_preview.run_if(any_with_component::<UiCanvas>),
            sync_canvas_sort_order_from_hierarchy.run_if(any_with_component::<UiCanvas>),
            debug_ui_tree,
        )
            .chain(),
    );
    // Two systems used to live here — `auto_switch_view_on_selection` and
    // `switch_to_3d_on_world_canvas` — whose whole job was steering
    // `ViewportView::Ui`: flip the viewport into UI view when a widget was
    // selected, flip it back to 3D on a camera or a world-space canvas. That
    // variant is gone with the in-viewport editor, and so are they. Selecting a
    // widget no longer changes what the viewport is looking at, which is the
    // point of the canvas being its own panel: the two surfaces stop reaching
    // into each other.
}

// ── Canvas reference resolution ─────────────────────────────────────────
//
// Matching the editor's bevy_ui render target to the active canvas's
// reference resolution is handled by `canvas_render::sync_render_target_to_
// reference` — it resizes the offscreen texture so the canvas always renders
// 1:1 in design space. The earlier approach wrote the *global* `UiScale` to
// fit a fixed-size texture, which scaled the entire editor shell (issue #55),
// since the chrome is native bevy_ui under that same global scale.

// ── Editor-only systems ─────────────────────────────────────────────────────

// `LastSelectionForViewSwitch`, `auto_switch_view_on_selection` and
// `switch_to_3d_on_world_canvas` stood here. All three existed only to steer
// `ViewportView::Ui` — flip the viewport into UI view when a widget was
// selected, flip it back to 3D on a camera, a light, or a canvas switched to
// world space. That variant went with the in-viewport editor, and they went with
// it. See the note at the end of `register_game_ui_editor`.

/// In the editor, sync `UiCanvas::sort_order` from `HierarchyOrder` so that
/// reordering canvases in the hierarchy panel updates their z-index.
/// Top of hierarchy (lowest HierarchyOrder) gets the highest sort_order → renders on top.
fn sync_canvas_sort_order_from_hierarchy(
    mut canvases: Query<(&mut UiCanvas, &renzora_scene_api::HierarchyOrder), Without<ChildOf>>,
) {
    let max_order = canvases.iter().map(|(_, h)| h.0).max().unwrap_or(0) as i32;
    for (mut canvas, order) in &mut canvases {
        let new_order = max_order - order.0 as i32;
        if canvas.sort_order != new_order {
            canvas.sort_order = new_order;
        }
    }
}

fn ensure_ui_visibility_components(
    mut commands: Commands,
    canvases_no_iv: Query<Entity, (With<UiCanvas>, Without<InheritedVisibility>)>,
    widgets_no_iv: Query<Entity, (With<UiWidget>, Without<InheritedVisibility>)>,
) {
    for entity in canvases_no_iv.iter().chain(widgets_no_iv.iter()) {
        commands
            .entity(entity)
            .try_insert((InheritedVisibility::default(), ViewVisibility::default()));
    }
}

/// Mark every UI node drawn by a camera that has just turned on as changed, so
/// it is drawn again.
///
/// Bevy extracts a UI node for rendering only on a frame where something about
/// it changed, and skips it when its camera cannot be found in the render
/// world, which is the case for a camera that is switched off. The editor
/// switches the viewport's cameras off while the viewport is hidden (another
/// tab in front of it), so UI built or edited then (saving its HTML view in
/// the code editor, say) was skipped once and never drawn: nothing about it
/// changed again when the viewport came back. Touching the nodes when their
/// camera wakes is the cheapest way to have them extracted that frame.
fn redraw_ui_on_camera_wake(
    cameras: Query<(Entity, &Camera), Changed<Camera>>,
    mut was_active: Local<bevy::platform::collections::HashSet<Entity>>,
    mut nodes: Query<&mut bevy::ui::ComputedUiTargetCamera>,
) {
    let mut woke: Vec<Entity> = Vec::new();
    for (entity, camera) in &cameras {
        if camera.is_active {
            if was_active.insert(entity) {
                woke.push(entity);
            }
        } else {
            was_active.remove(&entity);
        }
    }
    if woke.is_empty() {
        return;
    }
    for mut target in &mut nodes {
        if target.get().is_some_and(|c| woke.contains(&c)) {
            target.set_changed();
        }
    }
}

/// A top-level UI node that belongs to the scene but is not a canvas: see the
/// end of [`sync_ui_canvas_target_camera`].
type SceneUiRoot = (
    With<bevy::ui::Node>,
    With<renzora_scene_api::SceneEntityId>,
    Without<ChildOf>,
    Without<UiCanvas>,
);

/// Route every UI canvas to the one camera it should render through this frame.
///
/// This is the **single authority** on canvas `UiTargetCamera` in the editor,
/// for both modes — it previously shared the job with a second system
/// (`sync_canvases_to_editor_camera`) that re-added the edit-mode target after
/// this one removed it. That remove-then-re-add churn left a window where a
/// canvas perturbed by a reparent/reorder (or a freshly spawned one) could be
/// left with *no* target and fall back to Bevy's `IsDefaultUiCamera` — the
/// editor's own chrome camera — so game UI bled into the editor interface. One
/// system that only ever *sets* the correct camera, never removes, closes that
/// window: a canvas keeps a valid target at all times and merely switches it on
/// a mode change.
///
/// - **Edit mode** → the editor camera drawing the viewport (the 2D one in the
///   2D view), when the viewport's `show_game_ui` switch is on, so the game's
///   UI composites over the scene you are editing and is edited there
///   (`scene_view.rs`). With the switch off they go to the never-active
///   `UiCanvasRender` camera, which is the same as not being drawn, with no
///   second mechanism needed to hide them.
/// - **Play mode** → the editor viewport camera that renders the running game
///   into the viewport image, so the UI composites on top. A 2D game plays
///   through the editor 2D camera (the 3D editor camera is parked on a token
///   render target then — UI hung off it would rasterize into a 64² image
///   nobody displays). Play mode never renders through the *authored* scene
///   camera, so we deliberately don't target it.
///
/// **Does not touch `Visibility`** — that's the user's / the script's concern.
/// Earlier versions force-hid every canvas outside play mode, which polluted
/// saved scenes and broke shipped runtime visibility.
fn sync_ui_canvas_target_camera(
    mut commands: Commands,
    play_mode: Res<renzora_project_api::PlayModeState>,
    render: Option<Res<canvas_render::UiCanvasRender>>,
    editor_cam: Query<Entity, With<renzora_scene_api::EditorCamera>>,
    editor_cam_2d: Query<Entity, With<renzora_scene_api::EditorCamera2d>>,
    kind_2d: Query<(), With<bevy::camera::Camera2d>>,
    canvases: Query<(Entity, Option<&bevy::ui::UiTargetCamera>, &UiCanvas)>,
    scene_ui_roots: Query<(Entity, Option<&bevy::ui::UiTargetCamera>), SceneUiRoot>,
    settings: Option<Res<renzora_viewport_api::ViewportSettings>>,
    layout_cameras: Option<Res<renzora_ui::game_ui::draw2d::GameUiLayoutCameras>>,
    world_view: Option<ResMut<renzora_ui::game_ui::draw2d::GameUiWorldView>>,
    project: Option<Res<renzora_project_api::CurrentProject>>,
) {
    // In the 2D view, while editing, game UI is shown inside the game
    // window's outline and pans and zooms with the scene, rather than pinned
    // to the viewport: the 2D view is a picture of the world, and the UI is
    // part of what the game's camera will show of it.
    if let Some(mut world_view) = world_view {
        let in_2d = settings
            .as_ref()
            .is_some_and(|s| s.show_game_ui && s.viewport_view == renzora_viewport_api::ViewportView::Two);
        let size = project
            .as_ref()
            .map(|p| UVec2::new(p.config.viewport.width.max(1), p.config.viewport.height.max(1)))
            .unwrap_or(UVec2::new(1280, 720));
        let want = renzora_ui::game_ui::draw2d::GameUiWorldView {
            camera: (in_2d && !play_mode.is_in_play_mode()).then(|| editor_cam_2d.iter().next()).flatten(),
            size,
        };
        if *world_view != want {
            *world_view = want;
        }
    }
    let offscreen = render.as_ref().map(|r| r.camera_entity);
    let target = if play_mode.is_in_play_mode() {
        let game_is_2d = play_mode
            .active_game_camera
            .is_some_and(|e| kind_2d.get(e).is_ok());
        if game_is_2d {
            editor_cam_2d.iter().next()
        } else {
            editor_cam.iter().next()
        }
    } else if settings.as_ref().is_some_and(|s| s.show_game_ui) {
        // Through whichever editor camera is drawing the viewport: the 2D one
        // in the 2D view, where the 3D one is parked on a token target nobody
        // sees.
        let in_2d = settings
            .as_ref()
            .is_some_and(|s| s.viewport_view == renzora_viewport_api::ViewportView::Two);
        let cam = if in_2d { editor_cam_2d.iter().next() } else { editor_cam.iter().next() };
        cam.or(offscreen)
    } else {
        // Game UI switched off: the never-active sink camera, which is the
        // same as not being drawn, with no `Visibility` touched.
        offscreen
    };

    // No camera resolved yet (startup, or the render target not spawned) — leave
    // canvases as they are rather than stripping a target they already hold.
    let Some(target) = target else {
        return;
    };

    for (entity, existing_target_cam, canvas) in &canvases {
        // A world-space canvas is a 3D object routed to its OWN offscreen camera
        // (see `world_panel::sync_world_ui_canvases`); it must not be pointed at
        // the screen UI camera.
        if canvas.is_world() {
            continue;
        }
        // A canvas drawn as 2D is aimed at the layout camera standing in for
        // `target` (see `renzora_ui::game_ui::draw2d`), which is the same
        // camera as far as this is concerned; pointing it back would undo
        // that every frame.
        let needs_insert = existing_target_cam
            .is_none_or(|tc| !layout_cameras.as_ref().map_or(tc.entity() == target, |l| l.routes_to(tc.entity(), target)));
        if needs_insert {
            commands
                .entity(entity)
                .insert(bevy::ui::UiTargetCamera(target));
        }
    }

    // Scene UI that is not under a canvas: a root a game script spawned and the
    // live link mirrored here during Play, or one a scene was saved with. It is
    // routed exactly like a canvas. Left alone it falls back to Bevy's default
    // UI camera, which in the editor is the editor's own, and draws over the
    // editor's whole interface. Editor chrome is never caught here: it carries
    // no `SceneEntityId`.
    for (entity, existing_target_cam) in &scene_ui_roots {
        if existing_target_cam.is_none_or(|tc| tc.entity() != target) {
            commands
                .entity(entity)
                .insert(bevy::ui::UiTargetCamera(target));
        }
    }
}

/// Lay a canvas previewed *over the viewport* out at the size the shipped game
/// would lay it out at, then scale that result down to fit.
///
/// The game changes the *logical* size the tree is laid out in, by moving the
/// global `UiScale` before layout runs. The editor cannot: one resource drives
/// every `bevy_ui` tree in the process, so touching it would resize the dock,
/// the panels and the menu bar along with the preview. The preview therefore
/// has to reproduce those semantics per-canvas, and reproducing them means
/// doing **both** halves:
///
/// 1. lay the root out in a box of `target / scale` logical pixels, so
///    percentages and edge anchors resolve against the size the game would use;
/// 2. scale that box by `scale`, so it covers the real target exactly.
///
/// Doing only the second half is the bug this fixes (#110). Under `Expand` the
/// root is already `100% x 100%`, so a transform could resize the rendered tree
/// but could not change the width layout had used. A `64px` bar anchored to the
/// bottom was laid out against the true viewport, then the whole thing was
/// shrunk about its centre, so the bar ended up floating ~65px clear of the
/// bottom edge it was pinned to. Above the reference resolution the same
/// arithmetic ran the other way and pushed the edges off-screen.
///
/// `Fit` was never affected: its root is the fixed reference box, which is
/// exactly the thing a centre-scale is supposed to move, so the rect it wants
/// is already right and only the transform is needed. `Constant`'s factor is
/// `1.0`, so both halves are no-ops.
///
/// Why a rect and a transform rather than a second camera with its own target
/// scale factor: a camera's scale factor is part of its render target's
/// *identity* in Bevy 0.19 (`ImageRenderTarget` hashes and compares on it), and
/// two cameras composite onto one image only by sharing a main texture, which
/// is keyed on that identity. A preview camera at any factor but `1.0` gets its
/// own texture and writes it out over the scene rather than onto it, which
/// blanks the viewport.
///
/// Only canvases routed away from the UI editor's own camera need any of this.
/// That target is resized to the canvas's reference resolution
/// (`sync_render_target_to_reference`), so there the design box already fills it
/// exactly and the untouched root is correct.
fn scale_canvas_for_viewport_preview(
    mut commands: Commands,
    render: Option<Res<canvas_render::UiCanvasRender>>,
    render_target: Option<Res<renzora_project_api::ViewportRenderTarget>>,
    images: Res<Assets<Image>>,
    mut canvases: Query<
        (
            Entity,
            &UiCanvas,
            Option<&bevy::ui::UiTargetCamera>,
            &mut bevy::ui::Node,
            Option<&mut bevy::ui::UiTransform>,
            Has<renzora_ui::game_ui::draw2d::InGameWindow>,
        ),
        Without<renzora_scene_api::HideInHierarchy>,
    >,
    world_view: Option<Res<renzora_ui::game_ui::draw2d::GameUiWorldView>>,
) {
    let offscreen = render.as_ref().map(|r| r.camera_entity);
    let picture_size = render_target
        .as_ref()
        .and_then(|rt| rt.image.as_ref())
        .and_then(|h| images.get(h))
        .map(|img| img.size())
        .map(|s| Vec2::new(s.x as f32, s.y as f32));
    let window_size = world_view.as_ref().map(|w| w.size.as_vec2());

    for (entity, canvas, target_cam, mut node, existing, in_window) in &mut canvases {
        if canvas.is_world() {
            continue;
        }
        // A canvas shown in the game window is laid out in its pixels, so it
        // scales to the game window the way the game will scale it.
        let viewport_size = if in_window { window_size } else { picture_size };
        let on_ui_editor_camera = match (target_cam, offscreen) {
            (Some(tc), Some(off)) => tc.entity() == off,
            // Not routed anywhere yet — assume the editor's own target rather
            // than scaling against a viewport it may never be shown in.
            _ => true,
        };

        let mode = canvas.scale_mode();
        let sized = matches!(mode, components::CanvasScaleMode::Expand);
        let scale = match viewport_size {
            Some(size) if !on_ui_editor_camera && size.x > 0.0 && size.y > 0.0 => mode.scale_for(
                canvas.reference_width.max(1.0),
                canvas.reference_height.max(1.0),
                size.x,
                size.y,
            ),
            _ => 1.0,
        };

        // Hand the rect back to `heal_canvas_root_geometry` the moment this
        // canvas stops being a viewport preview, so the invariant resumes and
        // a stale preview rect cannot outlive the thing that wanted it.
        let owns_rect = sized && scale != 1.0 && !on_ui_editor_camera;
        if !owns_rect {
            commands
                .entity(entity)
                .remove::<components::CanvasPreviewSized>();
            // The transform is left to `heal_canvas_root_transform`, which
            // resets it for the same reason and also repairs scenes that were
            // saved with an older build's preview scale baked in.
            continue;
        }

        let Some(size) = viewport_size else { continue };
        let logical = size / scale;
        let offset = Vec2::new(
            components::preview_centre_scale_offset(logical.x, scale),
            components::preview_centre_scale_offset(logical.y, scale),
        );

        // Writes are guarded: an unconditional assignment dirties `Node` and
        // `UiTransform` every frame, which re-runs layout for the whole tree on
        // a viewport that is not even moving.
        let want_w = bevy::ui::Val::Px(logical.x);
        let want_h = bevy::ui::Val::Px(logical.y);
        if node.width != want_w || node.height != want_h {
            node.width = want_w;
            node.height = want_h;
        }

        let mut next = existing
            .as_deref()
            .copied()
            .unwrap_or(bevy::ui::UiTransform::IDENTITY);
        next.scale = Vec2::splat(scale);
        next.translation = bevy::ui::Val2::px(offset.x, offset.y);
        match existing {
            Some(mut current) if *current != next => *current = next,
            Some(_) => {}
            None => {
                commands.entity(entity).insert(next);
            }
        }

        commands
            .entity(entity)
            .insert(components::CanvasPreviewSized);
    }
}

fn debug_ui_tree(
    play_mode: Res<renzora_project_api::PlayModeState>,
    canvases: Query<
        (
            Entity,
            &Name,
            &Node,
            &Visibility,
            Option<&InheritedVisibility>,
            Option<&ViewVisibility>,
        ),
        With<UiCanvas>,
    >,
    widgets: Query<
        (
            Entity,
            &Name,
            &Node,
            &Visibility,
            Option<&InheritedVisibility>,
            Option<&ViewVisibility>,
            Option<&ChildOf>,
        ),
        With<UiWidget>,
    >,
    cameras: Query<(Entity, &Camera, Option<&Name>)>,
) {
    static LAST_PLAY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let in_play = play_mode.is_in_play_mode();
    let was_playing = LAST_PLAY.swap(in_play, std::sync::atomic::Ordering::Relaxed);
    if in_play == was_playing {
        return;
    }

    info!("[ui_editor] === UI TREE DUMP (play_mode={}) ===", in_play);

    for (entity, name, node, vis, inh_vis, view_vis) in &canvases {
        info!(
            "[ui_editor]   CANVAS {:?} name={} vis={:?} inherited={:?} view={:?} w={:?} h={:?} pos={:?}",
            entity, name, vis, inh_vis, view_vis, node.width, node.height, node.position_type,
        );
    }

    for (entity, name, node, vis, inh_vis, view_vis, parent) in &widgets {
        info!(
            "[ui_editor]   WIDGET {:?} name={} parent={:?} vis={:?} inherited={:?} view={:?} w={:?} h={:?}",
            entity,
            name,
            parent.map(|p| p.parent()),
            vis,
            inh_vis,
            view_vis,
            node.width,
            node.height,
        );
    }

    for (entity, camera, name) in &cameras {
        info!(
            "[ui_editor]   CAMERA {:?} name={:?} active={} order={}",
            entity,
            name.map(|n| n.as_str()),
            camera.is_active,
            camera.order,
        );
    }

    info!("[ui_editor] === END UI TREE DUMP ===");
}

/// Spawn a bare UI Canvas: the marker, a name, and the full-size absolute
/// `Node` that makes it a UI root. No template and no file written — pick one in
/// the inspector's UI Template slot, or make one there with "+".
///
/// Module-level (rather than nested in `register_ui_presets`) because three
/// things create a canvas now: the Add Entity preset, the "New UI Canvas"
/// starter, and the UI editor's own empty state.
pub(crate) fn spawn_ui_canvas(world: &mut World) -> Entity {
    let canvas = components::UiCanvas::default();
    // Not written out here: `heal_canvas_root_geometry` re-establishes exactly
    // this every frame, and two copies of the definition is how they drift.
    let node = components::canvas_root_node(&canvas);
    let entity = world.spawn((canvas, node)).id();
    // The engine's one-id-per-entity rule, applied here rather than left to the
    // caller. Spawning through Add Entity gets it for free —
    // `renzora_context_menu` re-ids every preset it spawns — but the "New UI
    // Canvas" starter and the UI editor's own empty state call this directly,
    // and they were producing a second entity called "UI Canvas". Three rows you
    // cannot tell apart, all racing for `ui/ui_canvas.html`, since the template
    // "+" names the file after the canvas.
    let id = renzora_scene_api::unique_entity_name(world, "UI Canvas", entity);
    world.entity_mut(entity).insert(Name::new(id));
    entity
}

/// Register the UI Canvas entity preset and the "New UI Canvas" scene starter.
fn register_ui_presets(app: &mut App) {
    use renzora_editor_api::{AppEditorExt, EntityPreset, SceneStarter};

    // UI Canvas — always spawned at root.
    app.register_entity_preset(EntityPreset {
        id: "ui_canvas",
        display_name: "UI Canvas",
        icon: "frame-corners",
        category: "ui",
        spawn_fn: spawn_ui_canvas,
    });

    // "New UI" scene starter — spawns a canvas and selects it, so the inspector
    // opens on the template slot that is the next thing to fill.
    app.register_scene_starter(SceneStarter {
        id: "ui",
        title: "New UI Canvas",
        description: "A canvas to mount a UI template on",
        icon: "frame-corners",
        // The one starter that still makes sense when the hierarchy is scoped
        // to UI — it is the thing that scope is looking for.
        produces: &["UiCanvas"],
        spawn_fn: |world: &mut World| {
            let canvas = spawn_ui_canvas(world);
            if let Some(selection) = world.get_resource::<renzora_editor_api::EditorSelection>() {
                selection.set(Some(canvas));
            }
        },
    });

    // There are no per-widget presets. Elements are added from the UI Widgets
    // palette, which inserts markup nodes; the old widget kit's 29 Add Entity
    // entries spawned entities nothing else understood, and were removed along
    // with the kit.
}
