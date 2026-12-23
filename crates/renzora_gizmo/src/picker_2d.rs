//! 2D viewport interaction — click-to-pick (with shift/ctrl multi-select),
//! rubber-band box selection, drag-to-move (moves the whole multi-selection),
//! resize handles, a rotate handle, and the viewport cursor.
//!
//! Shape: on left-click the picker decides whether the user grabbed the
//! rotate handle or a resize handle of the currently-selected sprite, the
//! body of any sprite, or empty space — and stores that decision in
//! [`Drag2dState`]. [`drag_move_2d_system`] then executes Move / Resize /
//! Rotate each frame until the mouse is released. A press on empty space arms
//! a rubber band instead ([`box_select_2d_system`]): drag to select every
//! sprite the band touches (Shift adds to the selection, Ctrl toggles), while
//! a no-drag release keeps the old click-empty-clears behaviour.
//!
//! Modifier clicks on a body: **Ctrl+click** toggles the entity in/out of the
//! selection, **Shift+click** adds it. A plain click on an entity that's
//! already part of a multi-selection keeps the selection and starts a group
//! move — every selected entity keeps its own cursor offset in
//! [`Drag2dState::move_set`], so the group translates rigidly.
//!
//! Rotation-aware throughout: hit-tests, alpha sampling, and resize all work
//! in the sprite's LOCAL frame (cursor rotated by the inverse of the entity's
//! z rotation), so a rotated sprite picks and resizes exactly along its own
//! axes. The captured resize bounds are local half-extents; only the final
//! translation is rotated back into world space.
//!
//! [`update_cursor_2d`] separately publishes the hover cursor each frame
//! (Move over a selected body, directional resize over handles, grab over the
//! rotate handle) via the shared [`ViewportCursorRequest`] — ember's cursor
//! system consumes it, keeping a single writer of the window `CursorIcon`.
//!
//! All work is gated on `viewport_view == Two`.

use bevy::prelude::*;
use bevy::sprite::Sprite;
use bevy::window::{PrimaryWindow, SystemCursorIcon};
use renzora_platform_api::resize::{resize_in_flight, ResizeBusy};
use renzora_viewport_api::{
    ViewportBoxSelect2d, ViewportCursorRequest, ViewportSettings, ViewportState, ViewportView,
};
// `HideInHierarchy` keeps the picker to scene content: the editor's own
// offscreen sprites (the Sprite Material preview's 640x640 sample sits at the
// origin on a layer the viewport does not draw) were clickable, so a click in
// an empty-looking spot selected editor chrome that could then be moved or
// deleted.
use renzora_scene_api::{HideInHierarchy, Node2d, PickBounds2d, PickOutline2d};
use renzora_project_api::PlayModeState;
use renzora_editor_framework::EditorSelection;

/// Cursor travel (window px) below which a rubber-band release counts as a
/// plain click on empty space (clear selection) rather than a box select.
const BOX_SELECT_MIN_PX: f32 = 4.0;

/// Hit threshold for handle picking, in panel pixels. Generous so users
/// don't have to be sub-pixel accurate on a small sprite.
pub(crate) const HANDLE_HIT_RADIUS: f32 = 8.0;
/// Distance of the rotate handle above the selection's top-center handle,
/// in panel pixels. Matches the overlay drawing in `native_overlay_2d`.
pub const ROTATE_HANDLE_OFFSET_PX: f32 = 22.0;
/// Grab radius of the rotate button, which the overlay draws 28 px across.
const ROTATE_BUTTON_RADIUS: f32 = 15.0;

/// Where a selected sprite's handles are, matching the overlay
/// (`overlay_2d`), so handles are grabbed where they are drawn.
pub(crate) struct HandleBox {
    /// The box the body test and (without a cube) the handles use, in world
    /// space: its centre, and half extents unrotated about it.
    pub center: Vec2,
    pub half: Vec2,
    /// Pixel art's tight box round what it draws, in the sprite's local
    /// frame; `None` for a smoothly filtered sprite, which keeps its bounds.
    pub tight: Option<(Vec2, Vec2)>,
    /// On an isometric grid, the box in the room the pixel art is framed by
    /// (see `IsoCube`), in the sprite's local frame; its corners are the
    /// handles.
    pub cube: Option<renzora_viewport_api::outline::IsoCube>,
}

/// The handle box for `sprite` at `translation`, turned by `angle`. Pixel art
/// uses the tight box round what it draws, not out in its transparent margin,
/// and on an isometric grid the isometric box round it.
pub(crate) fn handle_box(
    sprite: &Sprite,
    images: &Assets<Image>,
    outlines: Option<&renzora_viewport_api::outline::SpriteOutlines>,
    translation: Vec2,
    angle: f32,
    iso: bool,
) -> Option<HandleBox> {
    let size = sprite_size_from_query(sprite, images)?;
    if !renzora_viewport_api::sprite_pick::is_pixel_art(sprite, images) {
        return Some(HandleBox { center: translation, half: size * 0.5, tight: None, cube: None });
    }
    let (lo, hi) = outlines.map_or((-size * 0.5, size * 0.5), |o| o.local_bounds(sprite, images, size));
    let cube = if iso { outlines.and_then(|o| o.local_cube(sprite, images, size)) } else { None };
    Some(HandleBox {
        center: translation + Rot2::radians(angle) * ((lo + hi) * 0.5),
        half: (hi - lo) * 0.5,
        tight: Some((lo, hi)),
        cube,
    })
}

/// An isometric frame's handle points in world space: the four scale
/// handles (top-left, top-right, bottom-left, bottom-right) and the highest
/// corner the rotate button floats above.
#[derive(Clone, Copy)]
pub(crate) struct CubeHandles {
    pub corners: [Vec2; 4],
    pub crown: Vec2,
}

impl CubeHandles {
    /// `cube` (in the sprite's local frame) placed at `translation`, turned
    /// by `angle`.
    pub(crate) fn place(cube: &renzora_viewport_api::outline::IsoCube, translation: Vec2, angle: f32) -> Self {
        let rot = Rot2::radians(angle);
        Self {
            corners: cube.handle_corners().map(|p| translation + rot * p),
            crown: translation + rot * cube.crown(),
        }
    }
}

/// The grabbed and the anchoring (opposite) point of a pixel-art corner
/// handle, in the sprite's local frame: the cube's corners when it has one,
/// else the tight box's.
pub(crate) fn corner_pair(
    handle: ResizeHandle,
    tight: (Vec2, Vec2),
    cube: Option<&renzora_viewport_api::outline::IsoCube>,
) -> Option<(Vec2, Vec2)> {
    let (lo, hi) = tight;
    let [nw, ne, sw, se] = match cube {
        Some(c) => c.handle_corners(),
        None => [Vec2::new(lo.x, hi.y), hi, lo, Vec2::new(hi.x, lo.y)],
    };
    match handle {
        ResizeHandle::NW => Some((nw, se)),
        ResizeHandle::NE => Some((ne, sw)),
        ResizeHandle::SW => Some((sw, ne)),
        ResizeHandle::SE => Some((se, nw)),
        _ => None,
    }
}

/// Half-extent (world units) of the clickable / draggable box for a spriteless
/// 2D node — Point Light 2D, Occluder 2D, an empty `Node2d` group. These carry
/// no renderable geometry, so the sprite hit-test finds nothing and they'd be
/// selectable only from the Hierarchy and never draggable. Picking them against
/// this fixed box makes them behave like any other 2D entity, and the value
/// matches the selection frame the overlay draws for bare `Node2d`
/// (`native_overlay_2d`), so the hit area equals what's on screen.
const NODE_MARKER_HALF: f32 = 20.0;

/// Which resize handle the user grabbed. Named by which corner / edge
/// of the entity's LOCAL box the handle sits at (N = local +Y).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ResizeHandle {
    NW,
    N,
    NE,
    W,
    E,
    SW,
    S,
    SE,
}

impl ResizeHandle {
    /// Per-frame resize in the sprite's LOCAL frame: given the cursor's local
    /// position and the local bounds captured at drag start, returns
    /// `(new_local_center, new_size)`. The opposite handle stays anchored.
    pub(crate) fn resize(self, cursor: Vec2, init_min: Vec2, init_max: Vec2) -> (Vec2, Vec2) {
        let (mut min_x, mut max_x, mut min_y, mut max_y) =
            (init_min.x, init_max.x, init_min.y, init_max.y);
        match self {
            ResizeHandle::NW => {
                min_x = cursor.x;
                max_y = cursor.y;
            }
            ResizeHandle::N => {
                max_y = cursor.y;
            }
            ResizeHandle::NE => {
                max_x = cursor.x;
                max_y = cursor.y;
            }
            ResizeHandle::W => {
                min_x = cursor.x;
            }
            ResizeHandle::E => {
                max_x = cursor.x;
            }
            ResizeHandle::SW => {
                min_x = cursor.x;
                min_y = cursor.y;
            }
            ResizeHandle::S => {
                min_y = cursor.y;
            }
            ResizeHandle::SE => {
                max_x = cursor.x;
                min_y = cursor.y;
            }
        }
        // Allow flipping the box so dragging past the opposite handle
        // mirrors instead of going negative on the size.
        let (lo_x, hi_x) = if min_x <= max_x {
            (min_x, max_x)
        } else {
            (max_x, min_x)
        };
        let (lo_y, hi_y) = if min_y <= max_y {
            (min_y, max_y)
        } else {
            (max_y, min_y)
        };
        // Floor at 1 world unit so the sprite stays visible / pickable.
        let size = Vec2::new((hi_x - lo_x).max(1.0), (hi_y - lo_y).max(1.0));
        let translation = Vec2::new((lo_x + hi_x) * 0.5, (lo_y + hi_y) * 0.5);
        (translation, size)
    }

    /// A corner handle, which can scale both axes together.
    pub(crate) fn is_corner(self) -> bool {
        matches!(self, ResizeHandle::NW | ResizeHandle::NE | ResizeHandle::SW | ResizeHandle::SE)
    }

    /// The handle's outward direction in the entity's LOCAL frame (N = +Y).
    fn local_dir(self) -> Vec2 {
        match self {
            ResizeHandle::NW => Vec2::new(-1.0, 1.0),
            ResizeHandle::N => Vec2::new(0.0, 1.0),
            ResizeHandle::NE => Vec2::new(1.0, 1.0),
            ResizeHandle::W => Vec2::new(-1.0, 0.0),
            ResizeHandle::E => Vec2::new(1.0, 0.0),
            ResizeHandle::SW => Vec2::new(-1.0, -1.0),
            ResizeHandle::S => Vec2::new(0.0, -1.0),
            ResizeHandle::SE => Vec2::new(1.0, -1.0),
        }
    }

