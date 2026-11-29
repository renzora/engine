//! The 2D view's pointer tools on the tool strip: Lasso, Measure and the colour
//! picker.
//!
//! They used to sit among the snap pills, where they read as three more snaps,
//! though each changes what a click in the view does rather than where a moved
//! thing lands. As registry tools they sit with Select and the paint tools. The
//! section id sorts after the tilemap's, so the paint brushes come first.
//!
//! Each is a toggle over a `ViewportSettings` flag, which the 2D picker, the
//! measure tool and the eyedropper read, so nothing else changed for them.
//! They hide while painting, when a click paints and none of them applies.

use bevy::prelude::*;

use renzora_editor_framework::{AppEditorExt, ToolActiveStyle, ToolEntry, ToolSection};
use renzora_viewport_api::{ViewportMode, ViewportSettings, ViewportView};

const SECTION: ToolSection = ToolSection::Custom("view-2d");

/// In the 2D view and not painting, where a click selects.
fn selecting_2d(w: &World) -> bool {
    w.get_resource::<ViewportSettings>().is_some_and(|s| {
        s.viewport_view == ViewportView::Two && !matches!(s.viewport_mode, ViewportMode::Paint | ViewportMode::Erase)
    })
}

fn toggle(
    id: &'static str,
    icon: &'static str,
    tooltip: &'static str,
    order: i32,
    is_on: fn(&ViewportSettings) -> bool,
    flip: fn(&mut ViewportSettings),
) -> ToolEntry {
    ToolEntry::new(id, icon, tooltip, SECTION)
        .order(order)
        .visible_if(selecting_2d)
        .active_style(ToolActiveStyle::Tint)
        .active_if(move |w| w.get_resource::<ViewportSettings>().is_some_and(is_on))
        .on_activate(move |w| {
            if let Some(mut s) = w.get_resource_mut::<ViewportSettings>() {
                flip(&mut s);
            }
        })
}

pub(super) fn register(app: &mut App) {
    app.register_tool(toggle(
        "view2d.lasso",
        "lasso",
        "Lasso select (drag around what to select)",
        0,
        |s| s.lasso_select_2d,
        |s| s.lasso_select_2d = !s.lasso_select_2d,
    ));
    app.register_tool(toggle(
        "view2d.measure",
        "ruler",
        "Measure (drag to measure; Shift snaps to cells)",
        1,
        |s| s.measure_2d,
        |s| s.measure_2d = !s.measure_2d,
    ));
    app.register_tool(toggle(
        "view2d.eyedropper",
        "drop",
        "Colour picker: click the view to give the selection that colour (its Tint or Color)",
        2,
        |s| s.eyedropper_2d,
        |s| s.eyedropper_2d = !s.eyedropper_2d,
    ));
}
