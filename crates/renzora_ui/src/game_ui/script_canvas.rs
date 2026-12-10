//! Script draw canvas: the render half of the `on_draw(g)` API.
//!
//! A `<canvas>` element (`<canvas width="300px" height="300px"></canvas>`)
//! becomes a [`ScriptCanvas`] drawing surface. Each frame:
//!
//! 1. [`publish_canvas_surfaces`] tells `renzora_scripting` the surface's px size
//!    (via [`renzora_scripting_api::ScriptDrawSurfaces`]), so the script's `on_draw(g)` gets the
//!    right `g.width`/`g.height`.
//! 2. The script's `on_draw` fills [`renzora_scripting_api::ScriptDrawBuffer`] with `DrawCmd`s.
//! 3. [`render_script_canvas`] reconciles that list into a pool of child boxes
//!    under the canvas node, reused in place (no per-frame spawn/despawn churn)
//!    and ordered by draw index via `ZIndex`, so a needle drawn after its dial
//!    sits on top.
//!
//! Each child is an ordinary UI box painted in its background colour, given
//! the outline it draws as a [`Shape2d`] the way markup's `shape="..."` gives
//! one (see `game_ui::element_shape`): an ellipse for a circle, an arc for an
//! arc, its three corners for a triangle. A rectangle is the plain box, and a
//! line is a thin box turned to the line's angle. So script drawing is drawn by
//! the same 2D shape renderer as every other piece of UI, with no shapes of its
//! own.
//!
//! Coordinates are the canvas's local px (top-left origin, y-down).

use bevy::prelude::*;
use bevy::ui::{ComputedNode, UiTransform};

use renzora_scripting_api::DrawCmd;
use renzora_ui_api::shape::{Shape2d, Shape2dKind};

/// A `<canvas>` surface a script draws into via `on_draw(g)`.
#[derive(Component)]
pub struct ScriptCanvas {
    /// Where the search for the drawing script starts: the markup binding
    /// host. For a live template that is the canvas holding it; for a scene
    /// element it is the `<canvas>` element itself.
    pub owner: Entity,
    /// The entity whose `on_draw` feeds this surface: the nearest of `owner`
    /// and its ancestors with a script, found each frame by
    /// [`publish_canvas_surfaces`]. A scene element is its own host, so
    /// without the walk the script on the UI Canvas above it was never asked
    /// to draw. Bindings resolve up the tree the same way.
    drawer: Entity,
    // Per-kind child-entity pools, reused across frames. Per kind, so a slot
    // keeps the components it had last frame and only their values change.
    arcs: Vec<Entity>,
    lines: Vec<Entity>,
    circles: Vec<Entity>,
    rects: Vec<Entity>,
    tris: Vec<Entity>,
    texts: Vec<Entity>,
}

impl ScriptCanvas {
    pub fn new(owner: Entity) -> Self {
        Self {
            owner,
            drawer: owner,
            arcs: Vec::new(),
            lines: Vec::new(),
            circles: Vec::new(),
            rects: Vec::new(),
            tris: Vec::new(),
            texts: Vec::new(),
        }
    }
}

pub(crate) fn register(app: &mut App) {
    // Both gated on a script canvas existing, which most scenes have none of.
    // The publisher also runs while its list still holds anything, since it
    // clears and rebuilds it: the frame after the last canvas goes, it empties.
    //
    // Ordered around the scripting sets so one frame's picture is complete
    // when it is shown: the sizes go out before any script runs, and the
    // canvas is filled after `DebugDraw`, the last set any language paints
    // in (Lua in `ScriptExecution`, Rust in `DebugDraw`). Unordered, the
    // renderer could land between the two and show a Rust script's canvas
    // blank every frame.
    app.add_systems(
        Update,
        publish_canvas_surfaces
            .before(renzora_scripting::ScriptingSet::PreScript)
            .run_if(
                |canvases: Query<(), With<ScriptCanvas>>,
                 surfaces: Res<renzora_scripting_api::ScriptDrawSurfaces>| {
                    !canvases.is_empty() || !surfaces.per_entity.is_empty()
                },
            ),
    );
    // Every box written here is copied to 2D in `PostUpdate`, so all of a
    // frame's shapes are drawn together: a fast needle and its fill cannot
    // land on different frames and visibly separate.
    app.add_systems(
        Update,
        render_script_canvas
            .run_if(any_with_component::<ScriptCanvas>)
            .after(renzora_scripting::ScriptingSet::DebugDraw),
    );
}