    /// The directional resize cursor for this handle on an entity rotated by
    /// `angle`. World +Y is screen-up, so a pure-N handle at zero rotation is
    /// a NS resize; rotation shifts the direction through the four diagonal /
    /// axis cursor buckets (45° sectors).
    pub(crate) fn cursor(self, angle: f32) -> SystemCursorIcon {
        let world = (self.local_dir().to_angle() + angle).to_degrees();
        // Fold to 0..180 (a resize axis is direction-less) and bucket.
        let folded = world.rem_euclid(180.0);
        if !(22.5..157.5).contains(&folded) {
            SystemCursorIcon::EwResize
        } else if folded < 67.5 {
            // Up-right axis on screen (world y-up) = bottom-left↔top-right.
            SystemCursorIcon::NeswResize
        } else if folded < 112.5 {
            SystemCursorIcon::NsResize
        } else {
            SystemCursorIcon::NwseResize
        }
    }
}

/// A pixel-art corner drag's captured state, in the sprite's local frame at
/// drag start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PixelArtResize {
    /// The picture's own pixel size.
    pub native: Vec2,
    /// The sprite's drawn size when the drag started.
    pub start_size: Vec2,
    /// The grabbed corner (of the tight box, or of the isometric cube).
    pub grab: Vec2,
    /// The opposite corner, which stays put.
    pub anchor: Vec2,
}

/// What the active drag is doing, plus enough captured state to do it
/// without drift.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum DragMode {
    #[default]
    None,
    /// Translate the selection. Per-entity cursor offsets live in
    /// [`Drag2dState::move_set`] (captured at drag start so every entity stays
    /// pinned to its own grab offset — that's what makes a group move rigid).
    /// `grab_world` is the cursor's world position at grab time: translate
    /// snap quantizes the delta travelled since grab, NOT the absolute
    /// position, so entities keep their phase relative to the grid (a
    /// centre-anchored 16px tile lives at cell centres — multiples of 16
    /// plus 8 — and absolute snapping would shove it half a cell off).
    Move { grab_world: Vec2 },
    /// Rubber-band selection from a press on empty space. `start_win` is the
    /// press position in WINDOW pixels; `additive`/`toggle` capture the
    /// modifiers held at press time (Shift adds, Ctrl toggles). `lasso` makes
    /// it a freehand outline instead of a box (`ViewportSettings::
    /// lasso_select_2d`), its path in [`Drag2dState::lasso`]: one gesture with
    /// two shapes, so everything that stands aside for a band stands aside for
    /// a lasso too.
    BoxSelect {
        start_win: Vec2,
        additive: bool,
        toggle: bool,
        lasso: bool,
    },
    /// Resize via one of the eight handles. Bounds are LOCAL half-extent
    /// boxes captured at drag start (so the math doesn't accumulate float
    /// drift); `center`/`angle` are the entity pose at drag start, used to
    /// map the cursor into the local frame and the result back out.
    Resize {
        handle: ResizeHandle,
        init_min: Vec2,
        init_max: Vec2,
        center: Vec2,
        angle: f32,
        /// Set for pixel art, whose resize is an even scale about the
        /// opposite corner, settling on whole multiples of the picture (or
        /// halves and quarters below 1x), so no pixel is drawn wider than its
        /// neighbour.
        pixel_art: Option<PixelArtResize>,
    },
    /// Rotate via the handle above the selection. `start_angle` is the
    /// entity's z rotation and `grab_angle` the cursor's polar angle around
    /// the entity at drag start; the delta between the live cursor angle and
    /// `grab_angle` is added to `start_angle`, so the handle follows the
    /// cursor without snapping to it.
    Rotate { start_angle: f32, grab_angle: f32 },
}

#[derive(Resource, Default)]
pub struct Drag2dState {
    pub mode: DragMode,
    /// Primary entity of the drag (the one whose handles are hit-tested).
    pub entity: Option<Entity>,
    /// Every entity a Move drag translates, with its `local_translation -
    /// cursor_world` offset captured at drag start. Contains just the primary
    /// for a single selection; the whole selection for a group move.
    pub move_set: Vec<(Entity, Vec2)>,
    /// Pre-drag `(Transform, Sprite.custom_size)` of every entity this gesture
    /// touches, captured when the drag mode is set. Diffed against the live
    /// state on release to record one undo step per gesture (see
    /// [`drag_move_2d_system`]). Empty when no drag is in progress.
    pub starts: Vec<(Entity, Transform, Option<Vec2>)>,
    /// A lasso's outline so far, in WINDOW pixels, from the press onwards.
    /// Window space rather than world so panning mid-drag cannot bend it.
    pub lasso: Vec<Vec2>,
    /// What was under the press that started a lasso, so a press that never
    /// travels is a click on it rather than a lasso around nothing.
    pub click_hit: Option<Entity>,
    /// The grid axis a Move drag is held to, toggled with `X` and `Y` while
    /// dragging (see [`MoveAxis`]). `None` moves freely.
    pub axis_lock: Option<MoveAxis>,
    /// A keyboard grab (`G`, see `modal_2d`): the Move follows the cursor
    /// with no button held, a left click places it, and `Esc` or a right
    /// click puts everything back.
    pub modal: bool,
    /// Where (window pixels) the press that armed a Move landed, until the
    /// cursor has travelled [`MOVE_START_PX`] from it. A click that never
    /// travels only selects: applying the move from the first frame put the
    /// grid snap to work on a plain click and jumped the object to the grid.
    pub press_win: Option<Vec2>,
}

/// Window pixels the cursor must travel from the press before a body drag
/// starts moving anything.
const MOVE_START_PX: f32 = 4.0;

/// A grid axis a 2D move can be held to, like the 3D grab's `X`/`Y`. On an
/// isometric grid these are the diamond's axes, the directions a tile row and
/// a tile column run, so a prop slides along a wall instead of across the
/// floor; elsewhere they are screen x and y.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveAxis {
    X,
    Y,
}

impl MoveAxis {
    /// The axis's unit direction in world space on a grid of `shape`.
    pub(crate) fn dir(self, shape: renzora_scene_api::grid::GridShape) -> Vec2 {
        use renzora_scene_api::grid::GridShape;
        match (self, shape) {
            (MoveAxis::X, GridShape::Isometric) => Vec2::new(1.0, 0.5).normalize(),
            (MoveAxis::Y, GridShape::Isometric) => Vec2::new(-1.0, 0.5).normalize(),
            (MoveAxis::X, _) => Vec2::X,
            (MoveAxis::Y, _) => Vec2::Y,
        }
    }

    /// Distance along the axis between snap points for a grid `step` wide:
    /// one cell on a square grid, half a cell's edge on a diamond (the
    /// half-cell lattice the free isometric snap uses).
    fn snap_length(self, shape: renzora_scene_api::grid::GridShape, step: f32) -> f32 {
        match shape {
            renzora_scene_api::grid::GridShape::Isometric => Vec2::new(step / 4.0, step / 8.0).length(),
            _ => step,
        }
    }
}

impl Drag2dState {
    fn cancel(&mut self) {
        self.mode = DragMode::None;
        self.entity = None;
        self.move_set.clear();
        self.lasso.clear();
        self.click_hit = None;
        self.starts.clear();
        self.axis_lock = None;
        self.modal = false;
        self.press_win = None;
    }
}

/// Undo command for a 2D transform gesture. Restores both `Transform` and, for a
/// resize, the sprite's `custom_size` — the 3D `TransformCmd` doesn't cover
/// `custom_size`, and 2D resize changes it.
pub struct Sprite2dTransformCmd {
    pub entity: Entity,
    pub old_transform: Transform,
    pub new_transform: Transform,
    pub old_size: Option<Vec2>,
    pub new_size: Option<Vec2>,
}

impl renzora_undo::UndoCommand for Sprite2dTransformCmd {
    fn label(&self) -> &str {
        "Transform"
    }
    fn execute(&mut self, world: &mut World) {
        let resized = self.old_size != self.new_size;
        apply_2d_transform(world, self.entity, self.new_transform, resized.then_some(self.new_size));
    }
    fn undo(&mut self, world: &mut World) {
        let resized = self.old_size != self.new_size;
        apply_2d_transform(world, self.entity, self.old_transform, resized.then_some(self.old_size));
    }
}

/// Put a gesture's transform back, and its sprite's `custom_size` when the
/// gesture changed it (`Some`, holding the size to restore, which is `None`
/// for a sprite sized by its image). A move or rotate passes `None` and
/// leaves the size alone. Restoring only sizes that were set used to leave a
/// resized image-sized sprite at its new size after the undo.
fn apply_2d_transform(world: &mut World, entity: Entity, tf: Transform, size: Option<Option<Vec2>>) {
    if let Some(mut t) = world.get_mut::<Transform>(entity) {
        *t = tf;
    }
    if let Some(size) = size {
        if let Some(mut s) = world.get_mut::<Sprite>(entity) {
            s.custom_size = size;
        }
    }
}

/// Capture the pre-gesture `(Transform, custom_size)` for each entity so a drag
/// can be recorded as one undo step on release.
fn capture_2d_starts(
    entities: impl IntoIterator<Item = Entity>,
    transforms: &Query<&mut Transform>,
    sprites: &Query<&mut Sprite>,
) -> Vec<(Entity, Transform, Option<Vec2>)> {
    entities
        .into_iter()
        .filter_map(|e| {
            let tr = *transforms.get(e).ok()?;
            let size = sprites.get(e).ok().and_then(|s| s.custom_size);
            Some((e, tr, size))
        })
        .collect()
}

/// Diff the captured pre-drag state against the live state and, if anything
/// changed, queue one undo step (a `CompoundCmd` for a group move) onto the
/// active stack. No-op when nothing was captured or nothing moved.
fn record_2d_drag(
    drag: &Drag2dState,
    transforms: &Query<&mut Transform>,
    sprites: &Query<&mut Sprite>,
    commands: &mut Commands,
) {
    if drag.starts.is_empty() {
        return;
    }
    let mut cmds: Vec<Box<dyn renzora_undo::UndoCommand>> = Vec::new();
    for (e, old_t, old_size) in &drag.starts {
        let Ok(new_t) = transforms.get(*e) else {
            continue;
        };
        let new_size = sprites.get(*e).ok().and_then(|s| s.custom_size);
        if *old_t == *new_t && *old_size == new_size {
            continue;
        }
        cmds.push(Box::new(Sprite2dTransformCmd {
            entity: *e,
            old_transform: *old_t,
            new_transform: *new_t,
            old_size: *old_size,
            new_size,
        }));
    }
    if cmds.is_empty() {
        return;
    }
    let cmd: Box<dyn renzora_undo::UndoCommand> = if cmds.len() == 1 {
        cmds.pop().unwrap()
    } else {
        Box::new(renzora_undo::CompoundCmd {
            label: "Transform".to_string(),
            cmds,
        })
    };
    commands.queue(move |world: &mut World| {
        let ctx = renzora_undo::active_context(world);
        renzora_undo::record(world, ctx.clone(), cmd);
        renzora_undo::seal(world, &ctx);
    });
}

