//! 2D viewport collider editing — drag handles for the selected entity's
//! `CollisionShapeData` while the inspector's collider **Edit** toggle
//! (`ColliderEditMode.active`) is on.
//!
//! The 2D twin of `collider_handles` (the 3D sphere handles): same activation
//! flag, but hit-tested in panel space like the sprite selection frame. While
//! active the normal 2D picker stands down entirely (see the edit-mode gates
//! in `picker_2d`), so a click over the viewport edits the collider instead of
//! re-selecting or dragging the sprite — mirroring how the 3D transform gizmo
//! hides in edit mode. Dragging **inside** the shape moves its `offset`;
//! dragging a **handle** resizes (box edges/corners; circle and capsule radii
//! resize about the centre). One gesture = one undo step, diffed on release.
//!
//! The chrome (green outline + handles) is drawn by
//! `renzora_viewport::native_overlay_2d` beside the selection frame — that
//! crate owns all screen-space 2D chrome (gizmos can't sit above sprites).

use bevy::prelude::*;
use bevy::window::{PrimaryWindow, SystemCursorIcon};

use renzora_viewport_api::{
    ViewportCursorRequest, ViewportSettings, ViewportState, ViewportView,
};
use renzora_project_api::PlayModeState;
use renzora_editor_framework::EditorSelection;
use renzora_physics::{ColliderEditMode, CollisionShapeData, CollisionShapeType};

use crate::picker_2d::{
    cursor_to_world, rotation_z, world_to_panel, ResizeHandle, HANDLE_HIT_RADIUS,
};

/// The collider's half-extent box in the ENTITY's local frame, per shape —
/// what the handles and the body hit-test key off. The overlay drawer in
/// `renzora_viewport` mirrors this mapping (the crates don't link).
pub fn collider_half(shape: &CollisionShapeData) -> Vec2 {
    match shape.shape_type {
        // A Mesh shape has no editable extents in 3D, but in 2D it *renders*
        // as the fitted box (see the avian2d backend), so edit that box.
        CollisionShapeType::Box | CollisionShapeType::Mesh => shape.half_extents.truncate(),
        CollisionShapeType::Sphere | CollisionShapeType::Cylinder => Vec2::splat(shape.radius),
        CollisionShapeType::Capsule => {
            Vec2::new(shape.radius, shape.half_height + shape.radius)
        }
        // The box around the outline, for the body hit-test before any point.
        CollisionShapeType::Polygon => shape
            .points
            .iter()
            .fold(Vec2::ZERO, |h, p| h.max(p.abs()))
            .max(Vec2::splat(0.5)),
    }
}

/// The shape's own turn about z, which a polygon's points are turned by.
fn shape_turn(shape: &CollisionShapeData) -> Rot2 {
    Rot2::radians(shape.rotation.to_euler(EulerRot::XYZ).2)
}

/// A polygon's points in the ENTITY's local frame: offset and turned.
pub fn polygon_local_points(shape: &CollisionShapeData) -> Vec<Vec2> {
    let turn = shape_turn(shape);
    let center = shape.offset.truncate();
    shape.points.iter().map(|p| center + turn * *p).collect()
}