/// Publish each canvas's size so scripts' `on_draw` is sized correctly. Cleared +
/// rebuilt each frame; scripting reads it (a frame's lag on a resize is harmless).
fn publish_canvas_surfaces(
    mut canvases: Query<(&mut ScriptCanvas, &ComputedNode)>,
    scripted: Query<&renzora_scripting_api::component::ScriptComponent>,
    parents: Query<&ChildOf>,
    mut surfaces: ResMut<renzora_scripting_api::ScriptDrawSurfaces>,
) {
    surfaces.per_entity.clear();
    for (mut canvas, cn) in &mut canvases {
        let drawer = std::iter::once(canvas.owner)
            .chain(parents.iter_ancestors(canvas.owner))
            // A script actually attached, not just the component: a UI element
            // carries an empty `ScriptComponent` of its own, which stopped the
            // walk at the `<canvas>` itself.
            .find(|e| scripted.get(*e).is_ok_and(|sc| sc.scripts.iter().any(|s| s.enabled)))
            .unwrap_or(canvas.owner);
        if canvas.drawer != drawer {
            canvas.drawer = drawer;
        }
        surfaces.per_entity.insert(drawer, cn.size);
    }
}

fn col(c: [f32; 4]) -> Color {
    Color::srgba(c[0], c[1], c[2], c[3])
}

/// An absolutely-positioned child node covering `(left, top, w, h)` in the
/// canvas's local space: the box a shape fills.
fn abs_node(left: f32, top: f32, w: f32, h: f32) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: Val::Px(left),
        top: Val::Px(top),
        width: Val::Px(w.max(0.0)),
        height: Val::Px(h.max(0.0)),
        ..default()
    }
}

/// The outline of an arc of radius `r` from `start` to `end` degrees (0 to the
/// right, turning down the screen), `thickness` px thick: a band of the
/// circle, or a pie slice when it is as thick as the radius.
fn arc_outline(r: f32, start: f32, end: f32, thickness: f32) -> Shape2d {
    // `g.arc` counts from the right, turning clockwise on screen; an `Arc`
    // counts from the top, turning clockwise.
    let sweep = if end < start { end + 360.0 - start } else { end - start };
    Shape2d {
        kind: Shape2dKind::Arc,
        size: Vec2::splat(2.0 * r),
        arc_start: start + 90.0,
        arc_sweep: sweep,
        arc_inner: 1.0 - (thickness / r.max(0.001)).clamp(0.01, 1.0),
        ..default()
    }
}

/// The outline of a triangle inside its box, `min` being the box's top-left
/// corner and `size` its size, all in the canvas's px. A free polygon's points
/// are about the box's centre with y up, at a box of the shape's `size`.
fn triangle_outline(corners: [Vec2; 3], min: Vec2, size: Vec2) -> Shape2d {
    let centre = min + size * 0.5;
    let points = corners.iter().map(|c| Vec2::new(c.x - centre.x, centre.y - c.y)).collect();
    Shape2d { size, ..Shape2d::polygon(points) }
}

