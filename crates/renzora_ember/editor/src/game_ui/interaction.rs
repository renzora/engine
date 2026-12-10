//! Canvas interaction: click-to-select, drag-to-move, resize (8 handles),
//! rotate, and marquee (rubber-band) multi-select. Everything is computed in
//! **design space** from the hit layer's `UiCursor` (`normalized`
//! is centered −0.5..0.5; design px = `(norm + 0.5) * reference`). bevy_ui keeps
//! `normalized` populated even when the cursor is *outside* the frame (the value
//! just runs past ±0.5), so the same mapping covers marquees that start on the
//! dark background around the canvas. Angle/edge math is zoom-invariant.
//!
//! Press/drag model (matches what users expect from a 2D editor):
//!
//! - A press starts a *pending* gesture — nothing moves yet. Only once the
//!   cursor travels past [`DRAG_THRESHOLD`] does it become a real move/marquee.
//!   So clicking a widget no longer nudges it (a click has zero travel).
//! - Selection only *changes* on a click that didn't turn into a drag, so
//!   dragging never reselects something mid-gesture.
//! - Pressing inside the **currently selected** entity (its box, or any
//!   descendant) drags *that* entity — grab a selected root and drag it as a
//!   whole even though a child sits under the cursor. A plain click there still
//!   drills into the child.
//! - A press on no widget is the scene's: the UI is drawn over the viewport,
//!   and the viewport picks and box-selects through it as usual.
//!
//! Write-back is **parent-relative**: `Node` percentages resolve against the
//! parent, so a nested widget's left/top/width/height are expressed as a percent
//! of its parent's design box — not the canvas reference. Doing it against the
//! reference squashed nested widgets (a button row inside a 360px card became a
//! percent of 1280). A move also pins width/height so popping a flex child out of
//! its parent's layout doesn't collapse it to content size.

use bevy::math::Rot2;
use bevy::prelude::*;
use bevy::ui::UiTransform;
use renzora_ember::UiCursor;

use renzora_editor_api::EditorSelection;
use renzora_project_api::SplashState;
use renzora_ember::UiInteraction;

use crate::game_ui::geometry::{is_descendant_of, topmost_at};
use crate::game_ui::overlay::{CanvasHandle, CanvasHitLayer, HandleKind, ResizeHandle};
use crate::game_ui::NativeCanvasState;

/// Design-space pixels the cursor must travel after a press before the gesture
/// is treated as a drag (rather than a click).
const DRAG_THRESHOLD: f32 = 4.0;

/// The shape point editor's name in `OverlayHover2d` (`renzora_shape_2d`'s
/// `edit.rs`), which claims the pointer while it is over a point.
const SHAPE_POINTS: &str = "shape_points";

/// Axis-aligned box `(x, y, w, h)` in design space.
type Bbox = (f32, f32, f32, f32);

/// Marker on the canvas viewport background (the dark area *around* the design
/// frame). A click there clears the selection; a drag there starts a marquee.
#[derive(Component)]
pub(crate) struct CanvasBackground;

pub(crate) fn register(app: &mut App) {
    app.add_systems(
        Update,
        canvas_interact
            .run_if(in_state(SplashState::Editor))
            // Play mode runs *inside* the editor (SplashState stays `Editor`), so
            // without this guard drag-to-move/resize/rotate would keep editing the
            // live UI layout while the user is playtesting. Mirrors the 3D gizmo.
            .run_if(renzora_project_api::not_in_play_mode)
            // Without the canvas's hit layer it does exactly one thing: drop
            // its drag on a left release. So it runs while the layer exists,
            // and on every release, which keeps its `Local` drag honest even
            // when the panel closed mid-gesture.
            .run_if(|hit: Query<(), With<CanvasHitLayer>>, mouse: Res<ButtonInput<MouseButton>>| {
                !hit.is_empty() || mouse.just_released(MouseButton::Left)
            }),
    );
}

