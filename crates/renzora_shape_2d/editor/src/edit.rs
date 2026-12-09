//! A selected shape's handles in the 2D view.
//!
//! A free polygon shows a dot on every point and a smaller one halfway along
//! every edge. Drag a point to move it; drag an edge's dot to pull a new point
//! out of that edge; `Alt` and click a point to remove it (down to three). The
//! halfway dot, rather than a click anywhere on an edge, is what adds a point,
//! so grabbing a shape near its edge to move it never adds one by accident.
//!
//! Curves work the way a vector drawing program's paths do (see
//! `renzora_shape_2d::curve`). Clicking a point selects it, and the selected
//! point shows its handles along with the handles of the two edges it joins:
//!
//! - drag a handle to bend the curve; the handle opposite stays in line, so
//!   the curve passes through smoothly. Hold `Alt` to move the one handle on
//!   its own and put a kink in the curve (the point becomes a Corner);
//! - drag a point with `Alt` to pull a fresh pair of handles out of it, which
//!   is how a sharp corner is turned into a curve in one stroke;
//! - double-click a point to switch it between sharp and an automatic curve
//!   that needs no handles at all.
//!
//! The selected point's position and type are also on the Shape 2D card (see
//! [`ShapePointSelection`]).
//!
//! All of that is the Edit tool. The viewport toolbar (`toolbar.rs`) adds
//! three more for when a modifier key or a tiny dot is too fiddly, see
//! [`ShapeTool`]: Add Point (click anywhere on the outline), Curve (`Alt`
//! held for you) and Delete Point (click a point).
//!
//! A rectangle, ellipse or regular polygon gets eight handles round its size
//! instead, which resize it about its centre the way a circle collider's
//! handles do, so it stays where it was placed.
//!
//! A game UI element's outline is edited the same way. It has no `Transform`,
//! so its owner gives it a [`ShapeFrame`] saying where its points are, and as
//! it is drawn by a camera of its own (over the 2D view's), its handles are
//! drawn by that camera too ([`OwnerGizmos`]). Being sized by its layout, it
//! gets no size handles, and its points show only while Edit Points is on
//! (`ShapePointsEditing`): selecting something else, `Esc` or `Enter` ends it.
//!
//! Moves land on the grid while snap is on, or while `Shift` is held. Each drag
//! is one undo step. The body of the shape is left to the 2D picker, so a
//! press inside it selects and moves the shape as it does a sprite: these
//! handles claim only a press that lands on one of them, through
//! `OverlayHover2d`.

use bevy::prelude::*;
use bevy::window::{PrimaryWindow, SystemCursorIcon};

use renzora_editor_api::EditorSelection;
use renzora_project_api::{InputFocusState, PlayModeState};
use renzora_scene_api::EditorCamera2d;
use renzora_shape_2d::{PointMode, Shape2d, Shape2dKind, ShapeFrame, ShapeOutlineOnly, ShapePointsEditing};
use renzora_viewport_api::{OverlayHover2d, ViewportSettings, ViewportState, ViewportView};

/// This overlay's name in `OverlayHover2d`.
const OWNER: &str = "shape_points";
/// Close enough to a handle, in screen pixels, for a press to grab it.
const GRAB_PX: f32 = 7.0;
/// Close enough to the outline, in screen pixels, for the Add Point tool to
/// show where a point would go and add it there. Wider than a handle's reach,
/// since a line is much harder to land on than a dot is to see.
const OUTLINE_PX: f32 = 16.0;
const POINT_PX: f32 = 4.0;
const MIDPOINT_PX: f32 = 2.5;
const HANDLE_PX: f32 = 3.0;
/// How far, in screen pixels, an `Alt` press on a point has to travel before it
/// pulls handles instead of removing the point on release, and how far any
/// press on a point has to travel before the point moves at all: a click that
/// only picks or adds a point leaves it exactly where it was, even with snap
/// on.
const PULL_PX: f32 = 3.0;
const POINT: Color = Color::srgb(1.0, 0.85, 0.55);
const HANDLE: Color = Color::srgb(0.55, 0.8, 1.0);
const HOT: Color = Color::WHITE;
/// Two presses on one point within this long are a double-click.
const DOUBLE_CLICK_SECS: f64 = 0.4;

/// The point picked on the selected shape, whose handles show in the view and
/// whose position and type the Shape 2D card shows. Cleared when another
/// entity is selected or the point no longer exists.
#[derive(Resource, Default, Clone, Copy, PartialEq, Debug)]
pub struct ShapePointSelection {
    pub entity: Option<Entity>,
    pub point: Option<usize>,
}

