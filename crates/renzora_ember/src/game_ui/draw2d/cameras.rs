//! The cameras behind every camera game UI is drawn over as 2D, and the
//! routing that points each canvas at them.
//!
//! For each *source* camera (the one a canvas would have been drawn into by
//! bevy_ui) there is:
//!
//! - a **layout camera**: a bare [`Camera`] copying the source's target and
//!   viewport, never active and neither `Camera2d` nor `Camera3d`. Canvases
//!   target it, so bevy_ui lays them out and picks against them in exactly the
//!   space it would have, and draws none of them: bevy_ui only makes a UI pass
//!   for 2D and 3D cameras, and an inactive camera renders nothing at all.
//! - a **draw camera**: a `Camera2d` ordered just after the source, drawing
//!   this pair's render layer into the same target. It has a texture of its
//!   own, cleared to transparent and laid over the target with premultiplied
//!   blending, so the scene underneath is never touched and never tonemapped
//!   twice. Its texture is kept apart from the source's by giving it the
//!   opposite HDR setting: cameras on one target share a texture exactly when
//!   their format and MSAA match, and a transparent clear on a shared texture
//!   would wipe the scene.
//!
//! # In the game window
//!
//! The editor's 2D view shows game UI where the game will: inside the game
//! window's rectangle, panning and zooming with the scene (see
//! [`GameUiWorldView`]). For the camera named there the pair is a *world* pair:
//!
//! - its layout camera lays out in the game window's own pixels (a target of
//!   no surface, just a size), so a canvas is laid out exactly as the game
//!   lays it out, whatever the viewport's size;
//! - its draw camera copies the source camera's view, so the UI sits at world
//!   (0, 0) to (width, -height), on the game window's outline, and moves with
//!   the scene;
//! - a canvas that cannot be drawn as 2D yet is drawn by bevy_ui into an image
//!   of the game window's size, by a third camera, and that image is shown on
//!   the same rectangle. It pans and zooms with the rest, just less sharply.
//!
//! A pair no canvas used this frame is taken down at the end of it.

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::RenderLayers;
use bevy::camera::{CameraOutputMode, CameraUpdateSystems, Hdr, MsaaWriteback, RenderTarget, ScalingMode, Viewport};
use bevy::core_pipeline::tonemapping::{DebandDither, Tonemapping};
use bevy::prelude::*;
use bevy::render::render_resource::{BlendState, Extent3d, TextureDimension, TextureFormat, TextureUsages};
use bevy::render::view::Msaa;
use bevy::sprite::Anchor;
use bevy::ui::{IsDefaultUiCamera, UiTargetCamera};
use bevy::window::{PrimaryWindow, WindowRef};

use renzora_scene_api::{HideInHierarchy, IsolatedCamera};
use renzora_viewport_api::{GAME_UI_DRAW_LAYER_BASE, GAME_UI_DRAW_LAYER_COUNT};

use super::classify::Wants2d;
use super::DrawnAs2d;
use crate::game_ui::UiCanvas;

/// Which camera shows game UI inside the game window's rectangle in the 2D
/// world, and how big that window is. Written by the editor for its 2D view;
/// `camera: None` (the default, and always in a game) draws every canvas over
/// its camera's picture instead.
#[derive(Resource, Default, Clone, Copy, PartialEq, Eq, Debug)]
pub struct GameUiWorldView {
    pub camera: Option<Entity>,
    /// The game window, in its own pixels.
    pub size: UVec2,
}

impl GameUiWorldView {
    fn shows(&self, source: Option<Entity>) -> Option<UVec2> {
        (self.camera.is_some() && self.camera == source && self.size.x > 0 && self.size.y > 0).then_some(self.size)
    }
}

/// On a canvas laid out in the game window's pixels and shown in the 2D world
/// (see [`GameUiWorldView`]). The editor reads it to size the canvas against
/// the game window rather than the viewport.
#[derive(Component, Clone, Copy, Debug)]
pub struct InGameWindow;