enum Mode {
    /// Pressed, not yet past the threshold. `select` is what a click selects;
    /// `drag` is what a drag moves; `marquee` starts a rubber-band instead.
    Pending { select: Option<Entity>, drag: Option<Entity>, marquee: bool, start_cursor: Vec2, start_bbox: Bbox },
    /// Free placement: the node is already `position: absolute`, so dragging it
    /// writes coordinates. Nothing else in the layout moves.
    Move { entity: Entity, start_cursor: Vec2, start_bbox: Bbox },
    /// Flow drag: the node is laid out by its parent, so dragging it picks a new
    /// slot rather than a new coordinate. Nothing is written until release —
    /// each frame only recomputes `NativeCanvasState::drop` for the overlay.
    ///
    /// This is the case that used to go through `Move`, which pinned the node to
    /// `position: absolute` at the cursor. That is what "detached from its
    /// position with no way to get it back" was: the drag did not move the node
    /// within its layout, it removed it from the layout.
    Reflow { entity: Entity },
    Resize { entity: Entity, handle: ResizeHandle, start_cursor: Vec2, bbox: Bbox },
    Rotate { entity: Entity, center: Vec2, start_offset: f32 },
    Marquee { start: Vec2 },
}

#[allow(clippy::too_many_arguments)]
fn canvas_interact(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    mut active: Local<Option<Mode>>,
    hit: Query<&UiCursor, With<CanvasHitLayer>>,
    handles: Query<(&UiInteraction, &CanvasHandle)>,
    background: Query<&UiInteraction, With<CanvasBackground>>,
    parents: Query<&ChildOf>,
    mut state: ResMut<NativeCanvasState>,
    selection: Option<Res<EditorSelection>>,
    mut palette_drag: ResMut<crate::game_ui::palette::PaletteDrag>,
    hover: Option<Res<renzora_viewport_api::OverlayHover2d>>,
    (editing, point_bar): (
        Query<(), With<renzora_ui_api::shape::ShapePointsEditing>>,
        Query<&UiInteraction, With<crate::game_ui::overlay::PointEditButton>>,
    ),
    mut commands: Commands,
) {
    let Some(selection) = selection else { return };
    state.busy = active.is_some();
    let Ok(rcp) = hit.single() else {
        if mouse.just_released(MouseButton::Left) {
            *active = None;
            state.marquee = None;
        }
        return;
    };
    // Design-space cursor — valid even past the frame edge (normalized runs
    // beyond ±0.5 when the cursor is over the background).
    let cursor = rcp
        .normalized
        .map(|n| Vec2::new((n.x + 0.5) * state.canvas_width, (n.y + 0.5) * state.canvas_height));

    // ── Release ── finalize regardless of where the cursor ended up.
    if mouse.just_released(MouseButton::Left) {
        // A palette element dropped on the canvas. Taken before the `Mode` match
        // because there is no mode to match — and cleared unconditionally, so a
        // release anywhere else abandons the drag rather than leaving it armed
        // for the next click.
        if let Some(id) = palette_drag.0.take() {
            // The target is found among the UI already drawn, so a drop on an
            // empty canvas, or on an empty part of one, found nothing and was
            // thrown away: the first widget could not be dragged in at all. A
            // drop inside the canvas's frame with no node under it goes into
            // the canvas, after what is there.
            let inside = cursor.is_some_and(|c| {
                c.x >= 0.0 && c.y >= 0.0 && c.x <= state.canvas_width && c.y <= state.canvas_height
            });
            let fallback = state
                .active_canvas
                .filter(|_| inside)
                .map(|parent| crate::game_ui::geometry::DropTarget {
                    parent,
                    before: None,
                    parent_box: (0.0, 0.0, state.canvas_width, state.canvas_height),
                    line: (Vec2::ZERO, Vec2::ZERO),
                });
            if let Some(drop) = state.drop.take().or(fallback) {
                commands.queue(move |w: &mut World| {
                    let Some(markup) = crate::game_ui::palette::markup_for(id) else {
                        return;
                    };
                    // Dropped into a scene node: it joins the scene.
                    if crate::game_ui::scene_ui::holds_scene_ui(w, drop.parent) {
                        let index = drop.before.and_then(|b| {
                            w.get::<Children>(drop.parent).and_then(|k| k.iter().position(|c| c == b))
                        });
                        crate::game_ui::scene_ui::insert(w, drop.parent, index, markup);
                        return;
                    }
                    renzora_ember::markup::writeback::insert_node_in_markup(
                        w,
                        drop.parent,
                        drop.before,
                        markup,
                    );
                });
            }
            *active = None;
            state.marquee = None;
            return;
        }
        match active.take() {
            // Never became a drag → a click: apply its (possibly empty) selection.
            Some(Mode::Pending { select, .. }) => {
                selection.set(select);
            }
            // Marquee: select everything fully enclosed by the rubber-band.
            Some(Mode::Marquee { start }) => {
                if let Some(end) = cursor {
                    let (min, max) = (start.min(end), start.max(end));
                    let enclosed: Vec<Entity> = state
                        .widgets
                        .iter()
                        .filter(|g| g.x >= min.x && g.y >= min.y && g.x + g.width <= max.x && g.y + g.height <= max.y)
                        .map(|g| g.entity)
                        .collect();
                    if enclosed.is_empty() {
                        selection.set(None);
                    } else {
                        selection.set_multiple(enclosed);
                    }
                }
            }
            // Flow drag: commit the slot the overlay has been showing. This is
            // the only write the gesture makes — releasing without a target
            // (dragged off the canvas, or onto its own subtree) leaves the
            // layout exactly as it was, which is what makes the drag safe to
            // abandon.
            Some(Mode::Reflow { entity }) => {
                if let Some(drop) = state.drop.take() {
                    commands.queue(move |w: &mut World| {
                        // A scene node moves among entities; a template node
                        // moves within its file.
                        if crate::game_ui::scene_ui::is_scene_node(w, entity) {
                            crate::game_ui::scene_ui::move_node(w, entity, drop.parent, drop.before);
                            return;
                        }
                        renzora_ember::markup::writeback::move_node_in_markup(
                            w,
                            entity,
                            drop.parent,
                            drop.before,
                        );
                    });
                }
            }
            // A scene node's drag, resize or turn is written into its markup
            // once, here; the frames before only moved the live layout. A
            // template node's never was, which is still to be done.
            Some(Mode::Move { entity, .. }) => {
                commands.queue(move |w: &mut World| {
                    crate::game_ui::scene_ui::commit_layout(w, entity, crate::game_ui::scene_ui::Gesture::Move)
                });
            }
            Some(Mode::Resize { entity, .. }) => {
                commands.queue(move |w: &mut World| {
                    crate::game_ui::scene_ui::commit_layout(w, entity, crate::game_ui::scene_ui::Gesture::Resize)
                });
            }
            Some(Mode::Rotate { entity, .. }) => {
                commands.queue(move |w: &mut World| {
                    crate::game_ui::scene_ui::commit_layout(w, entity, crate::game_ui::scene_ui::Gesture::Rotate)
                });
            }
            _ => {}
        }
        state.marquee = None;
        state.drop = None;
        state.drop_slots.0.clear();
        return;
    }
    if !mouse.pressed(MouseButton::Left) {
        *active = None;
        state.marquee = None;
        state.drop = None;
        state.drop_slots.0.clear();
        return;
    }

    let Some(cursor) = cursor else { return };

    // ── Begin ──
    if mouse.just_pressed(MouseButton::Left) {
        // A point of the selected element's outline is under the press: the
        // shape's point editor has it (see `game_ui::element_shape`). Without
        // this the same press also started moving the element, or resizing
        // it when the point sat on one of the box's handles.
        // The point editing bar's ✓ and ✕ act on their own (`overlay.rs`);
        // picking what sits under them would end the editing first.
        if hover.as_ref().is_some_and(|h| h.has(SHAPE_POINTS)) || point_bar.iter().any(|i| *i != UiInteraction::None) {
            *active = None;
            return;
        }
        // The selected element's points are being edited: a press in its box
        // that missed every point neither moves it nor picks what is inside
        // it, so a near miss never drags the whole element away. A press
        // outside picks as usual, and picking something else ends the editing.
        if let Some(sel) = selection.get().filter(|e| editing.contains(*e)) {
            if bbox_contains(&state, sel, cursor) {
                *active = None;
                return;
            }
        }
        if let Some((_, handle)) = handles.iter().find(|(i, _)| **i == UiInteraction::Pressed) {
            // A grab handle takes precedence and acts immediately.
            if let Some(g) = state.widgets.iter().find(|g| g.entity == handle.widget) {
                *active = Some(match handle.kind {
                    HandleKind::Resize(rh) => Mode::Resize { entity: handle.widget, handle: rh, start_cursor: cursor, bbox: (g.x, g.y, g.width, g.height) },
                    HandleKind::Rotate => {
                        let center = Vec2::new(g.x + g.width * 0.5, g.y + g.height * 0.5);
                        let a = (cursor.y - center.y).atan2(cursor.x - center.x);
                        Mode::Rotate { entity: handle.widget, center, start_offset: a - g.rotation }
                    }
                });
            }
            return;
        }

        // Over the design frame? Use the **geometric** `cursor_over` (reliable
        // regardless of focus/blocking) so a press on a widget always runs the
        // widget path and is never mistaken for a background marquee.
        if rcp.cursor_over {
            let hit_e = topmost_at(&state.widgets, cursor.x, cursor.y);
            if keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight) {
                // Ctrl-click toggles the widget in the multi-selection (no drag).
                // Over no widget it is the scene's Ctrl-click, left alone.
                if let Some(e) = hit_e {
                    selection.toggle(e);
                }
                *active = None;
                return;
            }

            // Pressing within the current selection (its box or a descendant of
            // it) drags the selection; a click still drills to the child below.
            let current = selection.get();
            let within_sel = match (current, hit_e) {
                (Some(sel), Some(h)) => sel == h || is_descendant_of(&parents, h, sel) || bbox_contains(&state, sel, cursor),
                (Some(sel), None) => bbox_contains(&state, sel, cursor),
                _ => false,
            };
            let drag = if within_sel { current } else { hit_e };
            // Nothing of the UI under the press: it belongs to the scene behind,
            // which the viewport picks and box-selects as usual. The UI is drawn
            // over the scene, so taking these for a UI marquee would leave no
            // way to click the scene through a canvas.
            if !within_sel && hit_e.is_none() {
                *active = None;
                return;
            }
            let marquee = false;
            if !within_sel {
                selection.set(hit_e);
            }
            let start_bbox = drag
                .and_then(|e| state.widgets.iter().find(|g| g.entity == e))
                .map(|g| (g.x, g.y, g.width, g.height))
                .unwrap_or((cursor.x, cursor.y, 0.0, 0.0));
            *active = Some(Mode::Pending { select: hit_e, drag, marquee, start_cursor: cursor, start_bbox });
            return;
        }

        // Outside the frame: a press on the dark background starts a marquee (a
        // click there just deselects). Anywhere else (another panel) is ignored.
        if background.iter().any(|i| *i == UiInteraction::Pressed) {
            *active = Some(Mode::Pending { select: None, drag: None, marquee: true, start_cursor: cursor, start_bbox: (cursor.x, cursor.y, 0.0, 0.0) });
        } else {
            *active = None;
        }
        return;
    }

    // ── Promote a pending press once the cursor actually travels ──
    let promote = match active.as_ref() {
        Some(Mode::Pending { drag, marquee, start_cursor, start_bbox, .. })
            if (cursor - *start_cursor).length() > DRAG_THRESHOLD =>
        {
            Some((*drag, *marquee, *start_cursor, *start_bbox))
        }
        _ => None,
    };
    if let Some((drag, marquee, start_cursor, start_bbox)) = promote {
        *active = if marquee {
            Some(Mode::Marquee { start: start_cursor })
        } else if let Some(entity) = drag {
            selection.set(Some(entity));
            // Which drag this is depends on the node, not the gesture: one laid
            // out by its parent gets reordered, one already pinned gets moved.
            let in_flow = state
                .widgets
                .iter()
                .find(|g| g.entity == entity)
                .is_some_and(|g| g.in_flow);
            if in_flow {
                Some(Mode::Reflow { entity })
            } else {
                Some(Mode::Move { entity, start_cursor, start_bbox })
            }
        } else {
            None
        };
    }

    // ── Apply ──
    let grid = if state.snap_enabled { state.grid_size } else { 0.0 };
    match active.as_ref() {
        Some(Mode::Move { entity, start_cursor, start_bbox }) => {
            let (bx, by, bw, bh) = *start_bbox;
            let nx = snap(bx + cursor.x - start_cursor.x, grid);
            let ny = snap(by + cursor.y - start_cursor.y, grid);
            let e = *entity;
            let p = parent_rect(&state, e);
            commands.queue(move |w: &mut World| set_node_move(w, e, nx, ny, bw, bh, p));
        }
        Some(Mode::Reflow { entity }) => {
            // Recompute only — the drop is applied on release. Writing per frame
            // would rewrite the `.html` on every mouse move.
            let e = *entity;
            set_drop(&mut state, e, cursor, &parents);
        }
        // A palette drag is not a `Mode`: it starts in another panel, so there
        // was no press here to promote. It rides the same drop target and the
        // same overlay, and only the release differs — inserting new markup
        // instead of moving existing markup.
        _ if palette_drag.0.is_some() => {
            set_drop(&mut state, Entity::PLACEHOLDER, cursor, &parents);
        }
        Some(Mode::Resize { entity, handle, start_cursor, bbox }) => {
            let (l, t, r, b) = handle.sides();
            let dx = cursor.x - start_cursor.x;
            let dy = cursor.y - start_cursor.y;
            let nx = snap(bbox.0 + if l { dx } else { 0.0 }, grid);
            let ny = snap(bbox.1 + if t { dy } else { 0.0 }, grid);
            let nw = snap((bbox.2 + if r { dx } else { 0.0 } - if l { dx } else { 0.0 }).max(10.0), grid).max(10.0);
            let nh = snap((bbox.3 + if b { dy } else { 0.0 } - if t { dy } else { 0.0 }).max(10.0), grid).max(10.0);
            let e = *entity;
            let p = parent_rect(&state, e);
            commands.queue(move |w: &mut World| set_node_rect(w, e, nx, ny, nw, nh, p));
        }
        Some(Mode::Rotate { entity, center, start_offset }) => {
            let rot = (cursor.y - center.y).atan2(cursor.x - center.x) - start_offset;
            let e = *entity;
            commands.queue(move |w: &mut World| set_rotation(w, e, rot));
        }
        Some(Mode::Marquee { start }) => {
            state.marquee = Some((*start, cursor));
        }
        Some(Mode::Pending { .. }) | None => {}
    }
}

