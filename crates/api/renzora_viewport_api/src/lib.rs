//! The viewport vocabulary: render-target state, the editor's viewport slots and
//! settings, the render-layer numbers every preview and blit uses, visualization
//! modes, and the two run conditions that read them.
//!
//! A layer of the contract hierarchy, moved out of `renzora::core::viewport_types`
//! because runtime render crates (Solari, SSIL, terrain, virtual geometry) and
//! the editor both read it. Plugins still write `renzora::core::viewport_types::..`.

use std::sync::atomic::{AtomicBool, AtomicI32};

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

pub mod outline;
pub mod sprite_pick;

/// The centred part of an `image`-sized picture with the shape of `panel`: a
/// zoom-to-fill, for showing a viewport image whose render size lags its
/// panel (a divider being dragged) without stretching it or leaving gaps.
/// `None` when the two shapes already match, within half a percent so render
/// scale rounding does not crop a pixel row on and off.
pub fn cover_crop(image: Vec2, panel: Vec2) -> Option<Rect> {
    if image.x <= 0.0 || image.y <= 0.0 || panel.x <= 0.0 || panel.y <= 0.0 {
        return None;
    }
    let (image_aspect, panel_aspect) = (image.x / image.y, panel.x / panel.y);
    if ((panel_aspect - image_aspect) / image_aspect).abs() < 0.005 {
        return None;
    }
    let size = if panel_aspect > image_aspect {
        // The panel is wider: all of the width, part of the height.
        Vec2::new(image.x, image.x / panel_aspect)
    } else {
        Vec2::new(image.y * panel_aspect, image.y)
    };
    let min = (image - size) * 0.5;
    Some(Rect::from_corners(min, min + size))
}

#[cfg(test)]
mod cover_crop_tests {
    use super::*;

    #[test]
    fn matching_shapes_are_not_cropped() {
        assert_eq!(cover_crop(Vec2::new(1600.0, 900.0), Vec2::new(800.0, 450.0)), None);
    }

    /// A panel made shorter keeps the full width and the middle band of rows.
    #[test]
    fn a_shorter_panel_shows_the_middle_band() {
        let r = cover_crop(Vec2::new(1000.0, 1000.0), Vec2::new(1000.0, 500.0)).unwrap();
        assert_eq!(r, Rect::new(0.0, 250.0, 1000.0, 750.0));
    }

    /// A panel made narrower keeps the full height and the middle columns.
    #[test]
    fn a_narrower_panel_shows_the_middle_columns() {
        let r = cover_crop(Vec2::new(1000.0, 500.0), Vec2::new(500.0, 500.0)).unwrap();
        assert_eq!(r, Rect::new(250.0, 0.0, 750.0, 500.0));
    }
}

const DEFAULT_WIDTH: u32 = 1280;
const DEFAULT_HEIGHT: u32 = 720;

/// Run condition: returns true when the viewport is in 3D view. Use on
/// editor systems whose visuals (transform gizmo arrows, collider wireframes,
/// rotation pies, etc.) only make sense projecting through a 3D camera.
pub fn in_three_view(settings: Option<Res<ViewportSettings>>) -> bool {
    settings.is_none_or(|s| s.viewport_view == ViewportView::Three)
}

/// Run condition: returns true when the viewport is in 2D view. Use on
/// editor systems that pick/drag/draw 2D entities through the orthographic
/// editor camera.
pub fn in_two_view(settings: Option<Res<ViewportSettings>>) -> bool {
    settings.is_some_and(|s| s.viewport_view == ViewportView::Two)
}

/// Put the viewport back in plain select mode, for an action that hands you
/// entities to place: a duplicate, a paste, a new group. Each of the modes
/// below owns the left button, so they left the new entities undraggable: a
/// drag measured, sampled a colour or painted tiles instead of moving them.
/// The lasso is left alone: it is a saved choice of selection shape, and a
/// press on something already selected moves it in either shape.
///
/// Collider edit mode lives in `renzora_physics`; callers that can reach it
/// turn it off themselves.
pub fn return_to_select(world: &mut World) {
    if let Some(mut s) = world.get_resource_mut::<ViewportSettings>() {
        if s.measure_2d {
            s.measure_2d = false;
        }
        if s.eyedropper_2d {
            s.eyedropper_2d = false;
        }
        if matches!(s.viewport_mode, ViewportMode::Paint | ViewportMode::Erase) {
            s.viewport_mode = ViewportMode::Scene;
        }
    }
}

/// Tracks the render target image and current resolution.
#[derive(Resource)]
pub struct ViewportState {
    pub image_handle: Option<Handle<Image>>,
    pub current_size: UVec2,
    /// Whether the mouse cursor is currently over the viewport.
    pub hovered: bool,
    /// Screen-space position of the viewport panel (top-left corner).
    pub screen_position: Vec2,
    /// Screen-space size of the viewport panel.
    pub screen_size: Vec2,
    /// Whether the focused viewport panel is actually visible in the live dock
    /// (some leaf's active tab). `screen_position`/`screen_size` go STALE the
    /// moment the panel leaves the layout — the panel's per-frame resize
    /// requests stop — so screen-space chrome drawn outside the panel (the 2D
    /// rulers) must check this instead of trusting the rect.
    pub docked: bool,
}

impl Default for ViewportState {
    fn default() -> Self {
        Self {
            image_handle: None,
            current_size: UVec2::new(DEFAULT_WIDTH, DEFAULT_HEIGHT),
            hovered: false,
            screen_position: Vec2::ZERO,
            screen_size: Vec2::new(DEFAULT_WIDTH as f32, DEFAULT_HEIGHT as f32),
            docked: true,
        }
    }
}

/// `true` while a **modal draw tool** owns the viewport's left mouse button —
/// mesh draw's box and polyline are the ones that set it.
///
/// Those tools now live in Edit mode, alongside mesh editing's own vert / edge /
/// face picking, and both read raw `ButtonInput<MouseButton>` off the same
/// click. Without this, one press starts a box *and* picks a vertex. There is no
/// existing signal that separates them: mesh editing forces `ActiveTool::None`
/// on every frame it holds a target, which is the same value a draw tool sets
/// when it arms, so the two are indistinguishable through `ActiveTool`.
///
/// Lives in the contract crate because the tool that sets it and the systems
/// that must stand down for it are in crates that don't (and shouldn't) know
/// about each other. Republished every frame from the owning tool's own state,
/// so there is no way to leave it stuck on.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModalToolActive(pub bool);

/// The OS cursor the viewport interaction layer wants while the pointer is
/// over the viewport (e.g. Move over a selected sprite, a directional resize
/// cursor over a handle). `None` = no opinion. Written by the 2D picker each
/// frame; consumed by ember's cursor system, which prioritises hovered UI
/// widgets (their `HoverCursor` wins) and falls back to this before Default —
/// one writer of the window's `CursorIcon`, no fighting systems.
#[derive(Resource, Default)]
pub struct ViewportCursorRequest(pub Option<bevy::window::SystemCursorIcon>);

/// The cursor an asset drag wants over what it is hovering, which beats every
/// widget's own: a `NotAllowed` over a hierarchy row or a viewport the dragged
/// asset cannot be dropped on, even though that row's own cursor is a pointer.
/// `None` = no opinion. Each drop target sets it while it is the one hovered
/// and clears it otherwise, so a target only ever clears what it set.
#[derive(Resource, Default)]
pub struct DropCursorRequest(pub Option<bevy::window::SystemCursorIcon>);

/// Whether the asset being dragged over the viewport would drop into the game
/// UI under the pointer rather than into the scene: a particle effect over a
/// UI element becomes an element of that UI.
///
/// Set by the UI editor on every frame a drag is in flight, and left as it
/// was once the drag ends, so the release frame still reads what the last
/// hovered frame decided. The viewport's own drop leaves a claimed drop
/// alone; without that both would take it, and one drop made two effects.
#[derive(Resource, Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct AssetDropClaimedByUi(pub bool);

/// Active 2D rubber-band selection: `(start, current)` in WINDOW pixels.
/// Written by the 2D picker while a left-drag that started on empty space is
/// in flight; drawn by the 2D viewport overlay. `None` when no band is
/// active. Lives in the contract because the picker (gizmo crate) and the
/// overlay (viewport crate) must share it without depending on each other.
#[derive(Resource, Default)]
pub struct ViewportBoxSelect2d(pub Option<(Vec2, Vec2)>);

/// The 2D view's guide lines, in world units: `vertical` are x positions,
/// `horizontal` are y positions. Dragged out of the rulers by the viewport
/// crate; read by the 2D picker, which snaps moved sprites to them. Saved per
/// project.
#[derive(Resource, Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Guides2d {
    #[serde(default)]
    pub vertical: Vec<f32>,
    #[serde(default)]
    pub horizontal: Vec<f32>,
}

/// Whether the pointer is on a ruler or a guide, where a press makes or moves
/// a guide. The 2D picker and measure tool leave such a press alone, so
/// dragging a guide does not also start a box select.
#[derive(Resource, Default)]
pub struct GuideHover2d(pub bool);

/// Whether an overlay other than the guides has the pointer: a handle a press
/// there would drag, such as a camera's limits edge or a shape's point, or the
/// game UI drawn over the scene, which is edited in place. The 2D picker
/// leaves such a press alone, as it does for a guide, and so does the 3D one.
///
/// Kept per owner, by name, because each owner sets its own state every frame:
/// with one shared bool, the camera limits writing "not mine" every frame
/// cleared the shape editor's "mine" whenever it ran second, and a press on a
/// shape's point also started a box select. Separate from [`GuideHover2d`] for
/// the same reason.
///
/// An owner may also name the cursor its handle wants, which the 2D picker's
/// cursor system shows in place of its own. The picker otherwise shows Move
/// over the selected body, and that covers the handles sitting on it.
#[derive(Resource, Default)]
pub struct OverlayHover2d {
    owners: Vec<(&'static str, Option<bevy::window::SystemCursorIcon>)>,
}

impl OverlayHover2d {
    /// Say whether `owner`'s handles have the pointer this frame.
    pub fn set(&mut self, owner: &'static str, hot: bool) {
        match (self.owners.iter().position(|o| o.0 == owner), hot) {
            (None, true) => self.owners.push((owner, None)),
            (Some(i), false) => {
                self.owners.swap_remove(i);
            }
            _ => {}
        }
    }

    /// Set the cursor `owner` wants while it has the pointer. Ignored for an
    /// owner that does not have it, so a cursor never outlives the claim.
    pub fn set_cursor(&mut self, owner: &'static str, cursor: Option<bevy::window::SystemCursorIcon>) {
        if let Some(o) = self.owners.iter_mut().find(|o| o.0 == owner) {
            o.1 = cursor;
        }
    }

    /// Whether `owner` said its handles have the pointer.
    pub fn has(&self, owner: &'static str) -> bool {
        self.owners.iter().any(|o| o.0 == owner)
    }

    /// The cursor `owner` asked for, if it has the pointer.
    pub fn cursor_of(&self, owner: &'static str) -> Option<bevy::window::SystemCursorIcon> {
        self.owners.iter().find(|o| o.0 == owner).and_then(|o| o.1)
    }

    /// The cursor the overlays holding the pointer ask for (the first that
    /// names one).
    pub fn cursor(&self) -> Option<bevy::window::SystemCursorIcon> {
        self.owners.iter().find_map(|o| o.1)
    }