/// The parts a world pair has beyond a screen pair's.
struct WorldParts {
    /// Draws, with bevy_ui, the canvases that cannot be drawn as 2D.
    image_camera: Entity,
    image: Handle<Image>,
    /// Shows that image on the game window's rectangle.
    sprite: Entity,
    size: UVec2,
    /// Set by any canvas routed to the image camera this frame.
    image_used: bool,
    /// What the layout camera targets: the game window's size times
    /// `detail`, at a scale factor of `detail`. It holds no pixels and never
    /// reaches the GPU; only its size and scale are read.
    layout_image: Handle<Image>,
    /// How many physical pixels a design pixel is laid out at (see
    /// [`detail_for`]). Text is rasterized at this scale, so it stays sharp
    /// when the view is zoomed in; layout is in design pixels whatever it is.
    detail: f32,
}

/// The layout detail for a view zoomed to `scale` (an orthographic
/// projection's scale; below 1 is zoomed in): the next power of two of the
/// zoom, from 1 to 4.
///
/// At scale 1 text was rasterized at the game window's own resolution and
/// then magnified with everything else, so it went soft as the view zoomed in
/// while the shapes around it stayed sharp. Powers of two, so a steady zoom
/// re-rasterizes text only at a few steps, not on every wheel notch.
fn detail_for(scale: f32) -> f32 {
    // NaN and a zero or negative scale too.
    if scale.is_nan() || scale <= 0.0 {
        return 1.0;
    }
    (1.0 / scale).clamp(1.0, 4.0).log2().ceil().exp2()
}

/// The image a world pair's layout camera targets: `size` times `detail`.
fn layout_image(size: UVec2, detail: f32) -> Image {
    let mut image = Image::new_uninit(
        layout_extent(size, detail),
        TextureDimension::D2,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD,
    );
    image.texture_descriptor.usage = TextureUsages::RENDER_ATTACHMENT;
    image
}

fn layout_extent(size: UVec2, detail: f32) -> Extent3d {
    let physical = (size.as_vec2() * detail).round().as_uvec2().max(UVec2::ONE);
    Extent3d { width: physical.x, height: physical.y, depth_or_array_layers: 1 }
}

fn layout_target(handle: &Handle<Image>, detail: f32) -> RenderTarget {
    RenderTarget::Image(bevy::camera::ImageRenderTarget { handle: handle.clone(), scale_factor: detail })
}

/// One source camera's layout and draw cameras.
struct Pair {
    source: Entity,
    layout: Entity,
    draw: Entity,
    layer: usize,
    /// Set by any canvas routed through this pair this frame.
    used: bool,
    /// Made this frame: the draw camera has not copied its source's view yet.
    fresh: bool,
    world: Option<WorldParts>,
}

/// The layout and draw cameras of every camera game UI is drawn over as 2D.
///
/// Public for the editor, which chooses each canvas's camera itself and has to
/// recognise a canvas already routed through one of these as pointed at the
/// right camera (see [`Self::routes_to`]); otherwise it would point the canvas
/// back at the source every frame.
#[derive(Resource, Default)]
pub struct GameUiLayoutCameras {
    pairs: Vec<Pair>,
}

impl GameUiLayoutCameras {
    /// The source camera a canvas aimed at `camera` is drawn over, if
    /// `camera` is one of the cameras standing in for a source.
    pub fn source_of(&self, camera: Entity) -> Option<Entity> {
        self.pairs
            .iter()
            .find(|p| p.layout == camera || p.world.as_ref().is_some_and(|w| w.image_camera == camera))
            .map(|p| p.source)
    }

    /// Whether a canvas whose target is `existing` is already drawn over
    /// `source`: aimed at it directly, or at a camera standing in for it.
    pub fn routes_to(&self, existing: Entity, source: Entity) -> bool {
        existing == source || self.source_of(existing) == Some(source)
    }

