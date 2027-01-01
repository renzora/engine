//! Every path and example on docs/r1-alpha9/api/viewport.md, compiled. A failure here means the page needs the same change.
#![allow(unused_imports, dead_code, unused_variables)]
use renzora_sdk as renzora;

use renzora::bevy::prelude::*;

// Run conditions and the player's UI scale, at the root.
use renzora::{in_three_view, in_two_view, GameUiScale};

// The module, and its older path.
use renzora::viewport_types;
use renzora::core::viewport_types as core_viewport_types;

// Settings and modes.
use renzora::viewport_types::{
    return_to_select, CameraSettingsState, CollisionGizmoVisibility, EditorCameraSource, LabelScope,
    PhysicsDebugView, ProjectionMode, RenderToggles, SnapSettings, ViewAngleCommand, ViewportGizmoSpace,
    ViewportMode, ViewportModeRegistry, ViewportSettings, ViewportView, VisualizationGroup, VisualizationMode,
};

// Persisted preferences.
use renzora::viewport_types::{EditorPrefs, PersistedViewportSettings, DEFAULT_GRID_COLOR_2D};

// Render target, slots and the editor camera.
use renzora::viewport_types::{
    cover_crop, CameraOrbitSnapshot, EditorCameraMatrix, NavOverlayState, PivotMarkerState, ViewportSlot,
    ViewportState, Viewports, EDITOR_ZOOM_MAX, EDITOR_ZOOM_MIN, VIEWPORT_COUNT,
};

// Render resolution and quality.
use renzora::viewport_types::{GraphicsQuality, QualityGate, RenderResolution, ViewportRenderResolution};

// Redraw, pause and progress.
use renzora::viewport_types::{ViewportHold, ViewportOverlayChanged, ViewportWork, WorkItem};

// Cursor, 2D tools and requests.
use renzora::viewport_types::{
    AssetDropClaimedByUi, Camera2dControlSystems, DropCursorRequest, GuideHover2d, Guides2d, ModalToolActive,
    OverlayHover2d, StretchedView, ViewportBoxSelect2d, ViewportCursorRequest, Zoom2dAction, Zoom2dRequest,
};

// Render layers.
use renzora::viewport_types::{
    IMPORT_MATERIAL_PREVIEW_LAYER, IMPORT_PREVIEW_LAYER, MATERIAL_PREVIEW_2D_LAYER, MATERIAL_PREVIEW_LAYER,
    MATERIAL_THUMBNAIL_LAYER, MATERIAL_VIEWER_LAYER, MODEL_THUMBNAIL_LAYER, MODEL_VIEWER_LAYER,
    PARTICLE_PREVIEW_LAYER, RENDER_SCALE_BLIT_LAYER, SHADER_PREVIEW_LAYER, SHAPE_THUMBNAIL_LAYER,
    SPLASH_CHAMBER_LAYER, STUDIO_PREVIEW_LAYER, SURFACE_PROBE_LAYER, VFX_PREVIEW_LAYER, VIEWPORT_2D_GRID_LAYER_BASE,
    VIEWPORT_3D_GIZMO_LAYER_BASE, VIEWPORT_STRETCH_BLIT_LAYER,
};

// Axis colours.
use renzora::viewport_types::{AXIS_NEG_X, AXIS_NEG_Y, AXIS_NEG_Z, AXIS_X, AXIS_Y, AXIS_Z};

// Sprite picking and outlines.
use renzora::viewport_types::sprite_pick::{
    is_pixel_art, native_size, sprite_alpha_at, sprite_box_hit, sprite_hit, sprite_size,
};
use renzora::viewport_types::outline::{
    image_outline, outline_loops, IsoCube, SpriteOutlines, Traced, MAX_TRACED_PIXELS, OPAQUE,
};

fn ui_scale(world: &mut World) {
    world.resource_mut::<GameUiScale>().set(1.25);
}

fn register_mode(mut registry: ResMut<ViewportModeRegistry>) {
    registry.register(ViewportMode::Sculpt, &[ViewportView::Three]);
}

fn hold(mut hold: ResMut<ViewportHold>, busy: Local<bool>) {
    hold.set("my_plugin_bake", *busy);
}

fn progress(mut work: ResMut<ViewportWork>) {
    let next = Some(WorkItem { id: "my_bake", label: "Baking lightmaps".into(), done: 3, total: 10 });
    if work.differs("my_bake", next.as_ref()) {
        work.set("my_bake", next);
    }
}

use renzora::bevy::camera::visibility::RenderLayers;

fn my_preview_layer() -> RenderLayers {
    RenderLayers::layer(MATERIAL_PREVIEW_LAYER)
}

fn run_conditions(app: &mut App) {
    fn draw_my_3d_gizmo() {}
    fn draw_my_2d_overlay() {}
    app.add_systems(Update, (draw_my_3d_gizmo.run_if(in_three_view), draw_my_2d_overlay.run_if(in_two_view)));
}

fn read_settings(settings: Res<ViewportSettings>) {
    if settings.viewport_view == ViewportView::Two && settings.show_grid_2d {
        let size = settings.grid_size_2d;
    }
}

use renzora::viewport_types::DebugView;

fn show_clusters(world: &mut World, camera: Entity) {
    world.entity_mut(camera).insert(DebugView(VisualizationMode::VgClusters));
}

/// The editor's menu must never tint a game's camera, and a camera's own view
/// comes before the menu's.
#[test]
fn a_game_camera_shows_only_what_it_asks_for() {
    let menu = ViewportSettings { visualization_mode: VisualizationMode::VgLod, ..Default::default() };
    let own = DebugView(VisualizationMode::VgClusters);
    assert_eq!(DebugView::of(None, false, Some(&menu)), VisualizationMode::None);
    assert_eq!(DebugView::of(None, true, Some(&menu)), VisualizationMode::VgLod);
    assert_eq!(DebugView::of(None, true, None), VisualizationMode::None);
    assert_eq!(DebugView::of(Some(&own), false, None), VisualizationMode::VgClusters);
    assert_eq!(DebugView::of(Some(&own), true, Some(&menu)), VisualizationMode::VgClusters);
}

#[test]
fn every_documented_path_resolves() {}
