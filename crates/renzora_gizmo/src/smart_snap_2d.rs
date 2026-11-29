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

use bevy::prelude::*;

use renzora_editor_framework::HideInHierarchy;
use renzora_scene_api::PaintedTile;
use renzora_viewport_api::{Guides2d, ViewportSettings, ViewportState};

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
) {
    if !matches!(drag.mode, DragMode::Move { .. }) || !mouse.pressed(MouseButton::Left) || drag.move_set.is_empty() {
        return;
    }
    let Some(settings) = settings else { return };
    let use_guides = settings.show_guides_2d && guides.as_ref().is_some_and(|g| !g.vertical.is_empty() || !g.horizontal.is_empty());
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
    let world_of = |e: Entity, local: Vec3| -> Vec3 {
        match parents.get(e).ok().and_then(|c| parent_gts.get(c.parent()).ok()) {
            Some(pgt) => pgt.transform_point(local),
            None => local,
        }
    };
    let mut moving: Option<Bounds> = None;
    for (e, _) in &drag.move_set {
        let Ok(tr) = transforms.get(*e) else { continue };
        let center = world_of(*e, tr.translation).truncate();
        let half = sizes
            .get(*e)
            .ok()
            .and_then(|s| sprite_size_from_query(s, &images))
            .map_or(Vec2::ZERO, |s| s * tr.scale.truncate().abs() * 0.5);
        let bx = Bounds { min: center - half, max: center + half };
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
            let Some(size) = sprite_size_from_query(sprite, &images) else { continue };
            let c = gt.translation().truncate();
            let half = size * gt.scale().truncate().abs() * 0.5;
            let ob = Bounds { min: c - half, max: c + half };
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
    let offset = Vec2::new(snap_x.map_or(0.0, |s| s.0), snap_y.map_or(0.0, |s| s.0));
    if offset == Vec2::ZERO && snap_x.is_none() && snap_y.is_none() {
        return;
    }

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
    let moved = Bounds { min: moving.min + offset, max: moving.max + offset };
    if let Some((_, x, from)) = snap_x {
        let (lo, hi) = from.map_or((moved.min.y - 40.0 * per_px, moved.max.y + 40.0 * per_px), |o| {
            (moved.min.y.min(o.min.y), moved.max.y.max(o.max.y))
        });
        gizmos.line_2d(Vec2::new(x, lo), Vec2::new(x, hi), LINE);
    }
    if let Some((_, y, from)) = snap_y {
        let (lo, hi) = from.map_or((moved.min.x - 40.0 * per_px, moved.max.x + 40.0 * per_px), |o| {
            (moved.min.x.min(o.min.x), moved.max.x.max(o.max.x))
        });
        gizmos.line_2d(Vec2::new(lo, y), Vec2::new(hi, y), LINE);
    }
}