impl ShapePointSelection {
    /// The selected point of `entity`, if it has one.
    pub fn point_of(&self, entity: Entity) -> Option<usize> {
        self.point.filter(|_| self.entity == Some(entity))
    }
}

/// Which point tool is in hand, picked from the viewport toolbar (see
/// `toolbar.rs`). Each of the others is a way of doing with a plain click what
/// [`ShapeTool::Edit`] does with `Alt` or a halfway dot, so the toolbar is the
/// place to find them, not a second set of rules to learn.
#[derive(Resource, Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum ShapeTool {
    /// Drag points and handles; the halfway dots add points.
    #[default]
    Edit,
    /// Click anywhere on the outline to put a point there.
    Add,
    /// Click a point to curve or sharpen it, drag a point to pull handles out
    /// of it, drag a handle to bend one side only: `Alt` held for you.
    Curve,
    /// Click a point to remove it.
    Delete,
}

/// What a press grabbed.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Grab {
    /// A free polygon's point, by index into `Shape2d::points`.
    Point(usize),
    /// The dot halfway along the edge from point `i` to the next.
    Midpoint(usize),
    /// One of a point's curve handles: its out handle, or its in handle.
    Handle { point: usize, out: bool },
    /// An `Alt` press on a point: pulls handles out of it once it moves, and
    /// removes the point if it is let go where it was.
    Pull(usize),
    /// A size handle, by which side of the shape it is on: each component -1,
    /// 0 or 1 (a corner moves both, an edge one).
    Size(Vec2),
    /// With [`ShapeTool::Add`], the place on the outline under the cursor: the
    /// edge from point `edge`, `t` of the way along.
    Outline { edge: usize, t: f32 },
}

/// A drag in flight, and the shape as it was when it began, which is the undo
/// step's "before" on release.
struct Drag {
    entity: Entity,
    grab: Grab,
    before: Shape2d,
    /// For [`Grab::Pull`] and [`Grab::Point`]: whether it has moved far enough
    /// to be pulling or moving.
    pulled: bool,
    /// Where the press landed, in the shape's frame.
    start: Vec2,
}

/// Handles of a shape drawn by some camera other than the 2D view's (see
/// `ShapeFrame::drawn_on`), drawn with that camera on its render layers.
#[derive(Default, Reflect, GizmoConfigGroup)]
struct OwnerGizmos;

pub(crate) fn register(app: &mut App) {
    app.init_resource::<OverlayHover2d>()
        .init_resource::<ShapePointSelection>()
        .init_resource::<ShapeTool>()
        .init_gizmo_group::<OwnerGizmos>()
        .add_systems(
            Update,
            (owner_gizmo_layers, shape_handles)
                .chain()
                .after(renzora_viewport_api::Camera2dControlSystems)
                .run_if(in_state(renzora_project_api::SplashState::Editor)),
        );
}

/// Put [`OwnerGizmos`] on the layers of the camera drawing the selected
/// shape's owner. Apart from `shape_handles`, since drawing gizmos reads the
/// config this writes.
fn owner_gizmo_layers(
    selection: Option<Res<EditorSelection>>,
    frames: Query<&ShapeFrame>,
    mut store: ResMut<GizmoConfigStore>,
) {
    let layers = selection
        .and_then(|s| s.get())
        .and_then(|e| frames.get(e).ok())
        .and_then(|f| f.drawn_on.as_ref().map(|(layers, _)| layers.clone()));
    let Some(layers) = layers else { return };
    let (config, _) = store.config_mut::<OwnerGizmos>();
    if config.render_layers != layers {
        config.render_layers = layers;
    }
}