    /// Whether any overlay has the pointer.
    pub fn any(&self) -> bool {
        !self.owners.is_empty()
    }
}

/// The systems that pan and zoom the 2D editor cameras. Chrome drawn through
/// those cameras (the 2D overlay) runs after it, so it never draws with the
/// previous frame's view and trails a pan.
#[derive(bevy::ecs::schedule::SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct Camera2dControlSystems;

/// A one-shot zoom for the focused 2D view, consumed by the 2D camera
/// controller (`renzora_engine`). In the contract because the asker (the
/// viewport toolbar, the F key) and the camera are crates that do not link.
#[derive(Resource, Default)]
pub struct Zoom2dRequest(pub Option<Zoom2dAction>);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zoom2dAction {
    /// Zoom to this percentage (100 is one world unit per render pixel, what
    /// the status bar reads), keeping the middle of the view where it is.
    Percent(f32),
    /// Fit this world-space rectangle in the view, with a margin.
    Frame(Rect),
}

/// Number of editor viewport slots (the maximum number of camera views you can
/// dock at once). Slot 0 is the primary viewport (full 3D/2D/UI + toolbar);
/// slots 1.. are additional camera views of the same scene.
pub const VIEWPORT_COUNT: usize = 4;

/// Base bevy `RenderLayers` index for the per-slot 2D editor grid meshes.
///
/// Each viewport's 2D camera renders layer 0 (the scene) plus its own grid
/// layer `VIEWPORT_2D_GRID_LAYER_BASE + slot`, and that slot's grid mesh sits on
/// the same layer — so every viewport gets an independent grid framed to its own
/// zoom, and no camera ever draws another slot's grid. Kept well clear of the
/// low layers (0/1) the scene and 3D cameras use.
pub const VIEWPORT_2D_GRID_LAYER_BASE: usize = 20;

/// Base bevy `RenderLayers` index for the per-slot 3D gizmo overlays.
///
/// Every viewport's 3D scene camera renders layer 0 (the scene) only. Its
/// overlay camera (`ViewportOverlayCamera`) renders layer 1 (shared world-space
/// overlays: light/collider/skeleton gizmos, the selection box, which look
/// correct from any angle so one instance serves all views) and the slot's
/// own private overlay layer `VIEWPORT_3D_GIZMO_LAYER_BASE + slot`. Everything
/// on those layers draws on top of the scene, so it needs none of the scene's
/// depth. The
/// *camera-sized* transform gizmo (translate handles, rotate/scale/plane lines)
/// is drawn per slot onto that private layer, scaled and axis-flipped for that
/// slot's own camera — so each viewport shows a correctly-sized handle instead
/// of one shared handle sized for the focused camera. Kept clear of the 2D grid
/// layers (`VIEWPORT_2D_GRID_LAYER_BASE`, 20..) and the low scene layers (0/1).
pub const VIEWPORT_3D_GIZMO_LAYER_BASE: usize = 24;

// ── Offscreen rig render layers ──────────────────────────────────────────────
//
// Every preview panel and thumbnail capture in the editor is its own little
// scene — a camera, its own lights, sometimes a floor or a backdrop — sharing
// one `World` with all the others and with the real scene. A bevy `RenderLayers`
// index is the only thing keeping them apart, so each rig owns exactly one and
// no two rigs may own the same.
//
// They live here, in the contract crate, because a rig can only tell it has
// picked a free layer by looking at every *other* rig, and none of those crates
// depend on each other. When each defined its own private constant there was
// nowhere to look, and the allocation duplicated in the obvious way: the
// particle preview and the material thumbnail capture both took layer 7, and
// the material preview and the model thumbnail capture both took layer 8. A
// shared layer is not a crash — it is a quiet cross-contamination. The particle
// preview's checkerboard floor and its 5000-lux directional light rendered into
// every `.material` thumbnail, which is where the grey tiles under the sphere
// came from, and the material thumbnail rig's own two lights lit the particle
// preview back.
//
// Adding a rig means adding a constant here, not a private one next to the
// camera it belongs to.

/// The splash screen's 3D chamber.
pub const SPLASH_CHAMBER_LAYER: usize = 6;
/// Offscreen sphere capture for `.material` file thumbnails (asset browser).
pub const MATERIAL_THUMBNAIL_LAYER: usize = 7;
/// Offscreen capture for model (`.glb`/`.fbx`/…) file thumbnails (asset browser).
pub const MODEL_THUMBNAIL_LAYER: usize = 8;
/// The shader editor's live preview panel.
pub const SHADER_PREVIEW_LAYER: usize = 9;
/// The animation editor's studio preview panel.
pub const STUDIO_PREVIEW_LAYER: usize = 10;
/// The material editor's live preview panel (mesh + HDRI backdrop).
pub const MATERIAL_PREVIEW_LAYER: usize = 11;
/// Was the retired particle editor's preview panel. Nothing in the engine uses
/// it now; it stays defined (and the layer unclaimed) so a plugin that names it
/// still builds and still gets a layer nobody else draws on.
pub const PARTICLE_PREVIEW_LAYER: usize = 12;
/// The hub's model viewer.
pub const MODEL_VIEWER_LAYER: usize = 13;
/// The hub's material viewer.
pub const MATERIAL_VIEWER_LAYER: usize = 14;
/// The import dialog's 3D model preview.
pub const IMPORT_PREVIEW_LAYER: usize = 16;
/// The import dialog's material preview.
pub const IMPORT_MATERIAL_PREVIEW_LAYER: usize = 17;
/// The material editor's live preview of a Sprite material (2D camera, sample
/// sprite, checkerboard). Separate from [`MATERIAL_PREVIEW_LAYER`] so the 3D
/// rig's lights and sphere never reach the 2D camera.
pub const MATERIAL_PREVIEW_2D_LAYER: usize = 18;
/// The Shape Library's one-off thumbnail renders (one lit mesh per shape).
pub const SHAPE_THUMBNAIL_LAYER: usize = 15;
/// The `.vfx` effect editor's live preview (its own 3D and 2D cameras, a
/// ground, and the effect).
pub const VFX_PREVIEW_LAYER: usize = 19;
/// The swatches node-graph materials are measured on for the ray tracer
/// (`renzora_shader`'s `surface_probe`). 28 because 20 to 27 are the viewport
/// slots' 2D grids and 3D gizmos.
pub const SURFACE_PROBE_LAYER: usize = 28;
/// The runtime's render-scale upscale blit (sprite + present camera).
pub const RENDER_SCALE_BLIT_LAYER: usize = 30;
/// The runtime's viewport-stretch blit (sprite + present camera). Distinct from
/// [`RENDER_SCALE_BLIT_LAYER`] so the two present passes never collide.
pub const VIEWPORT_STRETCH_BLIT_LAYER: usize = 31;

/// Where viewport stretch shows the game in the window, while it is on.
///
/// Stretching renders the game cameras into an image of the project's
/// `[viewport]` size and draws that image scaled into the window, letterboxed
/// as the aspect mode says. A window cursor is then not a position in those
/// cameras' pixels, and a ray cast from it lands somewhere else: a click on a
/// sign in the 3D scene missed it whenever the window and the viewport sizes
/// differed, as they always do in the editor's Game panel. Anything that
/// turns the window cursor into a game camera's view goes through
/// [`StretchedView::window_to_view`]. Written by the runtime; absent when
/// stretching is off.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct StretchedView {
    /// The image the game cameras draw into, in its own pixels.
    pub size: UVec2,
    /// Where that image is drawn, in window (logical) pixels.
    pub rect: Rect,
}

impl StretchedView {
    /// A window cursor as a position in the game cameras' pixels, or `None`
    /// over the letterbox bars.
    pub fn window_to_view(&self, cursor: Vec2) -> Option<Vec2> {
        let shown = self.rect.size();
        if shown.x <= 0.0 || shown.y <= 0.0 || !self.rect.contains(cursor) {
            return None;
        }
        Some((cursor - self.rect.min) / shown * self.size.as_vec2())
    }
}

/// The first of the layers game UI is drawn on when it draws as 2D (shapes,
/// text, images, and the particles inside it): one per camera the UI is laid
/// over, up to [`GAME_UI_DRAW_LAYER_COUNT`], so UI laid over one camera never
/// shows in another's picture.
pub const GAME_UI_DRAW_LAYER_BASE: usize = 40;
/// How many cameras game UI can be drawn over at once as 2D.
pub const GAME_UI_DRAW_LAYER_COUNT: usize = 8;
/// The first of the layers the particle effects on world canvases in mesh
/// mode play on, one per element with an effect, each drawn by a camera of
/// its own into a picture that lies on the canvas just above the element. Up
/// to [`SIGN_PARTICLE_LAYER_COUNT`] such elements show their effects at once.
pub const SIGN_PARTICLE_LAYER_BASE: usize = GAME_UI_DRAW_LAYER_BASE + GAME_UI_DRAW_LAYER_COUNT;
/// How many elements on world canvases in mesh mode can show particle effects
/// at once, across every such canvas.
pub const SIGN_PARTICLE_LAYER_COUNT: usize = 16;

// Layer 0 is the scene and layer 1 the shared world-space overlays; 20..23 are
// the per-slot 2D grids and 24..27 the per-slot 3D gizmos (the two `_BASE`
// constants above, one each per `VIEWPORT_COUNT` slot), and 40..47 game UI.
// That leaves 2, 3, 4, 5, 28 and 29 free for the next rig.

/// Per-slot state for one editor viewport: its render-target image, panel rect,
/// and its own orbit camera (focus / distance / yaw / pitch).
///
/// The orbit is stored as raw fields rather than `renzora_camera::OrbitCameraState`
/// so this type can live in `renzora` core without depending on the camera crate.
/// The camera controller mirrors the focused slot's fields in and out of its
/// singleton `OrbitCameraState` each frame.
#[derive(Debug, Clone)]
pub struct ViewportSlot {
    /// Render-target image this slot's camera draws into (and the panel displays).
    pub image: Option<Handle<Image>>,
    /// The 3D editor camera entity bound to this slot.
    pub camera_entity: Option<Entity>,
    /// The 2D editor camera entity bound to this slot (its orthographic sibling,
    /// active only in 2D view). Renders into the same [`Self::image`].
    pub camera_2d_entity: Option<Entity>,
    /// Stored 2D pan for this slot: the camera's world translation on the XY
    /// plane. Persisted here so each viewport keeps an independent 2D framing
    /// even while another slot is the focused (live-controlled) one.
    pub pan_2d: Vec2,
    /// Stored 2D zoom for this slot: the orthographic `scale` (world units per
    /// render-image pixel). `0.0` is the "not yet framed" sentinel — a slot at
    /// zero inherits the focused view's framing the first time it's shown, then
    /// diverges independently.
    pub zoom_2d: f32,
    /// Current render-target resolution (pixels).
    pub current_size: UVec2,
    /// Screen-space top-left of the panel rect.
    pub screen_position: Vec2,
    /// Screen-space size of the panel rect.
    pub screen_size: Vec2,
    /// Whether the cursor is over this viewport's panel.
    pub hovered: bool,
    /// Whether this slot's panel is currently present in the dock tree.
    pub docked: bool,
    /// Orbit focus point.
    pub focus: Vec3,
    /// Orbit distance from focus.
    pub distance: f32,
    /// Orbit yaw (radians).
    pub yaw: f32,
    /// Orbit pitch (radians).
    pub pitch: f32,
    /// A view-angle snap requested for THIS slot (from its own view-angle
    /// dropdown), consumed by the camera controller — so each viewport can be
    /// set to a different preset (Front / Top / Side / …) independently. The
    /// global `ViewportSettings::pending_view_angle` still drives the focused
    /// view (keyboard shortcuts, the axis cube); this is the per-slot channel.
    pub pending_view_angle: Option<ViewAngleCommand>,
}

