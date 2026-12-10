//! Which canvases can be drawn as 2D, and which stay on bevy_ui.
//!
//! A canvas moves as a whole or not at all. Half a canvas on each renderer
//! would draw in the wrong order: the 2D pass is laid over the camera after
//! bevy_ui has drawn, so a box bevy_ui still draws would cover every 2D box,
//! whatever their stacking says.
//!
//! What keeps a canvas on bevy_ui is something it holds that bevy_ui draws in
//! a way `paint` and `text` do not copy yet. That is decided by type, from a
//! fixed list, because component names are not available at run time in this
//! build (Bevy's `debug` feature is off). A UI material a plugin brings of its
//! own is not on the list, so a canvas holding one draws as 2D without it;
//! moving that widget onto shapes is the fix, not a longer list.

use bevy::prelude::*;
use bevy::ui::widget::{NodeImageMode, ViewportNode};
use bevy::ui_render::prelude::MaterialNode;

use crate::game_ui::shapes as ui_shapes;
use crate::game_ui::UiCanvas;
use crate::widgets;

/// On a canvas that can be drawn as 2D this frame. `cameras` acts on it.
#[derive(Component)]
pub(crate) struct Wants2d;

/// The UI shape primitives and the script canvas built on them.
type ShapeWidgets = Or<(
    With<MaterialNode<ui_shapes::ArcMaterial>>,
    With<MaterialNode<ui_shapes::CircleMaterial>>,
    With<MaterialNode<ui_shapes::LineMaterial>>,
    With<MaterialNode<ui_shapes::PolygonMaterial>>,
    With<MaterialNode<ui_shapes::RadialProgressMaterial>>,
    With<MaterialNode<ui_shapes::RectangleMaterial>>,
    With<MaterialNode<ui_shapes::Tri3Material>>,
    With<MaterialNode<ui_shapes::TriangleMaterial>>,
    With<MaterialNode<ui_shapes::WedgeMaterial>>,
)>;

/// Widgets with a shader of their own, and the bevy_ui nodes that draw in
/// ways nothing here copies (another camera's picture, an editable field with
/// its cursor and selection).
type ShaderWidgets = Or<(
    With<MaterialNode<widgets::ChartMaterial>>,
    With<MaterialNode<widgets::PickerMaterial>>,
    With<MaterialNode<widgets::CurveMaterial>>,
    With<MaterialNode<widgets::ArcMaterial>>,
    With<MaterialNode<widgets::GradientMaterial>>,
    With<MaterialNode<widgets::CableMaterial>>,
    With<MaterialNode<widgets::GridMaterial>>,
    With<MaterialNode<widgets::WaveMaterial>>,
    With<ViewportNode>,
    With<bevy::text::EditableText>,
)>;

pub(crate) fn register(app: &mut App) {
    app.add_systems(
        PostUpdate,
        classify_canvases
            .before(super::cameras::route_canvases)
            .before(bevy::ui::UiSystems::Prepare)
            .run_if(any_with_component::<UiCanvas>),
    );
}

/// Mark every screen canvas that can be drawn as 2D, and unmark the rest.
fn classify_canvases(
    mut commands: Commands,
    renderer: Option<Res<renzora_ui_api::shape::ShapeRenderer>>,
    canvases: Query<(Entity, &UiCanvas, Has<Wants2d>)>,
    children: Query<&Children>,
    shape_widgets: Query<(), ShapeWidgets>,
    shader_widgets: Query<(), ShaderWidgets>,
    images: Query<&ImageNode>,
    mut stack: Local<Vec<Entity>>,
) {
    for (canvas, settings, marked) in &canvases {
        let drawable = renderer.is_some()
            && !settings.is_world()
            && subtree_drawable(canvas, &children, &shape_widgets, &shader_widgets, &images, &mut stack);
        if drawable && !marked {
            commands.entity(canvas).insert(Wants2d);
        } else if !drawable && marked {
            commands.entity(canvas).remove::<Wants2d>();
        }
    }
}

fn subtree_drawable(
    root: Entity,
    children: &Query<&Children>,
    shape_widgets: &Query<(), ShapeWidgets>,
    shader_widgets: &Query<(), ShaderWidgets>,
    images: &Query<&ImageNode>,
    stack: &mut Vec<Entity>,
) -> bool {
    stack.clear();
    stack.push(root);
    while let Some(e) = stack.pop() {
        if shape_widgets.contains(e) || shader_widgets.contains(e) {
            return false;
        }
        if images.get(e).is_ok_and(|image| !image_drawable(image)) {
            return false;
        }
        if let Ok(kids) = children.get(e) {
            stack.extend(kids.iter());
        }
    }
    true
}

/// An image `paint` can draw: the whole picture stretched over the box, the
/// way an `<image>` is almost always used. A sprite sheet frame, a cropped,
/// flipped, nine-sliced or tiled image is not copied yet.
pub(crate) fn image_drawable(image: &ImageNode) -> bool {
    image.texture_atlas.is_none()
        && image.rect.is_none()
        && !image.flip_x
        && !image.flip_y
        && matches!(image.image_mode, NodeImageMode::Auto | NodeImageMode::Stretch)
}
