//! 2D draw order from the hierarchy, Photoshop style.
//!
//! Sorting 2D by `Transform` Z meant layering a scene by keeping numbers in
//! line by hand, nothing in the editor showed the plan, and sprites that shared
//! a Z swapped which was on top from frame to frame (Bevy's sort is stable, and
//! the order items were queued in follows extraction, which moves as entities
//! change archetype). The hierarchy is the plan people already arrange:
//!
//! - the top of the Hierarchy draws in front, as Photoshop's Layers panel does;
//! - an entity's children draw over it and together, so an empty entity is a
//!   group: a background group, an objects group, a tilemap with its layers;
//! - inside a group, the entities with `YSort` are ordered by height on screen
//!   instead (lower draws in front), so a character walks behind a tree and in
//!   front of it without moving in the Hierarchy. The block takes the place of
//!   the topmost of them.
//!
//! [`compute_draw_order`] walks that tree every frame into [`DrawOrder2d`], and
//! the render half swaps it in as the 2D phase's sort key, so `Transform` Z is
//! no longer what layers a 2D scene and nothing is written into saved data.
//! Entities without a [`DrawOrder2d`] (the editor's own grid, brush ghost and
//! overlays) keep sorting by Z; scene content sits in a band between them, see
//! [`SCENE_KEY_STEP`]. Ties still left (two pieces of chrome at one Z) are put
//! in entity order first, so they no longer flicker either.

use std::cmp::Ordering;

use bevy::core_pipeline::core_2d::Transparent2d;
use bevy::ecs::entity::EntityHashMap;
use bevy::math::FloatOrd;
use bevy::prelude::*;
use bevy::render::render_phase::{sort_phase_system, ViewSortedRenderPhases};
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderSystems};

use renzora_scene_api::{DrawOrder2d, HideInHierarchy, HierarchyOrder, YSort};

/// The render sort key of one step of [`DrawOrder2d`]. Scene content lands in
/// `0 .. rank * step`, which stays above the editor's 2D grid (Z -900) and
/// below its brush ghost and overlays (Z 90 and up) for any scene under
/// several hundred thousand drawable entities.
pub const SCENE_KEY_STEP: f32 = 1e-4;

pub(crate) fn register(app: &mut App) {
    // The walk visits every scene entity to number the 2D drawables, about
    // 0.6 ms in a 6,000-entity 3D scene that has none. Gated on a drawable
    // existing outside editor chrome: the chrome is never under a scene root,
    // so with none the walk numbers nothing. Conservative the other way: a
    // drawable under a hidden root opens the gate though the walk skips it.
    app.add_systems(
        PostUpdate,
        compute_draw_order
            .after(TransformSystems::Propagate)
            .run_if(any_match_filter::<(Drawable2d, Without<HideInHierarchy>, Without<Node>)>),
    );
    if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
        render_app
            .init_resource::<ExtractedDrawOrders>()
            .add_systems(ExtractSchedule, extract_draw_orders)
            .add_systems(
                Render,
                apply_draw_order.in_set(RenderSystems::PhaseSort).before(sort_phase_system::<Transparent2d>),
            );
    }
}

/// What gets a [`DrawOrder2d`].
type Drawable2d = Or<(With<Sprite>, With<Mesh2d>, With<Text2d>)>;

/// The scene's roots and their saved order, leaving out editor chrome and UI.
type SceneRoots<'w, 's> = Query<
    'w,
    's,
    (Entity, Option<&'static HierarchyOrder>),
    (Without<ChildOf>, Without<HideInHierarchy>, Without<Node>),
>;

/// Root entities of the scene, in Hierarchy order from top to bottom: roots
/// without a [`HierarchyOrder`] first (just spawned in the editor, which puts
/// them at the top, or spawned by a game at runtime, which should appear in
/// front of the level), then the rest by their order. Editor chrome
/// ([`HideInHierarchy`]) and UI nodes are not scene content and are skipped.
fn roots_top_to_bottom(roots: &SceneRoots) -> Vec<Entity> {
    let mut list: Vec<(Entity, Option<u32>)> = roots.iter().map(|(e, o)| (e, o.map(|o| o.0))).collect();
    list.sort_by(|a, b| match (a.1, b.1) {
        (None, None) => a.0.index_u32().cmp(&b.0.index_u32()),
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some(x), Some(y)) => x.cmp(&y).then(a.0.index_u32().cmp(&b.0.index_u32())),
    });
    list.into_iter().map(|(e, _)| e).collect()
}