impl ViewportSlot {
    fn new(focus: Vec3, distance: f32, yaw: f32, pitch: f32) -> Self {
        Self {
            image: None,
            camera_entity: None,
            camera_2d_entity: None,
            pan_2d: Vec2::ZERO,
            zoom_2d: 0.0,
            current_size: UVec2::new(DEFAULT_WIDTH, DEFAULT_HEIGHT),
            screen_position: Vec2::ZERO,
            screen_size: Vec2::new(DEFAULT_WIDTH as f32, DEFAULT_HEIGHT as f32),
            hovered: false,
            docked: false,
            focus,
            distance,
            yaw,
            pitch,
            pending_view_angle: None,
        }
    }

    /// Aspect ratio of the panel rect, falling back to 16:9.
    pub fn aspect(&self) -> f32 {
        if self.screen_size.y > 0.0 {
            self.screen_size.x / self.screen_size.y
        } else {
            16.0 / 9.0
        }
    }
}

/// All editor viewport slots plus which one currently has focus.
///
/// The focused slot is the one the user is hovering / interacting with; the
/// camera controller mirrors it into the singleton `OrbitCameraState` /
/// [`ViewportState`] and ensures the `EditorCamera` marker sits on its camera,
/// so the entire existing single-viewport tool/gizmo/overlay stack transparently
/// operates on the focused view.
#[derive(Resource)]
pub struct Viewports {
    pub slots: [ViewportSlot; VIEWPORT_COUNT],
    pub focused: usize,
}

impl Default for Viewports {
    fn default() -> Self {
        use std::f32::consts::FRAC_PI_2;
        // Slot 0 matches the historical single-viewport default angle; the
        // extra slots start on classic orthographic-ish presets so a fresh
        // quad layout reads as perspective / front / top / side.
        Self {
            slots: [
                ViewportSlot::new(Vec3::ZERO, 4.5, 0.3, 0.4), // primary / user angle
                ViewportSlot::new(Vec3::ZERO, 4.5, 0.0, 0.0), // front
                ViewportSlot::new(Vec3::ZERO, 4.5, 0.0, FRAC_PI_2 - 0.001), // top
                ViewportSlot::new(Vec3::ZERO, 4.5, FRAC_PI_2, 0.0), // right side
            ],
            focused: 0,
        }
    }
}

/// Atomically-writable nav overlay drag state from the panel's `ui()` method.
///
/// The nav overlay buttons write drag deltas here (from `&World`), and the
/// camera controller system reads + consumes them each frame.
#[derive(Resource)]
pub struct NavOverlayState {
    /// Whether the pan button is currently being dragged.
    pub pan_dragging: AtomicBool,
    /// Whether the zoom button is currently being dragged.
    pub zoom_dragging: AtomicBool,
    /// Pan drag delta X (scaled by 1000 to preserve fractional part).
    pub pan_delta_x: AtomicI32,
    /// Pan drag delta Y (scaled by 1000 to preserve fractional part).
    pub pan_delta_y: AtomicI32,
    /// Zoom drag delta Y (scaled by 1000 to preserve fractional part).
    pub zoom_delta_y: AtomicI32,
    /// Whether the axis gizmo is currently being dragged (orbits).
    pub orbit_dragging: AtomicBool,
    /// Orbit drag delta X (scaled by 1000).
    pub orbit_delta_x: AtomicI32,
    /// Orbit drag delta Y (scaled by 1000).
    pub orbit_delta_y: AtomicI32,
}

impl Default for NavOverlayState {
    fn default() -> Self {
        Self {
            pan_dragging: AtomicBool::new(false),
            zoom_dragging: AtomicBool::new(false),
            pan_delta_x: AtomicI32::new(0),
            pan_delta_y: AtomicI32::new(0),
            zoom_delta_y: AtomicI32::new(0),
            orbit_dragging: AtomicBool::new(false),
            orbit_delta_x: AtomicI32::new(0),
            orbit_delta_y: AtomicI32::new(0),
        }
    }
}

/// The editor camera's zoom limits, in world units. The camera clamps its orbit
/// distance to this range; the viewport's height ruler shows how much of it is
/// left. Published here so both read the same numbers instead of each carrying
/// its own copy.
pub const EDITOR_ZOOM_MIN: f32 = 0.5;
pub const EDITOR_ZOOM_MAX: f32 = 100.0;

/// The editor's axis palette — red X, green Y, blue Z, with a deeper tone for
/// each negative direction.
///
/// Here rather than beside one of the gizmos that draw it because there are two
/// of those: the viewport's orientation cube and the import window's model
/// preview, in different crates, which each carried their own copy of these six
/// tuples. Two copies of a colour convention is two of them to drift.
///
/// Saturated deliberately. These are read at a glance off a 12px ball over a
/// rendered scene of every possible colour, which is the case a muted palette
/// loses: a desaturated red and a desaturated green are the same grey once they
/// are small enough and something busy is behind them.
pub const AXIS_X: (u8, u8, u8) = (255, 56, 76);
pub const AXIS_Y: (u8, u8, u8) = (133, 231, 35);
pub const AXIS_Z: (u8, u8, u8) = (51, 128, 255);
pub const AXIS_NEG_X: (u8, u8, u8) = (173, 31, 45);
pub const AXIS_NEG_Y: (u8, u8, u8) = (91, 147, 26);
pub const AXIS_NEG_Z: (u8, u8, u8) = (31, 84, 173);

/// Camera orbit orientation, written by the camera system and read by the axis gizmo overlay.
#[derive(Resource, Debug, Clone)]
pub struct CameraOrbitSnapshot {
    pub yaw: f32,
    pub pitch: f32,
    /// Distance from the orbit focus, clamped to
    /// [`EDITOR_ZOOM_MIN`]..[`EDITOR_ZOOM_MAX`]. Read by the height ruler to
    /// show how close the zoom is to either end.
    pub distance: f32,
}

impl Default for CameraOrbitSnapshot {
    fn default() -> Self {
        Self {
            yaw: 0.0,
            pitch: 0.0,
            distance: 10.0,
        }
    }
}

/// The editor camera's orbit pivot as the viewport should show it. Written by
/// the camera, which draws the marker; read by the viewport, which labels it
/// with the distance. `opacity` 0 means hidden.
#[derive(Resource, Debug, Clone, Default)]
pub struct PivotMarkerState {
    pub position: Vec3,
    /// From the camera to the pivot, in metres.
    pub distance: f32,
    /// Pivot lock (L) is on: zoom and pan keep the pivot where it is.
    pub locked: bool,
    pub opacity: f32,
}

/// Touched (mutably) by anything that changes what the 3D viewports' overlay
/// draws without changing an entity, so the overlay camera redraws.
///
/// The transform gizmo's rotate rings and scale lines are immediate-mode
/// gizmos: they are recorded every frame and leave no component change behind
/// when the hovered handle lights up. The viewport's redraw gate watches this
/// resource's change tick; the value itself means nothing. Touch it only when
/// the picture really changes, or the overlay renders every frame.
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct ViewportOverlayChanged;

/// Work in progress the viewport shows a progress card for: anything that
/// fills the scene in over several seconds (a large terrain being shaped and
/// built). Each owner keeps one entry under its own `id`, and removes it when
/// done; the viewport shows the first.
#[derive(Resource, Debug, Clone, Default)]
pub struct ViewportWork {
    pub items: Vec<WorkItem>,
}

/// One entry of [`ViewportWork`]: what is happening, and how far along it is.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkItem {
    pub id: &'static str,
    pub label: String,
    pub done: u32,
    pub total: u32,
}

impl ViewportWork {
    /// The entry `id` holds, if any.
    pub fn get(&self, id: &str) -> Option<&WorkItem> {
        self.items.iter().find(|w| w.id == id)
    }

    /// What `id`'s entry should become, `None` to remove it: whether that
    /// differs from what is there. Owners check this through a read before
    /// writing, so an unchanged entry does not wake the viewport every frame.
    pub fn differs(&self, id: &str, next: Option<&WorkItem>) -> bool {
        self.get(id) != next
    }

    /// Replace `id`'s entry, or remove it with `None`.
    pub fn set(&mut self, id: &'static str, next: Option<WorkItem>) {
        self.items.retain(|w| w.id != id);
        if let Some(item) = next {
            self.items.push(item);
        }
    }
}

/// Cached clip-from-world matrix of the editor camera, plus camera world position.
/// Updated every frame. Used by CPU-projected viewport overlays (grid, gizmos).
#[derive(Resource, Debug, Clone)]
pub struct EditorCameraMatrix {
    pub clip_from_world: Mat4,
    pub world_from_clip: Mat4,
    pub cam_pos: Vec3,
    pub cam_forward: Vec3,
    pub valid: bool,
}

impl Default for EditorCameraMatrix {
    fn default() -> Self {
        Self {
            clip_from_world: Mat4::IDENTITY,
            world_from_clip: Mat4::IDENTITY,
            cam_pos: Vec3::ZERO,
            cam_forward: Vec3::NEG_Z,
            valid: false,
        }
    }
}

/// Camera projection mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProjectionMode {
    #[default]
    Perspective,
    Orthographic,
}

/// Which scene camera drives the editor viewport's FOV (and, in `Selected`
/// mode, its pose when the selection changes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EditorCameraSource {
    /// Always mirror the `DefaultCamera` (or first scene camera). The editor
    /// fly-camera keeps its own position; only the FOV follows.
    #[default]
    Default,
    /// Follow whichever scene camera is selected: the editor view jumps to that
    /// camera's pose when you select it, and its FOV tracks the selection.
    Selected,
}

impl EditorCameraSource {
    pub const ALL: &'static [EditorCameraSource] = &[Self::Default, Self::Selected];

    pub fn label(&self) -> &'static str {
        match self {
            Self::Default => "Always Use Default",
            Self::Selected => "Change Camera to Selected",
        }
    }

    /// Parse a label (as produced by [`Self::label`]) back into a variant.
    pub fn from_label(label: &str) -> Self {
        match label {
            "Change Camera to Selected" => Self::Selected,
            _ => Self::Default,
        }
    }
}

// `RenderResolution` is scene vocabulary (`CameraRenderResolution` wraps it), so
// it lives in `renzora_scene_api` now; re-exported so this path keeps resolving.
pub use renzora_scene_api::RenderResolution;

// `GraphicsQuality` and `QualityGate` are a project setting, so they live in
// `renzora_project_api` now; re-exported here so `viewport_types::GraphicsQuality`
// keeps resolving.
pub use renzora_project_api::{GraphicsQuality, QualityGate};

// The player's multiplier on the game UI's canvas fit.
mod ui_scale;
pub use ui_scale::GameUiScale;

mod hold;
pub use hold::ViewportHold;

/// The render resolution the editor viewport is currently rendering at, derived
/// each frame from the relevant scene camera's [`renzora_scene_api::CameraRenderResolution`]
/// (selected camera → default camera → first scene camera). Read by the viewport
/// slot resizer so the editor view reflects the focused camera's resolution.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ViewportRenderResolution(pub RenderResolution);