/// Whether `p` is inside the closed outline (even-odd).
fn inside_polygon(p: Vec2, outline: &[Vec2]) -> bool {
    let mut inside = false;
    let mut j = outline.len().wrapping_sub(1);
    for i in 0..outline.len() {
        let (a, b) = (outline[i], outline[j]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// The closest point to `p` on segment `a`-`b`, and how far along it (0..1).
fn closest_on_segment(p: Vec2, a: Vec2, b: Vec2) -> (Vec2, f32) {
    let ab = b - a;
    let t = if ab.length_squared() > 0.0 { ((p - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
    (a + ab * t, t)
}

/// Polygon editing: a press on a point drags it, Alt+press removes it (down
/// to three), a press on an edge inserts a point there and drags it, a press
/// inside moves the whole outline. Returns the gesture to start, if any, and
/// whether the shape changed right away (a removal), which is its own step.
fn polygon_press(
    shape: &mut CollisionShapeData,
    entity_pos: Vec2,
    rot: Rot2,
    cursor_local: Vec2,
    cursor_panel: Vec2,
    alt: bool,
    to_panel: &dyn Fn(Vec2) -> Option<Vec2>,
) -> (Option<ColliderDragMode>, bool) {
    let pts = polygon_local_points(shape);
    let panel_of = |local: Vec2| to_panel(entity_pos + rot * local);
    let near_point = pts
        .iter()
        .position(|p| panel_of(*p).is_some_and(|pp| (pp - cursor_panel).length() <= HANDLE_HIT_RADIUS));
    if let Some(index) = near_point {
        if alt {
            if shape.points.len() > 3 {
                shape.points.remove(index);
                return (None, true);
            }
            return (None, false);
        }
        return (Some(ColliderDragMode::Vertex { index }), false);
    }
    for i in 0..pts.len() {
        let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
        let (on, _) = closest_on_segment(cursor_local, a, b);
        if panel_of(on).is_some_and(|pp| (pp - cursor_panel).length() <= HANDLE_HIT_RADIUS) && !alt {
            let turn = shape_turn(shape);
            let at = turn.inverse() * (on - shape.offset.truncate());
            shape.points.insert(i + 1, at);
            return (Some(ColliderDragMode::Vertex { index: i + 1 }), false);
        }
    }
    if inside_polygon(cursor_local, &pts) {
        return (Some(ColliderDragMode::Move { grab_local: cursor_local - shape.offset.truncate() }), false);
    }
    (None, false)
}

enum ColliderDragMode {
    /// Grabbed inside the shape: move `offset`. The grab point (local, relative
    /// to the shape centre) keeps the shape pinned under the cursor.
    Move { grab_local: Vec2 },
    /// Grabbed a handle: resize. Bounds are the shape's local box captured at
    /// drag start, so the math never accumulates drift.
    Resize {
        handle: ResizeHandle,
        init_min: Vec2,
        init_max: Vec2,
    },
    /// Grabbed one point of a polygon.
    Vertex { index: usize },
}

struct ColliderDrag {
    entity: Entity,
    mode: ColliderDragMode,
    start: CollisionShapeData,
}

#[derive(Resource, Default)]
pub struct ColliderDrag2d(Option<ColliderDrag>);

/// Undo step for one collider gesture: the whole `CollisionShapeData` before
/// and after (a corner drag changes offset and extents together).
struct ColliderShape2dCmd {
    entity: Entity,
    old: CollisionShapeData,
    new: CollisionShapeData,
}

impl renzora_undo::UndoCommand for ColliderShape2dCmd {
    fn label(&self) -> &str {
        "Collider"
    }
    fn execute(&mut self, world: &mut World) {
        if let Some(mut s) = world.get_mut::<CollisionShapeData>(self.entity) {
            *s = self.new.clone();
        }
    }
    fn undo(&mut self, world: &mut World) {
        if let Some(mut s) = world.get_mut::<CollisionShapeData>(self.entity) {
            *s = self.old.clone();
        }
    }
}

/// Diff a finished gesture against its captured start and queue one undo step.
/// (`Query::get` yields read-only items even on a `&mut` query, so this borrows
/// the system's shape query immutably.)
fn record_collider_drag(
    drag: ColliderDrag,
    shapes: &Query<(&mut CollisionShapeData, &GlobalTransform)>,
    commands: &mut Commands,
) {
    let Ok((shape, _)) = shapes.get(drag.entity) else {
        return;
    };
    if *shape == drag.start {
        return;
    }
    let cmd = ColliderShape2dCmd {
        entity: drag.entity,
        old: drag.start,
        new: shape.clone(),
    };
    commands.queue(move |world: &mut World| {
        let ctx = renzora_undo::active_context(world);
        renzora_undo::record(world, ctx.clone(), Box::new(cmd));
        renzora_undo::seal(world, &ctx);
    });
}

/// [`collider_edit_2d_system`]'s trigger: edit mode is on (it owns the cursor
/// request then, even outside the 2D view), or a drag is still to be recorded.
/// Otherwise it only takes a drag that is not there.
pub fn edit_or_drag_live(edit_mode: Option<Res<ColliderEditMode>>, drag: Res<ColliderDrag2d>) -> bool {
    edit_mode.is_some_and(|m| m.active) || drag.0.is_some()
}

/// Hit-test + drag for the selected collider, plus the hover cursor while the
/// edit mode owns the viewport. Runs only in 2D edit view; `picker_2d`'s
/// systems all stand down while `ColliderEditMode.active`, so this is the sole
/// consumer of the left button (and the sole cursor publisher) in that state.
#[allow(clippy::too_many_arguments)]
pub fn collider_edit_2d_system(
    edit_mode: Option<Res<ColliderEditMode>>,
    selection: Res<EditorSelection>,
    settings: Option<Res<ViewportSettings>>,
    viewport: Option<Res<ViewportState>>,
    play_mode: Option<Res<PlayModeState>>,
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    mut drag: ResMut<ColliderDrag2d>,
    mut request: ResMut<ViewportCursorRequest>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cameras_2d: Query<(&Camera, &GlobalTransform), With<renzora_scene_api::EditorCamera2d>>,
    mut shapes: Query<(&mut CollisionShapeData, &GlobalTransform)>,
    mut commands: Commands,
) {
    let in_2d = settings
        .map(|s| s.viewport_view == ViewportView::Two)
        .unwrap_or(false);
    // While `ColliderEditMode.active`, this system OWNS the cursor request —
    // `picker_2d::update_cursor_2d` stands down completely (two conditional
    // writers, exclusive conditions). So even when the view is unusable (3D
    // view, play mode) it must clear its own stale request rather than bail.
    let owns = edit_mode.is_some_and(|m| m.active);
    let active = owns && in_2d && !play_mode.is_some_and(|pm| pm.is_in_play_mode());
    if !active {
        // Edit mode ended mid-drag (Esc / inspector toggle): the gesture is
        // over — still record it so the change isn't silently un-undoable.
        if let Some(d) = drag.0.take() {
            record_collider_drag(d, &shapes, &mut commands);
        }
        if owns && request.0.is_some() {
            request.0 = None;
        }
        return;
    }

    // Release ends the gesture whatever else this frame resolves to.
    if !mouse.pressed(MouseButton::Left) {
        if let Some(d) = drag.0.take() {
            record_collider_drag(d, &shapes, &mut commands);
        }
    }

    let mut cursor_icon: Option<SystemCursorIcon> = None;
    'resolve: {
        let Some(entity) = selection.get() else {
            break 'resolve;
        };
        let Ok((mut shape, gt)) = shapes.get_mut(entity) else {
            break 'resolve;
        };
        let Some(vs) = viewport.as_deref() else {
            break 'resolve;
        };
        let Ok(window) = windows.single() else {
            break 'resolve;
        };
        let Some(cursor) = window.cursor_position() else {
            break 'resolve;
        };
        let Ok((camera, cam_gt)) = cameras_2d.single() else {
            break 'resolve;
        };

        // Everything below works in the ENTITY's local frame (like the sprite
        // resize): cursor rotated by the inverse of the entity's z rotation,
        // shape centre at `offset.xy`. A rotated entity edits exactly along
        // its own collider axes.
        let entity_pos = gt.translation().truncate();
        let angle = rotation_z(gt.rotation());
        let rot = Rot2::radians(angle);
        let center_local = shape.offset.truncate();
        let half = collider_half(&shape);

        let cursor_world = cursor_to_world(cursor, vs, camera, cam_gt);
        let cursor_local = cursor_world.map(|w| rot.inverse() * (w - entity_pos));
        let cursor_panel = cursor - vs.screen_position;

        // A polygon is edited point by point, not by the eight box handles.
        if shape.shape_type == CollisionShapeType::Polygon {
            let z = gt.translation().z;
            let to_panel = |w: Vec2| world_to_panel(w.extend(z), vs, camera, cam_gt);
            if let (true, true, Some(local)) = (mouse.just_pressed(MouseButton::Left), vs.hovered, cursor_local) {
                let alt = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);
                let start = shape.clone();
                let (mode, changed) = polygon_press(&mut shape, entity_pos, rot, local, cursor_panel, alt, &to_panel);
                if changed {
                    // A removal is a whole gesture on its own.
                    record_collider_drag(ColliderDrag { entity, mode: ColliderDragMode::Vertex { index: 0 }, start }, &shapes, &mut commands);
                } else if let Some(mode) = mode {
                    drag.0 = Some(ColliderDrag { entity, mode, start });
                }
                break 'resolve;
            }
            if let (Some(d), Some(local), true) = (drag.0.as_ref(), cursor_local, mouse.pressed(MouseButton::Left)) {
                if d.entity == entity {
                    match d.mode {
                        ColliderDragMode::Vertex { index } => {
                            let at = shape_turn(&shape).inverse() * (local - shape.offset.truncate());
                            if shape.points.get(index).is_some_and(|p| *p != at) {
                                shape.points[index] = at;
                            }
                            cursor_icon = Some(SystemCursorIcon::Grabbing);
                        }
                        ColliderDragMode::Move { grab_local } => {
                            let new_center = local - grab_local;
                            if shape.offset.truncate() != new_center {
                                shape.offset.x = new_center.x;
                                shape.offset.y = new_center.y;
                            }
                            cursor_icon = Some(SystemCursorIcon::Move);
                        }
                        ColliderDragMode::Resize { .. } => {}
                    }
                    break 'resolve;
                }
            }
            if vs.hovered {
                let pts = polygon_local_points(&shape);
                let on_point = pts.iter().any(|p| {
                    to_panel(entity_pos + rot * *p).is_some_and(|pp| (pp - cursor_panel).length() <= HANDLE_HIT_RADIUS)
                });
                cursor_icon = if on_point {
                    Some(SystemCursorIcon::Grab)
                } else if cursor_local.is_some_and(|l| inside_polygon(l, &pts)) {
                    Some(SystemCursorIcon::Move)
                } else {
                    None
                };
            }
            break 'resolve;
        }

        // Hover: nearest handle within the grab radius, else the body.
        let mut hovered: Option<ResizeHandle> = None;
        if drag.0.is_none() {
            for (handle, local) in handle_local_positions(center_local, half) {
                let world = entity_pos + rot * local;
                let Some(panel) = world_to_panel(
                    world.extend(gt.translation().z),
                    vs,
                    camera,
                    cam_gt,
                ) else {
                    continue;
                };
                if (panel - cursor_panel).length() <= HANDLE_HIT_RADIUS {
                    hovered = Some(handle);
                    break;
                }
            }
        }
        let inside_body = cursor_local.is_some_and(|l| {
            (l - center_local).abs().cmple(half).all()
        });

        // Press starts a gesture (only over the viewport, like the picker).
        if let (true, true, Some(local)) =
            (mouse.just_pressed(MouseButton::Left), vs.hovered, cursor_local)
        {
            if let Some(handle) = hovered {
                drag.0 = Some(ColliderDrag {
                    entity,
                    mode: ColliderDragMode::Resize {
                        handle,
                        init_min: center_local - half,
                        init_max: center_local + half,
                    },
                    start: shape.clone(),
                });
            } else if inside_body {
                drag.0 = Some(ColliderDrag {
                    entity,
                    mode: ColliderDragMode::Move {
                        grab_local: local - center_local,
                    },
                    start: shape.clone(),
                });
            }
        }

        // Drag update.
        if let (Some(d), Some(local), true) =
            (drag.0.as_ref(), cursor_local, mouse.pressed(MouseButton::Left))
        {
            if d.entity == entity {
                match &d.mode {
                    ColliderDragMode::Move { grab_local } => {
                        let new_center = local - *grab_local;
                        if shape.offset.truncate() != new_center {
                            shape.offset.x = new_center.x;
                            shape.offset.y = new_center.y;
                        }
                    }
                    ColliderDragMode::Resize {
                        handle,
                        init_min,
                        init_max,
                    } => {
                        apply_resize(&mut shape, &d.start, *handle, local, *init_min, *init_max);
                    }
                    ColliderDragMode::Vertex { .. } => {}
                }
                cursor_icon = Some(match &d.mode {
                    ColliderDragMode::Move { .. } => SystemCursorIcon::Move,
                    ColliderDragMode::Resize { handle, .. } => handle.cursor(angle),
                    ColliderDragMode::Vertex { .. } => SystemCursorIcon::Grabbing,
                });
                break 'resolve;
            }
        }

        // Hover cursor (no drag in flight).
        if vs.hovered {
            cursor_icon = hovered
                .map(|h| h.cursor(angle))
                .or(inside_body.then_some(SystemCursorIcon::Move));
        }
    }

    if request.0 != cursor_icon {
        request.0 = cursor_icon;
    }
}

/// The eight handle positions in the ENTITY's local frame (shape centre +
/// half-extent corners/edges). N = local +Y, matching `ResizeHandle`.
pub fn handle_local_positions(center: Vec2, half: Vec2) -> [(ResizeHandle, Vec2); 8] {
    let at = |x: f32, y: f32| center + Vec2::new(x, y);
    [
        (ResizeHandle::NW, at(-half.x, half.y)),
        (ResizeHandle::N, at(0.0, half.y)),
        (ResizeHandle::NE, at(half.x, half.y)),
        (ResizeHandle::W, at(-half.x, 0.0)),
        (ResizeHandle::E, at(half.x, 0.0)),
        (ResizeHandle::SW, at(-half.x, -half.y)),
        (ResizeHandle::S, at(0.0, -half.y)),
        (ResizeHandle::SE, at(half.x, -half.y)),
    ]
}

/// Apply a handle drag to the shape, per shape type. Boxes resize like the
/// sprite frame (opposite edge anchored, box may flip); circles and capsules
/// resize about their centre — their handles set radius / height directly, so
/// the shape stays symmetric the way the physics shape actually is.
fn apply_resize(
    shape: &mut CollisionShapeData,
    start: &CollisionShapeData,
    handle: ResizeHandle,
    cursor_local: Vec2,
    init_min: Vec2,
    init_max: Vec2,
) {
    let center = start.offset.truncate();
    let d = cursor_local - center;
    match shape.shape_type {
        CollisionShapeType::Box | CollisionShapeType::Mesh => {
            let (new_center, size) = handle.resize(cursor_local, init_min, init_max);
            shape.offset.x = new_center.x;
            shape.offset.y = new_center.y;
            shape.half_extents.x = (size.x * 0.5).max(0.01);
            shape.half_extents.y = (size.y * 0.5).max(0.01);
        }
        CollisionShapeType::Sphere | CollisionShapeType::Cylinder => {
            shape.radius = d.length().max(0.5);
        }
        CollisionShapeType::Capsule => match handle {
            // Side handles size the radius; top/bottom size the cylinder part
            // (total half-height = half_height + radius, hence the subtraction).
            ResizeHandle::W | ResizeHandle::E => shape.radius = d.x.abs().max(0.5),
            ResizeHandle::N | ResizeHandle::S => {
                shape.half_height = (d.y.abs() - start.radius).max(0.0)
            }
            _ => shape.radius = d.length().max(0.5),
        },
        // Edited point by point (`polygon_press`), never by these handles.
        CollisionShapeType::Polygon => {}
    }
}
