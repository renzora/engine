//! The cameras behind every camera game UI is drawn over as 2D, and the
//! routing that points each canvas at them.
//!
//! For each *source* camera (the one a canvas would have been drawn into by
//! bevy_ui) there is:
//!
//! - a **layout camera**: a bare [`Camera`] copying the source's target and
//!   viewport, never active when a frame is drawn and neither `Camera2d` nor
//!   `Camera3d`. Canvases target it, so bevy_ui lays them out and picks against
//!   them in exactly the space it would have, and draws none of them: bevy_ui
//!   only makes a UI pass for 2D and 3D cameras, and an inactive camera renders
//!   nothing at all. It is switched on for the moment picking runs (see
//!   [`wake_for_picking`]).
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
//!   the scene.
//!
//! # World canvases
//!
//! A world canvas builds its UI under a root of its own, aimed at a camera
//! that draws into the image shown on the canvas's quad (see `world_panel`).
//! That camera is a source like any other: the root is routed through a pair
//! whose layout camera targets the image and whose draw camera draws into it,
//! so a sign on a wall has every shape a screen menu has.
//!
//! A pair no canvas used this frame is taken down at the end of it.

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::RenderLayers;
use bevy::camera::{CameraOutputMode, CameraUpdateSystems, Hdr, MsaaWriteback, RenderTarget, ScalingMode, Viewport};
use bevy::core_pipeline::tonemapping::{DebandDither, Tonemapping};
use bevy::picking::PickingSystems;
use bevy::prelude::*;
use bevy::render::render_resource::{BlendState, Extent3d, TextureDimension, TextureFormat, TextureUsages};
use bevy::render::view::Msaa;
use bevy::ui::picking_backend::ui_picking;
use bevy::ui::{IsDefaultUiCamera, UiTargetCamera};
use bevy::window::{PrimaryWindow, WindowRef};

use renzora_scene_api::{HideInHierarchy, IsolatedCamera};
use renzora_ui_api::shape::{BackdropCapture, ShapeBackdrop};
use renzora_viewport_api::{GAME_UI_DRAW_LAYER_BASE, GAME_UI_DRAW_LAYER_COUNT};

use super::classify::{draws_its_tree, UiTreeRoot, Wants2d};
use super::DrawnAs2d;
use crate::game_ui::world_panel::WorldUiPanelOwner;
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
    size: UVec2,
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
        self.pairs.iter().find(|p| p.layout == camera).map(|p| p.source)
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
        self.pairs.iter().any(|p| p.layout == e || p.draw == e)
    }
}

/// On a camera that only lays UI out: a pair's layout camera, and the camera
/// of a world canvas in mesh mode. Never active when a frame is drawn, and
/// made pickable by [`wake_for_picking`].
#[derive(Component)]
pub(crate) struct UiLayoutCamera;

/// On a draw camera.
#[derive(Component)]
pub(crate) struct UiDrawCamera;

/// Whether a canvas drawn as 2D had its camera chosen for it (`Some`, by the
/// editor or a script setting `UiTargetCamera`) or takes the default UI camera
/// (`None`). Remembered because once the canvas points at a layout camera, its
/// `UiTargetCamera` no longer says which it was.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DrawSource(Option<Entity>);

/// A camera game UI could be drawn over: a 2D or 3D camera that is not one
/// of ours.
type SourceFilter = (Or<(With<Camera2d>, With<Camera3d>)>, Without<UiDrawCamera>, Without<UiLayoutCamera>);

type SourceQuery<'w, 's> =
    Query<'w, 's, (Entity, &'static Camera, &'static RenderTarget, Has<Hdr>, Has<IsDefaultUiCamera>), SourceFilter>;

pub(crate) fn register(app: &mut App) {
    app.init_resource::<GameUiLayoutCameras>()
        .init_resource::<GameUiWorldView>()
        // Inside the backend set, so after the pointer rays are built and
        // before anything reads the hits: sprite and mesh picking go by those
        // rays and never see a layout camera.
        .add_systems(
            PreUpdate,
            (wake_for_picking.before(ui_picking), sleep_after_picking.after(ui_picking).after(wake_for_picking))
                .in_set(PickingSystems::Backend)
                .run_if(any_with_component::<UiLayoutCamera>),
        )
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
        .add_systems(
            Last,
            (mirror_cameras, keep_backdrops).run_if(|pairs: Res<GameUiLayoutCameras>| !pairs.pairs.is_empty()),
        );
}