/// High-level viewport interaction mode (Blender-style mode switcher).
///
/// `Scene` is the default pick/move mode — its user-facing label is
/// **Select** (the variant keeps its historical name because it crosses the
/// plugin ABI and is matched all over the editor crates).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ViewportMode {
    #[default]
    Scene,
    Edit,
    Sculpt,
    Paint,
    /// Tile eraser (2D only): the paint brush with erase always on.
    Erase,
}

impl ViewportMode {
    /// Every mode, in dropdown-row order. UI that offers a per-view subset
    /// should use [`Self::for_view`]; `ALL` stays the index space the header
    /// dropdown rows are built from.
    pub const ALL: &'static [ViewportMode] = &[
        Self::Scene,
        Self::Edit,
        Self::Sculpt,
        Self::Paint,
        Self::Erase,
    ];
    /// The modes the header's Mode dropdown offers for the given view:
    /// Sculpt is mesh sculpting (3D only), Erase is the tile eraser (2D
    /// only).
    /// The modes a view offers, in dropdown order.
    ///
    /// 3D lists Select and Edit only. Sculpt and Paint were there and are not
    /// any more: sculpting is moving out to a plugin, and 3D vertex painting
    /// went with it — both are a brush over a mesh rather than something the
    /// scene editor does. Until that plugin exists the modes are unreachable
    /// from here, which is deliberate rather than an oversight.
    ///
    /// 2D keeps Paint and Erase. They look like the same two words but are the
    /// tilemap brush and its eraser, which is most of what a 2D viewport is for
    /// — dropping them would take tile editing with them.
    /// These are the **built-in** modes. A plugin adds its own through
    /// [`ViewportModeRegistry`], which is how `Sculpt` gets back into the 3D
    /// list now that it belongs to `plugins/mesh_edit`: hardcoding it here
    /// would offer a mode that does nothing in an editor without that plugin,
    /// which is worse than not offering it.
    pub fn for_view(view: ViewportView) -> &'static [ViewportMode] {
        match view {
            ViewportView::Two => &[Self::Scene, Self::Edit, Self::Paint, Self::Erase],
            _ => &[Self::Scene, Self::Edit],
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            Self::Scene => "Select",
            Self::Edit => "Edit",
            Self::Sculpt => "Sculpt",
            Self::Paint => "Paint",
            Self::Erase => "Erase",
        }
    }
}

/// Viewport modes contributed by plugins, on top of [`ViewportMode::for_view`].
///
/// A mode is only half a feature: the other half is the systems that make it do
/// something, and those can live in a plugin that may not be installed. The
/// dropdown offering `Sculpt` in an editor with no sculpting is worse than not
/// offering it, and `sanitize_mode_for_view` will not let anything *stay* in a
/// mode the view does not list — so a plugin has to be able to say "this mode
/// exists now" rather than the contract crate guessing.
///
/// Registration is additive and idempotent: registering a mode twice leaves one
/// entry, which matters because a native plugin is rebuilt and re-initialised
/// whenever its source changes.
#[derive(Resource, Default)]
pub struct ViewportModeRegistry {
    entries: Vec<(ViewportMode, &'static [ViewportView])>,
}

impl ViewportModeRegistry {
    /// Offer `mode` in each of `views`.
    pub fn register(&mut self, mode: ViewportMode, views: &'static [ViewportView]) {
        if let Some(slot) = self.entries.iter_mut().find(|(m, _)| *m == mode) {
            slot.1 = views;
            return;
        }
        self.entries.push((mode, views));
    }

    /// Take `mode` back out — for a plugin shutting down, so the dropdown stops
    /// offering something nothing implements any more.
    pub fn unregister(&mut self, mode: ViewportMode) {
        self.entries.retain(|(m, _)| *m != mode);
    }

    /// Every mode this view offers: the built-ins first, in their existing
    /// order, then whatever plugins added, so a saved habit of "second entry is
    /// Edit" keeps holding.
    pub fn available(&self, view: ViewportView) -> Vec<ViewportMode> {
        let mut modes: Vec<ViewportMode> = ViewportMode::for_view(view).to_vec();
        for (mode, views) in &self.entries {
            if views.contains(&view) && !modes.contains(mode) {
                modes.push(*mode);
            }
        }
        modes
    }

    /// Whether `view` offers `mode` at all. The question
    /// `sanitize_mode_for_view` asks every frame.
    pub fn allows(&self, view: ViewportView, mode: ViewportMode) -> bool {
        ViewportMode::for_view(view).contains(&mode)
            || self
                .entries
                .iter()
                .any(|(m, views)| *m == mode && views.contains(&view))
    }
}

/// What kind of content the viewport is currently displaying — the
/// camera/projection preset it uses.
///
/// There was a third variant, `Ui`, which swapped the viewport's rendered image
/// for the game-UI canvas editor mounted inside the panel. That editor is the
/// `ui_canvas` dock panel now, so the viewport shows a scene and nothing else,
/// and this enum is back to being about cameras.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ViewportView {
    #[default]
    Three,
    Two,
}

impl ViewportView {
    pub const ALL: &'static [ViewportView] = &[Self::Three, Self::Two];
    pub fn label(&self) -> &'static str {
        match self {
            Self::Three => "3D",
            Self::Two => "2D",
        }
    }
}

/// Visualization mode for debug rendering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VisualizationMode {
    #[default]
    None,
    Normals,
    Roughness,
    Metallic,
    Depth,
    UvChecker,
    /// Fixed-to-camera studio lighting plus screen-space cavity: the shading a
    /// sculptor works under.
    ///
    /// Not a lighting preference. Scene lighting is a function of the world, so
    /// orbiting a form changes its brightness and half of what moves is the
    /// light rather than the shape; and diffuse shading is a function of the
    /// normal, which a fine crease barely changes, so a wrinkle is invisible
    /// under any number of lights. A matcap fixes the lights to the camera and
    /// adds a curvature term, which is what makes surface detail legible.
    Matcap,
    /// Virtual geometry, coloured by cluster: each patch of up to 128
    /// triangles the renderer culls and picks a detail level for as one.
    /// Ordinary geometry is drawn dimmed. Drawn by `renzora_virtual_geometry`
    /// over the frame, in editor viewports only.
    VgClusters,
    /// Virtual geometry, coloured by triangle.
    VgTriangles,
    /// Virtual geometry, coloured by level of detail: full detail is the first
    /// colour, each coarser level the next.
    VgLod,
    /// Virtual geometry, coloured by instance: one colour per converted mesh.
    VgInstances,
    /// Virtual geometry, coloured by streaming: green where the detail the
    /// camera wants is on the GPU, red where a coarser level stands in while
    /// it streams in (or because the memory budget has no room for it).
    VgResidency,
    /// SSIL's gathered bounce light on its own. Drawn by `renzora_ssil` in
    /// place of the frame, in editor viewports only, and only where SSIL is
    /// on.
    SsilLight,
    /// SSIL's occlusion: white is open, black blocked.
    SsilOcclusion,
    /// Last frame as SSIL's taps read it: reprojected, from the blurred mip.
    SsilHistory,
}

/// Which submenu of the viewport's Visualization menu a mode is listed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisualizationGroup {
    /// Listed directly: the material-swap views.
    General,
    VirtualGeometry,
    Ssil,
}

/// Shows a debug view on this camera, in a game as well as in the editor.
///
/// The Visualization menu ([`ViewportSettings::visualization_mode`]) reaches
/// editor cameras only, so that a game preview or a thumbnail is never tinted by
/// it. A game that wants one, for a developer overlay, says so on the camera it
/// is for.
///
/// Only the views a rendering feature draws itself
/// ([`VisualizationMode::is_feature_view`]) work this way. The others swap
/// materials, which the editor does.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DebugView(pub VisualizationMode);

impl DebugView {
    /// What a camera shows: its own view, or on an editor camera without one the
    /// menu's.
    pub fn of(own: Option<&Self>, editor_camera: bool, settings: Option<&ViewportSettings>) -> VisualizationMode {
        match (own, settings) {
            (Some(own), _) => own.0,
            (None, Some(settings)) if editor_camera => settings.visualization_mode,
            _ => VisualizationMode::None,
        }
    }
}

impl VisualizationMode {
    pub const ALL: &'static [VisualizationMode] = &[
        Self::None,
        Self::Normals,
        Self::Roughness,
        Self::Metallic,
        Self::Depth,
        Self::UvChecker,
        Self::Matcap,
        Self::VgClusters,
        Self::VgTriangles,
        Self::VgLod,
        Self::VgInstances,
        Self::VgResidency,
        Self::SsilLight,
        Self::SsilOcclusion,
        Self::SsilHistory,
    ];

    /// The submenu this mode is listed in.
    pub fn group(self) -> VisualizationGroup {
        if self.is_virtual_geometry() {
            VisualizationGroup::VirtualGeometry
        } else if self.is_ssil() {
            VisualizationGroup::Ssil
        } else {
            VisualizationGroup::General
        }
    }

    /// A view a rendering feature draws itself, over or in place of the frame
    /// (virtual geometry, SSIL), rather than a material swap.
    ///
    /// These are drawn before TAA, and TAA's jitter and history then smear
    /// and shake flat debug colours, so while one is on the editor viewport
    /// runs without a temporal method (`renzora_antialiasing`).
    pub fn is_feature_view(self) -> bool {
        self.group() != VisualizationGroup::General
    }

    /// One of SSIL's views, which leave materials alone and are drawn by the
    /// SSIL pass.
    pub fn is_ssil(self) -> bool {
        matches!(self, Self::SsilLight | Self::SsilOcclusion | Self::SsilHistory)
    }

    /// The label inside its submenu, where the group's name is already said:
    /// "Clusters" under Virtual Geometry rather than the full [`Self::label`].
    pub fn menu_label(&self) -> &'static str {
        match self {
            Self::VgClusters => "Clusters",
            Self::VgTriangles => "Triangles",
            Self::VgLod => "LOD Level",
            Self::VgInstances => "Instances",
            Self::VgResidency => "Residency",
            Self::SsilLight => "Light",
            Self::SsilOcclusion => "Occlusion",
            Self::SsilHistory => "History",
            other => other.label(),
        }
    }

    /// One of the virtual geometry views, which leave materials alone and are
    /// drawn as an overlay by the virtual geometry renderer.
    pub fn is_virtual_geometry(self) -> bool {
        matches!(
            self,
            Self::VgClusters | Self::VgTriangles | Self::VgLod | Self::VgInstances | Self::VgResidency
        )
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Normals => "Normals",
            Self::Roughness => "Roughness",
            Self::Metallic => "Metallic",
            Self::Depth => "Depth",
            Self::UvChecker => "UV Checker",
            Self::Matcap => "Matcap",
            Self::VgClusters => "Virtual Geometry: Clusters",
            Self::VgTriangles => "Virtual Geometry: Triangles",
            Self::VgLod => "Virtual Geometry: LOD Level",
            Self::VgInstances => "Virtual Geometry: Instances",
            Self::VgResidency => "Virtual Geometry: Residency",
            Self::SsilLight => "SSIL: Light",
            Self::SsilOcclusion => "SSIL: Occlusion",
            Self::SsilHistory => "SSIL: History",
        }
    }
}

/// Which entities the in-viewport name-label overlay draws. Imported models
/// nest hundreds of named sub-meshes under one root, so labeling everything
/// (`All`) carpets dense scenes — the other scopes thin that out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LabelScope {
    /// Every named, non-chrome entity (can be very busy in big models).
    All,
    /// Only top-level objects: a placed model's root and standalone
    /// primitives/lights, not the sub-meshes parented beneath them.
    #[default]
    TopLevel,
    /// Only entities that have an actual mesh (skips empty transform nodes).
    Meshes,
    /// Only the currently selected entity.
    Selected,
}

