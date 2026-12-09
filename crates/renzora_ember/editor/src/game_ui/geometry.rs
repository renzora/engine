//! Per-frame snapshot of each widget's **design-space** rect, used by the
//! selection overlay + interaction. Design space == the offscreen render's
//! pixels (reference resolution), which is what the editor authors in.
//!
//! A widget's design rect comes from its laid-out `ComputedNode.size` +
//! `UiGlobalTransform.translation` (the node *center*), divided back out by
//! `UiScale` (1.0 in editor builds). This matches exactly how the egui canvas
//! computed handle positions.

use bevy::prelude::*;
use bevy::ui::{ComputedNode, UiGlobalTransform, UiScale};

use renzora_ember::game_ui::UiWidget;

use crate::game_ui::NativeCanvasState;

#[derive(Clone)]
pub(crate) struct WidgetGeom {
    pub entity: Entity,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub rotation: f32,
    pub locked: bool,
    pub parent: Option<Entity>,
    /// Bevy's own back-to-front paint order for this node.
    ///
    /// The hit-test ranks on this rather than on tree depth. Depth answers
    /// "how nested is it", which is only the same as "what is in front" inside
    /// one tree — across two canvases a deeply nested node on the *back* canvas
    /// outranked a shallow one on the front, so hovering the panel highlighted a
    /// button hidden behind it. This is the order the renderer actually draws
    /// in, so it settles both cases with one number.
    pub stack: u32,
    /// Whether this node is laid out by its parent's flex flow, rather than
    /// pinned with `position: absolute`.
    ///
    /// This is what decides which kind of drag it gets. A node in flow is
    /// *reordered* among its siblings; a node already pinned is moved freely,
    /// which is also the escape hatch — write `position="absolute"` in the
    /// markup and you get the old free placement back.
    pub in_flow: bool,
    /// Main axis of this node's own children: `true` for a row, `false` for a
    /// column. Used to decide whether an insertion point is left/right of a
    /// child or above/below it.
    pub row: bool,
    /// Whether the node paints anything: a fill, a border, text or an image.
    ///
    /// Only these are hit by a click in the viewport. The UI is drawn over the
    /// scene, and an invisible layout box (a full-screen column holding a HUD's
    /// corners) would otherwise take every click meant for the scene behind
    /// it. Such a box is still selected from the hierarchy, and dragged once
    /// selected.
    pub drawn: bool,
}

/// A pending flow drop: which container would receive the node, and where in it.
#[derive(Clone, Copy)]
pub(crate) struct DropTarget {
    pub parent: Entity,
    /// The sibling the node lands in front of, or `None` to go last.
    ///
    /// An *entity* rather than an index on purpose. The index would have to be
    /// counted among the live children and then applied to the file's children,
    /// and those two lists are only incidentally the same — a tag that flattens
    /// into its host, or one that builds no entity at all, puts them out of step
    /// and the reorder lands in the wrong slot. Naming the sibling lets the
    /// writeback look up its own recorded position in the file and sidestep the
    /// correspondence entirely.
    pub before: Option<Entity>,
    /// The parent's design-space box, for the boundary the overlay draws.
    pub parent_box: (f32, f32, f32, f32),
    /// Insertion line in design space, as `(from, to)`.
    pub line: (Vec2, Vec2),
}

/// Every slot a drop could land in, for the overlay to show faintly.
///
/// Separate from [`DropTarget`] so that stays `Copy`. Without these only the
/// *active* slot is drawn, and a container whose children are bunched at one
/// end — a row with `justify_content: flex_end`, say — looks like it has a
/// single fixed drop point at that end rather than a slot before each child.
#[derive(Default)]
pub(crate) struct DropSlots(pub Vec<(Vec2, Vec2)>);