/// Switch the layout cameras on while bevy_ui picks, and only then.
///
/// bevy_ui skips the UI of an inactive camera when picking, on the grounds
/// that it is not drawn. Ours is drawn, by the draw camera, so every button in
/// every game went dead when Bevy started doing that. Leaving the cameras on
/// is no way out: an active camera is extracted and rendered.
///
/// A pair whose source is off stays off: its UI is not on screen, and an
/// unseen menu must not take clicks. A mesh-mode world canvas's camera has no
/// source and is always picked against.
///
/// Neither half marks the camera changed, which would have `camera_system`
/// work out every layout camera again each frame.
fn wake_for_picking(
    pairs: Res<GameUiLayoutCameras>,
    sources: Query<&Camera, Without<UiLayoutCamera>>,
    mut layouts: Query<(Entity, &mut Camera), With<UiLayoutCamera>>,
) {
    for (entity, mut camera) in &mut layouts {
        let source = pairs.source_of(entity).and_then(|s| sources.get(s).ok());
        camera.bypass_change_detection().is_active = source.is_none_or(|s| s.is_active);
    }
}

/// The other half of [`wake_for_picking`].
fn sleep_after_picking(mut layouts: Query<&mut Camera, With<UiLayoutCamera>>) {
    for mut camera in &mut layouts {
        camera.bypass_change_detection().is_active = false;
    }
}

/// The blurred backdrop the glass on draw layer `layer` shows: the image its
/// draw camera's [`BackdropCapture`] keeps. Named by the layer rather than
/// handed out, so `paint` can give it to a box without asking which camera a
/// canvas is drawn by; it exists while that layer has glass.
pub(crate) fn backdrop_image(layer: usize) -> Handle<Image> {
    const BASE: u128 = 0x6d2b_51c4_0f7e_4a39_b1e2_8c0d_0000_0000;
    Handle::Uuid(bevy::asset::uuid::Uuid::from_u128(BASE + layer as u128), std::marker::PhantomData)
}

/// Give each draw camera a backdrop capture while it draws glass, and take it
/// (and its image) away when it stops: the capture is a few passes over the
/// source's whole picture every frame, not worth paying for nothing.
fn keep_backdrops(
    mut commands: Commands,
    pairs: Res<GameUiLayoutCameras>,
    glass: Query<&ShapeBackdrop>,
    captures: Query<&BackdropCapture>,
    mut images: ResMut<Assets<Image>>,
) {
    for pair in &pairs.pairs {
        let image = backdrop_image(pair.layer);
        let wanted = glass.iter().any(|g| g.image == image);
        match (captures.get(pair.draw).ok(), wanted) {
            (Some(c), true) if c.source == pair.source && c.image == image => {}
            (_, true) => {
                commands.entity(pair.draw).try_insert(BackdropCapture { source: pair.source, image });
            }
            (Some(_), false) => {
                commands.entity(pair.draw).try_remove::<BackdropCapture>();
                images.remove(image.id());
            }
            (None, false) => {}
        }
    }
}