/// Reconcile each canvas's draw list into its pooled child boxes.
fn render_script_canvas(
    mut commands: Commands,
    draws: Res<renzora_scripting_api::ScriptDrawBuffer>,
    mut canvases: Query<(Entity, &mut ScriptCanvas)>,
    mut outlines: Query<&mut Shape2d>,
) {
    let empty: Vec<DrawCmd> = Vec::new();
    for (canvas_entity, mut canvas) in &mut canvases {
        let cmds = draws.per_entity.get(&canvas.drawer).unwrap_or(&empty);
        let (mut ai, mut li, mut ci, mut ri, mut tri_i, mut ti) =
            (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);

        for (z, cmd) in cmds.iter().enumerate() {
            let z = ZIndex(z as i32);
            match cmd {
                DrawCmd::Arc { cx, cy, r, start, end, color, thickness } => {
                    let e = slot(&mut commands, &mut canvas.arcs, ai, canvas_entity);
                    commands.entity(e).try_insert((
                        abs_node(cx - r, cy - r, 2.0 * r, 2.0 * r),
                        z,
                        BackgroundColor(col(*color)),
                    ));
                    set_outline(&mut commands, &mut outlines, e, arc_outline(*r, *start, *end, *thickness));
                    ai += 1;
                }
                DrawCmd::Circle { cx, cy, r, color } => {
                    let e = slot(&mut commands, &mut canvas.circles, ci, canvas_entity);
                    commands.entity(e).try_insert((
                        abs_node(cx - r, cy - r, 2.0 * r, 2.0 * r),
                        z,
                        BackgroundColor(col(*color)),
                    ));
                    let circle = Shape2d { kind: Shape2dKind::Ellipse, size: Vec2::splat(2.0 * r), ..default() };
                    set_outline(&mut commands, &mut outlines, e, circle);
                    ci += 1;
                }
                DrawCmd::Rect { x, y, w, h, color } => {
                    let e = slot(&mut commands, &mut canvas.rects, ri, canvas_entity);
                    commands.entity(e).try_insert((abs_node(*x, *y, *w, *h), z, BackgroundColor(col(*color))));
                    ri += 1;
                }
                DrawCmd::Triangle { x1, y1, x2, y2, x3, y3, color } => {
                    let corners = [Vec2::new(*x1, *y1), Vec2::new(*x2, *y2), Vec2::new(*x3, *y3)];
                    let min = corners[0].min(corners[1]).min(corners[2]);
                    let max = corners[0].max(corners[1]).max(corners[2]);
                    let size = (max - min).max(Vec2::splat(1.0));
                    let e = slot(&mut commands, &mut canvas.tris, tri_i, canvas_entity);
                    commands.entity(e).try_insert((
                        abs_node(min.x, min.y, size.x, size.y),
                        z,
                        BackgroundColor(col(*color)),
                    ));
                    set_outline(&mut commands, &mut outlines, e, triangle_outline(corners, min, size));
                    tri_i += 1;
                }
                DrawCmd::Line { x1, y1, x2, y2, color, thickness } => {
                    // A box as long as the line and as tall as it is thick,
                    // centred on its middle and turned to its angle.
                    let (a, b) = (Vec2::new(*x1, *y1), Vec2::new(*x2, *y2));
                    let mid = (a + b) * 0.5;
                    let length = a.distance(b);
                    let angle = (b.y - a.y).atan2(b.x - a.x);
                    let e = slot(&mut commands, &mut canvas.lines, li, canvas_entity);
                    commands.entity(e).try_insert((
                        abs_node(mid.x - length * 0.5, mid.y - thickness * 0.5, length, *thickness),
                        UiTransform { rotation: Rot2::radians(angle), ..default() },
                        z,
                        BackgroundColor(col(*color)),
                    ));
                    li += 1;
                }
                DrawCmd::Text { x, y, text, size, color } => {
                    let e = slot(&mut commands, &mut canvas.texts, ti, canvas_entity);
                    commands.entity(e).try_insert((
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Px(*x),
                            top: Val::Px(*y),
                            ..default()
                        },
                        z,
                        Text::new(text.clone()),
                        TextFont { font_size: bevy::text::FontSize::Px(*size), ..default() },
                        TextColor(col(*color)),
                    ));
                    ti += 1;
                }
            }
        }

        // Hide pool entries the frame didn't use (Display::None keeps them cheap
        // and reusable instead of despawning + respawning next frame).
        hide_from(&mut commands, &canvas.arcs, ai);
        hide_from(&mut commands, &canvas.circles, ci);
        hide_from(&mut commands, &canvas.rects, ri);
        hide_from(&mut commands, &canvas.tris, tri_i);
        hide_from(&mut commands, &canvas.lines, li);
        hide_from(&mut commands, &canvas.texts, ti);
    }
}