/// What a node paints, for [`WidgetGeom::drawn`].
///
/// A gradient fill and a `shape=` count as paint. Both leave the node without
/// a visible `BackgroundColor` (a shape moves its fill onto a child layer and
/// clears the colour), so with only the colour checked a gradient button or a
/// hexagon key could not be clicked anywhere but on its label.
///
/// A particle effect counts too: an element holding only an effect paints
/// nothing of its own, and could otherwise be grabbed only where other UI
/// happened to lie behind it.
type Paint<'a> = (
    Option<&'a BackgroundColor>,
    Option<&'a BorderColor>,
    Has<Text>,
    Has<ImageNode>,
    Option<&'a BackgroundGradient>,
    Has<renzora_ember::markup::shape::ShapeLayerOf>,
    Has<renzora_ember::game_ui::draw2d::UiParticles>,
);

fn paints(
    cn: &ComputedNode,
    (bg, border, text, image, gradient, shaped, particles): (
        Option<&BackgroundColor>,
        Option<&BorderColor>,
        bool,
        bool,
        Option<&BackgroundGradient>,
        bool,
        bool,
    ),
) -> bool {
    let has_border = cn.border.min_inset.max_element() > 0.0 || cn.border.max_inset.max_element() > 0.0;
    text
        || image
        || shaped
        || particles
        || gradient.is_some_and(|g| !g.0.is_empty())
        || bg.is_some_and(|b| b.0.alpha() > 0.0)
        || (has_border && border.is_some_and(|b| b.top.alpha() > 0.0 || b.left.alpha() > 0.0))
}

pub(crate) fn snapshot_widgets(
    mut state: ResMut<NativeCanvasState>,
    ui_scale: Option<Res<UiScale>>,
    widgets: Query<(
        Entity,
        &UiWidget,
        &ComputedNode,
        &UiGlobalTransform,
        &Node,
        &bevy::ui::ComputedStackIndex,
        Option<&ChildOf>,
        Paint,
    )>,
    canvases: Query<(), With<renzora_ember::game_ui::UiCanvas>>,
    canvas_rects: Query<
        (
            Entity,
            &ComputedNode,
            &UiGlobalTransform,
            &bevy::ui::ComputedUiRenderTargetInfo,
            Has<renzora_ember::game_ui::draw2d::InGameWindow>,
        ),
        With<renzora_ember::game_ui::UiCanvas>,
    >,
    parents: Query<&ChildOf>,
) {
    state.widgets.clear();
    state.canvas_boxes.clear();
    if state.active_canvas.is_none() {
        return;
    }
    let ui_scale = ui_scale.map(|s| s.0).unwrap_or(1.0).max(0.001);
    // Layout pixels per design pixel, per canvas. Design space is the
    // viewport's picture, so a canvas over it divides by `UiScale` alone. A
    // canvas in the game window is laid out at a detail that follows the 2D
    // view's zoom (so its text stays sharp), and design space there is the
    // game window's own pixels: it divides by its whole scale factor, or every
    // box grows with the zoom and a backdrop's box swallows the buttons on it.
    let divisor_of = |canvas: Option<Entity>| {
        canvas
            .and_then(|c| canvas_rects.get(c).ok())
            .filter(|(.., in_window)| *in_window)
            .map(|(_, _, _, info, _)| info.scale_factor())
            .unwrap_or(ui_scale)
            .max(0.001)
    };
    // A box in design space from a node's laid-out size and its global
    // transform. The size is scaled by the transform too: a canvas drawn over
    // the viewport is scaled to fit it, and `ComputedNode` holds the size
    // before that scale.
    let design_box = |cn: &ComputedNode, ugt: &UiGlobalTransform, scale: f32| {
        let (s, _, translation) = ugt.to_scale_angle_translation();
        let w = cn.size.x * s.x.abs() / scale;
        let h = cn.size.y * s.y.abs() / scale;
        (translation.x / scale - w * 0.5, translation.y / scale - h * 0.5, w, h)
    };
    for (entity, cn, ugt, ..) in &canvas_rects {
        let scale = divisor_of(Some(entity));
        state.canvas_boxes.push((entity, design_box(cn, ugt, scale)));
    }
    for (entity, widget, cn, ugt, node, stack, child_of, paint) in &widgets {
        // Every canvas, not just the active one.
        //
        // Scoping this to the active canvas made a second template render but
        // be untouchable: it covers the first, so clicks land on it, and it was
        // not in the snapshot to be hit — the click found nothing and the canvas
        // below could not be reached through it either. Collecting all of them
        // means a click lands on whatever is actually under the cursor, and
        // `sync_active_canvas` follows the resulting selection.
        //
        // The canvas root itself stays out. It gets tagged `UiWidget` like every
        // other node once its template builds, and a click on empty canvas would
        // otherwise grab the root — a drag then rewrote its `Node` to a
        // zero-size box parked off-screen, which renders as a canvas that is
        // simply blank. There is nothing to drag it *within*, so it is excluded
        // rather than merely locked.
        if canvases.contains(entity) {
            continue;
        }
        let Some(canvas) = canvas_of(&parents, &canvases, entity) else {
            continue;
        };
        // Angle comes from the *global* transform, not the node's own
        // `UiTransform`. Rotation is inherited, so a `<text>` inside a rotated
        // `<button>` has no local rotation of its own — reading the local one
        // gave every child an angle of zero and drew an axis-aligned selection
        // box over a rotated widget. Position already came from the global
        // transform, so the box was centred correctly and only the angle was
        // wrong, which is exactly what it looked like.
        let (_, angle, _) = ugt.to_scale_angle_translation();
        let (x, y, w, h) = design_box(cn, ugt, divisor_of(Some(canvas)));
        state.widgets.push(WidgetGeom {
            entity,
            x,
            y,
            width: w,
            height: h,
            rotation: angle,
            locked: widget.locked,
            parent: child_of.map(|c| c.parent()),
            stack: stack.get().unwrap_or(0),
            in_flow: node.position_type == PositionType::Relative,
            row: matches!(
                node.flex_direction,
                FlexDirection::Row | FlexDirection::RowReverse
            ),
            drawn: paints(cn, paint),
        });
    }
}

