//! Which canvases can be drawn as 2D, and which are left to bevy_ui's own
//! drawing (plain boxes, pictures and text, none of the shapes).
//!
//! A canvas moves as a whole or not at all. Half a canvas on each renderer
//! would draw in the wrong order: the 2D pass is laid over the camera after
//! bevy_ui has drawn, so a box bevy_ui still draws would cover every 2D box,
//! whatever their stacking says.
//!
//! What leaves a canvas to bevy_ui is something it holds that bevy_ui draws in
//! a way `paint` and `text` do not copy yet. That is decided by type, from a
//! fixed list, because component names are not available at run time in this
//! build (Bevy's `debug` feature is off). A UI material a plugin brings of its
//! own is not on the list, so a canvas holding one draws as 2D without it;
//! moving that widget onto shapes is the fix, not a longer list.

use bevy::prelude::*;
use bevy::ui_render::prelude::MaterialNode;

use super::DrawnIn3d;
use crate::game_ui::world_panel::{WorldUiPanelOwner, WorldUiRoot};
use crate::game_ui::UiCanvas;
use crate::widgets;

/// On a canvas that can be drawn as 2D this frame. `cameras` acts on it.
#[derive(Component)]
pub(crate) struct Wants2d;

/// Widgets with a shader of their own that nothing here copies: the node
/// graph's cables and grid, which only editor panels hold. The rest are
/// copied by `widget_materials`.
type ShaderWidgets = Or<(With<MaterialNode<widgets::CableMaterial>>, With<MaterialNode<widgets::GridMaterial>>)>;

pub(crate) fn register(app: &mut App) {
    app.add_systems(
        PostUpdate,
        classify_canvases
            .before(super::cameras::route_canvases)
            .before(bevy::ui::UiSystems::Prepare)
            .run_if(any_with_component::<UiCanvas>),
    );
}

/// A tree of game UI with a camera of its own: a screen canvas, or the root a
/// world canvas builds its markup under (see `world_panel`).
pub(crate) type UiTreeRoot = Or<(With<UiCanvas>, With<WorldUiRoot>)>;

/// Whether a UI tree root is laid out and drawn by a camera of its own, as
/// opposed to a world canvas itself, which is a 3D object and lays nothing
/// out. A world canvas in mesh mode draws its root's boxes on itself in the
/// 3D scene (see [`sign_of`]), so that root has no picture and no camera pair.
pub(crate) fn draws_its_tree(
    settings: Option<&UiCanvas>,
    owner: Option<&WorldUiPanelOwner>,
    owners: &Query<&UiCanvas>,
) -> bool {
    match (settings, owner) {
        (Some(settings), _) => !settings.is_world(),
        (None, Some(owner)) => owners.get(owner.0).is_ok_and(|c| c.is_world() && !c.is_mesh_mode()),
        (None, None) => false,
    }
}

/// The world canvas whose UI root this is, when that canvas is in mesh mode:
/// its boxes are drawn on the canvas in the 3D scene (see [`DrawnIn3d`]).
pub(crate) fn sign_of(
    settings: Option<&UiCanvas>,
    owner: Option<&WorldUiPanelOwner>,
    owners: &Query<&UiCanvas>,
) -> Option<Entity> {
    let owner = owner.filter(|_| settings.is_none())?.0;
    owners.get(owner).is_ok_and(|c| c.is_world() && c.is_mesh_mode()).then_some(owner)
}

/// Mark every UI tree that can be drawn as 2D, and unmark the rest.
#[allow(clippy::type_complexity)]
fn classify_canvases(
    mut commands: Commands,
    renderer: Option<Res<renzora_ui_api::shape::ShapeRenderer>>,
    canvases: Query<
        (Entity, Option<&UiCanvas>, Option<&WorldUiPanelOwner>, Has<Wants2d>, Option<&DrawnIn3d>),
        UiTreeRoot,
    >,
    owners: Query<&UiCanvas>,
    children: Query<&Children>,
    shader_widgets: Query<(), ShaderWidgets>,
    mut stack: Local<Vec<Entity>>,
) {
    for (canvas, settings, owner, marked, in_3d) in &canvases {
        let drawable = renderer.is_some()
            && draws_its_tree(settings, owner, &owners)
            && subtree_drawable(canvas, &children, &shader_widgets, &mut stack);
        if drawable && !marked {
            commands.entity(canvas).insert(Wants2d);
        } else if !drawable && marked {
            commands.entity(canvas).remove::<Wants2d>();
        }
        // A sign has no other way to be drawn, so the shader widgets that
        // keep a screen canvas on bevy_ui do not matter here: they are
        // editor panels, never on a sign.
        let sign = renderer.as_ref().and_then(|_| sign_of(settings, owner, &owners)).map(|panel| DrawnIn3d { panel });
        if sign.as_ref() != in_3d {
            match sign {
                Some(s) => commands.entity(canvas).insert(s),
                None => commands.entity(canvas).remove::<DrawnIn3d>(),
            };
        }
    }
}

fn subtree_drawable(
    root: Entity,
    children: &Query<&Children>,
    shader_widgets: &Query<(), ShaderWidgets>,
    stack: &mut Vec<Entity>,
) -> bool {
    stack.clear();
    stack.push(root);
    while let Some(e) = stack.pop() {
        if shader_widgets.contains(e) {
            return false;
        }
        if let Ok(kids) = children.get(e) {
            stack.extend(kids.iter());
        }
    }
    true
}