    /// The layout detail of the world pair drawing on `layer` (see
    /// [`GameUiWorldView`]), or `None` when that layer's UI is drawn over a
    /// camera's picture instead of in the 2D world. A UI box's world position
    /// divided by this is where it sits in the 2D view's world.
    pub(crate) fn world_detail(&self, layer: usize) -> Option<f32> {
        self.pairs.iter().find(|p| p.layer == layer).and_then(|p| p.world.as_ref()).map(|w| w.detail)
    }

    fn is_ours(&self, e: Entity) -> bool {
        self.pairs.iter().any(|p| {
            p.layout == e || p.draw == e || p.world.as_ref().is_some_and(|w| w.image_camera == e)
        })
    }
}

/// On a layout camera.
#[derive(Component)]
pub(crate) struct UiLayoutCamera;

/// On a draw camera.
#[derive(Component)]
pub(crate) struct UiDrawCamera;

/// On the camera drawing a world pair's bevy_ui canvases into an image.
#[derive(Component)]
pub(crate) struct UiImageCamera;

/// Whether a canvas drawn as 2D had its camera chosen for it (`Some`, by the
/// editor or a script setting `UiTargetCamera`) or takes the default UI camera
/// (`None`). Remembered because once the canvas points at a layout camera, its
/// `UiTargetCamera` no longer says which it was.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DrawSource(Option<Entity>);

/// A camera game UI could be drawn over: a 2D or 3D camera that is not one
/// of ours.
type SourceFilter = (
    Or<(With<Camera2d>, With<Camera3d>)>,
    Without<UiDrawCamera>,
    Without<UiLayoutCamera>,
    Without<UiImageCamera>,
);

type SourceQuery<'w, 's> =
    Query<'w, 's, (Entity, &'static Camera, &'static RenderTarget, Has<Hdr>, Has<IsDefaultUiCamera>), SourceFilter>;

pub(crate) fn register(app: &mut App) {
    app.init_resource::<GameUiLayoutCameras>()
        .init_resource::<GameUiWorldView>()
        .add_systems(
            PostUpdate,
            (
                route_canvases
                    .before(CameraUpdateSystems)
                    .before(bevy::ui::UiSystems::Prepare)
                    .run_if(any_with_component::<UiCanvas>),
                follow_views
                    .after(route_canvases)
                    .before(CameraUpdateSystems)
                    .run_if(|pairs: Res<GameUiLayoutCameras>| !pairs.pairs.is_empty()),
            ),
        )
        // In `Last`, after anything that switches a source camera on or off
        // for the frame (the editor's redraw gate), so the draw camera renders
        // on exactly the frames its source does. One that ran alone would
        // blend the UI over a picture that already has it, a little brighter
        // every frame.
        .add_systems(Last, mirror_cameras.run_if(|pairs: Res<GameUiLayoutCameras>| !pairs.pairs.is_empty()));
}