/// Walk the scene back to front and number every drawable entity.
#[allow(clippy::type_complexity)]
fn compute_draw_order(
    roots: SceneRoots,
    children: Query<&Children>,
    ysorted: Query<(&YSort, &GlobalTransform)>,
    drawable: Query<(), Drawable2d>,
    mut orders: Query<&mut DrawOrder2d>,
    mut commands: Commands,
) {
    let mut back_to_front: Vec<Entity> = Vec::new();
    // The roots are siblings like any others, so their y-sorted ones sort
    // together too. Only children did before, and furniture dropped into a
    // level lands at the root: a nightstand beside a bed's headboard drew on
    // top of the bed whatever its Y Sort said.
    let roots_back_to_front: Vec<Entity> = roots_top_to_bottom(&roots).into_iter().rev().collect();
    emit_siblings(&roots_back_to_front, &children, &ysorted, &mut back_to_front);
    let mut rank = 0.0f32;
    for e in back_to_front {
        if !drawable.contains(e) {
            continue;
        }
        match orders.get_mut(e) {
            Ok(mut o) => {
                if o.0 != rank {
                    o.0 = rank;
                }
            }
            Err(_) => {
                commands.entity(e).try_insert(DrawOrder2d(rank));
            }
        }
        rank += 1.0;
    }
}

/// `entity`, then its children back to front: the last child first, since the
/// first child is the top of the panel. Y-sorted siblings are drawn as one
/// block at the place of the topmost of them, ordered by height with the
/// higher (further away) first.
fn emit(
    entity: Entity,
    children: &Query<&Children>,
    ysorted: &Query<(&YSort, &GlobalTransform)>,
    out: &mut Vec<Entity>,
) {
    out.push(entity);
    let Ok(kids) = children.get(entity) else { return };
    let back_to_front: Vec<Entity> = kids.iter().rev().collect();
    emit_siblings(&back_to_front, children, ysorted, out);
}

/// One parent's children (or the scene's roots), given back to front.
fn emit_siblings(
    back_to_front: &[Entity],
    children: &Query<&Children>,
    ysorted: &Query<(&YSort, &GlobalTransform)>,
    out: &mut Vec<Entity>,
) {
    let sort_height = |e: Entity| ysorted.get(e).ok().map(|(y, gt)| gt.translation().y + y.offset);
    let block: Vec<(Entity, f32)> = back_to_front.iter().filter_map(|&e| sort_height(e).map(|h| (e, h))).collect();
    let block_at = block.last().map(|(e, _)| *e);
    for &kid in back_to_front {
        if sort_height(kid).is_none() {
            emit(kid, children, ysorted, out);
        } else if Some(kid) == block_at {
            let mut sorted = block.clone();
            // Higher on screen is further away, so it draws first.
            sorted.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.index_u32().cmp(&b.0.index_u32())));
            for (e, _) in sorted {
                emit(e, children, ysorted, out);
            }
        }
    }
}

/// [`DrawOrder2d`] by main-world entity, for this frame's render.
#[derive(Resource, Default)]
struct ExtractedDrawOrders(EntityHashMap<f32>);

fn extract_draw_orders(mut extracted: ResMut<ExtractedDrawOrders>, orders: Extract<Query<(Entity, &DrawOrder2d)>>) {
    extracted.0.clear();
    extracted.0.extend(orders.iter().map(|(e, o)| (e, o.0)));
}

