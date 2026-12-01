//! Smart snap for 2D moves: while sprites are dragged, the moving group's left,
//! centre and right line up with guides and with other objects' left, centre
//! and right when within a few screen pixels, and the same for top, middle and
//! bottom. A line marks what it lined up with.
//!
//! Runs after `drag_move_2d_system`, which places the group from the cursor
//! every frame, and nudges it from there; so letting go of the snap is just
//! moving the cursor further. The undo step the drag records on release sees
//! the snapped positions, since they are what was last written.
//!
//! Guides always snap while they are shown; other objects only with
//! `ViewportSettings::smart_snap_2d`. Painted tiles are not snap targets:
//! every tile edge is a grid line, which the grid snap already covers, and
//! thousands of them would make everything stick to the floor.
//!
//! While the 2D grid is isometric the two snap axes are the grid's diagonals
//! instead of screen x and y. Lining up a rug's left with a sofa's left on
//! screen puts them nowhere in particular on an isometric floor; lining up
//! their edges along the diamond's axes sets them side by side the way the
//! room is laid out. Each object's extent is measured from its traced picture
//! (an isometric prop's silhouette corners are its footprint's corners), so
//! two props line up by what they draw, not by their images' empty margins.
//! Guides stay screen-aligned and are not used then.

use bevy::prelude::*;

use renzora_editor_framework::HideInHierarchy;
use renzora_scene_api::PaintedTile;
use renzora_viewport_api::outline::SpriteOutlines;
use renzora_viewport_api::{Guides2d, ViewportSettings, ViewportState};

/// The two axes objects line up along, as a change of basis from world space.
#[derive(Clone, Copy)]
enum Axes {
    /// Screen x and y.
    Square,
    /// The isometric grid's diagonals, `u = (1, 1/2)` and `v = (-1, 1/2)`
    /// (a 2:1 diamond): a world point is `a * u + b * v`.
    Isometric,
}

impl Axes {
    fn to_snap(self, p: Vec2) -> Vec2 {
        match self {
            Axes::Square => p,
            Axes::Isometric => Vec2::new(p.x * 0.5 + p.y, p.y - p.x * 0.5),
        }
    }
    fn to_world(self, s: Vec2) -> Vec2 {
        match self {
            Axes::Square => s,
            Axes::Isometric => Vec2::new(s.x - s.y, (s.x + s.y) * 0.5),
        }
    }
}

/// An object's corners in world space: its traced picture's outline points
/// when there is one, else its box. Rotation and scale come from `gt`.
fn object_points(
    sprite: &Sprite,
    images: &Assets<Image>,
    outlines: Option<&SpriteOutlines>,
    gt: &GlobalTransform,
) -> Option<Vec<Vec2>> {
    let size = sprite_size_from_query(sprite, images)?;
    let flip = Vec2::new(if sprite.flip_x { -1.0 } else { 1.0 }, if sprite.flip_y { -1.0 } else { 1.0 });
    let local: Vec<Vec2> = match outlines.and_then(|o| o.traced(sprite, images)) {
        Some(t) => t.loops.iter().flatten().map(|p| *p * flip * size).collect(),
        None => {
            let h = size * 0.5;
            vec![Vec2::new(-h.x, -h.y), Vec2::new(h.x, -h.y), Vec2::new(h.x, h.y), Vec2::new(-h.x, h.y)]
        }
    };
    Some(local.into_iter().map(|p| gt.transform_point(p.extend(0.0)).truncate()).collect())
}

use crate::picker_2d::{sprite_size_from_query, Drag2dState, DragMode};

/// Screen pixels within which an edge snaps.
const SNAP_PX: f32 = 6.0;

const LINE: Color = Color::srgb(1.0, 0.35, 0.75);

/// One object's box in world units.
#[derive(Clone, Copy)]
struct Bounds {
    min: Vec2,
    max: Vec2,
}

impl Bounds {
    fn xs(&self) -> [f32; 3] {
        [self.min.x, (self.min.x + self.max.x) * 0.5, self.max.x]
    }
    fn ys(&self) -> [f32; 3] {
        [self.min.y, (self.min.y + self.max.y) * 0.5, self.max.y]
    }
}

/// Every sprite that can be lined up with: not editor chrome, not a tile.
type SnapTargets<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static Sprite, &'static GlobalTransform),
    (Without<HideInHierarchy>, Without<PaintedTile>),