/// The handles a press can grab on `shape`, in the order it tests them, each
/// with where it sits and (for a curve handle) the point it hangs off.
///
/// The selected point's curve handles come first, then the points, then the
/// halfway dots: a handle drawn over a point stays reachable, and a short
/// edge's dot never hides a point.
///
/// The Delete tool grabs points only. The Add tool has no halfway dots, since
/// the whole outline adds a point then.
fn grabs(shape: &Shape2d, outline_only: bool, selected: Option<usize>, tool: ShapeTool) -> Vec<(Grab, Vec2, Option<Vec2>)> {
    // An outline-only shape is as large as its owner makes it (a UI element's
    // box), so it has no size of its own to drag; the owner's own handles
    // resize it.
    if shape.kind != Shape2dKind::Polygon && outline_only {
        return Vec::new();
    }
    if shape.kind != Shape2dKind::Polygon {
        let half = shape.size * 0.5;
        return [-1.0, 0.0, 1.0]
            .into_iter()
            .flat_map(|x| [-1.0, 0.0, 1.0].map(|y| Vec2::new(x, y)))
            .filter(|side| *side != Vec2::ZERO)
            .map(|side| (Grab::Size(side), side * half, None))
            .collect();
    }
    let p = &shape.points;
    let n = p.len();
    let mut out = Vec::new();
    if tool == ShapeTool::Delete {
        out.extend(p.iter().enumerate().map(|(i, at)| (Grab::Point(i), *at, None)));
        return out;
    }
    if let Some(s) = selected.filter(|s| *s < n && n >= 3) {
        // The selected point's own handles, and the handles of its neighbours
        // that shape the two edges it joins.
        let prev = (s + n - 1) % n;
        let next = (s + 1) % n;
        for (point, which_out) in [(s, false), (s, true), (prev, true), (next, false)] {
            if let Some((h_in, h_out)) = shape.handles(point) {
                let at = p[point] + if which_out { h_out } else { h_in };
                out.push((Grab::Handle { point, out: which_out }, at, Some(p[point])));
            }
        }
    }
    out.extend(p.iter().enumerate().map(|(i, at)| (Grab::Point(i), *at, None)));
    // On the curve, where the point it adds will land.
    if tool != ShapeTool::Add {
        out.extend((0..n).map(|i| (Grab::Midpoint(i), shape.edge_midpoint(i), None)));
    }
    out
}