/// Swap the hierarchy order in as the sort key of scene content, and put the
/// queue in entity order so ties left between chrome items sort the same way
/// every frame.
fn apply_draw_order(
    orders: Res<ExtractedDrawOrders>,
    mut phases: ResMut<ViewSortedRenderPhases<Transparent2d>>,
) {
    for phase in phases.values_mut() {
        for ((_, main), item) in phase.items.iter_mut() {
            if let Some(rank) = orders.0.get(&main.id()) {
                item.sort_key = FloatOrd(rank * SCENE_KEY_STEP);
            }
        }
        phase.items.sort_by(|(_, a), _, (_, b), _| a.cmp(b));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins).add_systems(Update, compute_draw_order);
        app
    }

    fn pump(app: &mut App, frames: usize) {
        for _ in 0..frames {
            app.update();
        }
    }

    fn sprite(app: &mut App, name: &str, order: Option<u32>) -> Entity {
        let mut e = app.world_mut().spawn((Name::new(name.to_string()), Sprite::default(), Transform::default(), GlobalTransform::default()));
        if let Some(o) = order {
            e.insert(HierarchyOrder(o));
        }
        e.id()
    }

    fn rank(app: &App, e: Entity) -> f32 {
        app.world().get::<DrawOrder2d>(e).expect("ranked").0
    }

    #[test]
    fn the_top_of_the_hierarchy_draws_in_front() {
        let mut app = app();
        let top = sprite(&mut app, "top", Some(0));
        let bottom = sprite(&mut app, "bottom", Some(1));
        pump(&mut app, 2);
        assert!(rank(&app, top) > rank(&app, bottom));
    }

    #[test]
    fn a_group_draws_together_at_its_place() {
        let mut app = app();
        let front = sprite(&mut app, "front", Some(0));
        let group = app.world_mut().spawn((HierarchyOrder(1), Transform::default())).id();
        let a = sprite(&mut app, "a", None);
        let b = sprite(&mut app, "b", None);
        app.world_mut().entity_mut(group).add_children(&[a, b]);
        let back = sprite(&mut app, "back", Some(2));
        pump(&mut app, 2);
        for inside in [a, b] {
            assert!(rank(&app, inside) < rank(&app, front));
            assert!(rank(&app, inside) > rank(&app, back));
        }
        // The first child is the top of the group.
        assert!(rank(&app, a) > rank(&app, b));
    }

    #[test]
    fn y_sorted_siblings_order_by_height_lower_in_front() {
        let mut app = app();
        let group = app.world_mut().spawn((HierarchyOrder(0), Transform::default())).id();
        let high = sprite(&mut app, "tree", None);
        let low = sprite(&mut app, "player", None);
        for (e, y) in [(high, 50.0), (low, -50.0)] {
            app.world_mut().entity_mut(e).insert((YSort::default(), GlobalTransform::from_xyz(0.0, y, 0.0)));
        }
        // Hierarchy says the tree is on top; height says the player is.
        app.world_mut().entity_mut(group).add_children(&[high, low]);
        pump(&mut app, 2);
        assert!(rank(&app, low) > rank(&app, high));
    }

    /// Furniture dropped into a level sits at the root; its Y Sort must still
    /// order it against the other furniture there.
    #[test]
    fn y_sorted_roots_order_by_height_too() {
        let mut app = app();
        let nightstand = sprite(&mut app, "nightstand", Some(0));
        let bed = sprite(&mut app, "bed", Some(1));
        let floor = sprite(&mut app, "floor", Some(2));
        for (e, y) in [(nightstand, 30.0), (bed, -20.0)] {
            app.world_mut().entity_mut(e).insert((YSort::default(), GlobalTransform::from_xyz(0.0, y, 0.0)));
        }
        pump(&mut app, 2);
        assert!(rank(&app, bed) > rank(&app, nightstand), "the nearer bed draws in front");
        assert!(rank(&app, nightstand) > rank(&app, floor), "the block keeps its place above the floor");
    }

    #[test]
    fn a_new_root_without_an_order_draws_in_front() {
        let mut app = app();
        let old = sprite(&mut app, "old", Some(0));
        let new = sprite(&mut app, "new", None);
        pump(&mut app, 2);
        assert!(rank(&app, new) > rank(&app, old));
    }

    #[test]
    fn editor_chrome_gets_no_order() {
        let mut app = app();
        let chrome = app.world_mut().spawn((Sprite::default(), HideInHierarchy, Transform::default())).id();
        pump(&mut app, 2);
        assert!(app.world().get::<DrawOrder2d>(chrome).is_none());
    }
}