>;

/// A candidate line to snap to on one axis, with the box it came from (none
/// for a guide), for drawing the alignment line.
type Target = (f32, Option<Bounds>);

#[allow(clippy::too_many_arguments)]
pub fn smart_snap_2d(
    mouse: Res<ButtonInput<MouseButton>>,
    drag: Res<Drag2dState>,
    settings: Option<Res<ViewportSettings>>,
    guides: Option<Res<Guides2d>>,
    viewport: Option<Res<ViewportState>>,
    images: Res<Assets<Image>>,
    cameras: Query<(&Camera, &GlobalTransform), With<renzora_scene_api::EditorCamera2d>>,
    others: SnapTargets,
    sizes: Query<&Sprite>,
    parents: Query<&ChildOf>,
    parent_gts: Query<&GlobalTransform>,
    mut transforms: Query<&mut Transform>,
    mut gizmos: Gizmos,
    outlines: Option<Res<SpriteOutlines>>,
    keys: Res<ButtonInput<KeyCode>>,
) {
    // A keyboard grab (`G`) moves with no button held.
    let moving = mouse.pressed(MouseButton::Left) || drag.modal;
    if !matches!(drag.mode, DragMode::Move { .. }) || !moving || drag.move_set.is_empty() {
        return;
    }
    // A move held to one axis (`X`, `Y` or `Shift`, see `MoveAxis`) stays on
    // its line; lining up with a neighbour would pull it off.
    // A press that has not become a drag yet moves nothing, so there is
    // nothing to line up (and snapping it would move a clicked object).
    if drag.press_win.is_some() {
        return;
    }
    if drag.axis_lock.is_some() || keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight) {
        return;
    }
    let Some(settings) = settings else { return };
    let axes = if settings.grid_shape_2d == renzora_scene_api::grid::GridShape::Isometric {
        Axes::Isometric
    } else {
        Axes::Square
    };
    let use_guides = matches!(axes, Axes::Square)
        && settings.show_guides_2d
        && guides.as_ref().is_some_and(|g| !g.vertical.is_empty() || !g.horizontal.is_empty());
    if !settings.smart_snap_2d && !use_guides {
        return;
    }

    // World units per screen pixel, from the camera and panel.
    let (Some(vs), Ok((camera, cam_gt))) = (viewport, cameras.single()) else { return };
    let image = vs.current_size.as_vec2();
    if image.x <= 0.0 || vs.screen_size.x <= 0.0 {
        return;
    }
    let (Ok(a), Ok(b)) = (
        camera.viewport_to_world_2d(cam_gt, Vec2::ZERO),
        camera.viewport_to_world_2d(cam_gt, Vec2::X * image.x),
    ) else {
        return;
    };
    let per_px = (b.x - a.x).abs() / vs.screen_size.x;
    let threshold = SNAP_PX * per_px;

    // Where each moving entity is now, in world space. Its `Transform` was just
    // written by the drag; its parent's `GlobalTransform` is current, since the
    // parent is not moving.
    let global_of = |e: Entity, tr: &Transform| -> GlobalTransform {
        match parents.get(e).ok().and_then(|c| parent_gts.get(c.parent()).ok()) {
            Some(pgt) => pgt.mul_transform(*tr),
            None => GlobalTransform::from(*tr),
        }
    };
    // An object's box in snap space (see `Axes`), from its corner points.
    let snap_bounds = |points: &[Vec2]| -> Option<Bounds> {
        let mut it = points.iter().map(|p| axes.to_snap(*p));
        let first = it.next()?;
        Some(it.fold(Bounds { min: first, max: first }, |b, p| Bounds { min: b.min.min(p), max: b.max.max(p) }))
    };
    let mut moving: Option<Bounds> = None;
    for (e, _) in &drag.move_set {
        let Ok(tr) = transforms.get(*e) else { continue };
        let gt = global_of(*e, tr);
        let points = sizes
            .get(*e)
            .ok()
            .and_then(|s| object_points(s, &images, outlines.as_deref(), &gt))
            .unwrap_or_else(|| vec![gt.translation().truncate()]);
        let Some(bx) = snap_bounds(&points) else { continue };
        moving = Some(match moving {
            Some(m) => Bounds { min: m.min.min(bx.min), max: m.max.max(bx.max) },
            None => bx,
        });
    }
    let Some(moving) = moving else { return };

    let mut xs: Vec<Target> = Vec::new();
    let mut ys: Vec<Target> = Vec::new();
    if use_guides {
        if let Some(g) = guides.as_ref() {
            xs.extend(g.vertical.iter().map(|&x| (x, None)));
            ys.extend(g.horizontal.iter().map(|&y| (y, None)));
        }
    }
    if settings.smart_snap_2d {
        // Only objects near the moving one: far ones cannot be within the
        // threshold on both an axis and in view, and skipping them keeps a big
        // scene cheap.
        let reach = Bounds { min: moving.min - Vec2::splat(400.0 * per_px), max: moving.max + Vec2::splat(400.0 * per_px) };
        for (e, sprite, gt) in &others {
            if drag.move_set.iter().any(|(m, _)| *m == e) {
                continue;
            }
            let Some(points) = object_points(sprite, &images, outlines.as_deref(), gt) else { continue };
            let Some(ob) = snap_bounds(&points) else { continue };
            if ob.max.x < reach.min.x || ob.min.x > reach.max.x || ob.max.y < reach.min.y || ob.min.y > reach.max.y {
                continue;
            }
            xs.extend(ob.xs().map(|x| (x, Some(ob))));
            ys.extend(ob.ys().map(|y| (y, Some(ob))));
        }
    }

    let best = |mine: [f32; 3], targets: &[Target]| -> Option<(f32, f32, Option<Bounds>)> {
        let mut found: Option<(f32, f32, Option<Bounds>)> = None;
        for m in mine {
            for &(t, from) in targets {
                let d = t - m;
                if d.abs() <= threshold && found.is_none_or(|(bd, _, _)| d.abs() < bd.abs()) {
                    found = Some((d, t, from));
                }
            }
        }
        found
    };
    let snap_x = best(moving.xs(), &xs);
    let snap_y = best(moving.ys(), &ys);
    let snap_offset = Vec2::new(snap_x.map_or(0.0, |s| s.0), snap_y.map_or(0.0, |s| s.0));
    if snap_x.is_none() && snap_y.is_none() {
        return;
    }
    // Back to world space: the change of basis is linear, so an offset maps
    // like a point.
    let offset = axes.to_world(snap_offset);

    for (e, _) in &drag.move_set {
        // The offset is in world space; a child moves by it in its parent's.
        let local = match parents.get(*e).ok().and_then(|c| parent_gts.get(c.parent()).ok()) {
            Some(pgt) => pgt.affine().inverse().transform_vector3(offset.extend(0.0)),
            None => offset.extend(0.0),
        };
        if let Ok(mut tr) = transforms.get_mut(*e) {
            tr.translation += local;
        }
    }

    // Alignment lines, spanning the moving box and what it lined up with (or
    // a stretch of the guide).
    // In snap space, then mapped to world, so on an isometric grid the lines
    // run along the diamond's axes.
    let moved = Bounds { min: moving.min + snap_offset, max: moving.max + snap_offset };
    let line = |gizmos: &mut Gizmos, a: Vec2, b: Vec2| gizmos.line_2d(axes.to_world(a), axes.to_world(b), LINE);
    if let Some((_, x, from)) = snap_x {
        let (lo, hi) = from.map_or((moved.min.y - 40.0 * per_px, moved.max.y + 40.0 * per_px), |o| {
            (moved.min.y.min(o.min.y), moved.max.y.max(o.max.y))
        });
        line(&mut gizmos, Vec2::new(x, lo), Vec2::new(x, hi));
    }
    if let Some((_, y, from)) = snap_y {
        let (lo, hi) = from.map_or((moved.min.x - 40.0 * per_px, moved.max.x + 40.0 * per_px), |o| {
            (moved.min.x.min(o.min.x), moved.max.x.max(o.max.x))
        });
        line(&mut gizmos, Vec2::new(lo, y), Vec2::new(hi, y));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Isometric snap space round-trips, and a step along the grid's x axis
    /// (`u`) moves only the first snap coordinate.
    #[test]
    fn isometric_axes_follow_the_diamond() {
        let p = Vec2::new(37.0, -12.5);
        assert!((Axes::Isometric.to_world(Axes::Isometric.to_snap(p)) - p).length() < 1e-4);
        let along_u = Axes::Isometric.to_snap(Vec2::new(64.0, 32.0));
        assert!(along_u.y.abs() < 1e-4 && along_u.x > 0.0);
    }
}