/// The `UiCanvas` an entity sits under, or `None` if it is not in one.
pub(crate) fn canvas_of(
    parents: &Query<&ChildOf>,
    canvases: &Query<(), With<renzora_ember::game_ui::UiCanvas>>,
    mut e: Entity,
) -> Option<Entity> {
    for _ in 0..256 {
        let parent = parents.get(e).ok()?.parent();
        if canvases.contains(parent) {
            return Some(parent);
        }
        e = parent;
    }
    None
}

/// Walk `ChildOf` upward from `e` looking for `ancestor`.
pub(crate) fn is_descendant_of(parents: &Query<&ChildOf>, mut e: Entity, ancestor: Entity) -> bool {
    for _ in 0..256 {
        if e == ancestor {
            return true;
        }
        match parents.get(e) {
            Ok(c) => e = c.parent(),
            Err(_) => return false,
        }
    }
    false
}

/// Track the widget under the cursor, for the hover name badge.
///
/// Separate from the interaction system's hit-test on purpose: that one runs
/// only on press and resolves "what does a press act on", which depends on the
/// current selection (pressing inside a selected node drags *it*, not the child
/// under the pointer). This is the plain question — what is the cursor over —
/// and the answer differs.
pub(crate) fn track_hover(
    mut state: ResMut<NativeCanvasState>,
    hit: Query<&renzora_ember::UiCursor, With<crate::game_ui::overlay::CanvasHitLayer>>,
) {
    let want = hit
        .iter()
        .next()
        .filter(|r| r.cursor_over)
        .and_then(|r| r.normalized)
        .map(|n| {
            Vec2::new(
                (n.x + 0.5) * state.canvas_width,
                (n.y + 0.5) * state.canvas_height,
            )
        })
        .and_then(|c| topmost_at(&state.widgets, c.x, c.y));
    if state.hovered != want {
        state.hovered = want;
    }
}