/// The entity's z rotation in radians. 2D scenes only rotate about z, so the
/// XYZ euler decomposition's z component is exact for editor-authored poses.
pub(crate) fn rotation_z(q: Quat) -> f32 {
    q.to_euler(EulerRot::XYZ).2
}

/// Look up the editor 2D camera via the entity reference cached by
/// [`crate::light_gizmo::update_editor_camera_2d_cache`]. The overlay
/// drawer runs with `&World`, which can't initialize a `QueryState`, so
/// we lean on the cache the same way the 3D scene-icon overlay does.
fn find_editor_camera_2d(world: &World) -> Option<(&Camera, &GlobalTransform)> {
    let entity = world
        .get_resource::<crate::light_gizmo::SceneIconCache>()?
        .editor_camera_2d?;
    let camera = world.get::<Camera>(entity)?;
    let cam_gt = world.get::<GlobalTransform>(entity)?;
    Some((camera, cam_gt))
}

/// Convert a window-space cursor position into 2D world space via the
/// active editor 2D camera, if the cursor is over the viewport panel.
pub(crate) fn cursor_to_world(
    cursor_window: Vec2,
    viewport: &ViewportState,
    camera: &Camera,
    cam_gt: &GlobalTransform,
) -> Option<Vec2> {
    let in_rect = cursor_window - viewport.screen_position;
    if in_rect.x < 0.0
        || in_rect.y < 0.0
        || in_rect.x >= viewport.screen_size.x
        || in_rect.y >= viewport.screen_size.y
    {
        return None;
    }
    // Through normalized device coordinates from the panel rect, which the
    // view's image always fills: right even while a dock divider is dragged
    // and the render image has not caught up with `current_size` (matches the
    // overlay's `world_to_window`, so handles are grabbed where drawn).
    let uv = in_rect / viewport.screen_size;
    let ndc = Vec3::new(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0);
    camera.ndc_to_world(cam_gt, ndc).map(|w| w.truncate())
}

/// Project a world-space point to panel-rect-relative pixel coords.
/// Returns `None` if the point is behind the camera.
pub(crate) fn world_to_panel(
    world_pos: Vec3,
    viewport: &ViewportState,
    camera: &Camera,
    cam_gt: &GlobalTransform,
) -> Option<Vec2> {
    // NDC onto the panel rect, for the reason given in `cursor_to_world`.
    let ndc = camera.world_to_ndc(cam_gt, world_pos)?;
    Some(Vec2::new(
        (ndc.x + 1.0) * 0.5 * viewport.screen_size.x,
        (1.0 - ndc.y) * 0.5 * viewport.screen_size.y,
    ))
}

/// Resolve the entity's effective 2D position. Reads `Transform` for
/// parentless entities so the overlay tracks an active drag without one
/// frame of `transform_propagate` lag.
fn entity_translation(world: &World, entity: Entity) -> Option<Vec3> {
    if world.get::<ChildOf>(entity).is_some() {
        Some(world.get::<GlobalTransform>(entity)?.translation())
    } else {
        Some(world.get::<Transform>(entity)?.translation)
    }
}

/// AABB half-extents for the selection. Sprites use `custom_size`,
/// `Node2d` groups get a small handle rectangle so empty groups have
/// visible feedback.
fn entity_half_size(world: &World, entity: Entity) -> Option<Vec2> {
    if let Some(sprite) = world.get::<Sprite>(entity) {
        let size = sprite_effective_size(world, sprite)?;
        if size.x <= 0.0 || size.y <= 0.0 {
            return None;
        }
        Some(size * 0.5)
    } else if let Some(bounds) = world.get::<PickBounds2d>(entity) {
        // Spriteless entity with a known footprint (e.g. a particle emitter's
        // shape) — its real extents beat the generic marker box.
        Some(bounds.half_extents)
    } else if world.get::<Node2d>(entity).is_some() {
        Some(Vec2::splat(NODE_MARKER_HALF))
    } else {
        None
    }
}

/// A sprite's effective render size, in world units. Falls back from
/// `custom_size` (explicit override) → `rect.size()` (sub-region of an
/// atlas) → the loaded image's native pixel dimensions. Returns `None`
/// while the image is still loading or if no image is bound — in
/// either case there's nothing meaningful to hit-test against.
pub fn sprite_effective_size(world: &World, sprite: &Sprite) -> Option<Vec2> {
    let images = world.get_resource::<Assets<Image>>()?;
    sprite_size_from_query(sprite, images)
}

/// System-friendly variant of `sprite_effective_size`. The one definition is
/// in `renzora_viewport_api::sprite_pick`, shared with the viewport's drop
/// targets so a drop and a click agree on which sprite is under the cursor.
pub fn sprite_size_from_query(sprite: &Sprite, images: &Assets<Image>) -> Option<Vec2> {
    renzora_viewport_api::sprite_pick::sprite_size(sprite, images)
}

/// The resize handles for the entity's (possibly rotated) box, in world
/// space: all eight, or for pixel art only the four corners. A pixel-art
/// sprite scales evenly (see [`resize_step`]), and an edge handle can only
/// stretch one axis, so it has none; its top-centre spot is the rotate handle.
fn handle_world_positions(
    translation: Vec2,
    half: Vec2,
    angle: f32,
    pixel_art: bool,
) -> Vec<(ResizeHandle, Vec2)> {
    let rot = Rot2::radians(angle);
    let at = |x: f32, y: f32| translation + rot * Vec2::new(x, y);
    let all = [
        (ResizeHandle::NW, at(-half.x, half.y)),
        (ResizeHandle::N, at(0.0, half.y)),
        (ResizeHandle::NE, at(half.x, half.y)),
        (ResizeHandle::W, at(-half.x, 0.0)),
        (ResizeHandle::E, at(half.x, 0.0)),
        (ResizeHandle::SW, at(-half.x, -half.y)),
        (ResizeHandle::S, at(0.0, -half.y)),
        (ResizeHandle::SE, at(half.x, -half.y)),
    ];
    all.into_iter().filter(|(h, _)| !pixel_art || h.is_corner()).collect()
}

/// Panel-space position of the rotate button: [`ROTATE_HANDLE_OFFSET_PX`]
/// pixels beyond the handle box's top-centre, along its (rotated) local up
/// direction. Computed in panel space so the offset is a constant on-screen
/// distance at any zoom.
fn rotate_handle_panel_pos(
    center: Vec2,
    half: Vec2,
    angle: f32,
    z: f32,
    viewport: &ViewportState,
    camera: &Camera,
    cam_gt: &GlobalTransform,
) -> Option<Vec2> {
    let top_center = center + Rot2::radians(angle) * Vec2::new(0.0, half.y);
    let c = world_to_panel(center.extend(z), viewport, camera, cam_gt)?;
    let t = world_to_panel(top_center.extend(z), viewport, camera, cam_gt)?;
    let dir = (t - c).normalize_or_zero();
    if dir == Vec2::ZERO {
        return None;
    }
    Some(t + dir * ROTATE_HANDLE_OFFSET_PX)
}

/// What the cursor is over, resolved for both click handling and the hover
/// cursor: the selected entity's rotate handle, one of its resize handles,
/// or nothing handle-shaped (body picking is separate).
enum HandleHit {
    Rotate,
    Resize(ResizeHandle),
}

/// Hit-test the selected entity's rotate + resize handles at a panel-space
/// cursor position. The rotate handle wins ties — it sits beyond the box, so
/// overlap only happens on tiny selections where rotate is the harder grab.
#[allow(clippy::too_many_arguments)]
fn hit_test_handles(
    translation: Vec3,
    half: Vec2,
    angle: f32,
    pixel_art: bool,
    cube: Option<CubeHandles>,
    cursor_panel: Vec2,
    viewport: &ViewportState,
    camera: &Camera,
    cam_gt: &GlobalTransform,
) -> Option<HandleHit> {
    let center = translation.truncate();
    let rotate_at = match cube {
        // Straight up on screen from the cube's highest corner.
        Some(c) => world_to_panel(c.crown.extend(translation.z), viewport, camera, cam_gt)
            .map(|p| p - Vec2::Y * ROTATE_HANDLE_OFFSET_PX),
        None => rotate_handle_panel_pos(center, half, angle, translation.z, viewport, camera, cam_gt),
    };
    if let Some(pos) = rotate_at {
        if (pos - cursor_panel).length() <= HANDLE_HIT_RADIUS.max(ROTATE_BUTTON_RADIUS) {
            return Some(HandleHit::Rotate);
        }
    }
    // On a small sprite the handles' grab circles cover most of its body, so a
    // press meant to move it resized it. Inside the body, away from its edges
    // by a margin that shrinks with the sprite's size on screen, the body wins;
    // the handles are still grabbed on and just outside the edge.
    let to_panel = |p: Vec2| world_to_panel(p.extend(translation.z), viewport, camera, cam_gt);
    let rot = Rot2::radians(angle);
    if let (Some(c), Some(ex), Some(ey)) =
        (to_panel(center), to_panel(center + rot * Vec2::new(half.x, 0.0)), to_panel(center + rot * Vec2::new(0.0, half.y)))
    {
        let (ax, ay) = (ex - c, ey - c);
        let (hx, hy) = (ax.length(), ay.length());
        if hx > 0.0 && hy > 0.0 {
            let d = cursor_panel - c;
            // Cursor offset along the box's own on-screen axes.
            let (u, v) = (d.dot(ax / hx).abs(), d.dot(ay / hy).abs());
            let margin_x = HANDLE_HIT_RADIUS.min(hx * 0.35);
            let margin_y = HANDLE_HIT_RADIUS.min(hy * 0.35);
            if u < hx - margin_x && v < hy - margin_y {
                return None;
            }
        }
    }
    let positions = match cube {
        Some(c) => {
            let [nw, ne, sw, se] = c.corners;
            vec![(ResizeHandle::NW, nw), (ResizeHandle::NE, ne), (ResizeHandle::SW, sw), (ResizeHandle::SE, se)]
        }
        None => handle_world_positions(center, half, angle, pixel_art),
    };
    for (handle, world_pos) in positions {
        let Some(panel_pos) = world_to_panel(
            Vec3::new(world_pos.x, world_pos.y, translation.z),
            viewport,
            camera,
            cam_gt,
        ) else {
            continue;
        };
        if (panel_pos - cursor_panel).length() <= HANDLE_HIT_RADIUS {
            return Some(HandleHit::Resize(handle));
        }
    }
    None
}

