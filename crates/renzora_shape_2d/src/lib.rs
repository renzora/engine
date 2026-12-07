//! Filled 2D shapes: the 2D level piece that is not a picture.
//!
//! A sprite is an image in a rectangle. A level that is not built from tiles
//! also wants ground with a sloped, uneven top, a cave mouth, a platform cut at
//! an angle, a round lamp glow: art whose outline is the point. [`Shape2d`] is
//! that outline, filled with a colour and, optionally, a texture that repeats
//! across it in world units, so a grass texture tiles along a hillside however
//! the hill is shaped.
//!
//! Four kinds: a rectangle, an ellipse and a regular polygon, sized by width
//! and height, and a free polygon, whose points are moved one by one in the 2D
//! view (concave is fine, see [`outline::triangulate`]).
//!
//! **The component is the saved truth; the mesh is derived.** Bevy's `Mesh2d`
//! holds a handle, which does not survive a save, so [`Shape2d`] stores what
//! the shape is and `systems` rebuilds the mesh and material whenever it
//! changes, in the editor and in a shipped game alike. That also publishes the
//! outline as `PickOutline2d`, so the 2D picker hits the shape where it is
//! drawn rather than anywhere in its box, and as `PickBounds2d` for the
//! selection frame.
//!
//! A shape draws in the hierarchy's 2D order like a sprite does
//! (`renzora_engine::sprite_order` numbers every `Mesh2d`), which is why its
//! material is always blended: only the blended 2D phase is sorted by it.

pub mod material;
pub mod outline;
mod systems;

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

pub use material::{ShapeMaterial, ShapeParams};

/// Which outline a [`Shape2d`] has.
#[derive(Reflect, Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[reflect(Default, Serialize, Deserialize)]
pub enum Shape2dKind {
    /// `size` wide and high.
    #[default]
    Rectangle,
    /// Fits `size`; a circle when width and height match.
    Ellipse,
    /// `sides` corners on the ellipse that fits `size`, the first at the top.
    RegularPolygon,
    /// The authored [`Shape2d::points`].
    Polygon,
}

/// A filled 2D shape. See the crate docs.
#[derive(Component, Reflect, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[reflect(Component, Default, Serialize, Deserialize)]
#[serde(default)]
// `Node2d` makes it a 2D node: the editor switches to the 2D view when one is
// selected, gives it the 2D icon, and frames it from its `PickBounds2d`.
#[require(Transform, Visibility, renzora_scene_api::Node2d)]
pub struct Shape2d {
    pub kind: Shape2dKind,
    /// Width and height, in world units, of a rectangle, ellipse or regular
    /// polygon. A free polygon ignores it.
    pub size: Vec2,
    /// Corners of a [`Shape2dKind::RegularPolygon`], 3 to 64.
    pub sides: u32,
    /// A free polygon's outline in the entity's local frame, in either
    /// winding. Fewer than three points draws nothing.
    pub points: Vec<Vec2>,
    /// Fill colour, sRGB, alpha straight. Multiplies the texture when there is
    /// one, as a sprite's tint does.
    pub color: [f32; 4],
    /// Asset path of the image to fill with; empty for a flat colour.
    pub texture: String,
    /// How much of the world one copy of the texture covers, in world units.
    /// The texture repeats beyond it, so it tiles evenly across any outline.
    pub texture_size: Vec2,
    /// Slides the texture across the shape, in world units, to line a pattern
    /// up with an edge.
    pub texture_offset: Vec2,
}

impl Default for Shape2d {
    fn default() -> Self {
        Self {
            kind: Shape2dKind::Rectangle,
            size: Vec2::new(100.0, 100.0),
            sides: 6,
            points: Vec::new(),
            color: [1.0, 1.0, 1.0, 1.0],
            texture: String::new(),
            texture_size: Vec2::new(64.0, 64.0),
            texture_offset: Vec2::ZERO,
        }
    }
}

impl Shape2d {
    /// A free polygon with these points.
    pub fn polygon(points: Vec<Vec2>) -> Self {
        Self { kind: Shape2dKind::Polygon, points, ..default() }
    }

    /// The same shape as a free polygon, its outline now points that can be
    /// moved one by one. What the editor's "Edit Points" does to a rectangle,
    /// an ellipse or a regular polygon.
    pub fn to_polygon(&self) -> Self {
        Self { kind: Shape2dKind::Polygon, points: self.outline(), ..self.clone() }
    }
}

#[derive(Default)]
pub struct Shape2dPlugin;

impl Plugin for Shape2dPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<Shape2d>();
        // A dedicated server draws nothing, and has no render app to add a
        // material to.
        if app.world().contains_resource::<renzora_project_api::DedicatedServer>() {
            return;
        }
        bevy::asset::embedded_asset!(app, "shape2d.wesl");
        app.add_plugins(bevy::sprite_render::Material2dPlugin::<ShapeMaterial>::default());
        systems::register(app);
    }
}