/// Apply a drag of `grab` to the cursor at `local` (the shape's frame, on the
/// grid when snapping). `raw` is the cursor off the grid, which is what says
/// whether the pointer has really moved.
fn drag_to(shape: &mut Shape2d, drag: &mut Drag, local: Vec2, raw: Vec2, alt: bool, pull_dist: f32) {
    if !drag.pulled && raw.distance(drag.start) > pull_dist {
        drag.pulled = true;
    }
    match drag.grab {
        // An outline press became a point when it began, and drags as one.
        Grab::Outline { .. } => {}
        Grab::Point(i) | Grab::Midpoint(i) => {
            // A halfway dot became a point when the drag began (see the press).
            if let (true, Some(p)) = (drag.pulled, shape.points.get_mut(i)) {
                *p = local;
            }
        }
        Grab::Handle { point, out } => {
            if let Some(p) = shape.points.get(point).copied() {
                shape.set_handle(point, out, local - p, alt);
            }
        }
        Grab::Pull(i) => {
            if let (true, Some(p)) = (drag.pulled, shape.points.get(i).copied()) {
                shape.pull_handles(i, local - p);
            }
        }
        Grab::Size(side) => {
            // About the centre: the dragged side goes to the cursor and the
            // opposite one mirrors it.
            if side.x != 0.0 {
                shape.size.x = (local.x.abs() * 2.0).max(1.0);
            }
            if side.y != 0.0 {
                shape.size.y = (local.y.abs() * 2.0).max(1.0);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn shape_handles(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    settings: Option<Res<ViewportSettings>>,
    (play, focus, collider_edit, time): (
        Option<Res<PlayModeState>>,
        Option<Res<InputFocusState>>,
        Option<Res<renzora_physics::ColliderEditMode>>,
        Res<Time<Real>>,
    ),
    selection: Option<Res<EditorSelection>>,
    viewport: Option<Res<ViewportState>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    editor_cams: Query<(&Camera, &Transform), With<EditorCamera2d>>,
    mut shapes: Query<(&mut Shape2d, Option<&GlobalTransform>, Option<&ShapeFrame>, Has<ShapeOutlineOnly>)>,
    (mut hover, mut picked, tool, editing): (
        ResMut<OverlayHover2d>,
        ResMut<ShapePointSelection>,
        Res<ShapeTool>,
        Query<Entity, With<ShapePointsEditing>>,
    ),
    // The last press on a point, `(shape, point, seconds)`, for a double-click.
    mut last_press: Local<Option<(Entity, usize, f64)>>,
    mut drag: Local<Option<Drag>>,
    (mut gizmos, mut owner_gizmos): (Gizmos, Gizmos<OwnerGizmos>),
    mut commands: Commands,
) {
    let tool = *tool;
    let alt = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);
    // The Curve tool is `Alt` held down for you.
    let alt = alt || tool == ShapeTool::Curve;

    // Finish a drag first, so its undo step is recorded even if the shape was
    // deselected or the view changed mid-drag.
    if drag.is_some() && !mouse.pressed(MouseButton::Left) {
        if let Some(d) = drag.take() {
            if let Ok((mut shape, ..)) = shapes.get_mut(d.entity) {
                let (entity, before) = (d.entity, d.before);
                let label = match d.grab {
                    // A Curve-tool click that never moved: switch the point
                    // between sharp and an automatic curve, as a double-click
                    // does with the Edit tool.
                    Grab::Pull(i) if !d.pulled && tool == ShapeTool::Curve => {
                        let sharp = shape.curve(i).mode == PointMode::Sharp;
                        shape.set_mode(i, if sharp { PointMode::Auto } else { PointMode::Sharp });
                        Some(if sharp { "Smooth shape point" } else { "Sharpen shape point" })
                    }
                    // An `Alt` click that never moved: remove the point.
                    Grab::Pull(i) if !d.pulled => {
                        if shape.points.len() > 3 {
                            shape.remove_point(i);
                            if picked.point_of(entity).is_some() {
                                picked.point = None;
                            }
                            Some("Remove shape point")
                        } else {
                            None
                        }
                    }
                    Grab::Handle { .. } | Grab::Pull(_) => Some("Shape curve"),
                    // A halfway dot's drag starts by adding the point.
                    _ if shape.points.len() > before.points.len() => Some("Add shape point"),
                    _ => Some("Shape points"),
                };
                if let Some(label) = label.filter(|_| *shape != before) {
                    commands.queue(move |w: &mut World| {
                        renzora_undo::record_component_change(w, entity, Some(before), label, None);
                    });
                }
            }
        }
    }

    let showing = settings.as_ref().is_some_and(|s| s.viewport_view == ViewportView::Two)
        && !play.is_some_and(|p| p.is_in_play_mode())
        && !collider_edit.is_some_and(|c| c.active);
    let single = selection.as_ref().is_some_and(|s| s.get_all().len() == 1);
    // A shape with somewhere to be: its own transform, or a frame its owner
    // gives it (see `ShapeFrame`).
    let placed = |e: Entity| shapes.get(e).is_ok_and(|(_, gt, frame, _)| gt.is_some() || frame.is_some());
    let target = selection.as_ref().and_then(|s| s.get()).filter(|e| single && placed(*e));
    // The picked point belongs to the selected shape only.
    if picked.entity.is_some() && picked.entity != target {
        *picked = ShapePointSelection::default();
    }
    // Editing an outline's points ends when it is no longer the one selected
    // shape in a 2D view that shows handles, or on `Esc` or `Enter`. The
    // marker's removal is the owner's cue that the editing is over.
    let typing = focus.is_some_and(|f| f.ui_wants_keyboard);
    let done_key = !typing && keys.any_just_pressed([KeyCode::Escape, KeyCode::Enter, KeyCode::NumpadEnter]);
    for e in &editing {
        if !showing || Some(e) != target || done_key {
            commands.entity(e).try_remove::<ShapePointsEditing>();
        }
    }
    let (true, Some(entity)) = (showing, target) else {
        set(&mut hover, None);
        return;
    };

    // The cursor in world space, and how many world units one screen pixel is,
    // for grab distances and dot sizes that stay the same at any zoom.
    let pointer = (|| {
        let vs = viewport.as_deref()?;
        let (cam, cam_tf) = editor_cams.single().ok()?;
        let gt = GlobalTransform::from(*cam_tf);
        let image = vs.current_size.as_vec2();
        if vs.screen_size.x <= 0.0 || image.x <= 0.0 {
            return None;
        }
        let a = cam.viewport_to_world_2d(&gt, Vec2::ZERO).ok()?;
        let b = cam.viewport_to_world_2d(&gt, Vec2::X * image.x).ok()?;
        let world_per_px = (b.x - a.x).abs() / vs.screen_size.x;
        let cursor = windows.single().ok()?.cursor_position();
        let world = cursor.and_then(|c| cam.viewport_to_world_2d(&gt, (c - vs.screen_position) * image / vs.screen_size).ok());
        Some((world, world_per_px, vs.hovered))
    })();
    let Some((cursor_world, world_per_px, over_view)) = pointer else {
        let hot = drag.as_ref().map(|d| d.grab);
        set(&mut hover, hot.map(|_| SystemCursorIcon::Move));
        return;
    };
    let Ok((mut shape, own, frame, outline_only)) = shapes.get_mut(entity) else { return };
    // An outline's points show only while they are being edited: its owner
    // moves and resizes it as a box, and points over the box's handles would
    // be in the way (see `ShapePointsEditing`). A drag already under way still
    // follows the cursor to its release.
    if outline_only && !editing.contains(entity) && drag.as_ref().is_none_or(|d| d.entity != entity) {
        picked.point = None;
        set(&mut hover, None);
        return;
    }
    let Some(gt) = frame.map(|f| f.to_world).or(own.copied()) else { return };
    let gt = &gt;
    let drawn_on = frame.and_then(|f| f.drawn_on.clone());
    if picked.point_of(entity).is_some_and(|p| p >= shape.points.len() || shape.kind != Shape2dKind::Polygon) {
        picked.point = None;
    }
    let to_world = |local: Vec2| gt.transform_point(local.extend(0.0)).truncate();
    let to_local = |world: Vec2| gt.affine().inverse().transform_point3(world.extend(gt.translation().z)).truncate();
    // A screen distance in the shape's own units, which differ from world
    // units when the entity is scaled.
    let local_len = |px: f32| (to_local(Vec2::X * px * world_per_px) - to_local(Vec2::ZERO)).length();

    // The cursor where a drag puts things: on the grid while snap is on or
    // Shift is held.
    let snapped = cursor_world.map(|w| {
        let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
        let step = settings.as_ref().and_then(|s| {
            if s.snap.translate_enabled && s.snap.translate_snap > 0.0 {
                Some(s.snap.translate_snap)
            } else if shift {
                Some(s.grid_size_2d.max(1.0))
            } else {
                None
            }
        });
        step.map_or(w, |step| (w / step).round() * step)
    });

    let mut hot: Option<Grab> = None;
    // With a point tool other than Edit in hand, the shape's body is held
    // too, so a press that misses the outline or a point does nothing rather
    // than reaching the 2D picker, which would drag the whole shape away.
    let mut hold_body = false;
    if let (Some(d), Some(at), Some(raw)) = (drag.as_mut(), snapped, cursor_world) {
        if d.entity == entity {
            let pull_dist = local_len(PULL_PX);
            drag_to(&mut shape, d, to_local(at), to_local(raw), alt, pull_dist);
            hot = Some(d.grab);
        }
    } else if let (Some(world), true) = (cursor_world, over_view) {
        let grab = GRAB_PX * world_per_px;
        hot = grabs(&shape, outline_only, picked.point_of(entity), tool)
            .into_iter()
            .find(|(_, local, _)| to_world(*local).distance(world) <= grab)
            .map(|(g, _, _)| g);
        // The Add tool: anywhere along the outline, once no point or handle
        // is nearer.
        if hot.is_none() && tool == ShapeTool::Add && shape.kind == Shape2dKind::Polygon {
            let reach = OUTLINE_PX * world_per_px;
            hot = shape
                .nearest_on_outline(to_local(world))
                .filter(|(_, _, at)| to_world(*at).distance(world) <= reach)
                .map(|(edge, t, _)| Grab::Outline { edge, t });
        }
        hold_body = hot.is_none()
            && tool != ShapeTool::Edit
            && shape.kind == Shape2dKind::Polygon
            && renzora_shape_2d::outline::contains(&shape.outline(), to_local(world));
        let pressed = mouse.just_pressed(MouseButton::Left) && !typing;
        if pressed && hot.is_none() && !hold_body {
            // A press off every handle (on the body, or off the shape) puts the
            // point down, as clicking away from a path does in a drawing tool.
            if picked.point_of(entity).is_some() {
                picked.point = None;
            }
        }
        if let (Some(g), true) = (hot, pressed) {
            let before = shape.clone();
            let start = to_local(world);
            let now = time.elapsed_secs_f64();
            // The second press of a double-click on the same point, which
            // switches it between sharp and an automatic curve. The first
            // press started a drag that moved nothing, so it left no undo step.
            let double = matches!(g, Grab::Point(i) if !alt && tool == ShapeTool::Edit
                && last_press.is_some_and(|(e, p, t)| e == entity && p == i && now - t <= DOUBLE_CLICK_SECS));
            *last_press = match g {
                Grab::Point(i) if !double && !alt => Some((entity, i, now)),
                _ => None,
            };
            let begin = |grab: Grab| Some(Drag { entity, grab, before: before.clone(), pulled: false, start });
            match g {
                Grab::Point(i) if double => {
                    let mode = if shape.curve(i).mode == PointMode::Sharp { PointMode::Auto } else { PointMode::Sharp };
                    shape.set_mode(i, mode);
                    let label = if mode == PointMode::Sharp { "Sharpen shape point" } else { "Smooth shape point" };
                    let before = before.clone();
                    commands.queue(move |w: &mut World| {
                        renzora_undo::record_component_change(w, entity, Some(before), label, None);
                    });
                }
                Grab::Point(i) if tool == ShapeTool::Delete => {
                    // Down to a triangle, the fewest a shape can have.
                    if shape.points.len() > 3 {
                        shape.remove_point(i);
                        if picked.point_of(entity).is_some() {
                            picked.point = None;
                        }
                        let before = before.clone();
                        commands.queue(move |w: &mut World| {
                            renzora_undo::record_component_change(w, entity, Some(before), "Remove shape point", None);
                        });
                    }
                }
                Grab::Point(i) => {
                    *picked = ShapePointSelection { entity: Some(entity), point: Some(i) };
                    *drag = begin(if alt { Grab::Pull(i) } else { Grab::Point(i) });
                }
                Grab::Outline { edge, t } => {
                    let new = shape.split_edge_at(edge, t);
                    *picked = ShapePointSelection { entity: Some(entity), point: Some(new) };
                    *drag = begin(Grab::Point(new));
                }
                Grab::Midpoint(i) if !alt => {
                    let new = shape.split_edge(i);
                    *picked = ShapePointSelection { entity: Some(entity), point: Some(new) };
                    *drag = begin(Grab::Point(new));
                }
                Grab::Midpoint(_) => hot = None,
                g => *drag = begin(g),
            }
        }
    }
    let selected = picked.point_of(entity);

    let icon = hot.map(|g| {
        // The way the handle points out of the shape, on screen. A point is
        // pushed out from the middle of the shape, so its cursor shows that.
        let out = match g {
            Grab::Size(side) => side,
            // Curving or removing a point does not move it, so it gets the
            // plain hand instead of a resize arrow.
            Grab::Point(_) if tool != ShapeTool::Edit && drag.is_none() => return SystemCursorIcon::Pointer,
            Grab::Point(i) => {
                let mid = shape.bounds().map_or(Vec2::ZERO, |(lo, hi)| (lo + hi) * 0.5);
                shape.points.get(i).map_or(Vec2::X, |p| *p - mid)
            }
            // A halfway dot pulls a new point out of its edge, so it gets the
            // same outward arrow a point does. It had the "copy" cursor, which
            // Windows draws as the plain arrow, so nothing changed over it.
            Grab::Midpoint(i) => {
                let mid = shape.bounds().map_or(Vec2::ZERO, |(lo, hi)| (lo + hi) * 0.5);
                shape.edge_midpoint(i) - mid
            }
            // Anywhere on the outline with the Add tool: a crosshair, which
            // every platform draws, for "a point goes exactly here".
            Grab::Outline { .. } => return SystemCursorIcon::Crosshair,
            Grab::Handle { .. } | Grab::Pull(_) => return SystemCursorIcon::Move,
        };
        resize_cursor(gt.affine().transform_vector3(out.extend(0.0)).truncate())
    });
    let held = hold_body.then_some(SystemCursorIcon::Default);
    set(&mut hover, if drag.is_some() { icon.or(Some(SystemCursorIcon::Move)) } else { icon.or(held) });

    // Drawn after any change above, so the handles never trail the shape.
    let list = grabs(&shape, outline_only, selected, tool);
    match drawn_on {
        // With the camera that draws the shape's owner, in its world (see
        // `ShapeFrame::drawn_on`).
        Some((_, s)) => {
            draw_handles(&mut owner_gizmos, &shape, list, hot, selected, |l| to_world(l) * s, world_per_px * s);
        }
        None => draw_handles(&mut gizmos, &shape, list, hot, selected, to_world, world_per_px),
    }
}

/// Draw a shape's handles. `to_view` takes a point of the shape to where the
/// gizmos' camera shows it, and `px` is one screen pixel there.
///
/// The outline itself is the selection chrome's (`renzora_viewport`'s 2D
/// overlay traces a shape's `PickOutline2d`), so only the dots are here. A
/// sharp point is a square, an automatic one a circle, a Smooth one a circle
/// in a circle and a Corner a diamond, so a point's type reads at a glance.
/// The selected point is white.
fn draw_handles<C: GizmoConfigGroup>(
    gizmos: &mut Gizmos<C>,
    shape: &Shape2d,
    list: Vec<(Grab, Vec2, Option<Vec2>)>,
    hot: Option<Grab>,
    selected: Option<usize>,
    to_view: impl Fn(Vec2) -> Vec2,
    px: f32,
) {
    // Where the Add tool would put a point: a dot on the outline under the
    // cursor.
    if let Some(Grab::Outline { edge, t }) = hot {
        if let Some(c) = shape.edge_curve(edge) {
            let at = to_view(renzora_shape_2d::curve::bezier(&c, t));
            gizmos.circle_2d(Isometry2d::from_translation(at), POINT_PX * px, HOT);
        } else if let (Some(a), Some(b)) = (shape.points.get(edge), shape.points.get((edge + 1) % shape.points.len().max(1))) {
            let at = to_view(a.lerp(*b, t));
            gizmos.circle_2d(Isometry2d::from_translation(at), POINT_PX * px, HOT);
        }
    }
    for (g, local, anchor) in list {
        let at = to_view(local);
        let lit = hot == Some(g)
            || matches!((g, hot), (Grab::Point(i), Some(Grab::Pull(j))) if i == j)
            || matches!(g, Grab::Point(i) if selected == Some(i));
        let color = if lit { HOT } else { POINT };
        let iso = Isometry2d::from_translation(at);
        match g {
            Grab::Handle { .. } => {
                if let Some(anchor) = anchor {
                    gizmos.line_2d(to_view(anchor), at, HANDLE);
                }
                gizmos.circle_2d(iso, HANDLE_PX * px, if hot == Some(g) { HOT } else { HANDLE });
            }
            Grab::Midpoint(_) => {
                gizmos.circle_2d(iso, MIDPOINT_PX * px, color);
            }
            Grab::Point(i) => {
                let r = POINT_PX * px;
                match shape.curve(i).mode {
                    PointMode::Sharp => {
                        gizmos.rect_2d(iso, Vec2::splat(r * 2.0), color);
                    }
                    PointMode::Auto => {
                        gizmos.circle_2d(iso, r, color);
                    }
                    PointMode::Smooth => {
                        gizmos.circle_2d(iso, r, color);
                        gizmos.circle_2d(iso, r * 0.45, color);
                    }
                    PointMode::Corner => {
                        let diamond = Isometry2d::new(at, Rot2::degrees(45.0));
                        gizmos.rect_2d(diamond, Vec2::splat(r * 1.7), color);
                    }
                }
            }
            Grab::Size(_) | Grab::Pull(_) | Grab::Outline { .. } => {
                gizmos.circle_2d(iso, POINT_PX * px, color);
            }
        }
    }
}

/// The two-way resize cursor nearest a world direction (y up). A point dead in
/// the middle of the shape has no direction, and gets the four-way one.
fn resize_cursor(dir: Vec2) -> SystemCursorIcon {
    if dir.length_squared() < 1e-6 {
        return SystemCursorIcon::Move;
    }
    // Folded onto 0..180 degrees: a line has no front and back.
    let deg = dir.y.atan2(dir.x).to_degrees().rem_euclid(180.0);
    match deg {
        d if !(22.5..157.5).contains(&d) => SystemCursorIcon::EwResize,
        d if d < 67.5 => SystemCursorIcon::NeswResize,
        d if d < 112.5 => SystemCursorIcon::NsResize,
        _ => SystemCursorIcon::NwseResize,
    }
}

/// Claim the pointer with `cursor`, or let it go with `None`. Compared first so
/// an unchanged frame does not mark the resource changed.
fn set(hover: &mut ResMut<OverlayHover2d>, cursor: Option<SystemCursorIcon>) {
    let hot = cursor.is_some();
    if hover.has(OWNER) != hot {
        hover.set(OWNER, hot);
    }
    if hover.cursor_of(OWNER) != cursor {
        hover.set_cursor(OWNER, cursor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use renzora_shape_2d::PointCurve;

    fn triangle() -> Shape2d {
        Shape2d::polygon(vec![Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(0.0, 10.0)])
    }

    #[test]
    fn a_polygon_has_a_point_and_a_halfway_dot_per_edge() {
        let h = grabs(&triangle(), false, None, ShapeTool::Edit);
        assert_eq!(h.len(), 6);
        assert_eq!((h[3].0, h[3].1), (Grab::Midpoint(0), Vec2::new(5.0, 0.0)));
    }

    #[test]
    fn a_selected_curved_point_shows_its_handles_first() {
        let mut s = triangle();
        s.set_mode(0, PointMode::Smooth);
        let h = grabs(&s, false, Some(0),ShapeTool::Edit);
        assert!(matches!(h[0].0, Grab::Handle { point: 0, out: false }));
        assert!(matches!(h[1].0, Grab::Handle { point: 0, out: true }));
        // Its sharp neighbours have no handles to show.
        assert_eq!(h.len(), 2 + 6);
    }

    #[test]
    fn an_alt_drag_pulls_handles_and_an_alt_click_does_not() {
        let mut s = triangle();
        let mut d = Drag { entity: Entity::PLACEHOLDER, grab: Grab::Pull(0), before: s.clone(), pulled: false, start: Vec2::ZERO };
        drag_to(&mut s, &mut d, Vec2::new(1.0, 0.0), Vec2::new(1.0, 0.0), false, 3.0);
        assert!(!d.pulled && s.curve(0) == PointCurve::default());
        drag_to(&mut s, &mut d, Vec2::new(5.0, 0.0), Vec2::new(5.0, 0.0), false, 3.0);
        assert!(d.pulled);
        assert_eq!(s.handles(0), Some((Vec2::new(-5.0, 0.0), Vec2::new(5.0, 0.0))));
    }

    #[test]
    fn a_click_on_a_point_leaves_it_where_it_was_even_when_snapping() {
        let mut s = triangle();
        let mut d = Drag { entity: Entity::PLACEHOLDER, grab: Grab::Point(1), before: s.clone(), pulled: false, start: Vec2::new(10.0, 0.0) };
        // The cursor has barely moved, but snapping put it on a grid line.
        drag_to(&mut s, &mut d, Vec2::new(16.0, 0.0), Vec2::new(10.5, 0.0), false, 3.0);
        assert_eq!(s.points[1], Vec2::new(10.0, 0.0));
        // A real drag moves it, onto the grid.
        drag_to(&mut s, &mut d, Vec2::new(16.0, 0.0), Vec2::new(15.0, 0.0), false, 3.0);
        assert_eq!(s.points[1], Vec2::new(16.0, 0.0));
    }

    #[test]
    fn the_delete_tool_grabs_points_only_and_the_add_tool_has_no_halfway_dots() {
        let mut s = triangle();
        s.set_mode(0, PointMode::Smooth);
        let delete = grabs(&s, false, Some(0),ShapeTool::Delete);
        assert!(delete.len() == 3 && delete.iter().all(|g| matches!(g.0, Grab::Point(_))));
        let add = grabs(&s, false, Some(0),ShapeTool::Add);
        assert!(!add.iter().any(|g| matches!(g.0, Grab::Midpoint(_))));
        assert!(add.iter().any(|g| matches!(g.0, Grab::Handle { .. })));
    }

    #[test]
    fn a_handle_gets_the_resize_cursor_it_points_along() {
        assert_eq!(resize_cursor(Vec2::new(1.0, 0.1)), SystemCursorIcon::EwResize);
        assert_eq!(resize_cursor(Vec2::new(-1.0, 0.0)), SystemCursorIcon::EwResize);
        assert_eq!(resize_cursor(Vec2::new(0.0, -1.0)), SystemCursorIcon::NsResize);
        // Up and right in the world is up and right on screen.
        assert_eq!(resize_cursor(Vec2::new(1.0, 1.0)), SystemCursorIcon::NeswResize);
        assert_eq!(resize_cursor(Vec2::new(-1.0, 1.0)), SystemCursorIcon::NwseResize);
        assert_eq!(resize_cursor(Vec2::ZERO), SystemCursorIcon::Move);
    }

    #[test]
    fn size_handles_resize_about_the_centre() {
        let mut s = Shape2d { size: Vec2::new(10.0, 10.0), ..default() };
        assert_eq!(grabs(&s, false, None, ShapeTool::Edit).len(), 8);
        let mut d = Drag { entity: Entity::PLACEHOLDER, grab: Grab::Size(Vec2::new(1.0, 0.0)), before: s.clone(), pulled: false, start: Vec2::ZERO };
        drag_to(&mut s, &mut d, Vec2::new(-30.0, 99.0), Vec2::new(-30.0, 99.0), false, 3.0);
        assert_eq!(s.size, Vec2::new(60.0, 10.0));
    }

    /// A UI element's shape is sized by its box: no size handles of its own,
    /// but its points are still there to drag once it is a polygon.
    #[test]
    fn an_outline_only_shape_has_points_but_no_size_handles() {
        let s = Shape2d { size: Vec2::new(10.0, 10.0), ..default() };
        assert!(grabs(&s, true, None, ShapeTool::Edit).is_empty());
        assert!(!grabs(&triangle(), true, None, ShapeTool::Edit).is_empty());
    }
}