/// The picker's view settings, the guide and overlay hovers that own a press,
/// the isometric turn it can ask for, and the traced pictures handles sit on.
type PickExtras<'w> = (
    Option<Res<'w, ViewportSettings>>,
    Option<Res<'w, renzora_viewport_api::GuideHover2d>>,
    Option<Res<'w, renzora_viewport_api::OverlayHover2d>>,
    ResMut<'w, crate::iso_turn::IsoTurnRequest>,
    Option<Res<'w, renzora_viewport_api::outline::SpriteOutlines>>,
);

/// On left-click, resolve what the user grabbed: the rotate handle or a
/// resize handle of the currently-selected entity, the body of any sprite
/// (with Shift-add / Ctrl-toggle multi-select), or empty space (arms the
/// rubber band). Updates `EditorSelection` and `Drag2dState` accordingly.
#[allow(clippy::too_many_arguments)]
pub fn pick_2d_system(
    selection: Res<EditorSelection>,
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    viewport: Option<Res<ViewportState>>,
    play_mode: Option<Res<PlayModeState>>,
    images: Res<Assets<Image>>,
    mut drag: ResMut<Drag2dState>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cameras_2d: Query<(&Camera, &GlobalTransform), With<renzora_scene_api::EditorCamera2d>>,
    sprites: Query<(Entity, &Sprite, &GlobalTransform, Option<&renzora_scene_api::DrawOrder2d>), Without<HideInHierarchy>>,
    nodes_2d: Query<
        (
            Entity,
            &GlobalTransform,
            Option<&PickBounds2d>,
            Option<&PickOutline2d>,
            Option<&renzora_scene_api::DrawOrder2d>,
        ),
        (With<Node2d>, Without<Sprite>, Without<HideInHierarchy>),
    >,
    transforms: Query<&Transform>,
    collider_edit: Option<Res<renzora_physics::ColliderEditMode>>,
    resizing: Option<Res<ResizeBusy>>,
    // Tupled: the system is at the 16-parameter cap. A press on a ruler or a
    // guide belongs to the guides (`renzora_viewport`'s `guides_2d`).
    // An overlay handle (a camera's limits edge) likewise belongs to its owner.
    (settings, guide_hover, overlay_hover, mut iso_turn, outlines): PickExtras,
    // What is locked, by the same rule as 3D: an entity or anything above it.
    resolver: crate::picking::PickResolver,
) {
    if play_mode.is_some_and(|pm| pm.is_in_play_mode()) {
        return;
    }
    // During a keyboard grab the click places the selection
    // (`drag_move_2d_system`); it must not also pick.
    if drag.modal {
        return;
    }
    // The press that grabs a dock divider or the bottom panel's grip lands
    // inside the viewport geometrically — the handle overhangs it — so without
    // this it arms the rubber band and the band follows the resize drag.
    if resize_in_flight(&resizing) {
        return;
    }
    // Collider edit mode owns the left button: clicks move/resize the selected
    // entity's collider (`collider_edit_2d`), the way the 3D transform gizmo
    // hides while its collider handles are up.
    if collider_edit.is_some_and(|c| c.active) {
        return;
    }
    if !mouse.just_pressed(MouseButton::Left) {
        return;
    }
    // The measure tool and the eyedropper own the left button while they are up
    // (see the viewport's `measure_2d` and `eyedropper_2d`); their click must
    // not also select or move.
    if settings.as_ref().is_some_and(|s| s.measure_2d || s.eyedropper_2d)
        || guide_hover.is_some_and(|g| g.0)
        || overlay_hover.is_some_and(|g| g.any())
    {
        return;
    }
    let Some(viewport) = viewport else { return };
    if !viewport.hovered {
        return;
    }
    let Ok(window) = windows.single() else { return };
    let Some(cursor) = window.cursor_position() else {
        return;
    };
    let Ok((camera, cam_gt)) = cameras_2d.single() else {
        return;
    };
    let Some(cursor_world) = cursor_to_world(cursor, &viewport, camera, cam_gt) else {
        return;
    };
    let cursor_panel = cursor - viewport.screen_position;
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);

    // --- Step 1: handle hit-test on the *currently selected* entity. ---
    // Skipped while Ctrl is held: a Ctrl click toggles selection, and a handle
    // grab would swallow it. Shift does not skip it, because Shift on a handle
    // means something (a corner keeps its aspect, rotation snaps coarsely),
    // and the entity whose handles these are is already selected, so a Shift
    // add has nothing to do. Skipping on Shift sent a Shift press on an edge
    // handle, which overhangs the sprite, to the rubber band instead.
    // Only for a single selection: with several, the overlay draws a frame
    // round the group and no handles, so there is nothing to grab here.
    let single = selection.get_all().len() == 1;
    if let (Some(entity), false, true) = (selection.get(), ctrl, single) {
        let tr = transforms.get(entity).ok();
        let sprite = sprites.get(entity).ok().map(|(_, s, _, _)| s);
        let iso = settings
            .as_ref()
            .is_some_and(|s| s.grid_shape_2d == renzora_scene_api::grid::GridShape::Isometric);
        let boxed = tr.zip(sprite).and_then(|(tr, s)| {
            handle_box(s, &images, outlines.as_deref(), tr.translation.truncate(), rotation_z(tr.rotation), iso)
        });
        if let (Some(tr), Some(sprite), Some(hb)) = (tr, sprite, boxed) {
            let angle = rotation_z(tr.rotation);
            let translation = tr.translation.truncate();
            let half = hb.half;
            let tight = hb.tight;
            let cube = hb.cube.as_ref().map(|c| CubeHandles::place(c, translation, angle));
            match hit_test_handles(
                hb.center.extend(tr.translation.z),
                half,
                angle,
                tight.is_some(),
                cube,
                cursor_panel,
                &viewport,
                camera,
                cam_gt,
            ) {
                // On an isometric grid the handle turns the object to its
                // next drawn facing (see `iso_turn`) instead of tilting it.
                Some(HandleHit::Rotate)
                    if settings.as_ref().is_some_and(|s| {
                        s.grid_shape_2d == renzora_scene_api::grid::GridShape::Isometric
                    }) =>
                {
                    iso_turn.0 = Some(entity);
                    return;
                }
                Some(HandleHit::Rotate) => {
                    drag.entity = Some(entity);
                    drag.mode = DragMode::Rotate {
                        start_angle: angle,
                        grab_angle: (cursor_world - translation).to_angle(),
                    };
                    return;
                }
                Some(HandleHit::Resize(handle)) => {
                    drag.entity = Some(entity);
                    // The handle box relative to the sprite's centre: the
                    // whole sprite, or pixel art's tight box.
                    let (init_min, init_max) = tight.unwrap_or((-half, half));
                    // Pixel art resizes by an even scale of its picture about
                    // the opposite corner (see `resize_step`), which needs its
                    // native and current sizes and the two corners.
                    let pixel_art = tight.and_then(|t| {
                        let native = renzora_viewport_api::sprite_pick::native_size(sprite, &images)?;
                        let size = sprite_size_from_query(sprite, &images)?;
                        let (grab, anchor) = corner_pair(handle, t, hb.cube.as_ref())?;
                        Some(PixelArtResize { native, start_size: size, grab, anchor })
                    });
                    drag.mode = DragMode::Resize {
                        handle,
                        init_min,
                        init_max,
                        center: translation,
                        angle,
                        pixel_art,
                    };
                    return;
                }
                None => {}
            }
        }
    }

    // --- Step 2: box hit-test against all sprites, then alpha test. ---
    // The test runs in each sprite's local frame, so rotated sprites pick
    // exactly along their drawn silhouette. Pixel-perfect picking: a sprite
    // with a transparent pixel at the click position shouldn't grab the
    // click — let it fall through to whatever's behind. Alpha == 0.0 →
    // skipped. If the image isn't loaded yet (alpha is `None`), fall back to
    // the box hit so the sprite isn't unclickable while loading.
    // The frontmost hit wins, by the same order the renderer draws in: the
    // hierarchy order (`DrawOrder2d`) for scene content, Z for anything without.
    let mut best: Option<(Entity, f32, Vec2)> = None;
    // The frontmost sprite whose box holds the cursor but whose pixel there is
    // transparent. Used only when nothing else is hit, below.
    let mut see_through: Option<(Entity, f32, Vec2)> = None;
    for (entity, sprite, gt, draw) in &sprites {
        // A locked entity, or one inside a locked parent, is not clickable:
        // the click passes through to whatever is drawn behind it.
        if resolver.is_locked(entity) {
            continue;
        }
        let pos = gt.translation();
        let front = draw.map_or(pos.z, |d| d.0);
        if !renzora_viewport_api::sprite_pick::sprite_hit(sprite, gt, &images, cursor_world) {
            if see_through.is_none_or(|(_, f, _)| front > f)
                && renzora_viewport_api::sprite_pick::sprite_box_hit(sprite, gt, &images, cursor_world)
            {
                see_through = Some((entity, front, pos.truncate()));
            }
            continue;
        }
        match best {
            None => best = Some((entity, front, pos.truncate())),
            Some((_, f, _)) if front > f => best = Some((entity, front, pos.truncate())),
            _ => {}
        }
    }

    // Spriteless 2D nodes (Point Light 2D, Occluder 2D, empty groups) have no
    // silhouette to alpha-test, so they're picked against the fixed marker box,
    // or against their `PickBounds2d` envelope when a system published one
    // (particle emitters). Which wins against a sprite under the cursor depends
    // on which box was used: the tiny marker is drawn as an on-top gizmo, so
    // clicking it means grabbing IT; a travel envelope can cover large areas (a
    // snow column), so it must not steal clicks from sprites inside it, and
    // wins only where no sprite was hit.
    for (entity, gt, bounds, outline, draw) in &nodes_2d {
        if resolver.is_locked(entity) {
            continue;
        }
        // A filled shape is solid art, not a marker or an envelope: hit where
        // it is drawn, and in front of or behind sprites by draw order, as a
        // sprite would be (see `PickOutline2d`).
        if let Some(outline) = outline {
            let pos = gt.translation();
            let local = gt.affine().inverse().transform_point3(cursor_world.extend(pos.z)).truncate();
            if !point_in_polygon(local, &outline.0) {
                continue;
            }
            let front = draw.map_or(pos.z, |d| d.0);
            if best.is_none_or(|(_, f, _)| front > f) {
                best = Some((entity, front, pos.truncate()));
            }
            continue;
        }
        let (half, offset) = bounds
            .map(|b| (b.half_extents, b.offset))
            .unwrap_or((Vec2::splat(NODE_MARKER_HALF), Vec2::ZERO));
        let pos = gt.translation();
        let local = Rot2::radians(-rotation_z(gt.rotation())) * (cursor_world - pos.truncate())
            - offset;
        if local.x.abs() > half.x || local.y.abs() > half.y {
            continue;
        }
        let wins = best.is_none() || bounds.is_none();
        if wins {
            // A marker always beats what is under it; an envelope stays below
            // anything else that is hit later.
            let front = if bounds.is_some() { f32::MIN } else { f32::MAX };
            best = Some((entity, front, pos.truncate()));
        }
    }

    // Nothing solid under the cursor: take the sprite whose empty part was
    // clicked. Letting the click through is only useful when there is
    // something behind to reach; otherwise an outline could be selected only
    // by hitting its thin line.
    let best = best.or(see_through);

    // The lasso is a tool, not a gesture that needs empty space: on a painted
    // level every point is a floor tile, so "drag from empty space" never
    // happened and every lasso grabbed and moved a tile instead. With it on, a
    // drag anywhere (bar the handles, tested above) draws the outline, and a
    // press that never travels is still a click on what is under it.
    //
    // Except on what is already selected, which a press grabs and moves as it
    // would with the box. Otherwise nothing could be moved with the lasso on:
    // not the tiles just lassoed, nor copies just duplicated (which are
    // selected), short of turning the lasso off to drag and on again.
    let on_selection = best.is_some_and(|(e, _, _)| selection.get_all().contains(&e));
    if settings.as_ref().is_some_and(|s| s.lasso_select_2d) && !on_selection {
        drag.entity = None;
        drag.move_set.clear();
        drag.lasso.clear();
        drag.lasso.push(cursor);
        drag.click_hit = best.map(|(e, _, _)| e);
        drag.mode = DragMode::BoxSelect {
            start_win: cursor,
            additive: shift,
            toggle: ctrl,
            lasso: true,
        };
        return;
    }

    if let Some((entity, _, _)) = best {
        if ctrl {
            // Ctrl+click: toggle membership, never start a drag — the user is
            // editing the selection, not grabbing it.
            selection.toggle(entity);
            drag.cancel();
            return;
        }
        // Shift+click on something not yet selected adds it. On something
        // already selected there is nothing to add, so it grabs the selection
        // instead: Shift held through a move keeps it on one grid axis (see
        // `MoveAxis`), and the drag can start with Shift already down.
        if shift && !selection.is_selected(entity) {
            let mut all = selection.get_all();
            all.push(entity);
            selection.set_multiple(all);
            drag.cancel();
            return;
        }
        // Plain click: an entity already inside a multi-selection keeps the
        // group (so you can drag the whole thing); anything else becomes the
        // sole selection.
        if !selection.is_selected(entity) {
            selection.set(Some(entity));
        }
        // Capture per-entity offsets for a rigid group move. Offsets are
        // against the entity's own `Transform` (what the drag writes), so a
        // parented entity doesn't jump by its parent's offset on grab.
        drag.move_set = selection
            .get_all()
            .into_iter()
            .filter_map(|e| {
                let tr = transforms.get(e).ok()?;
                Some((e, tr.translation.truncate() - cursor_world))
            })
            .collect();
        drag.entity = Some(entity);
        drag.mode = DragMode::Move {
            grab_world: cursor_world,
        };
        drag.press_win = Some(cursor);
    } else {
        // Empty space: arm the rubber band. Selection is intentionally left
        // alone until release — a no-drag release clears it (plain click),
        // a real band replaces/extends it (see `box_select_2d_system`).
        drag.entity = None;
        drag.move_set.clear();
        drag.mode = DragMode::BoxSelect {
            start_win: cursor,
            additive: shift,
            toggle: ctrl,
            lasso: false,
        };
    }
}