/// Recompute the drop target and the slots drawn beside it. One place, because
/// they have to be set and cleared together — a stale slot list under a fresh
/// target draws ticks for a container you are no longer over.
fn set_drop(
    state: &mut NativeCanvasState,
    dragged: Entity,
    cursor: Vec2,
    parents: &Query<&ChildOf>,
) {
    match crate::game_ui::geometry::drop_target_with_slots(&state.widgets, parents, dragged, cursor)
    {
        Some((target, slots)) => {
            state.drop = Some(target);
            state.drop_slots = slots;
        }
        None => {
            state.drop = None;
            state.drop_slots.0.clear();
        }
    }
}

/// Whether `cursor` (design space) is inside entity `e`'s current geometry box.
fn bbox_contains(state: &NativeCanvasState, e: Entity, cursor: Vec2) -> bool {
    state
        .widgets
        .iter()
        .find(|g| g.entity == e)
        .map(|g| cursor.x >= g.x && cursor.x <= g.x + g.width && cursor.y >= g.y && cursor.y <= g.y + g.height)
        .unwrap_or(false)
}

/// The design-space box of `e`'s parent — the basis a `Node` percentage resolves
/// against. Falls back to the whole canvas when the parent isn't a tracked
/// widget (i.e. the canvas root itself).
/// [`parent_rect`], for callers outside this module (the toolbar's
/// free-position toggle, which pins a node where it already sits).
pub(crate) fn parent_box(state: &NativeCanvasState, e: Entity) -> Bbox {
    parent_rect(state, e)
}