impl LabelScope {
    pub const ALL: &'static [LabelScope] =
        &[Self::All, Self::TopLevel, Self::Meshes, Self::Selected];

    pub fn label(&self) -> &'static str {
        match self {
            Self::All => "All Entities",
            Self::TopLevel => "Top-Level Objects",
            Self::Meshes => "Meshes Only",
            Self::Selected => "Selected Only",
        }
    }

    /// Parse from the persisted `{:?}` Debug string; unknown → default.
    pub fn from_debug(s: &str) -> Self {
        match s {
            "All" => Self::All,
            "Meshes" => Self::Meshes,
            "Selected" => Self::Selected,
            _ => Self::TopLevel,
        }
    }
}

/// Render feature toggles.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RenderToggles {
    pub textures: bool,
    pub wireframe: bool,
    pub lighting: bool,
    pub shadows: bool,
    /// Solid mesh rendering. Off hides mesh fill (wireframe still renders if on).
    pub mesh: bool,
}

impl Default for RenderToggles {
    fn default() -> Self {
        Self {
            textures: true,
            wireframe: false,
            lighting: true,
            shadows: true,
            mesh: true,
        }
    }
}

/// Physics debug drawing in the viewport, beyond the collider wireframes: what
/// the simulation is actually doing, for testing a scene or a physics engine.
/// Read from contract data only (contacts, velocities, resolved shapes, the
/// cast log), so it shows the same things whichever backend simulates.
///
/// Session state, not saved: these are for a debugging session, and a view
/// that came back full of arrows next launch would only be in the way.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PhysicsDebugView {
    /// Contact points, with normals pointing at the body being pushed.
    pub contacts: bool,
    /// Linear velocity arrows and angular velocity axes.
    pub velocities: bool,
    /// Every collider as the backend received it: mesh triangles, the
    /// terrain's heightfield, the scale applied. Where it differs from the
    /// authored wireframe is where a collider does not match its object.
    pub simulated_shapes: bool,
    /// Grey out bodies their backend has put to sleep.
    pub sleep: bool,
    /// Rays and shape sweeps made this frame, by anything, and what they hit.
    pub queries: bool,
}

/// Collision gizmo visibility mode.
///
/// `Off` exists because the other two only decide *when* collider wireframes
/// appear, never whether they do — a scene full of static bodies had no way to
/// get the green boxes out of the view. It is the state the Gizmos dropdown's
/// "Colliders" switch turns off into; the Selected Only / Always pair below it
/// picks between the remaining two.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CollisionGizmoVisibility {
    Off,
    #[default]
    SelectedOnly,
    Always,
}

/// Snapping settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SnapSettings {
    pub translate_enabled: bool,
    pub translate_snap: f32,
    /// If true, snap the entity's world-space AABB min corner to the grid
    /// instead of its pivot. Aligns cube edges to gridlines.
    pub translate_edge_snap: bool,
    pub rotate_enabled: bool,
    pub rotate_snap: f32,
    pub scale_enabled: bool,
    pub scale_snap: f32,
    /// If true, Y-axis scaling keeps the entity's world-space AABB bottom
    /// fixed (scales upward from the floor instead of symmetrically).
    pub scale_bottom_anchor: bool,
    pub object_snap_enabled: bool,
    pub object_snap_distance: f32,
    pub floor_snap_enabled: bool,
    pub floor_y: f32,
}

impl Default for SnapSettings {
    fn default() -> Self {
        Self {
            translate_enabled: false,
            translate_snap: 1.0,
            translate_edge_snap: true,
            rotate_enabled: false,
            rotate_snap: 15.0,
            scale_enabled: false,
            scale_snap: 0.25,
            scale_bottom_anchor: true,
            object_snap_enabled: true,
            object_snap_distance: 0.5,
            floor_snap_enabled: true,
            floor_y: 0.0,
        }
    }
}

/// Camera sensitivity settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraSettingsState {
    pub move_speed: f32,
    pub look_sensitivity: f32,
    pub orbit_sensitivity: f32,
    pub pan_sensitivity: f32,
    pub zoom_sensitivity: f32,
    pub invert_y: bool,
    pub distance_relative_speed: bool,
    /// Which scene camera the editor viewport mirrors (FOV always; pose on
    /// selection in `Selected` mode).
    pub editor_camera_source: EditorCameraSource,
}

impl Default for CameraSettingsState {
    fn default() -> Self {
        Self {
            move_speed: 10.0,
            look_sensitivity: 0.3,
            orbit_sensitivity: 0.5,
            pan_sensitivity: 1.0,
            zoom_sensitivity: 1.0,
            invert_y: false,
            distance_relative_speed: true,
            editor_camera_source: EditorCameraSource::default(),
        }
    }
}

/// A pending view angle command.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewAngleCommand {
    pub yaw: f32,
    pub pitch: f32,
}


/// Viewport overlay and rendering settings.
///
/// This resource is the single source of truth for the viewport header UI.
/// Other crates (camera, gizmo) read from this to apply changes.
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct ViewportSettings {
    pub render_toggles: RenderToggles,
    pub visualization_mode: VisualizationMode,
    /// The viewport toolbar's group order, by group key, as left by the last
    /// drag. Empty means "the order the toolbar was built in" — the default, and
    /// what a project that predates the setting gets.
    pub toolbar_order: Vec<String>,
    pub show_grid: bool,
    /// How finely the 3D floor grid is divided: 1 is the base cell, and each
    /// step halves the squares (2 = quarters, 4 = sixteenths). Drives the
    /// infinite grid's line frequency, stepped by the -/+ on the Display
    /// dropdown's Grid row. A count rather than a size because the grid is
    /// infinite and unitless — you subdivide what's there, you don't dial in a
    /// cell width. Defaults to **2**: the base cell alone is too coarse to place
    /// anything against at normal editing distances.
    pub grid_divisions: u32,
    pub show_subgrid: bool,
    /// The 2D editor's own grid toggle — independent of the 3D `show_grid`
    /// so turning the 2D grid off doesn't also kill the 3D floor grid.
    /// On by default, and faint ([`DEFAULT_GRID_COLOR_2D`]) so it does not
    /// compete with pixel art. The toolbar's grid pill toggles it in one
    /// click (2D view only).
    pub show_grid_2d: bool,
    /// The 2D view's drag-select shape on empty space: a box (`false`) or a
    /// freehand lasso (`true`), which selects what its outline encloses.
    /// Toolbar toggle (2D view only).
    pub lasso_select_2d: bool,
    /// Moving a 2D sprite lands its edges on whole pixels, so pixel art stays
    /// crisp. Toolbar toggle (2D view only).
    pub pixel_snap_2d: bool,
    /// The 2D measure tool is up: a left-drag measures instead of selecting.
    /// A mode for the moment, so it is not saved with the other settings.
    pub measure_2d: bool,
    /// The 2D colour eyedropper is up: the next left-click samples the colour
    /// on screen and gives it to the selection, instead of selecting. Not saved.
    pub eyedropper_2d: bool,
    /// The 2D guide lines are drawn, and moved sprites snap to them.
    pub show_guides_2d: bool,
    /// Moving a 2D sprite snaps its edges and centre to other objects' edges
    /// and centres, with an alignment line shown. Toolbar toggle (2D only).
    pub smart_snap_2d: bool,
    /// Cell size of the 2D grid, in world units. Its own setting — NOT the
    /// snap step: the grid used to draw at `snap.translate_snap`, which made
    /// the snap pill silently restyle the grid and left the lines misaligned
    /// with the default 16-unit tiles. Editable inline next to the Grid
    /// switch (2D view only).
    pub grid_size_2d: f32,
    /// Square cells, or 2:1 isometric diamonds `grid_size_2d` wide. Decides
    /// both the 2D grid's lines and what a snapped move lands on. Toolbar
    /// toggle next to the grid size (2D view only).
    pub grid_shape_2d: renzora_scene_api::grid::GridShape,
    /// The 2D view's ruler bars (+ tick labels and the cursor marker ticks).
    /// On by default — they're the coordinate reference for the whole 2D
    /// editor — but toggleable for a chrome-free view. Toolbar switch
    /// (2D view only).
    pub show_rulers_2d: bool,
    /// The status-bar cursor-coordinate readout for the 2D view. On by
    /// default; independent of the rulers so either can be shown alone.
    /// Toolbar switch (2D view only).
    pub show_cursor_coords_2d: bool,
    /// 2D grid line colour (R, G, B, A in 0–255). Alpha controls the
    /// minor-line opacity; major lines auto-bump the alpha by ~2× for
    /// the typical Photoshop-style minor/major hierarchy.
    pub grid_color_2d: [u8; 4],
    /// The 2D view's editor gizmo overlays — the always-visible light markers
    /// and the selected light/occluder outlines. On by default; the 2D
    /// counterpart of the 3D "Scene Icons" toggle (which is unreachable in 2D,
    /// since the whole Display dropdown is 3D-only). Toolbar switch, in the 2D
    /// Overlays dropdown (2D view only).
    pub show_gizmos_2d: bool,
    pub show_axis_gizmo: bool,
    /// The statistics readout in the scene's bottom-left corner — object /
    /// vertex / triangle totals, and the elevation range of the terrain you
    /// have in hand.
    ///
    /// **Off** by default. The numbers matter when you go looking for them —
    /// a scene that has started to feel heavy, a terrain whose relief you want
    /// against its envelope — and the rest of the time they are a block of
    /// chrome sitting on the render. Display → Overlays → Statistics.
    pub show_stats: bool,
    /// Toggle for in-viewport scene icons (light bulb / sun / camera glyphs).
    pub show_scene_icons: bool,
    /// Whether the game's own UI — every `UiCanvas` and the template under it —
    /// draws over the editor viewport.
    ///
    /// On by default: a HUD is part of the scene and you usually want it where
    /// you are placing things. Off is for when it is in the way, which a
    /// fullscreen menu over the level you are editing reliably is.
    ///
    /// One switch for the 2D and 3D views alike: hiding the UI is about the
    /// scene you are working on, not about which way you are looking at it.
    pub show_game_ui: bool,
    /// Toggle for in-viewport entity name labels (drawn with Bevy's stroke-font
    /// text gizmos above each named scene entity). Off by default to avoid
    /// clutter — it's an opt-in debug/orientation overlay.
    pub show_labels: bool,
    /// Size multiplier for entity name labels (`1.0` = the default auto size,
    /// which is itself distance-scaled to stay roughly screen-constant).
    pub label_size: f32,
    /// Base RGB colour (0–255) for entity name labels. The selected entity is
    /// always drawn gold regardless, as a selection cue.
    pub label_color: [u8; 3],
    /// Max camera distance at which a label is drawn; farther entities are
    /// culled so big scenes don't carpet the view with text.
    pub label_max_distance: f32,
    /// Which entities get a name label (all / top-level / meshes / selected).
    pub label_scope: LabelScope,
    /// The selected entity's wireframe bounding box. On by default — it is the
    /// primary "this is what you picked" cue — but it fights mesh-hugging work
    /// (sculpting, UV inspection), so it gets its own switch in the Gizmos
    /// dropdown rather than being unconditional.
    pub show_selection_box: bool,
    /// The octahedral bone meshes drawn for every `AnimatorComponent` entity.
    /// On by default. Unlike the line gizmos these are real `Mesh3d` entities
    /// re-spawned each frame, so hiding them is also the cheapest way to get a
    /// dense rig out of the frame budget while working on something else.
    pub show_skeleton_gizmos: bool,
    /// Light falloff wireframes (point radius, spot cones, sun arrow, area
    /// rect, probe box). On by default.
    pub show_light_gizmos: bool,
    /// The selected camera's frustum wireframe + forward arrow. On by default.
    pub show_camera_gizmos: bool,
    /// The editor camera's orbit pivot, drawn while you orbit, pan or zoom
    /// and for a moment after F / End / A / Home move it. On by default: how
    /// far away the pivot is sets how fast zoom and orbit move, and with
    /// nothing on screen a pivot left a kilometre off was invisible.
    pub show_pivot: bool,
    pub collision_gizmo_visibility: CollisionGizmoVisibility,
    pub projection_mode: ProjectionMode,
    pub viewport_mode: ViewportMode,
    pub viewport_view: ViewportView,
    pub camera: CameraSettingsState,
    pub snap: SnapSettings,
    /// Pending view angle command (consumed by camera system).
    pub pending_view_angle: Option<ViewAngleCommand>,
    /// A pending "send the camera home" request, consumed by the camera system,
    /// which restores the orbit's default focus / distance / yaw / pitch — the
    /// same thing the Home key's `ResetCamera` action does. A separate channel
    /// from [`Self::pending_view_angle`] because that one only carries an angle:
    /// a home is also a re-focus on the origin and a reset of the zoom.
    /// Transient, so it is never persisted.
    pub pending_camera_home: bool,
    // VSync and the graphics-quality tier are not here. The editor is the game
    // with chrome on top, so it runs on the game's own `[window] vsync` and
    // `[rendering] graphics_quality`. Each used to have an editor copy as well,
    // and the two disagreeing made a game look frame-limited (or slower) than
    // the editor had shown it.
    /// Render the viewport every frame (`true`), or only when the scene has
    /// changed (`false`, the default).
    ///
    /// The editor UI and the 3D viewport share one renderer and one frame, so a
    /// heavy scene used to drag every panel down to its frame rate. With this
    /// off the viewport renders for a short settle window after something
    /// changes, then holds its last image, and the UI runs at full speed while
    /// nothing in the scene moves. Display > Render > Realtime turns it back on
    /// for shader animation, particles and anything else that moves without the
    /// scene changing. See `renzora_viewport::redraw`.
    pub realtime: bool,
    /// Opacity (0–1) the transform gizmo fades to while a handle is being
    /// dragged. The handles render always-on-top, so at full opacity they hide
    /// whatever you're moving; fading them lets the object stay visible during
    /// the drag. `1.0` keeps the gizmo fully opaque (no fade).
    pub gizmo_drag_opacity: f32,
    /// Show the transform gizmo + selection outline/handles in **every** open
    /// viewport at once. Off by default — the gizmo follows the viewport your
    /// cursor is in, so the other views stay clean — matching most DCCs. Turn it
    /// on to see a (correctly-sized) handle in all viewports simultaneously.
    /// Settings → Viewport.
    pub gizmos_all_viewports: bool,
    /// Anchor the transform gizmo at the BOTTOM centre of the selection's
    /// bounds rather than the middle of them. On by default.
    ///
    /// The middle of the bounding box is where the handles float in mid-air on
    /// anything that stands on the ground: a character gets its move gizmo at
    /// chest height, and dropping it precisely onto a floor means eyeballing an
    /// offset. Anchoring at the base puts the handles where the object meets
    /// the ground, and rotate/scale then pivot about the base too — so a
    /// scaled or turned object stays standing on the surface instead of
    /// sinking into it. Settings → Viewport.
    pub gizmo_pivot_bottom: bool,
}