/// Point each canvas at the camera it is laid out with: its source's layout
/// camera when it can be drawn as 2D, a world pair's image camera when it
/// cannot but is shown in the game window, and its source itself otherwise.
#[allow(clippy::too_many_arguments)]
pub(crate) fn route_canvases(
    mut commands: Commands,
    mut pairs: ResMut<GameUiLayoutCameras>,
    world: Res<GameUiWorldView>,
    mut images: ResMut<Assets<Image>>,
    canvases: Query<(
        Entity,
        &UiCanvas,
        Option<&UiTargetCamera>,
        Option<&DrawSource>,
        Has<Wants2d>,
        Option<&DrawnAs2d>,
        Has<InGameWindow>,
    )>,
    sources: SourceQuery,
    primary: Query<Entity, With<PrimaryWindow>>,
) {
    let default_camera = default_ui_camera(&sources, primary.iter().next());
    for (canvas, settings, target, remembered, wants, drawn, in_window) in &canvases {
        if settings.is_world() {
            continue;
        }
        let existing = target.map(|t| t.entity());
        let (source, chosen) = match existing {
            Some(t) if pairs.source_of(t).is_some() => match remembered {
                Some(DrawSource(Some(s))) => (Some(*s), true),
                _ => (default_camera, false),
            },
            Some(t) => (Some(t), true),
            None => (default_camera, false),
        };
        let window = world.shows(source);

        // The camera to aim at, and the layer it is drawn on when drawn as 2D.
        let routed: Option<(Entity, Option<usize>)> = source
            .and_then(|s| sources.get(s).ok())
            .and_then(|(s, camera, render_target, hdr, _)| {
                if !wants && window.is_none() {
                    return None;
                }
                let index = ensure_pair(&mut pairs, &mut commands, &mut images, s, camera, render_target, hdr, window)?;
                let pair = &mut pairs.pairs[index];
                pair.used = true;
                match (&mut pair.world, wants) {
                    (_, true) => Some((pair.layout, Some(pair.layer))),
                    (Some(parts), false) => {
                        parts.image_used = true;
                        Some((parts.image_camera, None))
                    }
                    (None, false) => None,
                }
            });

        let mut ec = commands.entity(canvas);
        match routed {
            Some((camera, layer)) => {
                if existing != Some(camera) {
                    ec.insert(UiTargetCamera(camera));
                }
                let source_marker = DrawSource(chosen.then_some(source).flatten());
                if remembered != Some(&source_marker) {
                    ec.insert(source_marker);
                }
                match layer {
                    Some(layer) if drawn.map(|d| d.layer) != Some(layer) => {
                        ec.insert(DrawnAs2d { layer });
                    }
                    None if drawn.is_some() => {
                        ec.remove::<DrawnAs2d>();
                    }
                    _ => {}
                }
            }
            None => {
                // Back to bevy_ui: aim at the source itself again, or at no
                // camera when it was the default.
                if existing.is_some_and(|t| pairs.source_of(t).is_some()) {
                    match (chosen, source) {
                        (true, Some(s)) => {
                            ec.insert(UiTargetCamera(s));
                        }
                        _ => {
                            ec.remove::<UiTargetCamera>();
                        }
                    }
                }
                if drawn.is_some() {
                    ec.remove::<DrawnAs2d>();
                }
                if remembered.is_some() {
                    ec.remove::<DrawSource>();
                }
            }
        }
        let shown_in_window = routed.is_some() && window.is_some();
        if shown_in_window && !in_window {
            ec.insert(InGameWindow);
        } else if !shown_in_window && in_window {
            ec.remove::<InGameWindow>();
        }
    }
}

/// The camera a canvas with no target of its own is drawn over, the way
/// bevy_ui chooses it: the one marked [`IsDefaultUiCamera`], else the active
/// camera with the highest order on the primary window. Worked out here
/// rather than with bevy_ui's own `DefaultUiCamera` because that would count
/// the draw cameras, which are ordered above everything they draw over.
fn default_ui_camera(sources: &SourceQuery, primary: Option<Entity>) -> Option<Entity> {
    if let Some((e, ..)) = sources.iter().find(|(.., marked)| *marked) {
        return Some(e);
    }
    sources
        .iter()
        .filter(|(_, camera, target, ..)| {
            camera.is_active
                && match target {
                    RenderTarget::Window(WindowRef::Primary) => true,
                    RenderTarget::Window(WindowRef::Entity(w)) => primary == Some(*w),
                    _ => false,
                }
        })
        .max_by_key(|(_, camera, ..)| camera.order)
        .map(|(e, ..)| e)
}

