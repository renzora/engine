//! Game UI drawn as 2D: its boxes as [`Shape2d`]s, its text as glyph sprites,
//! under a 2D camera of its own laid over the camera the UI belongs to.
//!
//! # Why
//!
//! Drawn by bevy_ui, a game UI box can only be what bevy_ui draws: a rounded
//! rectangle, an image, a line of text. Game UI wants more: a button that is a
//! shape you can edit point by point, a panel masked to an outline, sparks
//! coming off a button, a video behind the menu. Those are what the 2D renderer
//! already does for level art, so the UI is drawn by it, in a 2D pass of its
//! own, and anything a 2D scene can hold can live in the UI.
//!
//! # How
//!
//! bevy_ui still does the layout and the hit testing; only its drawing is
//! replaced. A canvas drawn this way is pointed at a *layout camera*
//! (`cameras`): a plain [`Camera`] with the same target and viewport as the
//! camera the UI belongs to, never switched on and neither `Camera2d` nor
//! `Camera3d`, so bevy_ui lays the tree out and tests the pointer against it
//! but draws none of it. Beside it a *draw camera*, a `Camera2d` drawing one
//! render layer over the same target, shows what `paint` and `text` put on
//! that layer:
//!
//! - `paint` gives each box hidden 2D entities that copy its look from the
//!   components bevy_ui would have drawn (background, border, shadow,
//!   gradients, image, a `<viewport>`'s camera picture, outline, markup's
//!   `shape`). Copying from those, rather
//!   than from the markup, is what keeps hover colours, fades and every widget
//!   built from plain boxes working without each one knowing about this. The
//!   widgets bevy_ui drew with shaders of their own (gauges, charts,
//!   waveforms, pickers and the curve) are copied from their materials
//!   (`widget_materials`).
//! - `text` hands bevy_ui's own laid-out glyphs to the sprite renderer, so the
//!   text is the very same glyphs in the very same places. An editable field's
//!   selection, caret and IME underline are shapes from `paint`, and its text
//!   scrolls and clips to its content box as bevy_ui's does.
//!
//! The world is in the target's physical pixels, x right and y up, with the
//! viewport's top-left corner at the origin, so a box's place is its
//! [`UiGlobalTransform`](bevy::ui::UiGlobalTransform) with y turned over. Depth
//! is the box's place in bevy_ui's stacking order, so the 2D pass sorts boxes
//! exactly as bevy_ui would have.
//!
//! # When it does not
//!
//! A canvas that holds something this cannot draw is left to bevy_ui's own
//! drawing, whole (`classify`): a node graph, which only editor panels hold.
//! So is every canvas when no 2D shape renderer is installed (a dedicated
//! server; an export keeps 2D whenever it has game UI). bevy_ui then draws
//! plain boxes, pictures and text, and none of the shapes.
//!
//! # World canvases
//!
//! A world canvas in texture mode is drawn like a screen one, into the image
//! on its quad (see `cameras`).
//!
//! One in mesh mode ([`DrawnIn3d`]) is laid out the same way, against an
//! image it never draws into, and `paint` places each box's shapes on the
//! canvas itself in the 3D scene, marked [`ShapeIn3d`](renzora_ui_api::shape::ShapeIn3d)
//! so the shape renderer draws them with the 3D twin of the same material.
//! Every shape on one sign is measured from the sign's centre and stacked by
//! a sort bias in bevy_ui's order, so they keep their order from any angle.
//! Its text is not sprites (sprites draw only in 2D): `sign_text` gives each
//! box's text entity a mesh of the same glyphs, cut from the same font atlas,
//! placed and sorted by `paint` like any other part of the box.

mod cameras;
mod classify;
mod paint;
mod particles;
#[cfg(feature = "render_3d")]
mod sign_text;
mod text;
mod widget_materials;

use bevy::prelude::*;

pub(crate) use cameras::UiLayoutCamera;
pub use cameras::{GameUiLayoutCameras, GameUiWorldView, InGameWindow};
pub use particles::UiParticles;

/// On a canvas drawn as 2D, with the index of the layer it is drawn on (from
/// [`renzora_viewport_api::GAME_UI_DRAW_LAYER_BASE`]). Written by `cameras`;
/// not saved.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct DrawnAs2d {
    pub layer: usize,
}

impl DrawnAs2d {
    pub fn render_layers(self) -> bevy::camera::visibility::RenderLayers {
        bevy::camera::visibility::RenderLayers::layer(renzora_viewport_api::GAME_UI_DRAW_LAYER_BASE + self.layer)
    }
}

