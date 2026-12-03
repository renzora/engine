//! Editor-side bevy_ui render target.
//!
//! Spawns a dedicated `Camera2d` that renders bevy_ui to an offscreen
//! image. The canvas tab displays this image directly — what the user
//! sees IS the bevy_ui render, not an egui simulation. The active
//! `UiCanvas`'s `UiTargetCamera` is pointed at this camera in editor
//! edit mode so layout, clipping, theme, and visibility all behave
//! identically to runtime.
//!
//! Architecture mirrors `UiCanvasPreview` (the 3D scene preview) but is
//! UI-only: no Camera3d, no skybox sync, just a 2D camera whose only job
//! is to render the active canvas to a texture.

use bevy::asset::RenderAssetUsages;
use bevy::camera::RenderTarget;
use bevy::image::{Image, ImageSampler};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages};

/// *Initial* resolution of the UI editor render-target image (the default
/// canvas reference). The target is resized to follow the active canvas's
/// reference resolution by [`sync_render_target_to_reference`], so the render
/// is always 1:1 with design space — one design pixel = one texture pixel.
pub const UI_RENDER_WIDTH: u32 = 1280;
pub const UI_RENDER_HEIGHT: u32 = 720;

/// Resource holding the editor's UI render target — the offscreen image and
/// the camera entity that renders bevy_ui to it. Consumers display the render
/// via `image_handle` (a bevy_ui `ImageNode`).
#[derive(Resource)]
pub struct UiCanvasRender {
    pub image_handle: Handle<Image>,
    pub camera_entity: Entity,
    /// Current pixel size of `image_handle`, tracked so the resize system only
    /// reallocates the texture when the reference resolution actually changes.
    pub current_size: UVec2,
}

/// Marker component for the editor's dedicated UI render camera.
#[derive(Component)]
pub struct UiEditorRenderCamera;

/// Startup system — creates the render-target image and spawns the dedicated
/// 2D camera that renders bevy_ui to it.
pub fn setup_ui_canvas_render(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    let size = Extent3d {
        width: UI_RENDER_WIDTH,
        height: UI_RENDER_HEIGHT,
        depth_or_array_layers: 1,
    };

    // No CPU copy: only the GPU draws into or samples a render target, and
    // wgpu zero-fills one created without data.
    let mut image = Image::new_uninit(
        size,
        TextureDimension::D2,
        TextureFormat::Bgra8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.texture_descriptor.usage =
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST | TextureUsages::RENDER_ATTACHMENT;
    image.sampler = ImageSampler::linear();

    let image_handle = images.add(image);

    // Dedicated 2D camera. UI rendering hangs off any active camera with a
    // `Camera` + render target — Camera2d is the lightest setup that
    // satisfies bevy_ui's render graph requirements.
    //
    // Spawned `is_active = false`. `sync_viewport_camera_activation` in
    // `renzora_viewport` flips it on only while the Viewport panel is
    // mounted and its view is set to `ViewportView::Ui`. That's the
    // single source of truth for which of the three viewport-hosted
    // editor cameras (3D / 2D / UI) is rendering at any moment, so the
    // GPU doesn't pay for an unused canvas pass on every frame. The
    // `order = -10` keeps it draw-order-before the editor camera and
    // play-mode camera if they ever happen to be on simultaneously.
    let camera_entity = commands
        .spawn((
            Camera2d,
            Camera {
                clear_color: ClearColorConfig::Custom(Color::srgba(0.08, 0.08, 0.10, 0.0)),
                order: -10,
                is_active: false,
                ..default()
            },
            RenderTarget::Image(image_handle.clone().into()),
            UiEditorRenderCamera,
            renzora_scene_api::IsolatedCamera,
            renzora_scene_api::HideInHierarchy,
            renzora_scene_api::EditorLocked,
            Name::new("UI Editor Render Camera"),
        ))
        .id();

    commands.insert_resource(UiCanvasRender {
        image_handle,
        camera_entity,
        current_size: UVec2::new(UI_RENDER_WIDTH, UI_RENDER_HEIGHT),
    });
}

/// The render target size the active canvas asks for.
fn requested_size(state: &crate::game_ui::NativeCanvasState) -> UVec2 {
    // Clamp to the same bounds the `Ref Width`/`Ref Height` inspector fields
    // allow (1..=7680 × 1..=4320), guarding against a degenerate texture size.
    let w = (state.canvas_width.round() as i64).clamp(1, 7680) as u32;
    let h = (state.canvas_height.round() as i64).clamp(1, 4320) as u32;
    UVec2::new(w, h)
}

/// Run condition for [`sync_render_target_to_reference`]: the target is not
/// the size the canvas asks for, the first thing it checks.
pub(crate) fn render_target_resize_due(
    state: Res<crate::game_ui::NativeCanvasState>,
    render: Option<Res<UiCanvasRender>>,
) -> bool {
    render.is_some_and(|r| r.current_size != requested_size(&state))
}

/// Keep the offscreen render target sized to the **active canvas's reference
/// resolution** so the canvas renders 1:1 — one design pixel maps to one
/// texture pixel — with the global `UiScale` left at its default `1.0`.
///
/// This replaces the old `sync_ui_scale_to_canvas_reference`, which fit a
/// non-default reference (say 1920×1080) into a *fixed* 1280×720 texture by
/// writing the global `UiScale`. Because the editor shell is itself native
/// bevy_ui under the same global `UiScale`, that scaled the entire editor
/// chrome (ribbon, panels, popups) — see issue #55. Sizing the target to the
/// reference instead keeps design-space coordinates lined up everywhere
/// (geometry, overlay handles, drag math all already work in reference space ×
/// zoom) and never touches the chrome.
///
/// The texture is reused via [`Image::resize`]; it only reallocates when the
/// reference changes, which is a rare design-time edit. The display frame
/// stretches this texture to `reference × zoom`, so any size renders cleanly.
pub(crate) fn sync_render_target_to_reference(
    state: Res<crate::game_ui::NativeCanvasState>,
    render: Option<ResMut<UiCanvasRender>>,
    mut images: ResMut<Assets<Image>>,
) {
    let Some(mut render) = render else {
        return;
    };
    let requested = requested_size(&state);
    let (w, h) = (requested.x, requested.y);
    if render.current_size == requested {
        return;
    }
    if let Some(mut image) = images.get_mut(&render.image_handle) {
        image.resize(Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        });
        render.current_size = requested;
    }
}

// Canvas → target-camera assignment now lives entirely in
// `register::sync_ui_canvas_target_camera` (the single authority for both edit
// and play mode). Splitting it across two systems previously caused a
// remove-then-re-add race that could strand a canvas with no target camera,
// bleeding game UI into the editor chrome.
