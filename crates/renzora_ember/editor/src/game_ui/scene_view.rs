//! Editing game UI in the Scene viewport.
//!
//! Game UI is drawn by the viewport's own camera, over the scene, exactly as
//! the game will draw it. This is the layer the viewport lays over that
//! picture for editing it: the selection boxes and their handles, the hover
//! outline and the drop feedback, all from `overlay.rs`, driven by the same
//! `interaction.rs` the UI Editor panel used.
//!
//! **Design space is the viewport's picture.** Every canvas is drawn into the
//! viewport's render target, so the geometry snapshot measures in its pixels,
//! and this layer covers the picture with a zoom of on-screen pixels per
//! target pixel. One space for all canvases is what lets a click land on
//! whichever is in front.
//!
//! **The scene keeps the pointer unless the UI wants it.** The layer passes
//! the pointer through, and only claims a press (through `OverlayHover2d`,
//! which the 2D and 3D pickers both honour) while the cursor is over a node
//! that paints something, the selected node, or a handle. Anywhere else a click
//! picks the scene behind the UI, as it would with no UI at all.

use bevy::prelude::*;
use bevy::ui::ComputedNode;

use renzora_editor_api::EditorSelection;
use renzora_ember::font::EmberFonts;
use renzora_ember::interaction::PASS_THROUGH;
use renzora_ember::reactive::tracked::bind_display;
use renzora_ember::reactive::Rx;
use renzora_ember::{UiCursor, UiInteraction};
use renzora_project_api::SplashState;
use renzora_viewport_api::OverlayHover2d;

use crate::game_ui::overlay::{CanvasHandle, CanvasHitLayer};
use crate::game_ui::NativeCanvasState;

/// This layer's name in `OverlayHover2d`.
const OWNER: &str = "game_ui";

/// The layer laid over the viewport's picture.
#[derive(Component)]
pub(crate) struct ViewportUiLayer;

pub(crate) fn register(app: &mut App) {
    app.init_resource::<OverlayHover2d>().add_systems(
        Update,
        (
            // Before the snapshot, so it measures against this frame's size.
            // After the 2D view's pan and zoom, which it follows.
            fit_to_viewport
                .after(renzora_viewport_api::Camera2dControlSystems)
                .before(crate::game_ui::geometry::snapshot_widgets),
            claim_pointer.after(crate::game_ui::geometry::track_hover),
        )
            .run_if(in_state(SplashState::Editor))
            .run_if(any_with_component::<ViewportUiLayer>),
    );
}

/// Shown while the scene is being edited with its game UI on: not in Play,
/// where the UI is the game's to use, and not with the viewport's Game UI
/// switch off, where there is no UI drawn to edit.
fn shown(w: &Rx) -> bool {
    let playing = w
        .get_resource::<renzora_project_api::PlayModeState>()
        .is_some_and(|p| p.is_in_play_mode());
    let ui_on = w
        .get_resource::<renzora_viewport_api::ViewportSettings>()
        .is_none_or(|s| s.show_game_ui);
    !playing && ui_on
}

pub(crate) fn build(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let layer = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            PASS_THROUGH,
            ViewportUiLayer,
            Name::new("viewport-ui-layer"),
        ))
        .id();
    bind_display(commands, layer, shown);
    let overlay = crate::game_ui::overlay::build(commands, fonts);
    commands.entity(layer).add_child(overlay);
    layer
}