fn parent_rect(state: &NativeCanvasState, e: Entity) -> Bbox {
    let parent = state.widgets.iter().find(|g| g.entity == e).and_then(|g| g.parent);
    parent
        .and_then(|p| {
            state
                .widgets
                .iter()
                .find(|g| g.entity == p)
                .map(|g| (g.x, g.y, g.width, g.height))
                .or_else(|| state.canvas_boxes.iter().find(|c| c.0 == p).map(|c| c.1))
        })
        .unwrap_or((0.0, 0.0, state.canvas_width, state.canvas_height))
}

fn snap(v: f32, grid: f32) -> f32 {
    if grid > 0.0 {
        (v / grid).round() * grid
    } else {
        v
    }
}

/// Move write-back, parent-relative. Pops the widget to absolute at the dragged
/// position *and* pins its current size — without that a flex child snaps to its
/// content size the instant it leaves its parent's layout (the "drag a full-
/// height bar and it squashes" bug), and a full-size node loses its 100%.
fn set_node_move(world: &mut World, entity: Entity, nx: f32, ny: f32, nw: f32, nh: f32, parent: Bbox) {
    let (px, py, pw, ph) = (parent.0, parent.1, parent.2.max(1.0), parent.3.max(1.0));
    if let Ok(mut em) = world.get_entity_mut(entity) {
        if let Some(mut node) = em.get_mut::<Node>() {
            node.left = Val::Percent((nx - px) / pw * 100.0);
            node.top = Val::Percent((ny - py) / ph * 100.0);
            node.width = Val::Percent(nw / pw * 100.0);
            node.height = Val::Percent(nh / ph * 100.0);
            node.position_type = PositionType::Absolute;
        }
    }
}