impl Default for ViewportSettings {
    fn default() -> Self {
        Self {
            render_toggles: RenderToggles::default(),
            visualization_mode: VisualizationMode::default(),
            toolbar_order: Vec::new(),
            show_grid: true,
            grid_divisions: 2,
            show_subgrid: true,
            show_grid_2d: true,
            lasso_select_2d: false,
            pixel_snap_2d: false,
            measure_2d: false,
            eyedropper_2d: false,
            show_guides_2d: true,
            smart_snap_2d: true,
            // Matches the default tilemap tile size (16 units = 16 px art).
            grid_size_2d: 16.0,
            grid_shape_2d: renzora_scene_api::grid::GridShape::Square,
            show_rulers_2d: true,
            show_cursor_coords_2d: true,
            grid_color_2d: DEFAULT_GRID_COLOR_2D,
            show_gizmos_2d: true,
            show_axis_gizmo: true,
            show_stats: false,
            show_scene_icons: true,
            show_game_ui: true,
            show_labels: false,
            label_size: 1.0,
            label_color: [217, 230, 255],
            label_max_distance: 40.0,
            label_scope: LabelScope::default(),
            show_selection_box: true,
            show_skeleton_gizmos: true,
            show_light_gizmos: true,
            show_camera_gizmos: true,
            show_pivot: true,
            collision_gizmo_visibility: CollisionGizmoVisibility::default(),
            projection_mode: ProjectionMode::default(),
            viewport_mode: ViewportMode::default(),
            viewport_view: ViewportView::default(),
            camera: CameraSettingsState::default(),
            snap: SnapSettings::default(),
            pending_view_angle: None,
            pending_camera_home: false,
            realtime: false,
            gizmo_drag_opacity: default_gizmo_drag_opacity(),
            gizmos_all_viewports: false,
            gizmo_pivot_bottom: true,
        }
    }
}

/// Per-viewport transform-gizmo space (World vs Local), independent per slot so
/// one viewport can align the handles to the world axes while another aligns
/// them to the object's own rotation. `true` = Local. The *focused* slot's value
/// is mirrored into the global `GizmoSpace` resource each frame so the analytic
/// drag/hit-test (which always acts on the focused view) and any other
/// `Res<GizmoSpace>` reader keep working unchanged.
#[derive(Resource, Debug, Clone)]
pub struct ViewportGizmoSpace {
    pub local: [bool; VIEWPORT_COUNT],
}

impl Default for ViewportGizmoSpace {
    fn default() -> Self {
        Self {
            local: [false; VIEWPORT_COUNT],
        }
    }
}

// ── Persisted editor preferences (stored in project.toml) ──────────────────
//
// Editor-only fields. Stripped from exported builds (the runtime ignores the
// `[editor]` section of project.toml). Uses `#[serde(default)]` on every
// field so missing entries fall back to sensible defaults.

#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct PersistedViewportSettings {
    pub textures: bool,
    pub wireframe: bool,
    pub lighting: bool,
    pub shadows: bool,
    #[serde(default = "default_true")]
    pub mesh: bool,
    pub visualization_mode: String,
    /// Viewport toolbar group order. Absent for projects saved before the
    /// toolbar could be rearranged, which get the built-in order.
    #[serde(default)]
    pub toolbar_order: Vec<String>,
    pub show_grid: bool,
    /// Grid subdivision steps. Defaults to 1 (undivided) for projects saved
    /// before the field existed.
    #[serde(default = "default_grid_divisions")]
    pub grid_divisions: u32,
    pub show_subgrid: bool,
    /// 2D-view grid toggle. Defaults on.
    #[serde(default = "default_true")]
    pub show_grid_2d: bool,
    /// 2D drag-select is a lasso rather than a box. Defaults off.
    #[serde(default)]
    pub lasso_select_2d: bool,
    /// 2D moves land on whole pixels. Defaults off.
    #[serde(default)]
    pub pixel_snap_2d: bool,
    /// 2D guides are shown. Defaults on.
    #[serde(default = "default_true")]
    pub show_guides_2d: bool,
    /// 2D smart snap. Defaults on.
    #[serde(default = "default_true")]
    pub smart_snap_2d: bool,
    /// 2D grid cell size in world units. Defaults to 16 (the tilemap/pixel-art
    /// convention) for projects saved before the field existed.
    #[serde(default = "default_grid_size_2d")]
    pub grid_size_2d: f32,
    /// 2D grid shape. Square for projects saved before isometric grids.
    #[serde(default)]
    pub grid_shape_2d: renzora_scene_api::grid::GridShape,
    /// 2D-view ruler toggle. Defaults on — rulers pre-date the switch, so
    /// older projects keep looking the way they did.
    #[serde(default = "default_true")]
    pub show_rulers_2d: bool,
    /// 2D-view status-bar coordinate readout toggle. Defaults on (the
    /// readout pre-dates the switch).
    #[serde(default = "default_true")]
    pub show_cursor_coords_2d: bool,
    /// 2D grid line colour (R, G, B, A in 0–255). Defaults to subtle
    /// white when missing; major / minor split is automatic in the
    /// drawer.
    #[serde(default = "default_grid_color_2d")]
    pub grid_color_2d: [u8; 4],
    /// Written `true` by every save since the 2D grid became on by default and
    /// softer. Absent (`false`) means the two fields above were saved under the
    /// old defaults, so `apply` migrates them once.
    #[serde(default)]
    pub grid_2d_defaults_v2: bool,
    /// 2D-view gizmo-overlay toggle. Defaults on — the markers pre-date the
    /// switch, so older projects keep showing them.
    #[serde(default = "default_true")]
    pub show_gizmos_2d: bool,
    pub show_axis_gizmo: bool,
    /// Statistics-overlay toggle. Defaults off, matching a fresh project — a
    /// project saved before the overlay existed shouldn't gain chrome it never
    /// asked for on first open.
    #[serde(default)]
    pub show_stats: bool,
    #[serde(default = "default_true")]
    pub show_scene_icons: bool,
    #[serde(default = "default_true")]
    pub show_game_ui: bool,
    #[serde(default)]
    pub show_labels: bool,
    #[serde(default = "default_label_size")]
    pub label_size: f32,
    #[serde(default = "default_label_color")]
    pub label_color: [u8; 3],
    #[serde(default = "default_label_max_distance")]
    pub label_max_distance: f32,
    #[serde(default)]
    pub label_scope: String,
    /// Gizmo-visibility switches. All default on: every one of these gizmos
    /// pre-dates its switch, so a project saved before the Gizmos dropdown
    /// existed opens looking exactly as it did.
    #[serde(default = "default_true")]
    pub show_selection_box: bool,
    #[serde(default = "default_true")]
    pub show_skeleton_gizmos: bool,
    #[serde(default = "default_true")]
    pub show_light_gizmos: bool,
    #[serde(default = "default_true")]
    pub show_camera_gizmos: bool,
    #[serde(default = "default_true")]
    pub show_pivot: bool,
    /// The collider gizmo's on/off half. Stored separately from
    /// `collision_always` (rather than replacing both with one enum string) so
    /// existing configs keep their Selected Only / Always choice: they simply
    /// lack this key and default to on, which reproduces the old two-state
    /// behaviour exactly.
    #[serde(default = "default_true")]
    pub show_collider_gizmos: bool,
    pub collision_always: bool,
    pub orthographic: bool,
    pub move_speed: f32,
    pub look_sensitivity: f32,
    pub orbit_sensitivity: f32,
    pub pan_sensitivity: f32,
    pub zoom_sensitivity: f32,
    pub invert_y: bool,
    pub distance_relative_speed: bool,
    /// `"Default"` or `"Selected"` — which scene camera drives the editor view.
    #[serde(default)]
    pub editor_camera_source: String,
    pub translate_enabled: bool,
    pub translate_snap: f32,
    pub translate_edge_snap: bool,
    pub rotate_enabled: bool,
    pub rotate_snap: f32,
    pub scale_enabled: bool,
    pub scale_snap: f32,
    pub scale_bottom_anchor: bool,
    pub object_snap_enabled: bool,
    pub object_snap_distance: f32,
    pub floor_snap_enabled: bool,
    pub floor_y: f32,
    // `vsync` and `graphics_quality` were saved here until the editor started
    // following the game's own settings. A project that still has them loads
    // fine: serde skips keys the struct no longer names.
    /// Defaults off, the same as a fresh project: rendering on change is what
    /// every project gets from now on.
    #[serde(default)]
    pub realtime: bool,
    #[serde(default = "default_gizmo_drag_opacity")]
    pub gizmo_drag_opacity: f32,
    /// Missing in configs written before this field existed → `false`.
    #[serde(default)]
    pub gizmos_all_viewports: bool,
}