/// The index of the pair for `source` (a world pair when `window` is given),
/// made if it has none. `None` once every layer is taken, which leaves the
/// canvas on bevy_ui.
#[allow(clippy::too_many_arguments)]
fn ensure_pair(
    pairs: &mut GameUiLayoutCameras,
    commands: &mut Commands,
    images: &mut Assets<Image>,
    source: Entity,
    camera: &Camera,
    target: &RenderTarget,
    source_hdr: bool,
    window: Option<UVec2>,
) -> Option<usize> {
    if pairs.is_ours(source) {
        return None;
    }
    if let Some(index) = pairs.pairs.iter().position(|p| p.source == source && p.world.is_some() == window.is_some()) {
        return Some(index);
    }
    let layer = (0..GAME_UI_DRAW_LAYER_COUNT).find(|i| pairs.pairs.iter().all(|p| p.layer != *i))?;
    let layers = RenderLayers::layer(GAME_UI_DRAW_LAYER_BASE + layer);

    let layout_image_handle = window.map(|size| images.add(layout_image(size, 1.0)));
    let layout = match (window, &layout_image_handle) {
        // The game window's pixels: no surface, just its size, at the detail
        // `follow_views` sets from the view's zoom.
        (Some(_), Some(handle)) => commands.spawn((
            Camera { is_active: false, order: camera.order, ..default() },
            layout_target(handle, 1.0),
        )),
        _ => commands.spawn((
            Camera { is_active: false, order: camera.order, viewport: camera.viewport.clone(), ..default() },
            target.clone(),
        )),
    }
    .insert((
        // `camera_system` sizes every camera through its projection, and it
        // is that sizing bevy_ui lays out against.
        Projection::Orthographic(OrthographicProjection::default_2d()),
        UiLayoutCamera,
        IsolatedCamera,
        HideInHierarchy,
    ))
    .id();

    let projection = match window {
        // Replaced by the source's own view on the first mirror.
        Some(_) => Projection::Orthographic(OrthographicProjection::default_2d()),
        None => Projection::Orthographic(OrthographicProjection {
            viewport_origin: Vec2::new(0.0, 1.0),
            scaling_mode: draw_scaling(camera),
            ..OrthographicProjection::default_2d()
        }),
    };
    let mut draw = commands.spawn((
        Camera2d,
        Camera {
            is_active: camera.is_active,
            order: camera.order + 1,
            viewport: camera.viewport.clone(),
            clear_color: ClearColorConfig::Custom(Color::NONE),
            msaa_writeback: MsaaWriteback::Off,
            output_mode: CameraOutputMode::Write {
                blend_state: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                clear_color: ClearColorConfig::None,
            },
            ..default()
        },
        target.clone(),
        projection,
        layers.clone(),
        // The UI is drawn in the colours it was given, as bevy_ui draws it:
        // no tone curve, no dithering, and edges smoothed by the shapes
        // themselves.
        Tonemapping::None,
        DebandDither::Disabled,
        Msaa::Off,
        UiDrawCamera,
        IsolatedCamera,
        HideInHierarchy,
    ));
    if !source_hdr {
        draw.insert(Hdr);
    }
    let draw = draw.id();

    let world = window.zip(layout_image_handle).map(|(size, layout_image)| {
        let image = images.add(window_image(size));
        let image_camera = commands
            .spawn((
                Camera2d,
                Camera {
                    is_active: false,
                    // Before every camera that could show its image.
                    order: -100 - layer as isize,
                    clear_color: ClearColorConfig::Custom(Color::NONE),
                    ..default()
                },
                RenderTarget::Image(image.clone().into()),
                // bevy_ui only: a 2D camera would otherwise draw the scene's
                // sprites and shapes into the image too.
                RenderLayers::none(),
                Msaa::Off,
                UiImageCamera,
                IsolatedCamera,
                HideInHierarchy,
            ))
            .id();
        let sprite = commands
            .spawn((
                Sprite { image: image.clone(), custom_size: Some(size.as_vec2()), ..default() },
                Anchor::TOP_LEFT,
                // Behind the canvases drawn as shapes.
                Transform::from_xyz(0.0, 0.0, -1.0),
                layers.clone(),
                HideInHierarchy,
            ))
            .id();
        WorldParts { image_camera, image, sprite, size, image_used: false, layout_image, detail: 1.0 }
    });

    pairs.pairs.push(Pair { source, layout, draw, layer, used: false, fresh: true, world });
    Some(pairs.pairs.len() - 1)
}

