//! Filled 2D shapes: the 2D level piece that is not a picture.
//!
//! A sprite is an image in a rectangle. A level that is not built from tiles
//! also wants ground with a sloped, uneven top, a cave mouth, a platform cut at
//! an angle, a round lamp glow: art whose outline is the point. [`Shape2d`] is
//! that outline, filled with a colour and, optionally, a texture that repeats
//! across it in world units, so a grass texture tiles along a hillside however
//! the hill is shaped.
//!
//! Sized kinds (a rectangle, an ellipse, a regular polygon, a star, a skewed
//! box, a box with cut corners) and a free polygon, whose points are moved one
//! by one in the 2D view (concave is fine, see [`outline::triangulate`]). A
//! free polygon's edges can curve, shaped by handles on its points the way a
//! vector drawing program's paths are (see [`curve`]). The data is in the
//! UI contract, `renzora_ui_api::shape`; this crate draws it.
//!
//! **The component is the saved truth; the mesh is derived.** Bevy's `Mesh2d`
//! holds a handle, which does not survive a save, so [`Shape2d`] stores what
//! the shape is and `systems` rebuilds the mesh and material whenever it
//! changes, in the editor and in a shipped game alike. That also publishes the
//! outline as `PickOutline2d`, so the 2D picker hits the shape where it is
//! drawn rather than anywhere in its box, and as `PickBounds2d` for the
//! selection frame.
//!
//! Beyond the fill, a shape can have a gradient, a stroke, a glow and a drop
//! shadow, and a rectangle or regular polygon rounded corners (see [`style`]).
//!
//! A shape draws in the hierarchy's 2D order like a sprite does
//! (`renzora_engine::sprite_order` numbers every `Mesh2d`), which is why its
//! material is always blended: only the blended 2D phase is sorted by it.
//!
//! A shape marked `ShapeIn3d` is drawn in the 3D scene instead, by
//! `ShapeMaterial3d`: the same bindings and the same shader on the 3D mesh
//! pipeline (the `render_3d` feature). That is how game UI on a world canvas
//! in mesh mode is drawn.

pub mod backdrop;
pub mod material;
mod mesh;
mod systems;
mod video;

use bevy::prelude::*;

// The data lives in the UI contract (`renzora::ui::shape`) so game UI and
// scripts can build shapes without linking the renderer; these keep every path
// that named them here working.
pub use renzora_ui_api::shape::{curve, outline, style};
pub use renzora_ui_api::shape::{
    BackdropCapture, GradientKind, GradientStop, PointCurve, ShapeBackdrop, ShapeBlend, PointMode, Shape2d, Shape2dKind, ShapeBuildSet, ShapeClip, ShapeClipOutline, ShapeClipRadius, ShapeFilter, ShapeFrame, ShapeGlow, ShapeIn3d, ShapeLateBuildSet, ShapeOutlineOnly,
    ShapeGradient, ShapePointsEditing, ShapeShadow, ShapeSlice, ShapeStroke, ShapeTexture, ShapeTexturePremultiplied, ShapeTextureRegion, StrokeAlign,
    MAX_GRADIENT_STOPS, MAX_SHADOWS,
};

pub use material::{ShapeMaterial, ShapeParams};

#[derive(Default)]
pub struct Shape2dPlugin;

impl Plugin for Shape2dPlugin {
    fn build(&self, app: &mut App) {
        renzora_ui_api::register_types(app);
        // A dedicated server draws nothing, and has no render app to add a
        // material to.
        if app.world().contains_resource::<renzora_project_api::DedicatedServer>() {
            return;
        }
        bevy::asset::embedded_asset!(app, "shape2d.wesl");
        app.add_plugins(bevy::sprite_render::Material2dPlugin::<ShapeMaterial>::default());
        #[cfg(feature = "render_3d")]
        app.add_plugins(bevy::pbr::MaterialPlugin::<material::ShapeMaterial3d>::default());
        app.init_resource::<renzora_ui_api::shape::ShapeRenderer>();
        systems::register(app);
        backdrop::register(app);
        video::register(app);
    }
}