/// Pixel snap: put a sprite's corner on a whole pixel. A centred sprite with an
/// odd size has its centre on a half pixel, so rounding the centre would put
/// every edge between two pixels; rounding the corner keeps the art crisp.
/// Without a size (a light, a group), the position itself is rounded.
fn pixel_align(pos: Vec2, size: Option<Vec2>) -> Vec2 {
    match size {
        Some(size) => {
            let half = size * 0.5;
            (pos - half).round() + half
        }
        None => pos.round(),
    }
}

/// Snap a value to the nearest multiple of `grid`. Returns the value
/// unchanged when `grid <= 0`.
#[inline]
fn snap_to_grid(value: f32, grid: f32) -> f32 {
    if grid <= 0.0 {
        value
    } else {
        (value / grid).round() * grid
    }
}

/// Execute the active drag: Move sets `Transform.translation` to
/// `cursor_world + offset`; Resize recomputes size + translation from the
/// captured local bounds and the cursor mapped into the sprite's frame;
/// Rotate turns the entity to follow the cursor's polar angle. When the
/// viewport's translate-snap toggle is on, Move quantizes the cursor's
/// travel since grab to the grid step, so entities step in whole grid
/// increments and keep their original alignment; Rotate snaps to the rotate
/// step (or 15° with Shift). Releases drag when the mouse button is released
/// or the cursor leaves the viewport.
pub fn drag_move_2d_system(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    viewport: Option<Res<ViewportState>>,
    settings: Option<Res<ViewportSettings>>,
    play_mode: Option<Res<PlayModeState>>,
    mut drag: ResMut<Drag2dState>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cameras_2d: Query<(&Camera, &GlobalTransform), With<renzora_scene_api::EditorCamera2d>>,
    mut transforms: Query<&mut Transform>,
    mut sprites: Query<&mut Sprite>,
    mut commands: Commands,
    collider_edit: Option<Res<renzora_physics::ColliderEditMode>>,
    images: Res<Assets<Image>>,
    mut gizmos: Gizmos,
) {
    if play_mode.is_some_and(|pm| pm.is_in_play_mode()) {
        drag.cancel();
        return;
    }
    // Collider edit mode owns the left button (see `pick_2d_system`) — cancel
    // rather than bare-return so a drag armed the frame edit mode flipped on
    // can't keep moving the sprite underneath the collider gesture.
    if collider_edit.is_some_and(|c| c.active) {
        drag.cancel();
        return;
    }
    // The rubber band has its own lifecycle (it must COMMIT on release, which
    // the blanket cancel below would eat) — `box_select_2d_system` owns it.
    if matches!(drag.mode, DragMode::BoxSelect { .. }) {
        return;
    }
    if drag.modal {
        // A keyboard grab: a left click places it as one undo step; `Esc` or
        // a right click puts every moved entity back where it started.
        if mouse.just_pressed(MouseButton::Left) {
            record_2d_drag(&drag, &transforms, &sprites, &mut commands);
            drag.cancel();
            return;
        }
        if keys.just_pressed(KeyCode::Escape) || mouse.just_pressed(MouseButton::Right) {
            for (e, start, _) in drag.starts.clone() {
                if let Ok(mut tr) = transforms.get_mut(e) {
                    *tr = start;
                }
            }
            drag.cancel();
            return;
        }
    } else if !mouse.pressed(MouseButton::Left) {
        // Gesture ended — record one undo step for whatever actually moved.
        record_2d_drag(&drag, &transforms, &sprites, &mut commands);
        drag.cancel();
        return;
    }
    let Some(viewport) = viewport else {
        record_2d_drag(&drag, &transforms, &sprites, &mut commands);
        drag.cancel();
        return;
    };
    if !viewport.hovered {
        return;
    }
    let Some(entity) = drag.entity else { return };
    let Ok(window) = windows.single() else { return };
    let Some(cursor) = window.cursor_position() else {
        return;
    };
    let Ok((camera, cam_gt)) = cameras_2d.single() else {
        return;
    };
    let Some(cursor_world) = cursor_to_world(cursor, &viewport, camera, cam_gt) else {
        return;
    };
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);

    // On the first frame of a real drag, snapshot the pre-drag transforms (before
    // the match below writes them) so the release can record one undo step.
    if drag.starts.is_empty() && !matches!(drag.mode, DragMode::None | DragMode::BoxSelect { .. })
    {
        let mut ents: Vec<Entity> = drag.move_set.iter().map(|(e, _)| *e).collect();
        if let Some(e) = drag.entity {
            if !ents.contains(&e) {
                ents.push(e);
            }
        }
        drag.starts = capture_2d_starts(ents, &transforms, &sprites);
    }

    match drag.mode {
        DragMode::None | DragMode::BoxSelect { .. } => {}
        DragMode::Move { grab_world } => {
            // Nothing moves until the press has become a drag (see
            // `Drag2dState::press_win`).
            if let Some(press) = drag.press_win {
                if (cursor - press).length() < MOVE_START_PX {
                    return;
                }
                drag.press_win = None;
            }
            // Group move: every selected entity follows the cursor with the
            // offset it was grabbed at, so the formation stays rigid.
            //
            // Snap puts the grabbed entity's bottom-left corner on the grid,
            // and moves the rest of the selection by the same amount. Its
            // corner, not its centre: tiles are centred sprites sitting at
            // cell centres, so snapping the centre shoved an aligned tile half
            // a cell off. Snapping only the distance travelled (as it was
            // before) kept that right but never fixed an entity that started
            // off the grid: it moved in whole steps and stayed off by the
            // same amount.
            let mut delta = cursor_world - grab_world;
            let snap = settings
                .as_deref()
                .filter(|s| s.snap.translate_enabled && s.snap.translate_snap > 0.0)
                .map(|s| (s.snap.translate_snap, s.grid_shape_2d));
            let shape = settings.as_deref().map(|s| s.grid_shape_2d).unwrap_or_default();
            // `X` / `Y` hold the move to a grid axis (press again to free it);
            // `Shift` holds it to whichever axis the drag is mostly along.
            for (key, axis) in [(KeyCode::KeyX, MoveAxis::X), (KeyCode::KeyY, MoveAxis::Y)] {
                if keys.just_pressed(key) {
                    drag.axis_lock = if drag.axis_lock == Some(axis) { None } else { Some(axis) };
                }
            }
            let lock = drag.axis_lock.or_else(|| {
                shift.then(|| {
                    let along = |a: MoveAxis| delta.dot(a.dir(shape)).abs();
                    if along(MoveAxis::X) >= along(MoveAxis::Y) { MoveAxis::X } else { MoveAxis::Y }
                })
            });
            if let Some(axis) = lock {
                let dir = axis.dir(shape);
                let mut t = delta.dot(dir);
                // Snap along the axis only, so the move stays on its line.
                if let Some((step, _)) = snap {
                    let l = axis.snap_length(shape, step);
                    t = (t / l).round() * l;
                }
                delta = dir * t;
                if let Some((_, offset)) = drag.move_set.iter().find(|(m, _)| *m == entity).copied() {
                    let at = grab_world + offset;
                    let color = match axis {
                        MoveAxis::X => Color::srgb(1.0, 0.3, 0.3),
                        MoveAxis::Y => Color::srgb(0.3, 1.0, 0.4),
                    };
                    gizmos.line_2d(at - dir * 100_000.0, at + dir * 100_000.0, color);
                }
            } else if let Some((step, shape)) = snap.filter(|(_, s)| *s != renzora_scene_api::grid::GridShape::Square) {
                // On a diamond or hex grid there is no corner to line up: the
                // grabbed entity's position goes to the nearest point of the
                // half-cell lattice (cell centres, corners, and a diamond's edge
                // midpoints), so a prop can stand in the middle of a tile or on
                // its seam, and the rest of the selection keeps its offset.
                let grid = renzora_scene_api::grid::TileGrid::new(shape, step, 0.0);
                if let Some((_, offset)) = drag.move_set.iter().find(|(m, _)| *m == entity).copied() {
                    let pos = grab_world + offset + delta;
                    delta += grid.snap(pos, true) - pos;
                }
            } else if let Some((grid, _)) = snap {
                let grabbed = drag.move_set.iter().find(|(m, _)| *m == entity).copied();
                match grabbed {
                    Some((e, offset)) => {
                        let half = sprites
                            .get(e)
                            .ok()
                            .and_then(|s| sprite_size_from_query(s, &images))
                            .zip(transforms.get(e).ok().map(|t| t.scale.truncate().abs()))
                            .map_or(Vec2::ZERO, |(size, scale)| size * scale * 0.5);
                        let corner = grab_world + offset + delta - half;
                        let snapped = Vec2::new(snap_to_grid(corner.x, grid), snap_to_grid(corner.y, grid));
                        delta += snapped - corner;
                    }
                    None => {
                        delta.x = snap_to_grid(delta.x, grid);
                        delta.y = snap_to_grid(delta.y, grid);
                    }
                }
            }
            let pixel_snap = settings.as_deref().is_some_and(|s| s.pixel_snap_2d);
            for (e, offset) in drag.move_set.clone() {
                let size = pixel_snap
                    .then(|| sprites.get(e).ok().and_then(|s| sprite_size_from_query(s, &images)))
                    .flatten();
                let Ok(mut tr) = transforms.get_mut(e) else {
                    continue;
                };
                let mut pos = Vec2::new(grab_world.x + offset.x + delta.x, grab_world.y + offset.y + delta.y);
                if pixel_snap {
                    pos = pixel_align(pos, size.map(|s| s * tr.scale.truncate().abs()));
                }
                tr.translation.x = pos.x;
                tr.translation.y = pos.y;
            }
        }
        DragMode::Resize {
            handle,
            init_min,
            init_max,
            center,
            angle,
            pixel_art,
        } => resize_step(
            handle,
            init_min,
            init_max,
            center,
            angle,
            shift,
            pixel_art,
            entity,
            cursor_world,
            &mut transforms,
            &mut sprites,
        ),
        DragMode::Rotate {
            start_angle,
            grab_angle,
        } => {
            let Ok(mut tr) = transforms.get_mut(entity) else {
                return;
            };
            let center = tr.translation.truncate();
            let cursor_angle = (cursor_world - center).to_angle();
            let mut angle = start_angle + (cursor_angle - grab_angle);
            // Shift always coarse-snaps; otherwise honour the viewport's
            // rotate-snap toggle (degrees, same as the 3D gizmo).
            let snap_deg = if shift {
                15.0
            } else {
                settings
                    .as_deref()
                    .filter(|s| s.snap.rotate_enabled)
                    .map(|s| s.snap.rotate_snap)
                    .unwrap_or(0.0)
            };
            if snap_deg > 0.0 {
                angle = (angle.to_degrees() / snap_deg).round() * snap_deg;
                angle = angle.to_radians();
            }
            tr.rotation = Quat::from_rotation_z(angle);
        }
    }
}

