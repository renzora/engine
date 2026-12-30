//! Render-resolution scale for the runtime.
//!
//! The active game camera is redirected to render into an **offscreen image
//! sized `final_scale ×` the LOGICAL window**, and a window-facing blit camera
//! upscales that image to fill the OS window with the UI composited on top at
//! native resolution. `final_scale` is the project's `[rendering] render_scale`
//! (a fraction of the design/logical window) times the per-camera
//! [`renzora_scene_api::CameraRenderResolution`] (Full/Half/Quarter).
//!
//! **Sizing off the LOGICAL window is deliberate — it makes the DPI fix free.**
//! At `render_scale = 1.0` the offscreen is the *design* resolution (e.g.
//! 1280×720). On a high-DPI display the physical framebuffer is larger (1920×1008
//! at 150%), so rendering at the design resolution is ~2× fewer pixels — undoing
//! HiDPI pixel-bloat with no per-machine tuning. On a 1.0-DPI display the design
//! resolution *equals* the physical one, so the "offscreen ≥ physical on both
//! axes" gate below renders straight to the window at zero overhead. Raising the
//! slider to/past the display's DPI factor likewise saturates to native — we
//! never super-sample on a weak GPU.
//!
//! **`[rendering] max_pixels` puts a ceiling on the result.** `render_scale` is a
//! fraction of the window, so on its own a bigger window always costs more. With
//! a ceiling the image stops growing once it holds that many pixels, and
//! enlarging the window further only stretches it: the frame rate holds.
//!
//! Runtime-only (added under `!is_editor`); the editor uses its own per-slot
//! viewport render-scale and never reads `[rendering] render_scale`.
//!
//! Composition with [`super::viewport_stretch`]: that plugin redirects the game
//! `Camera2d` and blits at order 999 with a full-window black clear. The two must
//! never be co-active (999's clear would wipe our order-998 output, and in a 3D
//! scene they'd grab different cameras). So this plugin **stands fully down**
//! whenever `[viewport] stretch_mode` is not `Disabled` — hands its camera back to
//! the window and tears its blit down — leaving viewport-stretch as the sole
//! present pass.

use bevy::camera::visibility::RenderLayers;
use bevy::camera::{ClearColorConfig, RenderTarget};
use bevy::image::{Image, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages};
// `bevy::ui` is gone from a lean export that stripped the `ui` capability, and
// the module does not exist to import from — so the gate has to be on the import
// as well as the use, not just on the spawn.
#[cfg(feature = "ui")]
use bevy::ui::IsDefaultUiCamera;
use bevy::window::{PrimaryWindow, WindowResized};

use renzora_scene_api::{CameraRenderResolution, HideInHierarchy};
use renzora_project_api::StretchMode;

use crate::upscale::UpscaleMaterial;

/// Render layer for the upscale blit sprite + camera. Distinct from
/// `viewport_stretch`'s so the two present passes never collide — both are
/// allocated in the contract crate's registry, alongside every offscreen rig's.
use renzora_viewport_api::RENDER_SCALE_BLIT_LAYER as RS_BLIT_LAYER;

/// Marker on the quad that displays the downscaled offscreen image.
#[derive(Component)]
struct RsBlitSprite;

/// Marker on the camera that upscales [`RsBlitSprite`] to the window.
#[derive(Component)]
struct RsBlitCamera;

/// Tracks the offscreen target + blit entities + which game camera we redirected.
#[derive(Resource, Default)]
struct RenderScaleState {
    image: Option<Handle<Image>>,
    size: UVec2,
    sprite: Option<Entity>,
    blit_cam: Option<Entity>,
    /// The game camera currently redirected into `image` (so we can restore it).
    cam: Option<Entity>,
    /// The size last asked for, and how many seconds it has been the same.
    wanted: UVec2,
    still: f32,
    /// Frames until the blit shows `image`, while it still shows the one before.
    unseen: u8,
}

/// Seconds a new size must hold before the image is made again. A window edge
/// being dragged asks for another size every frame, and each one rebuilds every
/// screen-sized buffer the camera has (60 ms a frame where it otherwise took
/// 26). The picture is stretched meanwhile, which costs nothing.
const SETTLE: f32 = 0.15;

