//! Shape widgets: a circle, arc, ring, line, triangle, polygon, rectangle or
//! wedge filling a UI node.
//!
//! Each is only a component (`CircleShape`, `ArcShape`, ...) on an ordinary
//! node, which sizes it. The 2D shape renderer draws it from that component
//! (see `draw2d`'s `widget_shapes`); nothing here renders.

pub mod arc;
pub mod circle;
pub mod line;
pub mod polygon;
pub mod radial_progress;
pub mod rectangle;
pub mod tri3;
pub mod triangle;
pub mod wedge;

pub use arc::*;
pub use circle::*;
pub use line::*;
pub use polygon::*;
pub use radial_progress::*;
pub use rectangle::*;
pub use tri3::*;
pub use triangle::*;
pub use wedge::*;

use bevy::prelude::*;

/// Marker component for shape widget entities.
/// Used to exclude shapes from `BackgroundColor` insertion in `ensure_style_components`.
#[derive(Component, Clone, Copy, Debug, Default, Reflect)]
#[reflect(Component)]
pub struct UiShapeWidget;

pub struct ShapesPlugin;

impl Plugin for ShapesPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<UiShapeWidget>();
        app.register_type::<CircleShape>();
        app.register_type::<ArcShape>();
        app.register_type::<RadialProgressShape>();
        app.register_type::<LineShape>();
        app.register_type::<TriangleShape>();
        app.register_type::<PolygonShape>();
        app.register_type::<RectangleShape>();
        app.register_type::<WedgeShape>();
    }
}
