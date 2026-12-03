//! The paint tools on the viewport toolbar.
//!
//! The Tilemap panel's tool row was the only place to pick Brush, Fill or the
//! Picker, while the painting itself happens in the viewport, so switching tool
//! meant a trip across the screen and back. These buttons drive the same
//! [`TilemapTool`] and [`BrushTransform`] the panel's row does, so the two never
//! disagree and either can be used.
//!
//! The tools show whenever the 2D view has a tilemap to paint, since picking
//! one is also how you start painting (it switches the view to Paint). The
//! brush's turn and flips only mean something while painting, so they show in
//! Paint mode only, which keeps the toolbar short while selecting.

use bevy::prelude::*;

use renzora_editor_api::{AppEditorExt, ToolActiveStyle, ToolEntry, ToolSection};
use renzora_viewport_api::{ViewportMode, ViewportSettings};

use crate::{is_2d_view, ActiveTilemap, BrushTransform, TilemapTool};

/// The section these buttons share with Randomise, so the tilemap's buttons sit
/// together on the strip.
const SECTION: ToolSection = ToolSection::Custom("tilemap");

fn mode(world: &World) -> Option<ViewportMode> {
    world.get_resource::<ViewportSettings>().map(|s| s.viewport_mode)
}

fn has_tilemap(world: &World) -> bool {
    is_2d_view(world) && world.get_resource::<ActiveTilemap>().is_some_and(|a| a.0.is_some())
}

fn painting(world: &World) -> bool {
    has_tilemap(world) && matches!(mode(world), Some(ViewportMode::Paint | ViewportMode::Erase))
}

fn set_mode(world: &mut World, mode: ViewportMode) {
    if let Some(mut s) = world.get_resource_mut::<ViewportSettings>() {
        if s.viewport_mode != mode {
            s.viewport_mode = mode;
        }
    }
}

/// One tool button: active while it is the tool and the view is painting.
fn tool(id: &'static str, icon: &'static str, tooltip: &'static str, order: i32, which: TilemapTool) -> ToolEntry {
    ToolEntry::new(id, icon, tooltip, SECTION)
        .order(order)
        .visible_if(has_tilemap)
        .active_if(move |w| {
            mode(w) == Some(ViewportMode::Paint) && w.get_resource::<TilemapTool>().is_some_and(|t| *t == which)
        })
        .on_activate(move |w| {
            w.insert_resource(which);
            set_mode(w, ViewportMode::Paint);
        })
}

/// One brush toggle: lit while its part of the brush transform is on.
fn brush(
    id: &'static str,
    icon: &'static str,
    tooltip: &'static str,
    order: i32,
    is_on: fn(&BrushTransform) -> bool,
    toggle: fn(&mut BrushTransform),
) -> ToolEntry {
    ToolEntry::new(id, icon, tooltip, SECTION)
        .order(order)
        .visible_if(painting)
        .active_style(ToolActiveStyle::Tint)
        .active_if(move |w| w.get_resource::<BrushTransform>().is_some_and(is_on))
        .on_activate(move |w| {
            if let Some(mut x) = w.get_resource_mut::<BrushTransform>() {
                toggle(&mut x);
            }
        })
}