/// Work out where a flow drag would drop `dragged` if released at `cursor`.
///
/// The container is chosen from the deepest widget under the cursor that is not
/// the dragged node or inside it — dropping a node into itself is the one move
/// that cannot be expressed. A leaf (a `<text>`, an `<icon>`) is not a container,
/// so the search continues up to its parent; that is what makes dropping "onto"
/// a button mean "next to that button" rather than "inside its label".
///
/// The index comes from comparing the cursor against the midpoints of the
/// container's existing children along its main axis, which is the rule every
/// list reorder uses and the only one that feels right when the thing you are
/// dragging is still occupying one of the slots.
pub(crate) fn drop_target_at(
    widgets: &[WidgetGeom],
    parents: &Query<&ChildOf>,
    dragged: Entity,
    cursor: Vec2,
) -> Option<DropTarget> {
    drop_target_with_slots(widgets, parents, dragged, cursor).map(|(t, _)| t)
}

/// [`drop_target_at`], also returning every slot in the chosen container.
pub(crate) fn drop_target_with_slots(
    widgets: &[WidgetGeom],
    parents: &Query<&ChildOf>,
    dragged: Entity,
    cursor: Vec2,
) -> Option<(DropTarget, DropSlots)> {
    let contains = |g: &WidgetGeom| {
        cursor.x >= g.x && cursor.x <= g.x + g.width && cursor.y >= g.y && cursor.y <= g.y + g.height
    };
    // Deepest hit that is not the dragged subtree.
    let hit = widgets
        .iter()
        .enumerate()
        .filter(|(_, g)| {
            contains(g) && g.entity != dragged && !is_descendant_of(parents, g.entity, dragged)
        })
        .max_by_key(|(i, g)| (g.stack, *i))
        .map(|(_, g)| g)?;

    // A node with no children of its own cannot receive one, so aim at its
    // parent and treat the hit as the sibling we are landing beside.
    let has_children = widgets.iter().any(|g| g.parent == Some(hit.entity));
    let parent = if has_children {
        hit
    } else {
        let p = hit.parent?;
        widgets.iter().find(|g| g.entity == p)?
    };
    if parent.entity == dragged || is_descendant_of(parents, parent.entity, dragged) {
        return None;
    }

    // Siblings in layout order along the main axis. The dragged node stays in
    // the list: it still occupies a slot, and removing it here would make the
    // index refer to a different arrangement than the file has.
    let mut siblings: Vec<&WidgetGeom> = widgets
        .iter()
        .filter(|g| g.parent == Some(parent.entity))
        .collect();
    if parent.row {
        siblings.sort_by(|a, b| a.x.total_cmp(&b.x));
    } else {
        siblings.sort_by(|a, b| a.y.total_cmp(&b.y));
    }

    let mid = |g: &WidgetGeom| {
        if parent.row {
            g.x + g.width * 0.5
        } else {
            g.y + g.height * 0.5
        }
    };
    let along = if parent.row { cursor.x } else { cursor.y };
    let index = siblings.iter().take_while(|g| along > mid(g)).count();

    // The insertion line spans the container across the main axis, drawn at the
    // boundary the node would land on.
    let at = match siblings.get(index) {
        Some(next) => {
            if parent.row {
                next.x
            } else {
                next.y
            }
        }
        None => match siblings.last() {
            Some(last) => {
                if parent.row {
                    last.x + last.width
                } else {
                    last.y + last.height
                }
            }
            None => {
                if parent.row {
                    parent.x
                } else {
                    parent.y
                }
            }
        },
    };
    let line_at = |at: f32| {
        if parent.row {
            (
                Vec2::new(at, parent.y),
                Vec2::new(at, parent.y + parent.height),
            )
        } else {
            (
                Vec2::new(parent.x, at),
                Vec2::new(parent.x + parent.width, at),
            )
        }
    };

    // Every boundary between siblings, plus the two ends. Drawn faintly so the
    // container's available slots are visible at a glance instead of having to
    // be discovered by sweeping the cursor.
    let leading = |g: &WidgetGeom| if parent.row { g.x } else { g.y };
    let trailing = |g: &WidgetGeom| {
        if parent.row {
            g.x + g.width
        } else {
            g.y + g.height
        }
    };
    let mut slots: Vec<(Vec2, Vec2)> = siblings.iter().map(|g| line_at(leading(g))).collect();
    if let Some(last) = siblings.last() {
        slots.push(line_at(trailing(last)));
    }

    Some((
        DropTarget {
            parent: parent.entity,
            before: siblings.get(index).map(|g| g.entity),
            parent_box: (parent.x, parent.y, parent.width, parent.height),
            line: line_at(at),
        },
        DropSlots(slots),
    ))
}