/// The image a world pair's bevy_ui canvases are drawn into.
fn window_image(size: UVec2) -> Image {
    // No CPU copy: only the GPU draws into or samples a render target, and
    // wgpu zero-fills one created without data.
    let mut image = Image::new_uninit(
        Extent3d { width: size.x.max(1), height: size.y.max(1), depth_or_array_layers: 1 },
        TextureDimension::D2,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.texture_descriptor.usage =
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST | TextureUsages::RENDER_ATTACHMENT;
    image
}

/// One world unit per physical pixel of the source's viewport: the units
/// bevy_ui lays out in, so a box's place and size go across unchanged.
fn draw_scaling(source: &Camera) -> ScalingMode {
    let size = source.physical_viewport_size().unwrap_or(UVec2::ONE).max(UVec2::ONE).as_vec2();
    ScalingMode::Fixed { width: size.x, height: size.y }
}

/// Whether two targets are the same surface. `RenderTarget` has no
/// `PartialEq`, and writing one back unchanged would still mark the camera
/// changed every frame.
fn same_target(a: &RenderTarget, b: &RenderTarget) -> bool {
    match (a, b) {
        (RenderTarget::Window(x), RenderTarget::Window(y)) => match (x, y) {
            (WindowRef::Primary, WindowRef::Primary) => true,
            (WindowRef::Entity(a), WindowRef::Entity(b)) => a == b,
            _ => false,
        },
        (RenderTarget::Image(x), RenderTarget::Image(y)) => x.handle == y.handle && x.scale_factor == y.scale_factor,
        (RenderTarget::TextureView(x), RenderTarget::TextureView(y)) => x == y,
        (RenderTarget::None { size: x }, RenderTarget::None { size: y }) => x == y,
        _ => false,
    }
}

/// Whether two viewports cover the same pixels. `Viewport` has no
/// `PartialEq` either.
fn same_viewport(a: &Option<Viewport>, b: &Option<Viewport>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.physical_position == b.physical_position && a.physical_size == b.physical_size && a.depth == b.depth
        }
        _ => false,
    }
}