pub(crate) fn register(app: &mut App) {
    app.register_tool(tool("tilemap.brush", "paint-brush", "Brush: paint where you drag (B)", 0, TilemapTool::Brush));
    app.register_tool(tool("tilemap.line", "line-segment", "Line: drag from one cell to another", 1, TilemapTool::Line));
    app.register_tool(tool("tilemap.rect", "rectangle", "Rectangle: drag to fill a box (or Shift+drag)", 2, TilemapTool::Rect));
    app.register_tool(tool("tilemap.fill", "paint-bucket", "Fill: click to fill the connected area", 3, TilemapTool::Fill));
    app.register_tool(tool("tilemap.pick", "eyedropper", "Picker: click a painted tile to make it the brush (I)", 4, TilemapTool::Pick));
    app.register_tool(tool(
        "tilemap.terrain",
        "mountains",
        "Terrain: paint the selected terrain; edges and corners pick themselves",
        4,
        TilemapTool::Terrain,
    ));
    app.register_tool(tool(
        "tilemap.select",
        "selection",
        "Select cells: drag a box, then Ctrl+C / Ctrl+X / Ctrl+V or Delete (M)",
        -1,
        TilemapTool::Select,
    ));
    app.register_tool(
        ToolEntry::new("tilemap.erase", "eraser", "Erase: drag to remove tiles (or Alt+drag)", SECTION)
            .order(5)
            .visible_if(has_tilemap)
            .active_if(|w| mode(w) == Some(ViewportMode::Erase))
            .on_activate(|w| set_mode(w, ViewportMode::Erase)),
    );
    app.register_tool(brush(
        "tilemap.rotate",
        "arrow-clockwise",
        "Rotate the brush 90 degrees (Z)",
        6,
        |x| x.quarter_turns % 4 != 0,
        |x| x.quarter_turns = (x.quarter_turns + 1) % 4,
    ));
    app.register_tool(brush(
        "tilemap.flip_x",
        "arrows-left-right",
        "Flip the brush horizontally",
        7,
        |x| x.flip_x,
        |x| x.flip_x = !x.flip_x,
    ));
    app.register_tool(brush(
        "tilemap.flip_y",
        "arrows-down-up",
        "Flip the brush vertically",
        8,
        |x| x.flip_y,
        |x| x.flip_y = !x.flip_y,
    ));
    // Paint mode is the first thing it checks; outside it there is no key to take.
    app.add_systems(Update, tool_shortcuts.run_if(crate::paint_mode_on));
    // Which layer strokes go to, while painting. The panel's highlighted row
    // says it too, but the panel is often not where you are looking.
    use renzora_shell_api::RenzoraShellExt;
    app.register_shell_status_item(renzora_shell_api::ShellStatusItem {
        id: "tilemap-paint-layer",
        align: renzora_shell_api::ShellStatusAlign::Left,
        order: -18,
        render: paint_layer_status,
    });
}

/// "Painting: Level / Base" while a paint tool is live, nothing otherwise.
fn paint_layer_status(world: &World) -> Vec<renzora_shell_api::ShellStatusSegment> {
    if !world.get_resource::<crate::TilemapPaintMode>().is_some_and(|p| p.active) {
        return Vec::new();
    }
    let Some(tilemap) = world.get_resource::<ActiveTilemap>().and_then(|a| a.0) else { return Vec::new() };
    let name = |e: Entity| world.get::<Name>(e).map(|n| n.as_str().to_string());
    let layer = world
        .get_resource::<crate::ActivePaintLayer>()
        .and_then(|a| a.0)
        .and_then(name)
        .unwrap_or_else(|| "Base".to_string());
    let text = match name(tilemap) {
        Some(map) => format!("Painting: {map} / {layer}"),
        None => format!("Painting: {layer}"),
    };
    vec![renzora_shell_api::ShellStatusSegment::new("stack", text, [150, 150, 164])]
}

/// B for the brush, I for the picker and M for select while painting, the
/// tools reached for mid-stroke. Fixed keys like Z's rotate, and only in Paint mode over the
/// 2D view with no text field taking keys, so they never shadow the editor's
/// own bindings (G is Grab, L is taken). No other tool has a free letter.
fn tool_shortcuts(
    keys: Res<ButtonInput<KeyCode>>,
    paint: Res<crate::TilemapPaintMode>,
    viewport: Option<Res<renzora_viewport_api::ViewportState>>,
    focus: Option<Res<renzora_project_api::InputFocusState>>,
    mut tool: ResMut<TilemapTool>,
    mut settings: Option<ResMut<ViewportSettings>>,
) {
    if !paint.active || !viewport.is_some_and(|v| v.hovered) || focus.is_some_and(|f| f.ui_wants_keyboard) {
        return;
    }
    let modifier = [
        KeyCode::ControlLeft,
        KeyCode::ControlRight,
        KeyCode::AltLeft,
        KeyCode::AltRight,
        KeyCode::ShiftLeft,
        KeyCode::ShiftRight,
    ]
    .iter()
    .any(|k| keys.pressed(*k));
    if modifier {
        return;
    }
    let pick = if keys.just_pressed(KeyCode::KeyB) {
        TilemapTool::Brush
    } else if keys.just_pressed(KeyCode::KeyI) {
        TilemapTool::Pick
    } else if keys.just_pressed(KeyCode::KeyM) {
        // M for marquee, as image editors have it.
        TilemapTool::Select
    } else {
        return;
    };
    *tool = pick;
    // From Erase, a tool key goes back to painting with that tool.
    if let Some(s) = settings.as_mut() {
        if s.viewport_mode != ViewportMode::Paint {
            s.viewport_mode = ViewportMode::Paint;
        }
    }
}