/// The frontmost non-locked widget that paints something (see
/// [`WidgetGeom::drawn`]) and whose AABB contains the design-space point.
///
/// Ranked by [`ComputedStackIndex`](bevy::ui::ComputedStackIndex) — Bevy's own
/// back-to-front paint order — so the hit is whatever is visibly on top.
///
/// Two earlier answers were both wrong. Searching the list in reverse assumed
/// later entries paint on top, but the list comes out of a query ordered by
/// *archetype*, which is arbitrary. Ranking by tree depth fixed that within one
/// template and broke across two: a deeply nested node on the *back* canvas
/// outranked a shallow one in front, so hovering a panel highlighted a button
/// hidden behind it.
///
/// Paint order settles both, and it also gives the loader's promise for free —
/// a child draws after its parent, so clicking a `<text>` inside a `<panel>`
/// still lands on the text. Ties fall back to the later entry.
///
/// A box that paints nothing is hit only when the point is already on drawn
/// UI and the box is in front of it. A container like a heading block (two
/// lines of text in an invisible box) sits over a full-screen background
/// glow; between its lines the point is on the glow, and without this the
/// glow took the hover and the click meant for the block the cursor is
/// plainly inside. Over nothing drawn the point still belongs to the scene.
pub(crate) fn topmost_at(widgets: &[WidgetGeom], px: f32, py: f32) -> Option<Entity> {
    let under = |g: &WidgetGeom| !g.locked && px >= g.x && px <= g.x + g.width && py >= g.y && py <= g.y + g.height;
    let rank = |(i, g): &(usize, &WidgetGeom)| (g.stack, *i);
    let drawn = widgets.iter().enumerate().filter(|(_, g)| g.drawn && under(g)).max_by_key(rank)?;
    let front = widgets
        .iter()
        .enumerate()
        .filter(|(_, g)| !g.drawn && under(g) && g.stack > drawn.1.stack)
        .max_by_key(rank);
    Some(front.unwrap_or(drawn).1.entity)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geom(entity: u32, rect: (f32, f32, f32, f32), stack: u32, drawn: bool) -> WidgetGeom {
        WidgetGeom {
            entity: Entity::from_raw_u32(entity).unwrap(),
            x: rect.0,
            y: rect.1,
            width: rect.2,
            height: rect.3,
            rotation: 0.0,
            locked: false,
            parent: None,
            stack,
            in_flow: false,
            row: true,
            drawn,
        }
    }

    #[test]
    fn an_invisible_box_in_front_of_drawn_ui_takes_the_point_between_its_children() {
        let glow = geom(1, (0.0, 0.0, 1000.0, 1000.0), 1, true);
        let block = geom(2, (100.0, 100.0, 400.0, 200.0), 2, false);
        let line = geom(3, (150.0, 120.0, 300.0, 40.0), 3, true);
        let ws = [glow, block, line];
        // On a line of text: the text.
        assert_eq!(topmost_at(&ws, 200.0, 130.0), Some(ws[2].entity));
        // Inside the block, between its lines: the block, not the glow behind.
        assert_eq!(topmost_at(&ws, 200.0, 250.0), Some(ws[1].entity));
        // Outside the block: the glow.
        assert_eq!(topmost_at(&ws, 700.0, 700.0), Some(ws[0].entity));
    }

    #[test]
    fn over_nothing_drawn_the_point_is_the_scenes() {
        let wrapper = geom(1, (0.0, 0.0, 1000.0, 1000.0), 1, false);
        assert_eq!(topmost_at(&[wrapper], 500.0, 500.0), None);
    }
}