type DrawCameras<'w, 's> = Query<
    'w,
    's,
    (&'static mut Camera, &'static mut RenderTarget, &'static mut Projection),
    (With<UiDrawCamera>, Without<UiLayoutCamera>, Without<UiImageCamera>),
>;

/// Give each world pair's draw camera its source's view for this frame.
///
/// Before `CameraUpdateSystems`, which turns a camera's projection into the
/// matrix it renders with: a view copied any later (in `Last`, with the rest
/// of [`mirror_cameras`]) is drawn with last frame's zoom and this frame's
/// place, and the UI jumps for a frame whenever the view is zoomed. The
/// sources are moved in `Update`, so their transforms are already final here,
/// and as root cameras their global transform is their transform.
///
/// It also sets the layout detail from the view's zoom (see [`detail_for`]).
/// The UI is then laid out `detail` times larger in world units, so the view
/// copied to the draw camera is scaled by the same amount: placed `detail`
/// times further out and zoomed `detail` times further back, it frames the UI
/// exactly as the source frames the game window. The layout, the text and the
/// view all change in this frame, so a step in detail shows no jump.
#[allow(clippy::type_complexity)]
fn follow_views(
    mut pairs: ResMut<GameUiLayoutCameras>,
    mut images: ResMut<Assets<Image>>,
    sources: Query<(Ref<Transform>, Ref<Projection>, &Camera), SourceFilter>,
    mut draws: Query<
        (&mut Projection, &mut Transform, &mut GlobalTransform),
        (With<UiDrawCamera>, Without<UiLayoutCamera>, Without<UiImageCamera>),
    >,
    mut layouts: Query<
        (&mut RenderTarget, &mut Projection),
        (With<UiLayoutCamera>, Without<UiDrawCamera>, Without<UiImageCamera>),
    >,
    mut sprites: Query<&mut Transform, (With<Sprite>, Without<Camera>, Without<UiDrawCamera>)>,
) {
    for pair in pairs.pairs.iter_mut() {
        let Some(parts) = pair.world.as_mut() else { continue };
        let fresh = std::mem::take(&mut pair.fresh);
        let (Ok((transform, projection, _)), Ok((mut draw_projection, mut draw_transform, mut draw_global))) =
            (sources.get(pair.source), draws.get_mut(pair.draw))
        else {
            continue;
        };

        let zoom = match projection.as_ref() {
            Projection::Orthographic(ortho) => ortho.scale,
            _ => 1.0,
        };
        let detail = detail_for(zoom);
        let detail_changed = detail != parts.detail;
        if detail_changed {
            parts.detail = detail;
            if let Some(mut image) = images.get_mut(&parts.layout_image) {
                image.resize(layout_extent(parts.size, detail));
            }
            if let Ok((mut target, mut layout_projection)) = layouts.get_mut(pair.layout) {
                *target = layout_target(&parts.layout_image, detail);
                // `camera_system` re-reads a target's size and scale only when
                // the camera, its projection or its viewport changed, or an
                // image event names the target; a new `RenderTarget` is none
                // of those, and the resized image's event comes a frame late.
                // Until then the UI is laid out at the old detail under a
                // view already scaled for the new one: one frame of the whole
                // UI drawn at twice or half its size whenever the zoom
                // crossed a step.
                layout_projection.set_changed();
            }
            if let Ok(mut sprite) = sprites.get_mut(parts.sprite) {
                sprite.scale = Vec3::new(detail, detail, 1.0);
            }
        }

        if fresh || detail_changed || projection.is_changed() {
            let mut scaled = (*projection).clone();
            if let Projection::Orthographic(ortho) = &mut scaled {
                ortho.scale *= detail;
            }
            *draw_projection = scaled;
        }
        if fresh || detail_changed || transform.is_changed() {
            let mut scaled = *transform;
            scaled.translation.x *= detail;
            scaled.translation.y *= detail;
            *draw_transform = scaled;
            *draw_global = GlobalTransform::from(scaled);
        }
    }
}

/// Keep each pair matching its source, and take down the pairs no canvas
/// used this frame or whose source is gone.
#[allow(clippy::too_many_arguments)]
fn mirror_cameras(
    mut commands: Commands,
    mut pairs: ResMut<GameUiLayoutCameras>,
    world: Res<GameUiWorldView>,
    mut images: ResMut<Assets<Image>>,
    sources: Query<(&Camera, &RenderTarget), SourceFilter>,
    mut layouts: Query<(&mut Camera, &mut RenderTarget), (With<UiLayoutCamera>, Without<UiDrawCamera>, Without<UiImageCamera>)>,
    mut draws: DrawCameras,
    mut image_cameras: Query<&mut Camera, (With<UiImageCamera>, Without<UiLayoutCamera>, Without<UiDrawCamera>)>,
    mut sprites: Query<&mut Sprite>,
    mut copies: Query<(&RenderLayers, &mut Mesh2d), With<super::paint::UiDrawProxyOf>>,
) {
    pairs.pairs.retain_mut(|pair| {
        let source = sources.get(pair.source).ok();
        let Some((camera, target)) = source.filter(|_| pair.used) else {
            if let Some(parts) = &pair.world {
                images.remove(&parts.layout_image);
                images.remove(&parts.image);
            }
            for e in [Some(pair.layout), Some(pair.draw), pair.world.as_ref().map(|w| w.image_camera), pair.world.as_ref().map(|w| w.sprite)]
                .into_iter()
                .flatten()
            {
                if let Ok(mut ec) = commands.get_entity(e) {
                    ec.despawn();
                }
            }
            return false;
        };
        pair.used = false;

        if let Some(parts) = &mut pair.world {
            // The game window resized (a project setting changed).
            if world.size != parts.size && world.size.x > 0 && world.size.y > 0 {
                parts.size = world.size;
                if let Some(mut image) = images.get_mut(&parts.image) {
                    image.resize(Extent3d { width: world.size.x, height: world.size.y, depth_or_array_layers: 1 });
                }
                if let Ok(mut sprite) = sprites.get_mut(parts.sprite) {
                    sprite.custom_size = Some(world.size.as_vec2());
                }
                if let Some(mut image) = images.get_mut(&parts.layout_image) {
                    image.resize(layout_extent(world.size, parts.detail));
                }
            }
            if let Ok(mut image_camera) = image_cameras.get_mut(parts.image_camera) {
                let active = parts.image_used && camera.is_active;
                if image_camera.is_active != active {
                    image_camera.is_active = active;
                }
            }
            parts.image_used = false;
        } else if let Ok((mut layout, mut layout_target)) = layouts.get_mut(pair.layout) {
            if !same_viewport(&layout.viewport, &camera.viewport) {
                layout.viewport = camera.viewport.clone();
            }
            if layout.order != camera.order {
                layout.order = camera.order;
            }
            if !same_target(&layout_target, target) {
                *layout_target = target.clone();
            }
        }

        let Ok((mut draw, mut draw_target, mut draw_projection)) = draws.get_mut(pair.draw) else {
            return true;
        };
        if draw.is_active != camera.is_active {
            draw.is_active = camera.is_active;
            if camera.is_active {
                // Back on: Bevy dropped this view's 2D render phases and
                // pipelines while it was off, and sets them up again only for
                // meshes that changed since. A shape copy that sat still
                // (most of a menu) was never drawn again until something
                // respawned it: hiding the viewport behind the Game tab, or
                // pressing Play, emptied the UI of everything but its text
                // and particles. Marking each copy's mesh changed is what a
                // moving copy gets anyway, once, on the frame it wakes.
                let layers = super::DrawnAs2d { layer: pair.layer }.render_layers();
                for (copy_layers, mut mesh) in &mut copies {
                    if copy_layers.intersects(&layers) {
                        mesh.set_changed();
                    }
                }
            }
        }
        if !same_viewport(&draw.viewport, &camera.viewport) {
            draw.viewport = camera.viewport.clone();
        }
        if draw.order != camera.order + 1 {
            draw.order = camera.order + 1;
        }
        if !same_target(&draw_target, target) {
            *draw_target = target.clone();
        }
        if pair.world.is_none() {
            let scaling = draw_scaling(camera);
            let current = match draw_projection.as_ref() {
                Projection::Orthographic(OrthographicProjection {
                    scaling_mode: ScalingMode::Fixed { width, height }, ..
                }) => Some(Vec2::new(*width, *height)),
                _ => None,
            };
            if let ScalingMode::Fixed { width, height } = scaling {
                if current != Some(Vec2::new(width, height)) {
                    if let Projection::Orthographic(ortho) = draw_projection.as_mut() {
                        ortho.scaling_mode = scaling;
                    }
                }
            }
        }
        true
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detail_steps_in_powers_of_two_as_the_view_zooms_in() {
        assert_eq!(detail_for(1.0), 1.0);
        // Zoomed out needs no more than the game's own resolution.
        assert_eq!(detail_for(3.0), 1.0);
        assert_eq!(detail_for(0.9), 2.0);
        assert_eq!(detail_for(0.5), 2.0);
        assert_eq!(detail_for(0.4), 4.0);
        assert_eq!(detail_for(0.05), 4.0);
        assert_eq!(detail_for(0.0), 1.0);
        assert_eq!(detail_for(f32::NAN), 1.0);
    }

    #[test]
    fn the_layout_image_is_the_window_times_the_detail() {
        let e = layout_extent(UVec2::new(1280, 720), 2.0);
        assert_eq!((e.width, e.height), (2560, 1440));
    }
}