impl PersistedViewportSettings {
    pub fn from_settings(s: &ViewportSettings) -> Self {
        let rt = s.render_toggles;
        let c = s.camera;
        let sn = s.snap;
        Self {
            textures: rt.textures,
            wireframe: rt.wireframe,
            lighting: rt.lighting,
            shadows: rt.shadows,
            mesh: rt.mesh,
            visualization_mode: format!("{:?}", s.visualization_mode),
            toolbar_order: s.toolbar_order.clone(),
            show_grid: s.show_grid,
            grid_divisions: s.grid_divisions,
            show_subgrid: s.show_subgrid,
            show_grid_2d: s.show_grid_2d,
            lasso_select_2d: s.lasso_select_2d,
            pixel_snap_2d: s.pixel_snap_2d,
            show_guides_2d: s.show_guides_2d,
            smart_snap_2d: s.smart_snap_2d,
            grid_size_2d: s.grid_size_2d,
            grid_shape_2d: s.grid_shape_2d,
            show_rulers_2d: s.show_rulers_2d,
            show_cursor_coords_2d: s.show_cursor_coords_2d,
            grid_color_2d: s.grid_color_2d,
            grid_2d_defaults_v2: true,
            show_gizmos_2d: s.show_gizmos_2d,
            show_axis_gizmo: s.show_axis_gizmo,
            show_stats: s.show_stats,
            show_scene_icons: s.show_scene_icons,
            show_game_ui: s.show_game_ui,
            show_labels: s.show_labels,
            label_size: s.label_size,
            label_color: s.label_color,
            label_max_distance: s.label_max_distance,
            label_scope: format!("{:?}", s.label_scope),
            show_selection_box: s.show_selection_box,
            show_skeleton_gizmos: s.show_skeleton_gizmos,
            show_light_gizmos: s.show_light_gizmos,
            show_camera_gizmos: s.show_camera_gizmos,
            show_pivot: s.show_pivot,
            show_collider_gizmos: !matches!(
                s.collision_gizmo_visibility,
                CollisionGizmoVisibility::Off
            ),
            collision_always: matches!(
                s.collision_gizmo_visibility,
                CollisionGizmoVisibility::Always
            ),
            orthographic: matches!(s.projection_mode, ProjectionMode::Orthographic),
            move_speed: c.move_speed,
            look_sensitivity: c.look_sensitivity,
            orbit_sensitivity: c.orbit_sensitivity,
            pan_sensitivity: c.pan_sensitivity,
            zoom_sensitivity: c.zoom_sensitivity,
            invert_y: c.invert_y,
            distance_relative_speed: c.distance_relative_speed,
            editor_camera_source: format!("{:?}", c.editor_camera_source),
            translate_enabled: sn.translate_enabled,
            translate_snap: sn.translate_snap,
            translate_edge_snap: sn.translate_edge_snap,
            rotate_enabled: sn.rotate_enabled,
            rotate_snap: sn.rotate_snap,
            scale_enabled: sn.scale_enabled,
            scale_snap: sn.scale_snap,
            scale_bottom_anchor: sn.scale_bottom_anchor,
            object_snap_enabled: sn.object_snap_enabled,
            object_snap_distance: sn.object_snap_distance,
            floor_snap_enabled: sn.floor_snap_enabled,
            floor_y: sn.floor_y,
            realtime: s.realtime,
            gizmo_drag_opacity: s.gizmo_drag_opacity,
            gizmos_all_viewports: s.gizmos_all_viewports,
        }
    }

    pub fn apply(&self, s: &mut ViewportSettings) {
        s.render_toggles = RenderToggles {
            textures: self.textures,
            wireframe: self.wireframe,
            lighting: self.lighting,
            shadows: self.shadows,
            mesh: self.mesh,
        };
        s.visualization_mode = match self.visualization_mode.as_str() {
            "Normals" => VisualizationMode::Normals,
            "Roughness" => VisualizationMode::Roughness,
            "Metallic" => VisualizationMode::Metallic,
            "Depth" => VisualizationMode::Depth,
            "UvChecker" => VisualizationMode::UvChecker,
            "Matcap" => VisualizationMode::Matcap,
            "VgClusters" => VisualizationMode::VgClusters,
            "VgTriangles" => VisualizationMode::VgTriangles,
            "VgLod" => VisualizationMode::VgLod,
            "VgInstances" => VisualizationMode::VgInstances,
            "VgResidency" => VisualizationMode::VgResidency,
            "SsilLight" => VisualizationMode::SsilLight,
            "SsilOcclusion" => VisualizationMode::SsilOcclusion,
            "SsilHistory" => VisualizationMode::SsilHistory,
            _ => VisualizationMode::None,
        };
        s.toolbar_order = self.toolbar_order.clone();
        s.show_grid = self.show_grid;
        s.grid_divisions = self.grid_divisions.clamp(1, 64);
        s.show_subgrid = self.show_subgrid;
        s.grid_size_2d = self.grid_size_2d;
        s.grid_shape_2d = self.grid_shape_2d;
        s.lasso_select_2d = self.lasso_select_2d;
        s.pixel_snap_2d = self.pixel_snap_2d;
        s.show_guides_2d = self.show_guides_2d;
        s.smart_snap_2d = self.smart_snap_2d;
        s.show_rulers_2d = self.show_rulers_2d;
        s.show_cursor_coords_2d = self.show_cursor_coords_2d;
        if self.grid_2d_defaults_v2 {
            s.show_grid_2d = self.show_grid_2d;
            s.grid_color_2d = self.grid_color_2d;
        } else {
            // Saved before the 2D grid's defaults changed. Every save writes
            // every field, so `false` and the old colour are what everybody
            // has whether they chose them or not: the grid goes on, and the
            // colour moves to the new softer default unless it was changed.
            s.show_grid_2d = true;
            s.grid_color_2d = if OLD_GRID_COLORS_2D.contains(&self.grid_color_2d) {
                DEFAULT_GRID_COLOR_2D
            } else {
                self.grid_color_2d
            };
        }
        s.show_gizmos_2d = self.show_gizmos_2d;
        s.show_axis_gizmo = self.show_axis_gizmo;
        s.show_stats = self.show_stats;
        s.show_scene_icons = self.show_scene_icons;
        s.show_game_ui = self.show_game_ui;
        s.show_labels = self.show_labels;
        s.label_size = self.label_size;
        s.label_color = self.label_color;
        s.label_max_distance = self.label_max_distance;
        s.label_scope = LabelScope::from_debug(&self.label_scope);
        s.show_selection_box = self.show_selection_box;
        s.show_skeleton_gizmos = self.show_skeleton_gizmos;
        s.show_light_gizmos = self.show_light_gizmos;
        s.show_camera_gizmos = self.show_camera_gizmos;
        s.show_pivot = self.show_pivot;
        s.collision_gizmo_visibility = match (self.show_collider_gizmos, self.collision_always) {
            (false, _) => CollisionGizmoVisibility::Off,
            (true, true) => CollisionGizmoVisibility::Always,
            (true, false) => CollisionGizmoVisibility::SelectedOnly,
        };
        s.projection_mode = if self.orthographic {
            ProjectionMode::Orthographic
        } else {
            ProjectionMode::Perspective
        };
        s.camera = CameraSettingsState {
            move_speed: self.move_speed,
            look_sensitivity: self.look_sensitivity,
            orbit_sensitivity: self.orbit_sensitivity,
            pan_sensitivity: self.pan_sensitivity,
            zoom_sensitivity: self.zoom_sensitivity,
            invert_y: self.invert_y,
            distance_relative_speed: self.distance_relative_speed,
            editor_camera_source: match self.editor_camera_source.as_str() {
                "Selected" => EditorCameraSource::Selected,
                _ => EditorCameraSource::Default,
            },
        };
        s.snap = SnapSettings {
            translate_enabled: self.translate_enabled,
            translate_snap: self.translate_snap,
            translate_edge_snap: self.translate_edge_snap,
            rotate_enabled: self.rotate_enabled,
            rotate_snap: self.rotate_snap,
            scale_enabled: self.scale_enabled,
            scale_snap: self.scale_snap,
            scale_bottom_anchor: self.scale_bottom_anchor,
            object_snap_enabled: self.object_snap_enabled,
            object_snap_distance: self.object_snap_distance,
            floor_snap_enabled: self.floor_snap_enabled,
            floor_y: self.floor_y,
        };
        s.realtime = self.realtime;
        s.gizmo_drag_opacity = self.gizmo_drag_opacity;
        s.gizmos_all_viewports = self.gizmos_all_viewports;
    }
}

fn default_true() -> bool {
    true
}

fn default_grid_divisions() -> u32 {
    2
}

fn default_grid_size_2d() -> f32 {
    16.0
}

fn default_grid_color_2d() -> [u8; 4] {
    DEFAULT_GRID_COLOR_2D
}

/// The 2D grid's line colour: white at about 4% for the cell lines, which the
/// drawer brightens by 1.6x for every eighth. The grid sits behind the art and
/// only has to be findable; at the old 8% the lines competed with pixel art.
pub const DEFAULT_GRID_COLOR_2D: [u8; 4] = [255, 255, 255, 10];

/// Colours earlier builds used as the 2D grid default, so a saved one can be
/// told apart from a colour somebody picked. See `grid_2d_defaults_v2`.
const OLD_GRID_COLORS_2D: [[u8; 4]; 2] = [[255, 255, 255, 20], [255, 255, 255, 18]];

fn default_label_size() -> f32 {
    1.0
}

fn default_label_color() -> [u8; 3] {
    [217, 230, 255]
}

fn default_label_max_distance() -> f32 {
    40.0
}

fn default_gizmo_drag_opacity() -> f32 {
    0.25
}