/// Drive the rubber band: while the press is held, publish the band rect (in
/// window pixels, clamped to the viewport panel) for the overlay to draw; on
/// release, select every sprite whose AABB intersects the band — replacing the
/// selection, adding to it (Shift), or toggling membership (Ctrl). A release
/// with almost no travel is a plain empty-space click and keeps the old
/// behaviour: clear the selection (unless a modifier was held).
#[allow(clippy::too_many_arguments)]
pub fn box_select_2d_system(
    mouse: Res<ButtonInput<MouseButton>>,
    viewport: Option<Res<ViewportState>>,
    images: Res<Assets<Image>>,
    selection: Res<EditorSelection>,
    mut drag: ResMut<Drag2dState>,
    mut band: ResMut<ViewportBoxSelect2d>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cameras_2d: Query<(&Camera, &GlobalTransform), With<renzora_scene_api::EditorCamera2d>>,
    sprites: Query<(Entity, &Sprite, &GlobalTransform), Without<HideInHierarchy>>,
    nodes_2d: Query<
        (Entity, &GlobalTransform, Option<&PickBounds2d>),
        (With<Node2d>, Without<Sprite>, Without<HideInHierarchy>),
    >,
    collider_edit: Option<Res<renzora_physics::ColliderEditMode>>,
    resolver: crate::picking::PickResolver,
) {
    // Collider edit mode owns the left button (see `pick_2d_system`).
    if collider_edit.is_some_and(|c| c.active) {
        band.0 = None;
        return;
    }
    let DragMode::BoxSelect {
        start_win,
        additive,
        toggle,
        lasso,
    } = drag.mode
    else {
        if band.0.is_some() {
            band.0 = None;
        }
        return;
    };
    let Some(viewport) = viewport else {
        band.0 = None;
        drag.cancel();
        return;
    };
    // Clamp the live corner to the panel so the band (and the world rect
    // derived from it) never reaches under other panels.
    let clamp = |p: Vec2| {
        p.clamp(
            viewport.screen_position,
            viewport.screen_position + viewport.screen_size - Vec2::ONE,
        )
    };
    let current = windows
        .single()
        .ok()
        .and_then(|w| w.cursor_position())
        .map(clamp)
        .or_else(|| band.0.map(|(_, c)| c))
        .unwrap_or(start_win);

    if mouse.pressed(MouseButton::Left) {
        if lasso {
            // A point every few pixels: enough to follow the hand, few enough
            // that a long loop stays a cheap polygon test and a short line strip.
            if drag.lasso.last().is_none_or(|p| p.distance(current) >= LASSO_STEP_PX) {
                drag.lasso.push(current);
            }
        } else {
            band.0 = Some((start_win, current));
        }
        return;
    }

    // Release: commit.
    let start = clamp(start_win);
    band.0 = None;
    let path = std::mem::take(&mut drag.lasso);
    let click_hit = drag.click_hit.take();
    drag.cancel();

    // Travel, not end distance: a lasso is drawn as a loop and released near
    // where it started.
    let travelled = if lasso {
        path.iter().fold(Rect::from_corners(start, start), |r, p| r.union_point(*p)).size().max_element()
    } else {
        (current - start).length()
    };
    if travelled < BOX_SELECT_MIN_PX {
        match click_hit {
            // A lasso press that never moved, on something: a click on it.
            Some(entity) => commit_marquee(&selection, vec![entity], additive, toggle),
            None if !additive && !toggle => selection.set(None),
            None => {}
        }
        return;
    }
    let Ok((camera, cam_gt)) = cameras_2d.single() else {
        return;
    };

    if lasso {
        let outline: Vec<Vec2> =
            path.iter().filter_map(|p| cursor_to_world(*p, &viewport, camera, cam_gt)).collect();
        if outline.len() < 3 {
            return;
        }
        // By centre: a lasso drawn through a row of tiles takes the ones it
        // goes round, where "touching" would take every tile the line crosses.
        let mut hits: Vec<Entity> = sprites
            .iter()
            .filter(|(_, sprite, _)| sprite_size_from_query(sprite, &images).is_some())
            .filter(|(_, _, gt)| point_in_polygon(gt.translation().truncate(), &outline))
            .map(|(e, _, _)| e)
            .collect();
        hits.extend(nodes_2d.iter().filter_map(|(e, gt, bounds)| {
            let offset = bounds.map(|b| b.offset).unwrap_or(Vec2::ZERO);
            let center = gt.translation().truncate() + Rot2::radians(rotation_z(gt.rotation())) * offset;
            point_in_polygon(center, &outline).then_some(e)
        }));
        hits.retain(|e| !resolver.is_locked(*e));
        commit_marquee(&selection, hits, additive, toggle);
        return;
    }
    let (Some(wa), Some(wb)) = (
        cursor_to_world(start, &viewport, camera, cam_gt),
        cursor_to_world(current, &viewport, camera, cam_gt),
    ) else {
        return;
    };
    let rect = Rect::from_corners(wa, wb);

    // Every sprite whose (unrotated) AABB touches the band. Rotation is
    // ignored on purpose: for a marquee, the axis-aligned box is what users
    // expect to be judged against, and it keeps the test cheap.
    let mut hits: Vec<Entity> = sprites
        .iter()
        .filter_map(|(e, sprite, gt)| {
            let size = sprite_size_from_query(sprite, &images)?;
            if size.x <= 0.0 || size.y <= 0.0 {
                return None;
            }
            let pos = gt.translation().truncate();
            let half = size * 0.5;
            let sprite_rect = Rect::from_center_half_size(pos, half);
            (!rect.intersect(sprite_rect).is_empty()).then_some(e)
        })
        .collect();

    // Spriteless nodes (lights, occluders, empty groups) join the marquee via
    // their fixed marker box, so a rubber band grabs them alongside sprites.
    hits.extend(nodes_2d.iter().filter_map(|(e, gt, bounds)| {
        let (half, offset) = bounds
            .map(|b| (b.half_extents, b.offset))
            .unwrap_or((Vec2::splat(NODE_MARKER_HALF), Vec2::ZERO));
        let center =
            gt.translation().truncate() + Rot2::radians(rotation_z(gt.rotation())) * offset;
        let node_rect = Rect::from_center_half_size(center, half);
        (!rect.intersect(node_rect).is_empty()).then_some(e)
    }));

    // Locked entities, and everything inside a locked parent, stay out of a
    // marquee as they stay out of a click.
    hits.retain(|e| !resolver.is_locked(*e));
    commit_marquee(&selection, hits, additive, toggle);
}