fn set_node_rect(world: &mut World, entity: Entity, nx: f32, ny: f32, nw: f32, nh: f32, parent: Bbox) {
    let (px, py, pw, ph) = (parent.0, parent.1, parent.2.max(1.0), parent.3.max(1.0));
    let flex = renzora_ember::game_ui::spawn::is_flex_child(world, entity);
    if let Ok(mut em) = world.get_entity_mut(entity) {
        if let Some(mut node) = em.get_mut::<Node>() {
            node.width = Val::Percent(nw / pw * 100.0);
            node.height = Val::Percent(nh / ph * 100.0);
            if !flex {
                node.left = Val::Percent((nx - px) / pw * 100.0);
                node.top = Val::Percent((ny - py) / ph * 100.0);
                node.position_type = PositionType::Absolute;
            }
        }
    }
}

/// Rotation write-back. `rot` is the angle the user is aiming the handle at on
/// screen, so it is a **global** angle; `UiTransform.rotation` is **local**, and
/// rotation is inherited, so the parent's own global angle has to come off first.
///
/// It is identical either way for a node whose ancestors are unrotated, which is
/// most of them — but rotate a child inside a rotated parent without this and it
/// jumps by the parent's angle the moment you grab it.
fn set_rotation(world: &mut World, entity: Entity, rot: f32) {
    let parent_angle = world
        .get::<ChildOf>(entity)
        .map(|c| c.parent())
        .and_then(|p| world.get::<bevy::ui::UiGlobalTransform>(p))
        .map(|t| t.to_scale_angle_translation().1)
        .unwrap_or(0.0);
    if let Ok(mut em) = world.get_entity_mut(entity) {
        if em.get::<UiTransform>().is_none() {
            em.insert(UiTransform::IDENTITY);
        }
        if let Some(mut t) = em.get_mut::<UiTransform>() {
            t.rotation = Rot2::radians(rot - parent_angle);
        }
    }
}