/// **Gone from `project.toml`.** Editor preferences used to live in a project's
/// own file under `[editor]`. They are per-user, so the viewport settings moved
/// to the `[viewport]` section of `~/.renzora/settings.toml`, and
/// `ProjectConfig` has no `editor` field any more. A project file is what a game
/// ships with, and none of that describes the game.
///
/// The type survives only so the migration can name the old shape while reading
/// a `project.toml` written before the move; see
/// `renzora_viewport::persistence::legacy_viewport_prefs`. Nothing serializes it
/// any more. An old file's tutorial keys are ignored: the tutorial is gone.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct EditorPrefs {
    pub viewport: PersistedViewportSettings,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 1280x720 game shown letterboxed in a 1600x1000 window: the window
    /// cursor maps into the game's pixels, and the bars map to nothing.
    #[test]
    fn a_window_cursor_maps_into_the_stretched_view() {
        let view = StretchedView {
            size: UVec2::new(1280, 720),
            rect: Rect::from_center_size(Vec2::new(800.0, 500.0), Vec2::new(1600.0, 900.0)),
        };
        assert_eq!(view.window_to_view(Vec2::new(800.0, 500.0)), Some(Vec2::new(640.0, 360.0)));
        assert_eq!(view.window_to_view(Vec2::new(0.0, 50.0)), Some(Vec2::ZERO));
        assert_eq!(view.window_to_view(Vec2::new(800.0, 20.0)), None);
    }

    fn nondefault_viewport() -> ViewportSettings {
        // Touch every field so the round-trip really exercises the
        // PersistedViewportSettings <-> ViewportSettings bridge — a missed
        // field on either side would make this test fail.
        ViewportSettings {
            render_toggles: RenderToggles {
                textures: false,
                wireframe: true,
                lighting: false,
                shadows: false,
                mesh: false,
            },
            visualization_mode: VisualizationMode::Normals,
            toolbar_order: vec!["snaps".into(), "tools".into()],
            show_grid: false,
            grid_divisions: 4,
            show_subgrid: false,
            // Non-default (defaults are false / true / true) so the round-trip
            // exercises all three 2D toggles.
            show_grid_2d: true,
            lasso_select_2d: true,
            pixel_snap_2d: true,
            measure_2d: false,
            eyedropper_2d: false,
            show_guides_2d: false,
            smart_snap_2d: false,
            grid_size_2d: 32.0,
            grid_shape_2d: renzora_scene_api::grid::GridShape::Isometric,
            show_rulers_2d: false,
            show_cursor_coords_2d: false,
            grid_color_2d: [128, 200, 255, 60],
            show_gizmos_2d: false,
            show_axis_gizmo: false,
            // Defaults to false, so true is the non-default here.
            show_stats: true,
            // Defaults to true, so false is the non-default this test wants.
            gizmo_pivot_bottom: false,
            show_scene_icons: false,
            show_game_ui: false,
            show_labels: true,
            label_size: 2.5,
            label_color: [10, 20, 30],
            label_max_distance: 99.0,
            label_scope: LabelScope::Selected,
            // All four default to true, so false round-trips the new switches.
            show_selection_box: false,
            show_skeleton_gizmos: false,
            show_light_gizmos: false,
            show_camera_gizmos: false,
            show_pivot: false,
            collision_gizmo_visibility: CollisionGizmoVisibility::Always,
            projection_mode: ProjectionMode::Orthographic,
            viewport_mode: ViewportMode::default(),
            viewport_view: ViewportView::default(),
            camera: CameraSettingsState {
                move_speed: 11.5,
                look_sensitivity: 0.7,
                orbit_sensitivity: 0.42,
                pan_sensitivity: 1.7,
                zoom_sensitivity: 2.3,
                invert_y: true,
                distance_relative_speed: false,
                editor_camera_source: EditorCameraSource::Selected,
            },
            snap: SnapSettings {
                translate_enabled: true,
                translate_snap: 0.5,
                translate_edge_snap: true,
                rotate_enabled: true,
                rotate_snap: 15.0,
                scale_enabled: false,
                scale_snap: 0.25,
                scale_bottom_anchor: true,
                object_snap_enabled: true,
                object_snap_distance: 1.5,
                floor_snap_enabled: true,
                floor_y: -1.5,
            },
            pending_view_angle: None,
            pending_camera_home: false,
            // Non-default (default is false) so the round-trip exercises it.
            realtime: true,
            gizmo_drag_opacity: 0.6,
            // Non-default (default is false) so the round-trip exercises it.
            gizmos_all_viewports: true,
        }
    }

    #[test]
    fn persisted_round_trip_preserves_every_field() {
        let original = nondefault_viewport();
        let persisted = PersistedViewportSettings::from_settings(&original);
        let mut restored = ViewportSettings::default();
        persisted.apply(&mut restored);

        // Skip pending_view_angle / pending_camera_home (transient) and
        // viewport_mode (not persisted).
        assert_eq!(original.render_toggles, restored.render_toggles);
        assert!(matches!(
            restored.visualization_mode,
            VisualizationMode::Normals
        ));
        assert_eq!(original.show_grid, restored.show_grid);
        assert_eq!(original.grid_divisions, restored.grid_divisions);
        assert_eq!(original.toolbar_order, restored.toolbar_order);
        assert_eq!(original.show_subgrid, restored.show_subgrid);
        assert_eq!(original.show_grid_2d, restored.show_grid_2d);
        assert_eq!(original.grid_color_2d, restored.grid_color_2d);
        assert_eq!(original.lasso_select_2d, restored.lasso_select_2d);
        assert_eq!(original.pixel_snap_2d, restored.pixel_snap_2d);
        assert_eq!(original.show_guides_2d, restored.show_guides_2d);
        assert_eq!(original.smart_snap_2d, restored.smart_snap_2d);
        assert_eq!(original.grid_size_2d, restored.grid_size_2d);
        assert_eq!(original.grid_shape_2d, restored.grid_shape_2d);
        assert_eq!(original.show_rulers_2d, restored.show_rulers_2d);
        assert_eq!(original.show_cursor_coords_2d, restored.show_cursor_coords_2d);
        assert_eq!(original.show_gizmos_2d, restored.show_gizmos_2d);
        assert_eq!(original.show_axis_gizmo, restored.show_axis_gizmo);
        assert_eq!(original.show_stats, restored.show_stats);
        assert_eq!(original.show_scene_icons, restored.show_scene_icons);
        assert_eq!(original.show_labels, restored.show_labels);
        assert_eq!(original.label_size, restored.label_size);
        assert_eq!(original.label_color, restored.label_color);
        assert_eq!(original.label_max_distance, restored.label_max_distance);
        assert_eq!(original.label_scope, restored.label_scope);
        assert_eq!(original.show_selection_box, restored.show_selection_box);
        assert_eq!(original.show_skeleton_gizmos, restored.show_skeleton_gizmos);
        assert_eq!(original.show_light_gizmos, restored.show_light_gizmos);
        assert_eq!(original.show_camera_gizmos, restored.show_camera_gizmos);
        assert_eq!(original.show_pivot, restored.show_pivot);
        assert!(matches!(
            restored.collision_gizmo_visibility,
            CollisionGizmoVisibility::Always
        ));
        assert!(matches!(
            restored.projection_mode,
            ProjectionMode::Orthographic
        ));
        assert_eq!(original.camera, restored.camera);
        assert_eq!(original.snap, restored.snap);
        assert_eq!(original.realtime, restored.realtime);
        assert_eq!(original.gizmo_drag_opacity, restored.gizmo_drag_opacity);
        assert_eq!(
            original.gizmos_all_viewports,
            restored.gizmos_all_viewports
        );
    }

    /// A project saved while the editor had its own VSync and quality tier
    /// still carries both keys under `[editor.viewport]`. They must not stop
    /// the rest of the viewport prefs loading.
    /// Settings saved before the 2D grid's defaults changed: the grid is on
    /// afterwards and the old default colour becomes the new one, but a colour
    /// somebody picked survives.
    #[test]
    fn pre_v2_grid_settings_migrate_once() {
        let mut s = ViewportSettings::default();
        let old: PersistedViewportSettings =
            toml::from_str("show_grid_2d = false\ngrid_color_2d = [255, 255, 255, 20]\n").unwrap();
        old.apply(&mut s);
        assert!(s.show_grid_2d);
        assert_eq!(s.grid_color_2d, DEFAULT_GRID_COLOR_2D);

        let picked: PersistedViewportSettings =
            toml::from_str("show_grid_2d = false\ngrid_color_2d = [0, 255, 0, 90]\n").unwrap();
        picked.apply(&mut s);
        assert_eq!(s.grid_color_2d, [0, 255, 0, 90]);

        // Saved since: what it says is what was chosen, off included.
        let mut off = ViewportSettings::default();
        off.show_grid_2d = false;
        PersistedViewportSettings::from_settings(&off).apply(&mut s);
        assert!(!s.show_grid_2d);
    }

    #[test]
    fn retired_vsync_and_quality_keys_still_load() {
        let parsed: PersistedViewportSettings = toml::from_str(
            "vsync = false\ngraphics_quality = \"High\"\nshow_grid = false",
        )
        .expect("parse");
        assert!(!parsed.show_grid);
    }

    #[test]
    fn visualization_mode_string_round_trips_through_persisted() {
        for &mode in VisualizationMode::ALL {
            let mut s = ViewportSettings::default();
            s.visualization_mode = mode;
            let p = PersistedViewportSettings::from_settings(&s);
            let mut restored = ViewportSettings::default();
            p.apply(&mut restored);
            assert!(
                std::mem::discriminant(&restored.visualization_mode)
                    == std::mem::discriminant(&mode),
                "round trip lost mode {:?}, got {:?}",
                mode,
                restored.visualization_mode,
            );
        }
    }

    #[test]
    fn collision_gizmo_visibility_round_trips_all_three_states() {
        for mode in [
            CollisionGizmoVisibility::Off,
            CollisionGizmoVisibility::SelectedOnly,
            CollisionGizmoVisibility::Always,
        ] {
            let mut s = ViewportSettings::default();
            s.collision_gizmo_visibility = mode;
            let p = PersistedViewportSettings::from_settings(&s);
            let mut restored = ViewportSettings::default();
            p.apply(&mut restored);
            assert_eq!(
                restored.collision_gizmo_visibility, mode,
                "round trip lost {:?}",
                mode
            );
        }
    }

    #[test]
    fn configs_without_the_collider_switch_keep_their_old_two_state_choice() {
        // `show_collider_gizmos` post-dates `collision_always`, so a project
        // saved before the Off state existed must never come back as Off —
        // it should land on whichever of the original two it had.
        for (toml_src, want) in [
            ("collision_always = false", CollisionGizmoVisibility::SelectedOnly),
            ("collision_always = true", CollisionGizmoVisibility::Always),
        ] {
            let parsed: PersistedViewportSettings = toml::from_str(toml_src).expect("parse");
            let mut restored = ViewportSettings::default();
            parsed.apply(&mut restored);
            assert_eq!(restored.collision_gizmo_visibility, want);
        }
    }

    #[test]
    fn editor_prefs_default_has_default_viewport() {
        let prefs = EditorPrefs::default();
        assert_eq!(prefs.viewport, PersistedViewportSettings::default());
    }

    #[test]
    fn persisted_viewport_serde_is_keyed_by_field_name() {
        // Hand-rolled TOML has to deserialize cleanly — proves we didn't
        // accidentally tag the struct or rename a field.
        let s = r#"
            textures = true
            wireframe = false
            lighting = true
            shadows = true
            mesh = true
            visualization_mode = "None"
            show_grid = true
            show_subgrid = true
            show_axis_gizmo = true
            show_scene_icons = true
            collision_always = false
            orthographic = false
            move_speed = 10.0
            look_sensitivity = 1.0
            orbit_sensitivity = 1.0
            pan_sensitivity = 1.0
            zoom_sensitivity = 1.0
            invert_y = false
            distance_relative_speed = true
            translate_enabled = false
            translate_snap = 1.0
            translate_edge_snap = false
            rotate_enabled = false
            rotate_snap = 15.0
            scale_enabled = false
            scale_snap = 0.1
            scale_bottom_anchor = false
            object_snap_enabled = false
            object_snap_distance = 1.0
            floor_snap_enabled = false
            floor_y = 0.0
        "#;
        let parsed: PersistedViewportSettings = toml::from_str(s).expect("parse");
        assert!(parsed.mesh);
    }
}