/// Window pixels the cursor moves before a lasso records another point.
const LASSO_STEP_PX: f32 = 3.0;

/// Apply a box or lasso's hits: replace the selection, add to it (Shift), or
/// toggle each one (Ctrl).
fn commit_marquee(selection: &EditorSelection, hits: Vec<Entity>, additive: bool, toggle: bool) {
    if toggle {
        for e in hits {
            selection.toggle(e);
        }
    } else if additive {
        let mut all = selection.get_all();
        for e in hits {
            if !all.contains(&e) {
                all.push(e);
            }
        }
        selection.set_multiple(all);
    } else {
        selection.set_multiple(hits);
    }
}

/// Whether `p` is inside the closed polygon `outline` (even-odd rule, so a
/// lasso that crosses itself still gives a sensible answer for each lobe).
fn point_in_polygon(p: Vec2, outline: &[Vec2]) -> bool {
    let mut inside = false;
    let mut j = outline.len().wrapping_sub(1);
    for i in 0..outline.len() {
        let (a, b) = (outline[i], outline[j]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Draw the lasso while it is being dragged: the path so far, closed back to
/// where it started so the shape that will be selected is what is shown.
pub fn draw_lasso_2d(
    drag: Res<Drag2dState>,
    viewport: Option<Res<ViewportState>>,
    cameras_2d: Query<(&Camera, &GlobalTransform), With<renzora_scene_api::EditorCamera2d>>,
    mut gizmos: Gizmos,
) {
    if !matches!(drag.mode, DragMode::BoxSelect { lasso: true, .. }) || drag.lasso.len() < 2 {
        return;
    }
    let (Some(viewport), Ok((camera, cam_gt))) = (viewport, cameras_2d.single()) else {
        return;
    };
    let mut outline: Vec<Vec2> =
        drag.lasso.iter().filter_map(|p| cursor_to_world(*p, &viewport, camera, cam_gt)).collect();
    if let Some(&first) = outline.first() {
        outline.push(first);
    }
    gizmos.linestrip_2d(outline, Color::srgb_u8(66, 150, 250));
}

#[cfg(test)]
mod lasso_tests {
    use super::{pixel_align, point_in_polygon};
    use bevy::prelude::Vec2;
    use super::{pixel_art_scale, pixel_scale, ResizeHandle};

    /// A 64 px sprite at 1x whose picture fills its lower-left quarter-ish:
    /// dragging the tight box's NE corner twice as far from the SW anchor
    /// doubles the sprite and keeps the anchor where it was.
    #[test]
    fn a_pixel_art_corner_drag_scales_evenly_about_the_opposite_corner() {
        let (lo, hi) = (Vec2::new(-20.0, -32.0), Vec2::new(10.0, 0.0));
        let native = Vec2::splat(64.0);
        let cursor = lo + (hi - lo) * 2.0;
        let (grab, anchor) = super::corner_pair(ResizeHandle::NE, (lo, hi), None).unwrap();
        let r = super::PixelArtResize { native, start_size: native, grab, anchor };
        let (centre, size) = pixel_art_scale(cursor, r).unwrap();
        assert_eq!(size, Vec2::splat(128.0));
        // The anchor corner, in the new frame, is still at `lo`.
        assert_eq!(centre + lo * 2.0, lo);
    }

    /// On an isometric grid the move axes run along the diamond's edges
    /// (slope one half), and one snap step along X is half a cell's edge.
    #[test]
    fn isometric_move_axes_run_along_the_diamond() {
        use super::MoveAxis;
        use renzora_scene_api::grid::GridShape;
        let x = MoveAxis::X.dir(GridShape::Isometric);
        let y = MoveAxis::Y.dir(GridShape::Isometric);
        assert!((x.y / x.x - 0.5).abs() < 1e-5);
        assert!((y.y / y.x + 0.5).abs() < 1e-5);
        assert_eq!(MoveAxis::X.dir(GridShape::Square), Vec2::X);
        let l = MoveAxis::X.snap_length(GridShape::Isometric, 128.0);
        assert!((l - Vec2::new(32.0, 16.0).length()).abs() < 1e-4);
    }

    #[test]
    fn pixel_art_settles_on_whole_scales() {
        assert_eq!(pixel_scale(1.4), 1.0);
        assert_eq!(pixel_scale(1.6), 2.0);
        assert_eq!(pixel_scale(0.6), 0.5);
        assert_eq!(pixel_scale(0.1), 0.25);
    }

    #[test]
    fn pixel_snap_puts_edges_on_whole_pixels() {
        // A 15-wide sprite: its centre belongs on a half pixel.
        let p = pixel_align(Vec2::new(10.3, 4.9), Some(Vec2::new(15.0, 16.0)));
        assert_eq!(p, Vec2::new(10.5, 5.0));
        assert_eq!(pixel_align(Vec2::new(3.6, -2.2), None), Vec2::new(4.0, -2.0));
    }

    #[test]
    fn a_point_inside_a_square_lasso_is_in() {
        let square = [Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)];
        assert!(point_in_polygon(Vec2::new(5.0, 5.0), &square));
        assert!(!point_in_polygon(Vec2::new(15.0, 5.0), &square));
        assert!(!point_in_polygon(Vec2::new(5.0, -1.0), &square));
    }

    /// An L-shaped loop: the notch it goes around is outside.
    #[test]
    fn the_notch_of_a_concave_lasso_is_out() {
        let l = [
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 4.0),
            Vec2::new(4.0, 4.0),
            Vec2::new(4.0, 10.0),
            Vec2::new(0.0, 10.0),
        ];
        assert!(point_in_polygon(Vec2::new(2.0, 8.0), &l));
        assert!(!point_in_polygon(Vec2::new(8.0, 8.0), &l));
    }
}

/// The nearest scale pixel art stays crisp at: a whole number from 1x up, and
/// a half or a quarter below it. Anything between draws some source pixels a
/// screen pixel wider than others.
pub(crate) fn pixel_scale(raw: f32) -> f32 {
    if raw >= 0.75 {
        raw.round().max(1.0)
    } else if raw >= 0.375 {
        0.5
    } else {
        0.25
    }
}

/// Pixel art's corner drag: an even scale about the opposite corner, by how
/// far the cursor has carried the grabbed corner along the line between them,
/// settled on a [`pixel_scale`] of the picture. Everything is in the sprite's
/// local frame about its centre at drag start. Returns the sprite's new local
/// centre and size, or `None` for a degenerate pair.
pub(crate) fn pixel_art_scale(local_cursor: Vec2, r: PixelArtResize) -> Option<(Vec2, Vec2)> {
    let PixelArtResize { native, start_size, grab, anchor } = r;
    let diagonal = grab - anchor;
    let length_sq = diagonal.length_squared();
    if length_sq <= f32::EPSILON || native.x <= 0.0 || start_size.x <= 0.0 {
        return None;
    }
    // The cursor projected onto the diagonal, as a multiple of it.
    let k = ((local_cursor - anchor).dot(diagonal) / length_sq).max(0.0);
    let start_scale = start_size.x / native.x;
    let k = pixel_scale(start_scale * k) / start_scale;
    // Scaling about the anchor moves the sprite's centre (the local origin)
    // to `anchor + (0 - anchor) * k`.
    Some((anchor * (1.0 - k), start_size * k))
}

#[allow(clippy::too_many_arguments)]
fn resize_step(
    handle: ResizeHandle,
    init_min: Vec2,
    init_max: Vec2,
    center: Vec2,
    angle: f32,
    aspect_lock: bool,
    pixel_art: Option<PixelArtResize>,
    entity: Entity,
    cursor_world: Vec2,
    transforms: &mut Query<&mut Transform>,
    sprites: &mut Query<&mut Sprite>,
) {
    // Map the cursor into the sprite's local frame captured at drag start;
    // all the box math below is rotation-free.
    let local_cursor = Rot2::radians(-angle) * (cursor_world - center);

    if let Some(r) = pixel_art {
        if let Some((translation, size)) = pixel_art_scale(local_cursor, r) {
            let world_translation = center + Rot2::radians(angle) * translation;
            if let Ok(mut tr) = transforms.get_mut(entity) {
                tr.translation.x = world_translation.x;
                tr.translation.y = world_translation.y;
            }
            if let Ok(mut sprite) = sprites.get_mut(entity) {
                sprite.custom_size = Some(size);
            }
        }
        return;
    }

    let (mut new_translation, mut new_size) = handle.resize(local_cursor, init_min, init_max);

    // Shift+drag on a corner handle locks the aspect ratio to the
    // initial size's. Edge handles are 1D resizes — aspect lock isn't
    // meaningful, so we leave them alone.
    if aspect_lock && handle.is_corner() {
        let initial = init_max - init_min;
        if initial.x > f32::EPSILON && initial.y > f32::EPSILON {
            let aspect = initial.x / initial.y;
            let new_aspect = new_size.x / new_size.y.max(f32::EPSILON);
            if new_aspect > aspect {
                new_size.x = new_size.y * aspect;
            } else {
                new_size.y = new_size.x / aspect;
            }
            // Recompute the center so the *opposite* corner stays
            // anchored to its initial position — same invariant as the
            // un-locked resize, just with the locked size.
            let anchor = match handle {
                ResizeHandle::NW => Vec2::new(init_max.x, init_min.y),
                ResizeHandle::NE => Vec2::new(init_min.x, init_min.y),
                ResizeHandle::SW => Vec2::new(init_max.x, init_max.y),
                ResizeHandle::SE => Vec2::new(init_min.x, init_max.y),
                _ => unreachable!(),
            };
            let half = new_size * 0.5;
            new_translation = match handle {
                ResizeHandle::NW => Vec2::new(anchor.x - half.x, anchor.y + half.y),
                ResizeHandle::NE => Vec2::new(anchor.x + half.x, anchor.y + half.y),
                ResizeHandle::SW => Vec2::new(anchor.x - half.x, anchor.y - half.y),
                ResizeHandle::SE => Vec2::new(anchor.x + half.x, anchor.y - half.y),
                _ => unreachable!(),
            };
        }
    }

    // Local center back to world space.
    let world_translation = center + Rot2::radians(angle) * new_translation;
    if let Ok(mut tr) = transforms.get_mut(entity) {
        tr.translation.x = world_translation.x;
        tr.translation.y = world_translation.y;
    }
    if let Ok(mut sprite) = sprites.get_mut(entity) {
        sprite.custom_size = Some(new_size);
    }
}

/// Publish the viewport cursor for the current hover / drag state:
/// grab over the rotate handle, a directional resize cursor over resize
/// handles, Move over the selected entity's body. Runs unconditionally in
/// the editor (no `in_two_view` gate) so it can CLEAR the request when the
/// pointer leaves the viewport or the view leaves 2D.
#[allow(clippy::too_many_arguments)]
pub fn update_cursor_2d(
    selection: Option<Res<EditorSelection>>,
    settings: Option<Res<ViewportSettings>>,
    viewport: Option<Res<ViewportState>>,
    play_mode: Option<Res<PlayModeState>>,
    images: Res<Assets<Image>>,
    drag: Option<Res<Drag2dState>>,
    mut request: ResMut<ViewportCursorRequest>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cameras_2d: Query<(&Camera, &GlobalTransform), With<renzora_scene_api::EditorCamera2d>>,
    sprites: Query<(&Sprite, &GlobalTransform)>,
    nodes_2d: Query<Option<&PickBounds2d>, (With<Node2d>, Without<Sprite>)>,
    transforms: Query<&Transform>,
    collider_edit: Option<Res<renzora_physics::ColliderEditMode>>,
    outlines: Option<Res<renzora_viewport_api::outline::SpriteOutlines>>,
    overlay_hover: Option<Res<renzora_viewport_api::OverlayHover2d>>,
) {
    // Collider edit mode publishes its own cursor (`collider_edit_2d`); two
    // writers would fight over the request, so this one stands down entirely —
    // not even clearing — while edit mode is on.
    if collider_edit.is_some_and(|c| c.active) {
        return;
    }
    let mut cursor_icon: Option<SystemCursorIcon> = None;
    // Deferred assignment (rather than early returns) so every bail-out path
    // still clears a stale request.
    'resolve: {
        let iso = settings
            .as_ref()
            .is_some_and(|s| s.grid_shape_2d == renzora_scene_api::grid::GridShape::Isometric);
        let in_2d = settings.map(|s| s.viewport_view == ViewportView::Two).unwrap_or(false);
        let editing = !play_mode.is_some_and(|pm| pm.is_in_play_mode());
        if !in_2d || !editing {
            break 'resolve;
        }
        let Some(vs) = viewport else { break 'resolve };
        if !vs.hovered {
            break 'resolve;
        }
        // An overlay holding the pointer (a shape's point, a camera's limits
        // edge) leaves the press alone here, so its cursor is the right one,
        // not this system's Move over the body under it.
        if let Some(icon) = overlay_hover.as_ref().and_then(|o| o.cursor()) {
            cursor_icon = Some(icon);
            break 'resolve;
        }

        // Mid-drag the cursor reflects the ACTION, not what's under the
        // pointer — a fast drag routinely outruns the handle.
        if let Some(drag) = drag.as_deref() {
            match drag.mode {
                DragMode::Move { .. } => {
                    cursor_icon = Some(SystemCursorIcon::Move);
                    break 'resolve;
                }
                DragMode::Rotate { .. } => {
                    cursor_icon = Some(SystemCursorIcon::Grabbing);
                    break 'resolve;
                }
                DragMode::Resize { handle, angle, .. } => {
                    cursor_icon = Some(handle.cursor(angle));
                    break 'resolve;
                }
                DragMode::BoxSelect { .. } => {
                    cursor_icon = Some(SystemCursorIcon::Crosshair);
                    break 'resolve;
                }
                DragMode::None => {}
            }
        }

        let Ok(window) = windows.single() else { break 'resolve };
        let Some(cursor) = window.cursor_position() else {
            break 'resolve;
        };
        let Ok((camera, cam_gt)) = cameras_2d.single() else {
            break 'resolve;
        };
        let Some(cursor_world) = cursor_to_world(cursor, &vs, camera, cam_gt) else {
            break 'resolve;
        };
        let cursor_panel = cursor - vs.screen_position;

        let Some(sel) = selection.as_ref() else {
            break 'resolve;
        };

        // Resize/rotate handles are drawn for the PRIMARY only, so hit-test
        // them there first — a handle grab wins over a plain move.
        if let Some(entity) = sel.get() {
            let boxed = transforms.get(entity).ok().and_then(|tr| {
                let (s, _) = sprites.get(entity).ok()?;
                let b = handle_box(s, &images, outlines.as_deref(), tr.translation.truncate(), rotation_z(tr.rotation), iso)?;
                Some((tr, b))
            });
            if let Some((tr, hb)) = boxed {
                let angle = rotation_z(tr.rotation);
                let cube = hb.cube.as_ref().map(|c| CubeHandles::place(c, tr.translation.truncate(), angle));
                match hit_test_handles(
                    hb.center.extend(tr.translation.z),
                    hb.half,
                    angle,
                    hb.tight.is_some(),
                    cube,
                    cursor_panel,
                    &vs,
                    camera,
                    cam_gt,
                )
                {
                    Some(HandleHit::Rotate) => {
                        cursor_icon = Some(SystemCursorIcon::Grab);
                        break 'resolve;
                    }
                    Some(HandleHit::Resize(handle)) => {
                        cursor_icon = Some(handle.cursor(angle));
                        break 'resolve;
                    }
                    None => {}
                }
            }
        }

        // Move when hovering ANY selected entity's body (rotated frame) — the
        // whole selection drags together, so the cursor previews that over each.
        for entity in sel.get_all() {
            let Ok(tr) = transforms.get(entity) else {
                continue;
            };
            // Sprite body uses its render size; a spriteless node uses its
            // known footprint (particle emitters) or falls back to the marker
            // box so lights / occluders preview a Move cursor too.
            let (half, offset) = if let Some(size) = sprites
                .get(entity)
                .ok()
                .and_then(|(s, _)| sprite_size_from_query(s, &images))
            {
                (size * 0.5, Vec2::ZERO)
            } else if let Ok(bounds) = nodes_2d.get(entity) {
                bounds
                    .map(|b| (b.half_extents, b.offset))
                    .unwrap_or((Vec2::splat(NODE_MARKER_HALF), Vec2::ZERO))
            } else {
                continue;
            };
            let angle = rotation_z(tr.rotation);
            let local =
                Rot2::radians(-angle) * (cursor_world - tr.translation.truncate()) - offset;
            if local.x.abs() <= half.x && local.y.abs() <= half.y {
                cursor_icon = Some(SystemCursorIcon::Move);
                break;
            }
        }
    }

    if request.0 != cursor_icon {
        request.0 = cursor_icon;
    }
}

/// Arrow-key nudge for the selected 2D entity. 1 unit per press, 10
/// units when Shift is held. Gated on viewport hover (so typing in
/// inspector text fields doesn't move the selection) and 2D view via
/// the system's run-condition.
///
/// Also stands down while a focused list panel has claimed the arrows
/// ([`renzora_project_api::ArrowKeysClaimed`] — the hierarchy tree walking its
/// selection). Hover isn't enough on its own: click a row in the tree, drift the
/// cursor over the viewport, and every press would nudge the sprite *and* walk
/// the selection off it. Focus outranks hover for a keypress, so a click back in
/// the viewport is what hands the arrows to the nudge.
pub fn keyboard_nudge_2d(
    selection: Res<EditorSelection>,
    keys: Res<ButtonInput<KeyCode>>,
    viewport: Option<Res<ViewportState>>,
    play_mode: Option<Res<PlayModeState>>,
    claimed: Option<Res<renzora_project_api::ArrowKeysClaimed>>,
    mut transforms: Query<&mut Transform>,
    mut commands: Commands,
) {
    if play_mode.is_some_and(|pm| pm.is_in_play_mode()) {
        return;
    }
    if claimed.is_some_and(|c| c.0) {
        return;
    }
    if !viewport.is_some_and(|v| v.hovered) {
        return;
    }
    let selected = selection.get_all();
    if selected.is_empty() {
        return;
    }

    let mut delta = Vec2::ZERO;
    if keys.just_pressed(KeyCode::ArrowLeft) {
        delta.x -= 1.0;
    }
    if keys.just_pressed(KeyCode::ArrowRight) {
        delta.x += 1.0;
    }
    if keys.just_pressed(KeyCode::ArrowDown) {
        delta.y -= 1.0;
    }
    if keys.just_pressed(KeyCode::ArrowUp) {
        delta.y += 1.0;
    }
    if delta == Vec2::ZERO {
        return;
    }

    let multiplier = if keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight) {
        10.0
    } else {
        1.0
    };
    delta *= multiplier;

    // Nudge the whole selection so multi-selects move as a group, capturing
    // old/new for one undo step per keypress.
    let mut records: Vec<(Entity, Transform, Transform)> = Vec::new();
    for entity in selected {
        let Ok(mut tr) = transforms.get_mut(entity) else {
            continue;
        };
        let old = *tr;
        tr.translation.x += delta.x;
        tr.translation.y += delta.y;
        records.push((entity, old, *tr));
    }
    if records.is_empty() {
        return;
    }
    commands.queue(move |world: &mut World| {
        let ctx = renzora_undo::active_context(world);
        let cmds: Vec<Box<dyn renzora_undo::UndoCommand>> = records
            .into_iter()
            .map(|(entity, old, new)| {
                Box::new(renzora_undo::TransformCmd { entity, old, new })
                    as Box<dyn renzora_undo::UndoCommand>
            })
            .collect();
        let cmd: Box<dyn renzora_undo::UndoCommand> = if cmds.len() == 1 {
            // one entity — unwrap the single command
            cmds.into_iter().next().unwrap()
        } else {
            Box::new(renzora_undo::CompoundCmd {
                label: "Nudge".to_string(),
                cmds,
            })
        };
        renzora_undo::record(world, ctx.clone(), cmd);
        renzora_undo::seal(world, &ctx);
    });
}