/// Size design space to the viewport's picture and the zoom to how large it is
/// shown.
///
/// The picture's size comes from the render target, not the panel: a viewport
/// set to render at half resolution has a target half the panel's size, and
/// the UI is laid out in the target.
///
/// In the 2D view the UI is shown inside the game window's outline instead
/// (see `GameUiWorldView`), so design space is the game window's pixels and
/// the hit layer is moved onto that outline as the scene is panned and zoomed.
/// Everything the overlay draws and hits is measured from the hit layer, so
/// that one rectangle is all that has to follow the camera.
#[allow(clippy::too_many_arguments)]
fn fit_to_viewport(
    mut state: ResMut<NativeCanvasState>,
    layer: Query<&ComputedNode, With<ViewportUiLayer>>,
    mut hit: Query<&mut Node, With<CanvasHitLayer>>,
    target: Option<Res<renzora_project_api::ViewportRenderTarget>>,
    images: Res<Assets<Image>>,
    ui_scale: Option<Res<bevy::ui::UiScale>>,
    world_view: Option<Res<renzora_ember::game_ui::draw2d::GameUiWorldView>>,
    cameras: Query<(&Transform, &Projection)>,
) {
    let Ok(cn) = layer.single() else { return };
    let Some(size) = target
        .as_ref()
        .and_then(|t| t.image.as_ref())
        .and_then(|h| images.get(h))
        .map(|i| i.size().as_vec2())
    else {
        return;
    };
    let shown = cn.size() * cn.inverse_scale_factor();
    if size.x < 1.0 || size.y < 1.0 || shown.x < 1.0 {
        return;
    }
    // On-screen pixels per pixel of the viewport's picture.
    let per_pixel = shown / size;

    // Where the game window's corners land in the viewport, in the 2D view.
    //
    // Worked out from the camera's transform and projection as they are now,
    // just after the 2D view's controls moved them, rather than from the
    // camera's computed matrices: those are only brought up to date later in
    // the frame, and the outline would trail the zoom by a frame.
    let window = world_view.as_ref().and_then(|w| {
        let (transform, projection) = cameras.get(w.camera?).ok()?;
        let Projection::Orthographic(ortho) = projection else { return None };
        let mut ortho = ortho.clone();
        bevy::camera::CameraProjection::update(&mut ortho, size.x, size.y);
        let area = ortho.area;
        if area.width() <= 0.0 || area.height() <= 0.0 {
            return None;
        }
        let eye = transform.translation.truncate();
        // A world point to the picture's pixels, y down.
        let to_picture = |p: Vec2| {
            let local = p - eye;
            Vec2::new(
                (local.x - area.min.x) / area.width() * size.x,
                (area.max.y - local.y) / area.height() * size.y,
            )
        };
        let extent = w.size.as_vec2();
        let top_left = to_picture(Vec2::ZERO);
        let bottom_right = to_picture(Vec2::new(extent.x, -extent.y));
        Some((extent, top_left * per_pixel, (bottom_right - top_left) * per_pixel))
    });

    let (design, zoom, frame) = match window {
        Some((extent, at, span)) if span.x > 0.0 => (extent, span.x / extent.x, Some((at, span))),
        _ => {
            let scale = ui_scale.map(|s| s.0).unwrap_or(1.0).max(0.001);
            let design = size / scale;
            (design, shown.x / design.x, None)
        }
    };
    if state.canvas_width != design.x || state.canvas_height != design.y || state.zoom != zoom {
        state.canvas_width = design.x;
        state.canvas_height = design.y;
        state.zoom = zoom;
    }

    let (left, top, width, height) = match frame {
        Some((at, span)) => (Val::Px(at.x), Val::Px(at.y), Val::Px(span.x), Val::Px(span.y)),
        None => (Val::Px(0.0), Val::Px(0.0), Val::Percent(100.0), Val::Percent(100.0)),
    };
    for mut node in &mut hit {
        if node.left != left || node.top != top || node.width != width || node.height != height {
            node.left = left;
            node.top = top;
            node.width = width;
            node.height = height;
        }
    }
}

/// Say whether the UI has the pointer, so the viewport's pickers leave a press
/// here to `interaction.rs`.
fn claim_pointer(
    state: Res<NativeCanvasState>,
    hit: Query<&UiCursor, With<CanvasHitLayer>>,
    // The point editing bar's buttons too, or a press on one also reached the
    // scene behind it.
    handles: Query<&UiInteraction, Or<(With<CanvasHandle>, With<crate::game_ui::overlay::PointEditButton>)>>,
    selection: Option<Res<EditorSelection>>,
    mut hover: ResMut<OverlayHover2d>,
) {
    let on_handle = handles.iter().any(|i| *i != UiInteraction::None);
    let over = hit.single().ok().filter(|c| c.cursor_over).and_then(|c| c.normalized);
    let on_selected = over.is_some_and(|n| {
        let p = Vec2::new((n.x + 0.5) * state.canvas_width, (n.y + 0.5) * state.canvas_height);
        let selected = selection.as_ref().and_then(|s| s.get());
        state.widgets.iter().any(|g| {
            Some(g.entity) == selected && p.x >= g.x && p.x <= g.x + g.width && p.y >= g.y && p.y <= g.y + g.height
        })
    });
    let hot = on_handle || state.busy || (over.is_some() && (state.hovered.is_some() || on_selected));
    if hover.has(OWNER) != hot {
        hover.set(OWNER, hot);
    }
}
