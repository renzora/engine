//! Editor-only half of `renzora_shape_2d`.
//!
//! - **Add Entity** ([`presets`]): Rectangle 2D, Circle 2D and Polygon 2D under
//!   the 2D nodes.
//! - **The Shape 2D card** ([`inspector`]): kind, size, colour and texture,
//!   and the buttons that turn a shape into editable points or into a collider.
//! - **Handles in the 2D view** ([`edit`]): a free polygon's points drag, and
//!   the dot halfway along each edge drags out a new one; a rectangle, ellipse
//!   or regular polygon gets eight size handles instead.
//! - **The viewport toolbar** ([`toolbar`]): the point tools (Edit, Add Point,
//!   Curve, Delete Point), while a shape is selected.
//!
//! A crate of its own so `renzora_shape_2d` compiles lean, without the editor
//! contract a game build does not carry.

mod edit;
mod inspector;
mod library;
mod presets;
mod toolbar;

use bevy::prelude::*;
use renzora_editor_api::AppEditorExt;
use renzora_shape_2d::Shape2d;

#[derive(Default)]
pub struct Shape2dEditorPlugin;

impl Plugin for Shape2dEditorPlugin {
    fn build(&self, app: &mut App) {
        app.register_inspector(inspector::entry()).inspector_reads::<Shape2d>("shape_2d");
        app.register_component_icon(renzora_editor_api::ComponentIconEntry {
            type_id: std::any::TypeId::of::<Shape2d>(),
            name: "Shape 2D",
            icon: "polygon",
            color: [180, 220, 130],
            // Level with a sprite's: both are 2D art.
            priority: 50,
            dynamic_icon_fn: None,
        });
        presets::register(app);
        library::register(app);
        edit::register(app);
        toolbar::register(app);
    }
}