/// Point each canvas at the camera it is laid out with: its source's layout
/// camera when it can be drawn as 2D, and its source itself otherwise, where
/// bevy_ui draws its plain boxes, pictures and text and none of its shapes.
#[allow(clippy::too_many_arguments)]
pub(crate) fn route_canvases(
    mut commands: Commands,
    mut pairs: ResMut<GameUiLayoutCameras>,
    world: Res<GameUiWorldView>,
    mut images: ResMut<Assets<Image>>,
    canvases: Query<
        (
            Entity,
            Option<&UiCanvas>,
            Option<&WorldUiPanelOwner>,
            Option<&UiTargetCamera>,
            Option<&DrawSource>,
            Has<Wants2d>,
            Option<&DrawnAs2d>,
            Has<InGameWindow>,
        ),
        UiTreeRoot,
    >,
    owners: Query<&UiCanvas>,
    sources: SourceQuery,
    primary: Query<Entity, With<PrimaryWindow>>,
) {
    let default_camera = default_ui_camera(&sources, primary.iter().next());
    for (canvas, settings, owner, target, remembered, wants, drawn, in_window) in &canvases {
        if !draws_its_tree(settings, owner, &owners) {
            // A screen canvas turned into a world one: it is a 3D object now,
            // and kept marked it would go on being painted on its old layer.
            if drawn.is_some() || remembered.is_some() || in_window {
                commands.entity(canvas).remove::<(DrawnAs2d, DrawSource, InGameWindow)>();
            }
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

        // The layout camera to aim at, and the layer it is drawn on.
        let routed: Option<(Entity, usize)> = source
            .filter(|_| wants)
            .and_then(|s| sources.get(s).ok())
            .and_then(|(s, camera, render_target, hdr, _)| {
                let index = ensure_pair(&mut pairs, &mut commands, &mut images, s, camera, render_target, hdr, window)?;
                let pair = &mut pairs.pairs[index];
                pair.used = true;
                Some((pair.layout, pair.layer))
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
                if drawn.map(|d| d.layer) != Some(layer) {
                    ec.insert(DrawnAs2d { layer });
                }
            }
            None => {
                // Left to bevy_ui's own drawing: aim at the source itself
                // again, or at no camera when it was the default.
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
/// canvas to bevy_ui's own drawing.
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
            // Same bundle as `Camera`: its on_add hook warns unless the graph
            // is already there. Never active, so it renders nothing.
            bevy::render::camera::CameraRenderGraph::new(bevy::core_pipeline::Core2d),
            layout_target(handle, 1.0),
        )),
        _ => commands.spawn((
            Camera { is_active: false, order: camera.order, viewport: camera.viewport.clone(), ..default() },
            bevy::render::camera::CameraRenderGraph::new(bevy::core_pipeline::Core2d),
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

    let world = window.zip(layout_image_handle).map(|(size, layout_image)| WorldParts { size, layout_image, detail: 1.0 });

    pairs.pairs.push(Pair { source, layout, draw, layer, used: false, fresh: true, world });
    Some(pairs.pairs.len() - 1)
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
    (With<UiDrawCamera>, Without<UiLayoutCamera>),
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
    mut draws: Query<(&mut Projection, &mut Transform, &mut GlobalTransform), (With<UiDrawCamera>, Without<UiLayoutCamera>)>,
    mut layouts: Query<(&mut RenderTarget, &mut Projection), (With<UiLayoutCamera>, Without<UiDrawCamera>)>,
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
    mut layouts: Query<(&mut Camera, &mut RenderTarget), (With<UiLayoutCamera>, Without<UiDrawCamera>)>,
    mut draws: DrawCameras,
    mut copies: Query<(&RenderLayers, &mut Mesh2d), With<super::paint::UiDrawProxyOf>>,
) {
    pairs.pairs.retain_mut(|pair| {
        let source = sources.get(pair.source).ok();
        let Some((camera, target)) = source.filter(|_| pair.used) else {
            if let Some(parts) = &pair.world {
                images.remove(&parts.layout_image);
            }
            for e in [pair.layout, pair.draw] {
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
                if let Some(mut image) = images.get_mut(&parts.layout_image) {
                    image.resize(layout_extent(world.size, parts.detail));
                }
            }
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

    /// How many nodes bevy_ui's own picking finds under the mouse, over one
    /// node filling a 100 pixel window and aimed at a layout camera. `source`
    /// is whether the camera it stands in for is on, or `None` for a layout
    /// camera with no source (a mesh-mode world canvas's).
    fn picks_through_a_layout_camera(source: Option<bool>) -> usize {
        use bevy::camera::{ComputedCameraValues, RenderTargetInfo};
        use bevy::ecs::message::Messages;
        use bevy::picking::backend::PointerHits;
        use bevy::picking::pointer::{Location, PointerId, PointerLocation, PointerMap};
        use bevy::reflect::GetPath;
        use bevy::ui::{ComputedUiTargetCamera, UiGlobalTransform, UiStack};

        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<Assets<Image>>()
            .init_resource::<UiStack>()
            .init_resource::<UiPickingSettings>()
            .init_resource::<PointerMap>()
            .add_message::<PointerHits>()
            .add_systems(PreUpdate, ui_picking.in_set(PickingSystems::Backend));
        register(&mut app);

        let world = app.world_mut();
        let window = world.spawn((Window::default(), PrimaryWindow)).id();
        let target_info = RenderTargetInfo { physical_size: UVec2::splat(100), scale_factor: 1.0 };
        let computed = ComputedCameraValues { target_info: Some(target_info), ..default() };
        let layout = world.spawn((Camera { is_active: false, computed, ..default() }, UiLayoutCamera)).id();
        if let Some(is_active) = source {
            let source = world.spawn((Camera2d, Camera { is_active, ..default() })).id();
            let draw = Entity::PLACEHOLDER;
            let pair = Pair { source, layout, draw, layer: 0, used: true, fresh: false, world: None };
            world.resource_mut::<GameUiLayoutCameras>().pairs.push(pair);
        }

        // These fields are private to bevy_ui, which fills them in when it
        // lays the UI out.
        let mut aimed = ComputedUiTargetCamera::default();
        *aimed.path_mut::<Option<Entity>>("camera").unwrap() = Some(layout);
        let button = (
            Node::default(),
            ComputedNode { size: Vec2::splat(100.0), ..default() },
            UiGlobalTransform::from_xy(50.0, 50.0),
            InheritedVisibility::VISIBLE,
            aimed,
        );
        let button = world.spawn(button).id();
        let mut stack = world.resource_mut::<UiStack>();
        *stack.path_mut::<Vec<Entity>>("uinodes").unwrap() = vec![button];
        *stack.path_mut::<Vec<std::ops::Range<usize>>>("partition").unwrap() = std::iter::once(0..1).collect();
        let target = RenderTarget::default().normalize(Some(window)).unwrap();
        world.spawn((PointerId::Mouse, PointerLocation::new(Location { target, position: Vec2::splat(50.0) })));

        app.update();

        let camera = app.world().get::<Camera>(layout).unwrap();
        assert!(!camera.is_active, "left on, it would be extracted and rendered");
        app.world_mut().resource_mut::<Messages<PointerHits>>().drain().map(|hits| hits.picks.len()).sum()
    }

    /// Bevy skips an inactive camera's UI when picking, and every layout
    /// camera is inactive: no button in any game could be clicked.
    #[test]
    fn ui_on_a_layout_camera_can_be_picked() {
        assert_eq!(picks_through_a_layout_camera(Some(true)), 1);
        assert_eq!(picks_through_a_layout_camera(None), 1, "a mesh-mode world canvas");
        assert_eq!(picks_through_a_layout_camera(Some(false)), 0, "its source is off, so it is not on screen");
    }

    #[test]
    fn a_draw_camera_captures_a_backdrop_only_while_it_draws_glass() {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>().add_systems(Update, keep_backdrops);
        let source = app.world_mut().spawn_empty().id();
        let draw = app.world_mut().spawn_empty().id();
        let pair = Pair {
            source,
            layout: Entity::PLACEHOLDER,
            draw,
            layer: 3,
            used: true,
            fresh: false,
            world: None,
        };
        app.insert_resource(GameUiLayoutCameras { pairs: vec![pair] });

        app.update();
        assert!(app.world().get::<BackdropCapture>(draw).is_none(), "no glass, no capture");

        let glass = ShapeBackdrop { image: backdrop_image(3), blur: 16.0, filter: default() };
        let shape = app.world_mut().spawn(glass).id();
        // Glass on another layer is not this camera's.
        app.world_mut().spawn(ShapeBackdrop { image: backdrop_image(4), blur: 16.0, filter: default() });
        app.update();
        let capture = app.world().get::<BackdropCapture>(draw).expect("glass on its layer");
        assert_eq!((capture.source, capture.image.clone()), (source, backdrop_image(3)));

        app.world_mut().despawn(shape);
        app.update();
        assert!(app.world().get::<BackdropCapture>(draw).is_none(), "taken away with the glass");
    }
}