/// On the UI root of a world canvas in mesh mode: its boxes are drawn as
/// shapes lying on the canvas (`panel`) in the 3D scene, by the same `paint`
/// as every other canvas, rather than into an image. Written by `classify`;
/// not saved.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DrawnIn3d {
    pub panel: Entity,
}

/// Where the 2D copies of game UI are brought up to date: after bevy_ui's
/// layout and text.
///
/// That is necessarily after transforms propagate and shapes are built,
/// because bevy_ui's whole chain runs after camera updates, which run after
/// propagation. Ordering this before either is a schedule cycle, and a cycle
/// in `PostUpdate` takes the whole app down. So the copies write their own
/// `GlobalTransform` (they are roots with no children, so propagation has
/// nothing to add), and a changed look is built into a shape by the late
/// build pass ([`renzora_ui_api::shape::ShapeLateBuildSet`]), ordered after this
/// set. Left to the next frame's build, every box drawn its old size for a
/// frame whenever the layout changed scale: a zoom step in the editor showed
/// the boxes at half or twice their size, with the grid through the gaps.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GameUiDrawSet;

pub(crate) fn register(app: &mut App) {
    app.configure_sets(PostUpdate, GameUiDrawSet.after(bevy::ui::UiSystems::PostLayout))
        .configure_sets(PostUpdate, renzora_ui_api::shape::ShapeLateBuildSet.after(GameUiDrawSet));
    classify::register(app);
    cameras::register(app);
    paint::register(app);
    particles::register(app);
    text::register(app);
    #[cfg(feature = "render_3d")]
    sign_text::register(app);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ordering here sits among bevy_ui's, the camera update and transform
    /// propagation. A cycle among them fails only when `PostUpdate` is first
    /// built, and in the editor that took every system in it down (the
    /// window came up blank), so it is built here.
    #[test]
    fn post_update_has_no_ordering_cycle() {
        assert_eq!(build_post_update(|_| {}), Ok(()));
        // The ordering that once took the editor down, to show this would
        // have caught it.
        let old = build_post_update(|app| {
            app.configure_sets(PostUpdate, GameUiDrawSet.before(TransformSystems::Propagate));
        });
        assert!(old.is_err());
    }

    /// Build `PostUpdate` with bevy_ui and this module, without running it.
    fn build_post_update(extra: impl FnOnce(&mut App)) -> Result<(), String> {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin::default(),
            bevy::window::WindowPlugin { primary_window: None, ..default() },
            bevy::input::InputPlugin,
            TransformPlugin,
            bevy::camera::CameraPlugin,
            bevy::text::TextPlugin,
            bevy::ui::UiPlugin,
        ));
        app.init_asset::<Image>();
        app.init_resource::<renzora_ui_api::shape::ShapeRenderer>();
        app.configure_sets(PostUpdate, renzora_ui_api::shape::ShapeBuildSet.before(TransformSystems::Propagate));
        // What `renzora_shape_2d` adds for its late pass.
        app.configure_sets(
            PostUpdate,
            renzora_ui_api::shape::ShapeLateBuildSet
                .after(renzora_ui_api::shape::ShapeBuildSet)
                .before(bevy::asset::AssetEventSystems),
        );
        app.add_systems(PostUpdate, (|| {}).in_set(renzora_ui_api::shape::ShapeLateBuildSet));
        // What `renzora_planar_reflection` adds, which puts transform
        // propagation ahead of the camera update and so of all of bevy_ui.
        // Bevy alone leaves them unordered, which is why the cycle never
        // showed outside the full engine.
        #[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
        struct BetweenPropagateAndCameras;
        app.configure_sets(
            PostUpdate,
            BetweenPropagateAndCameras
                .after(TransformSystems::Propagate)
                .before(bevy::camera::CameraUpdateSystems),
        );
        app.add_systems(PostUpdate, (|| {}).in_set(BetweenPropagateAndCameras));
        register(&mut app);
        extra(&mut app);
        // `schedule_scope`, not `resource_scope` over `Schedules`: initializing
        // a schedule inserts `Schedules` again, which Bevy refuses (a panic in
        // debug) while the resource is scoped out.
        app.world_mut()
            .try_schedule_scope(PostUpdate, |world, schedule| {
                schedule.initialize(world).map(|_| ()).map_err(|e| format!("{e:?}"))
            })
            .map_err(|_| "no PostUpdate".to_string())?
    }
}