/// Give a box its outline: changed in place when it already has one, so a
/// shape a script moves every frame is an edit, not a fresh insert. Inserting
/// a `Shape2d` runs the observers that make it an element's outline (which
/// take back the `Transform` it requires), and doing that every frame would
/// move the box between archetypes every frame.
fn set_outline(commands: &mut Commands, outlines: &mut Query<&mut Shape2d>, entity: Entity, outline: Shape2d) {
    match outlines.get_mut(entity) {
        Ok(mut current) => {
            if *current != outline {
                *current = outline;
            }
        }
        Err(_) => {
            commands.entity(entity).try_insert(outline);
        }
    }
}

/// Get pool slot `index`, spawning a fresh child under `parent` if the pool is
/// exhausted. Children are hidden from the scene hierarchy.
fn slot(commands: &mut Commands, pool: &mut Vec<Entity>, index: usize, parent: Entity) -> Entity {
    if let Some(&e) = pool.get(index) {
        return e;
    }
    let e = commands.spawn((renzora_scene_api::HideInHierarchy, ChildOf(parent))).id();
    pool.push(e);
    e
}

/// Hide every pool entry from `used` onward this frame.
fn hide_from(commands: &mut Commands, pool: &[Entity], used: usize) {
    for &e in pool.iter().skip(used) {
        commands.entity(e).try_insert(Node { display: Display::None, ..default() });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;

    /// A scene `<canvas>` element is its own binding host; the script that
    /// draws on it sits on the UI Canvas above, and is the one asked to draw.
    /// The element's own empty `ScriptComponent`, which every UI element
    /// has, does not count as a script.
    #[test]
    fn a_canvas_is_drawn_by_the_nearest_scripted_ancestor() {
        use renzora_scripting_api::component::ScriptComponent;
        let mut world = World::new();
        world.init_resource::<renzora_scripting_api::ScriptDrawSurfaces>();
        let ui_canvas = world.spawn(ScriptComponent::from_file("scripts/hud.rs".into())).id();
        let group = world.spawn(ChildOf(ui_canvas)).id();
        let element = world.spawn((ChildOf(group), ScriptComponent::default())).id();
        world.entity_mut(element).insert((ScriptCanvas::new(element), ComputedNode::default()));
        world.run_system_once(publish_canvas_surfaces).unwrap();
        let surfaces = world.resource::<renzora_scripting_api::ScriptDrawSurfaces>();
        assert!(surfaces.per_entity.contains_key(&ui_canvas));
        assert!(!surfaces.per_entity.contains_key(&element));
        assert_eq!(world.get::<ScriptCanvas>(element).unwrap().drawer, ui_canvas);
    }

    #[test]
    fn an_arc_from_the_right_round_to_the_bottom_is_a_quarter_from_three_oclock() {
        let s = arc_outline(50.0, 0.0, 90.0, 10.0);
        assert_eq!(s.kind, Shape2dKind::Arc);
        assert_eq!(s.arc_start, 90.0);
        assert_eq!(s.arc_sweep, 90.0);
        assert!((s.arc_inner - 0.8).abs() < 1e-5);
        // Every point is on the lower right, y up.
        assert!(s.outline().iter().all(|p| p.x >= -1e-3 && p.y <= 1e-3));
        // An end before the start goes the long way round.
        assert_eq!(arc_outline(50.0, 270.0, 90.0, 50.0).arc_sweep, 180.0);
    }

    #[test]
    fn a_triangle_is_its_corners_about_the_box_centre_with_y_up() {
        let corners = [Vec2::new(10.0, 10.0), Vec2::new(30.0, 10.0), Vec2::new(10.0, 50.0)];
        let s = triangle_outline(corners, Vec2::new(10.0, 10.0), Vec2::new(20.0, 40.0));
        assert_eq!(s.kind, Shape2dKind::Polygon);
        assert_eq!(s.size, Vec2::new(20.0, 40.0));
        assert_eq!(s.points, vec![Vec2::new(-10.0, 20.0), Vec2::new(10.0, 20.0), Vec2::new(-10.0, -20.0)]);
    }
}