/// Frames a new image is drawn into before the window shows it: it is black
/// until the first has gone through.
const UNSEEN_FRAMES: u8 = 3;

pub struct RenderScalePlugin;

impl Plugin for RenderScalePlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(crate::upscale::plugin)
            .init_resource::<RenderScaleState>()
            .add_systems(Update, apply_render_scale);
    }
}

fn on_game_layer(layers: Option<&RenderLayers>) -> bool {
    layers.is_none_or(|l| l.intersects(&RenderLayers::default()))
}

fn make_image(images: &mut Assets<Image>, size: UVec2) -> Handle<Image> {
    let ext = Extent3d {
        width: size.x,
        height: size.y,
        depth_or_array_layers: 1,
    };
    // No CPU copy: only the GPU draws into or samples a render target, and
    // wgpu zero-fills one created without data.
    let mut image = Image::new_uninit(
        ext,
        TextureDimension::D2,
        TextureFormat::Bgra8UnormSrgb,
        bevy::asset::RenderAssetUsages::default(),
    );
    image.texture_descriptor.usage =
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST | TextureUsages::RENDER_ATTACHMENT;
    // Linear sampling: the upscale starts from the blend this gives (see
    // `upscale.wesl`). Pixel art is `viewport_stretch`, which uses nearest.
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor::linear());
    images.add(image)
}

/// The size to draw a `window` (logical) at: `scale` times it, brought down to
/// `max_pixels` in total if it has more (`0` is no limit).
///
/// The limit is on the total, not on the height, because the total is what a
/// frame costs: capped by height, an ultrawide window at "1080" would still
/// draw twice the pixels of a 16:9 one. The window's shape is always kept.
fn drawn_size(window: Vec2, scale: f32, max_pixels: u32) -> UVec2 {
    let size = window * scale;
    let pixels = size.x * size.y;
    let over = max_pixels > 0 && pixels > max_pixels as f32;
    let size = if over { size * (max_pixels as f32 / pixels).sqrt() } else { size };
    size.round().as_uvec2().max(UVec2::ONE)
}

/// Despawn the blit pass and forget the offscreen target. Does *not* restore the
/// game camera's render target — the caller handles that where it has the entity.
fn teardown_blit(commands: &mut Commands, state: &mut RenderScaleState) {
    if let Some(s) = state.sprite.take() {
        commands.entity(s).despawn();
    }
    if let Some(c) = state.blit_cam.take() {
        commands.entity(c).despawn();
    }
    state.image = None;
    state.size = UVec2::ZERO;
    state.cam = None;
}

#[allow(clippy::type_complexity)]
fn apply_render_scale(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut state: ResMut<RenderScaleState>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cams: Query<
        (
            Entity,
            &Camera,
            Option<&CameraRenderResolution>,
            Option<&RenderLayers>,
            &RenderTarget,
        ),
        (
            Without<RsBlitCamera>,
            Or<(With<Camera3d>, With<Camera2d>)>,
        ),
    >,
    mut blit: Query<(&MeshMaterial2d<UpscaleMaterial>, &mut Transform), With<RsBlitSprite>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<UpscaleMaterial>>,
    mut resize_events: MessageReader<WindowResized>,
    project: Option<Res<renzora_project_api::CurrentProject>>,
    time: Res<Time<Real>>,
) {
    let Ok(window) = windows.single() else {
        return;
    };

    // The requested 3D render scale (a fraction of the LOGICAL window) plus whether
    // viewport-stretch is inactive. Read once from the project config; an absent
    // config → native (1.0) with stretch inactive.
    let (mut render_scale, stretch_disabled) = project
        .as_ref()
        .map(|p| {
            (
                p.config.rendering.render_scale,
                p.config.viewport.stretch_mode == StretchMode::Disabled,
            )
        })
        .unwrap_or((1.0, true));
    // A malformed value (0 / negative / NaN from a hand-edited toml) would size a
    // degenerate offscreen; fall back to native, then clamp to a sane band.
    if !render_scale.is_finite() || render_scale <= 0.0 {
        render_scale = 1.0;
    }
    render_scale = render_scale.clamp(0.1, 2.0);

    // Stand fully down while `viewport_stretch` owns the present: it redirects the
    // game `Camera2d` and blits at order 999 with a full-window BLACK clear that
    // would wipe our order-998 output, and in a 3D scene it grabs a *different*
    // camera than we prefer (Camera3d) — so both would blit. Hand our camera back
    // to the window and tear our blit down so exactly one present pass is live.
    if !stretch_disabled {
        if let Some(prev) = state.cam {
            if cams.get(prev).is_ok() {
                crate::camera_target::to_window(&mut commands, prev);
            }
        }
        teardown_blit(&mut commands, &mut state);
        return;
    }

    let win = Vec2::new(window.width(), window.height());
    let phys = window.physical_size();
    if win.x < 1.0 || win.y < 1.0 || phys.x < 1 || phys.y < 1 {
        return;
    }
    let resized = !resize_events.is_empty();
    resize_events.clear();

    // Pick the active game camera we should manage: it must render the default
    // layer and currently target the window (or already be the one we redirected
    // — tracked via `state.cam`). Cameras pointed at some *other* image (editor
    // target, viewport-stretch) are intentionally left alone.
    let mut chosen: Option<(Entity, f32)> = None;
    for (e, cam, res, layers, rt) in cams.iter() {
        if !cam.is_active || !on_game_layer(layers) {
            continue;
        }
        let ours = state.cam == Some(e);
        let on_window = matches!(rt, RenderTarget::Window(_));
        if !ours && !on_window {
            continue;
        }
        chosen = Some((e, res.map(|r| r.0.scale()).unwrap_or(1.0)));
        break;
    }
    let chosen_e = chosen.map(|(e, _)| e);

    // If we previously redirected a different (or now-inactive) camera, hand it
    // back to the window before doing anything else.
    if let Some(prev) = state.cam {
        if Some(prev) != chosen_e && cams.get(prev).is_ok() {
            crate::camera_target::to_window(&mut commands, prev);
        }
    }

    let Some((cam, cam_scale)) = chosen else {
        teardown_blit(&mut commands, &mut state);
        return;
    };

    // Effective scale = project `render_scale` × the per-camera
    // `CameraRenderResolution` (Full/Half/Quarter). Sized off the LOGICAL window,
    // so at `render_scale = 1.0` the offscreen is the *design* resolution
    // (e.g. 1280×720) — which on a high-DPI display is fewer pixels than the
    // physical framebuffer (1920×1008 at 150%). That's the DPI pixel-bloat fix,
    // automatic and free.
    let final_scale = (render_scale * cam_scale).clamp(0.05, 2.0);
    let max_pixels = project.as_ref().map_or(0, |p| p.config.rendering.max_pixels);
    let desired = drawn_size(win, final_scale, max_pixels);

    // Render straight to the window whenever the offscreen would be at least the
    // physical framebuffer on both axes — nothing is saved by an equal-or-larger
    // intermediate, and we deliberately never super-sample on a weak GPU. This is
    // the no-op for a 1.0-DPI display at `render_scale = 1.0` (logical == physical),
    // and the native saturation when the slider is raised to/past the DPI factor.
    //
    // Not with a pixel limit set: there the window may be enlarged past the limit
    // at any moment, and moving the camera off the window is two black frames. So
    // it stays offscreen from the start, at the window's own size.
    let native = desired.x >= phys.x && desired.y >= phys.y;
    let desired = if native { phys } else { desired };
    if native && max_pixels == 0 {
        if state.cam == Some(cam) {
            crate::camera_target::to_window(&mut commands, cam);
        }
        teardown_blit(&mut commands, &mut state);
        return;
    }

    if state.wanted != desired {
        state.wanted = desired;
        state.still = 0.0;
    } else {
        state.still += time.delta_secs();
    }

    // Ensure the offscreen image exists at the right size. A new size is a new
    // image, never a resize of the old one: resized under the same handle, the
    // window kept showing the last frame drawn before the change, with only the
    // UI still moving, until the blit was torn down. Forgetting the camera here
    // is what sends it to the new image below; the blit follows once there is
    // something in it to show.
    let image = match &state.image {
        Some(image) if state.size == desired || state.still < SETTLE => image.clone(),
        _ => {
            let image = make_image(&mut images, desired);
            state.image = Some(image.clone());
            state.size = desired;
            state.cam = None;
            state.unseen = UNSEEN_FRAMES;
            image
        }
    };
    if state.unseen > 0 {
        state.unseen -= 1;
        if state.unseen == 0 {
            let shown = blit.single().ok().and_then(|(m, _)| materials.get_mut(&m.0));
            if let Some(mut material) = shown {
                material.picture = image.clone();
            }
        }
    }

    // Redirect the camera into the offscreen image if we haven't already.
    if state.cam != Some(cam) {
        crate::camera_target::retarget(&mut commands, cam, RenderTarget::Image(image.clone().into()));
        state.cam = Some(cam);
    }

    // Ensure the blit pass exists.
    if state.sprite.is_none() {
        let sprite = commands
            .spawn((
                Mesh2d(meshes.add(Rectangle::new(1.0, 1.0))),
                MeshMaterial2d(materials.add(UpscaleMaterial { picture: image.clone() })),
                Transform::from_xyz(win.x * 0.5, -win.y * 0.5, 0.0).with_scale(win.extend(1.0)),
                RenderLayers::layer(RS_BLIT_LAYER),
                RsBlitSprite,
                Name::new("Render Scale Blit Sprite"),
                // Engine chrome, not scene content. Without it this sprite
                // counted as the scene's 2D drawable, and every 3D game with a
                // render scale below 1 walked its whole hierarchy for 2D draw
                // order each frame (`renzora_engine::sprite_order`).
                HideInHierarchy,
            ))
            .id();
        let blit_cam = commands
            .spawn((
                Camera2d,
                Camera {
                    // After the game camera (0), before viewport_stretch's blit (999).
                    order: 998,
                    clear_color: ClearColorConfig::Custom(Color::BLACK),
                    ..default()
                },
                RenderLayers::layer(RS_BLIT_LAYER),
                RsBlitCamera,
                // Make the window-facing blit the game's default UI camera while
                // it's live, so the FPS overlay / game canvases render on the
                // WINDOW at native res instead of following the 3D camera into the
                // downscaled offscreen (they'd blur). Torn down at native/no-op, and
                // viewport-stretch can't be co-active, so the "exactly one
                // IsDefaultUiCamera" invariant holds. Nothing to claim when the
                // export stripped the UI layer — there is no UI to place.
                #[cfg(feature = "ui")]
                IsDefaultUiCamera,
                Name::new("Render Scale Blit Camera"),
            ))
            .id();
        state.sprite = Some(sprite);
        state.blit_cam = Some(blit_cam);
    } else if resized {
        // Keep the upscaled sprite filling the window. The blit Camera2d shares
        // the engine-wide viewport_origin (0, 1) convention (set by the Camera2d
        // observer in renzora_engine), so the visible region is (0, -win) to
        // (win, 0); centre the sprite within it.
        if let Ok((_, mut transform)) = blit.single_mut() {
            transform.scale = win.extend(1.0);
            transform.translation.x = win.x * 0.5;
            transform.translation.y = -win.y * 0.5;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image_of(target: &RenderTarget) -> AssetId<Image> {
        match target {
            RenderTarget::Image(t) => t.handle.id(),
            other => panic!("the camera is not drawing offscreen: {other:?}"),
        }
    }

    /// Enlarging a capped window must not draw more, whatever its shape.
    #[test]
    fn a_pixel_limit_holds_for_any_window() {
        let limit = 1920 * 1080;
        for window in [Vec2::new(2560.0, 1440.0), Vec2::new(3840.0, 2160.0), Vec2::new(5120.0, 1400.0), Vec2::new(1080.0, 2400.0)] {
            let drawn = drawn_size(window, 1.0, limit);
            let share = (drawn.x * drawn.y) as f32 / limit as f32;
            assert!((share - 1.0).abs() < 0.002, "{window} drew {drawn}");
            let shape = drawn.as_vec2();
            assert!((shape.x / shape.y - window.x / window.y).abs() < 0.01, "{window} drew {drawn}");
        }
        // Below the limit, and with none, nothing changes.
        assert_eq!(drawn_size(Vec2::new(1280.0, 720.0), 1.0, limit), UVec2::new(1280, 720));
        assert_eq!(drawn_size(Vec2::new(3840.0, 2160.0), 1.0, 0), UVec2::new(3840, 2160));
        assert_eq!(drawn_size(Vec2::new(1920.0, 1080.0), 0.5, limit), UVec2::new(960, 540));
    }

    /// With a limit set the camera is offscreen before the window outgrows it,
    /// because the move off the window shows. Without one it draws to the window.
    #[test]
    fn a_pixel_limit_keeps_a_small_window_offscreen() {
        for (max_pixels, offscreen) in [(0, false), (1920 * 1080, true)] {
            let mut app = App::new();
            let mut config = renzora_project_api::ProjectConfig::default();
            config.rendering.max_pixels = max_pixels;
            app.add_plugins((MinimalPlugins, bevy::asset::AssetPlugin::default()))
                .init_asset::<Image>()
            .init_asset::<Mesh>()
            .init_asset::<Shader>()
                .add_message::<WindowResized>()
                .insert_resource(renzora_project_api::CurrentProject { path: "game".into(), config })
                .add_plugins(RenderScalePlugin);
            app.world_mut().spawn((Window::default(), PrimaryWindow));
            let camera = app.world_mut().spawn((Camera3d::default(), RenderTarget::default())).id();
            app.update();
            let target = app.world().get::<RenderTarget>(camera).unwrap();
            assert_eq!(matches!(target, RenderTarget::Image(_)), offscreen);
            if offscreen {
                let image = app.world().resource::<Assets<Image>>().get(image_of(target)).unwrap();
                assert_eq!(image.size(), Window::default().physical_size());
            }
        }
    }

    /// A new size is a new image. The camera moves to it once the size has held,
    /// and the blit a few frames later. Resized in place, the window froze on
    /// the last frame of the old size; swapped at once, on every frame of a
    /// drag, it was black.
    #[test]
    fn a_new_size_is_a_new_image_shown_once_it_is_drawn() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::asset::AssetPlugin::default()))
            .init_asset::<Image>()
            .init_asset::<Mesh>()
            .init_asset::<Shader>()
            // Bevy's window plugin registers this in a real game.
            .add_message::<WindowResized>()
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_millis(20),
            ))
            .insert_resource(renzora_project_api::CurrentProject {
                path: "game".into(),
                config: Default::default(),
            })
            .add_plugins(RenderScalePlugin);
        app.world_mut().spawn((Window::default(), PrimaryWindow));
        let camera = app.world_mut().spawn((Camera3d::default(), RenderTarget::default())).id();

        // One frame at `scale`: the image drawn into, and the one shown.
        let mut frame = |scale: f32| {
            let mut project = app.world_mut().resource_mut::<renzora_project_api::CurrentProject>();
            project.config.rendering.render_scale = scale;
            app.update();
            let world = app.world_mut();
            let drawn = image_of(world.get::<RenderTarget>(camera).unwrap());
            let mut quads = world.query_filtered::<&MeshMaterial2d<UpscaleMaterial>, With<RsBlitSprite>>();
            let material = quads.single(world).unwrap().0.id();
            let shown = world.resource::<Assets<UpscaleMaterial>>().get(material).unwrap();
            (drawn, shown.picture.id())
        };
        let (first, shown) = frame(0.5);
        assert_eq!(first, shown);
        for _ in 0..20 {
            frame(0.5);
        }
        // A drag: another size every frame, and nothing is made again.
        for step in 1..20 {
            assert_eq!(frame(0.5 + step as f32 * 0.01), (first, first));
        }
        // It stops. The camera moves first, the window after it.
        let mut frames = (0..30).map(|_| frame(0.75)).skip_while(|f| f.0 == first);
        let (second, shown) = frames.next().expect("the size held, so it is drawn at");
        assert_eq!(shown, first, "the window waits for the new image to be drawn");
        assert_eq!(frames.last(), Some((second, second)));
    }
}
