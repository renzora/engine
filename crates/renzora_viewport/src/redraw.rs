//! Render the viewport only when the scene changes.
//!
//! # Why
//!
//! The editor UI and the 3D viewport are one Bevy app: the same frame renders
//! both, on the same GPU queue. A scene that takes 150 ms to render (Solari on a
//! big level does) therefore held every panel, every hover and every keystroke
//! to 6 FPS, even while nothing in the scene was moving.
//!
//! With [`ViewportSettings::realtime`] off (the default) the viewport cameras
//! render for [`SETTLE_FRAMES`] after anything changes, then switch off. The
//! panel keeps showing the last image, and the UI runs at its own frame rate
//! until the next change. It does not make a frame that moves any cheaper.
//!
//! # What counts as a change
//!
//! Erring on the side of rendering. A false alarm only costs what every frame
//! cost before; a missed change leaves a stale picture on screen, which is the
//! failure that actually matters. So this scans broadly and only ignores what
//! is known to churn:
//!
//! - **Any component changed, added or removed on a scene entity** (anything
//!   with a `GlobalTransform` that is not UI and is visible to the viewport),
//!   minus [`ignored_components`], which Bevy rewrites every frame on its own.
//! - **The viewport cameras moving**: transform, projection, render target only.
//!   Their effect components are rewritten every frame (Bevy writes
//!   `reset = false` into TAA, DLSS and Solari through a mutable reference), and
//!   the settings behind them live on the World Environment, which the scene
//!   scan already watches.
//! - **Mesh, material and texture assets** changing or finishing loading.
//! - **Editor state**: viewport settings, selection, effect routing, the clear
//!   colour, gizmo config, and a viewport panel resizing or docking.
//! - **A press, the wheel or a key over a viewport.** Plain mouse movement does
//!   not count: nothing in the scene follows the cursor.
//! - **Simulate**, which renders every frame.
//!
//! Play is the opposite: the game runs in its own window, and the viewport
//! pauses until it stops (see [`game_running`]).
//!
//! # The overlay has a gate of its own
//!
//! Gizmos, labels and the on-top selection box are drawn by each viewport's
//! overlay camera (`crate::overlay`) into a transparent image over the scene
//! image, so they can change without the scene rendering. The overlay renders
//! whenever the scene does, and on its own for a short burst
//! ([`OVERLAY_SETTLE_FRAMES`]) when something on the overlay layers changes or
//! [`renzora_viewport_api::ViewportOverlayChanged`] is touched (the
//! gizmo handle under the cursor lighting up). That is the case plain mouse
//! movement used to wake the whole scene for.
//!
//! Shader animation (wind, water, clouds) and GPU particles move without the
//! scene changing, so they hold still while idle. Display > Render > Realtime
//! is for when that matters.
//!
//! # Why settle frames
//!
//! TAA, Solari's ReSTIR and DLSS all build their image up over several frames.
//! Stopping on the first frame after a change would freeze a noisy, half
//! converged picture.

use std::any::TypeId;

use bevy::asset::AssetEvent;
use bevy::camera::primitives::{Aabb, CascadesFrusta, CubemapFrusta, Frustum};
use bevy::camera::visibility::{
    CascadesVisibleEntities, CubemapVisibleEntities, InheritedVisibility, RenderLayers,
    ViewVisibility, VisibleEntities, VisibleMeshEntities,
};
use bevy::camera::RenderTarget;
use bevy::ecs::component::ComponentId;
use bevy::ecs::message::{MessageCursor, Messages};
use bevy::ecs::query::QueryState;
use bevy::input::mouse::MouseWheel;
use bevy::light::cluster::Clusters;
use bevy::light::Cascades;
use bevy::pbr::PreviousGlobalTransform;
use bevy::prelude::*;
use bevy::transform::components::TransformTreeChanged;
use renzora_viewport_api::{ViewportSettings, Viewports};
use renzora_scene_api::{IsolatedCamera, ViewportCamera, ViewportCamera2d, ViewportRedrawIdle};
use renzora_editor_framework::EditorSelection;
use renzora_shader::material::GraphMaterial;

/// Frames the viewport keeps rendering after the last change. Enough for TAA
/// and Solari's temporal reuse to converge; at 60 FPS it is a third of a second.
pub(crate) const SETTLE_FRAMES: u32 = 20;

/// Frames the overlay keeps rendering after an overlay-only change. Gizmo lines
/// need no temporal settling; the second frame is margin for a change made
/// after this frame's check, which the next frame's check then sees.
const OVERLAY_SETTLE_FRAMES: u32 = 2;

/// Frames of rendering without a single idle frame before saying why. At 60
/// FPS that is ten seconds, long enough that it is not a drag in progress.
const NEVER_IDLE_FRAMES: u32 = 600;

/// Whether the viewport cameras may render this frame.
#[derive(Resource)]
pub struct ViewportRedraw {
    frames_left: u32,
    /// Frames rendered since the viewport last idled.
    awake_for: u32,
    /// The reason the "never idles" line last gave in this stretch, so it is
    /// printed again (every [`NEVER_IDLE_FRAMES`]) only when the cause changes.
    /// Once per stretch was not enough: a stretch first blamed on the pointer
    /// over the viewport never said what kept it awake after the pointer left.
    reported: Option<String>,
    /// The last thing that woke it, for that line.
    last_reason: String,
    /// Frames the overlay cameras keep rendering for an overlay-only change.
    overlay_frames_left: u32,
    /// Paused this frame (see [`paused`]). Read by the camera activation,
    /// which renders in Realtime without asking this gate and so has to be
    /// told separately.
    paused: bool,
    /// Realtime was on this frame. The scene cameras then render without
    /// asking this gate, and [`Self::should_render_overlay`] answers from the
    /// overlay's own changes alone.
    realtime: bool,
}

impl Default for ViewportRedraw {
    fn default() -> Self {
        Self {
            frames_left: SETTLE_FRAMES,
            awake_for: 0,
            reported: None,
            last_reason: String::new(),
            overlay_frames_left: SETTLE_FRAMES,
            paused: false,
            realtime: false,
        }
    }
}

impl ViewportRedraw {
    /// Whether the viewport is paused (a running game, or a
    /// [`renzora_viewport_api::ViewportHold`]). Realtime does not override it.
    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// Whether the viewport cameras should render this frame.
    pub fn should_render(&self) -> bool {
        self.frames_left > 0
    }

    /// Whether the overlay cameras should render this frame: whenever the
    /// scene does, so the two images always show the same view, and on their
    /// own after an overlay-only change. In Realtime, only after a change
    /// (see `detect_viewport_changes`): the scene renders every frame there
    /// whether or not anything moved, and the overlay need not follow it.
    pub fn should_render_overlay(&self) -> bool {
        if self.realtime {
            return self.overlay_frames_left > 0;
        }
        self.should_render() || self.overlay_frames_left > 0
    }
}

/// The scans and message cursors, kept between frames.
#[derive(Default)]
pub(crate) struct DetectState {
    scene: Option<QueryState<EntityRef<'static>, SceneFilter>>,
    cameras: Option<QueryState<EntityRef<'static>, CameraFilter>>,
    primary: Option<QueryState<Option<&'static RenderLayers>, PrimaryFilter>>,
    /// Entity and archetype signature of the scene, so spawns, despawns and
    /// component removals count, which change ticks cannot see.
    signature: u64,
    /// The same for the entities on the overlay layers.
    overlay_signature: u64,
    /// Size and docking of every viewport slot.
    slots: u64,
    wheel: MessageCursor<MouseWheel>,
    meshes: MessageCursor<AssetEvent<Mesh>>,
    standard: MessageCursor<AssetEvent<StandardMaterial>>,
    graph: MessageCursor<AssetEvent<GraphMaterial>>,
    images: MessageCursor<AssetEvent<Image>>,
    /// The viewport was paused for a running game last frame.
    paused_for_game: bool,
    /// What the scan reads in each scene archetype, by archetype index,
    /// worked out the first time the archetype is seen (see [`ArchetypeScan`]).
    archetypes: Vec<Option<ArchetypeScan>>,
}

/// The components of one archetype that the scene scan reads, split by where
/// their change ticks live.
///
/// An archetype's components and its table never change, so this is worked
/// out once. Worked out every frame, it was most of the scan: each archetype's
/// component list walked and filtered against [`ignored_components`] and every
/// column looked up, about 0.25 ms a frame whether the scene held 5,500
/// entities or none, because the cost was per archetype, not per entity.
struct ArchetypeScan {
    /// Components stored in the table, read a whole column at a time.
    columns: Vec<ComponentId>,
    /// Sparse-set components, read per entity.
    sparse: Vec<ComponentId>,
    /// Whether the archetype has `RenderLayers`, so its entities can draw on
    /// different layers and need looking at one by one.
    has_layers: bool,
}

impl ArchetypeScan {
    fn new(
        archetype: &bevy::ecs::archetype::Archetype,
        table: &bevy::ecs::storage::Table,
        ignored: &[ComponentId],
        layers_id: Option<ComponentId>,
    ) -> Self {
        let mut columns = Vec::new();
        let mut sparse = Vec::new();
        for &id in archetype.components() {
            if ignored.contains(&id) {
                continue;
            }
            if table.get_changed_ticks_slice_for(id).is_some() {
                columns.push(id);
            } else {
                sparse.push(id);
            }
        }
        Self {
            columns,
            sparse,
            has_layers: layers_id.is_some_and(|id| archetype.contains(id)),
        }
    }
}

/// Scene entities: anything placed in the world that is not UI and not a
/// viewport camera. UI has no `GlobalTransform` in Bevy 0.20; the filter on
/// `Node` is belt and braces.
type SceneFilter = (
    With<GlobalTransform>,
    Without<Node>,
    Without<renzora_scene_api::ViewportRedrawExempt>,
    Without<ViewportCamera>,
    Without<ViewportCamera2d>,
    Without<IsolatedCamera>,
);

type CameraFilter = Or<(With<ViewportCamera>, With<ViewportCamera2d>)>;

type PrimaryFilter = With<renzora_scene_api::PrimaryViewportCamera>;

/// Components Bevy (or the editor) writes every frame whether or not anything
/// changed. A missing entry here does no harm beyond the viewport never
/// idling, and [`NEVER_IDLE_FRAMES`] says which entity is doing it.
fn ignored_components() -> [TypeId; 16] {
    [
        // Ticked mutably every frame by Bevy whether or not anything plays, so
        // a model with an animator kept the viewport awake while idle. A clip
        // that really plays moves its targets' transforms, which still count.
        TypeId::of::<bevy::animation::AnimationPlayer>(),
        // Re-inserted every frame on every 3D camera (`update_previous_view_data`),
        // so a camera in the scene, such as the game's own, kept the viewport
        // awake forever.
        TypeId::of::<bevy::core_pipeline::prepass::PreviousViewData>(),
        TypeId::of::<ViewVisibility>(),
        TypeId::of::<InheritedVisibility>(),
        TypeId::of::<VisibleEntities>(),
        TypeId::of::<VisibleMeshEntities>(),
        TypeId::of::<CascadesVisibleEntities>(),
        TypeId::of::<CubemapVisibleEntities>(),
        TypeId::of::<Frustum>(),
        TypeId::of::<CascadesFrusta>(),
        TypeId::of::<CubemapFrusta>(),
        TypeId::of::<Cascades>(),
        TypeId::of::<Clusters>(),
        TypeId::of::<Aabb>(),
        TypeId::of::<PreviousGlobalTransform>(),
        TypeId::of::<TransformTreeChanged>(),
    ]
}

/// The only viewport-camera components that mean the picture moved.
fn camera_components() -> [TypeId; 3] {
    [
        TypeId::of::<GlobalTransform>(),
        TypeId::of::<Projection>(),
        TypeId::of::<RenderTarget>(),
    ]
}

/// Decide whether the viewport renders this frame. Exclusive, because it reads
/// change ticks on every component of every scene entity, which no typed query
/// can express.
pub(crate) fn detect_viewport_changes(world: &mut World, mut state: Local<DetectState>) {
    let state = &mut *state;
    // An exclusive system sees its own last run as the world's last change tick.
    let last_run = world.last_change_tick();
    let this_run = world.read_change_tick();

    let realtime = world
        .get_resource::<ViewportSettings>()
        .is_some_and(|s| s.realtime);
    let playing = world
        .get_resource::<renzora_project_api::PlayModeState>()
        .is_some_and(|p| !p.is_editing());

    // A renderer feature can ask for longer settling, or for every frame (see
    // `ViewportRedrawDemand`).
    let demand = world.get_resource::<renzora_scene_api::ViewportRedrawDemand>().copied().unwrap_or_default();
    let settle_frames = demand.settle_frames.max(SETTLE_FRAMES);

    // Paused while the game runs in its own window, or while something holds
    // the viewport: see `paused`.
    if paused(world) {
        let mut redraw = world.resource_mut::<ViewportRedraw>();
        redraw.frames_left = 0;
        redraw.overlay_frames_left = 0;
        redraw.awake_for = 0;
        redraw.reported = None;
        redraw.paused = true;
        state.paused_for_game = true;
        return;
    }
    world.resource_mut::<ViewportRedraw>().paused = false;
    // Back from a pause: render once, whether or not the scan below finds
    // anything, so the picture is never one from before it.
    let resumed = std::mem::take(&mut state.paused_for_game);

    let mut overlay_changed = false;
    let reason = if resumed {
        Some("the viewport resumed".to_string())
    } else if playing {
        Some("play mode".to_string())
    } else if let Some(why) = demand.continuous {
        Some(why.to_string())
    } else {
        find_change(world, state, last_run, this_run, &mut overlay_changed)
    };
    // Overlay-only changes that are not an entity: the gizmo handle under the
    // cursor (see `ViewportOverlayChanged`), and the orbit pivot's ring, which
    // fades out after the camera stops and has to be redrawn until it is gone,
    // or the last frame holds a half-faded ring on screen.
    let resource_changed = |ticks: Option<bevy::ecs::change_detection::ComponentTicks>| {
        ticks.is_some_and(|t| t.is_changed(last_run, this_run))
    };
    if resource_changed(
        world.get_resource_change_ticks::<renzora_viewport_api::ViewportOverlayChanged>(),
    ) || resource_changed(
        world.get_resource_change_ticks::<renzora_viewport_api::PivotMarkerState>(),
    ) {
        overlay_changed = true;
    }

    // In Realtime the scene renders every frame anyway, so a change matters
    // only to the overlay: anything that could move the scene picture can
    // move a gizmo drawn for it (a light's lines, a selection box, the
    // camera itself), so it redraws the overlay too. Without a change the
    // overlay keeps its last image. It used to render every frame in
    // Realtime, and an overlay camera is a whole second view to Bevy: its own
    // clustering, mesh preprocessing and render passes, all on the render
    // thread, to redraw lines that had not moved.
    if realtime && reason.is_some() {
        overlay_changed = true;
    }
    let mut redraw = world.resource_mut::<ViewportRedraw>();
    redraw.realtime = realtime;
    redraw.overlay_frames_left = if overlay_changed {
        OVERLAY_SETTLE_FRAMES
    } else {
        redraw.overlay_frames_left.saturating_sub(1)
    };
    if realtime {
        // Realtime renders every frame through `sync_viewport_camera_activation`
        // reading the setting directly; keep the window full so switching it off
        // settles rather than cutting to a half-converged frame.
        redraw.frames_left = settle_frames;
        redraw.awake_for = 0;
        redraw.reported = None;
        return;
    }
    match reason {
        Some(reason) => {
            redraw.frames_left = settle_frames;
            redraw.last_reason = reason;
        }
        None => redraw.frames_left = redraw.frames_left.saturating_sub(1),
    }
    if redraw.frames_left == 0 {
        redraw.awake_for = 0;
        redraw.reported = None;
    } else {
        redraw.awake_for += 1;
        let due = redraw.awake_for.is_multiple_of(NEVER_IDLE_FRAMES);
        let new_cause = redraw.reported.as_deref() != Some(redraw.last_reason.as_str());
        if due && new_cause && !playing && demand.continuous.is_none() {
            redraw.reported = Some(redraw.last_reason.clone());
            // To the Console panel, not only the log: a viewport that never
            // idles renders the whole scene every frame for nothing, and the
            // log is a terminal nobody is watching.
            renzora_log_api::console_info(
                "Viewport",
                format!(
                    "The viewport renders on change, but something has changed every frame for {NEVER_IDLE_FRAMES} frames, so it never stops. Last change: {}",
                    redraw.last_reason
                ),
            );
        }
    }
}

/// Whether a game started with Play is running, which pauses the viewport.
///
/// The game has its own window, so the editor drawing the same scene again was
/// a second full render of it on the same GPU, and never idled: the live link
/// mirrors the game's movement into the editor's world, and every mirrored
/// move counted as a change. Paused, the viewport keeps its last image until
/// the game stops. Realtime does not override it (see
/// `sync_viewport_camera_activation`).
pub(crate) fn game_running(world: &World) -> bool {
    world
        .get_resource::<renzora_project_api::PlayModeState>()
        .is_some_and(|p| p.game_launched)
}

/// Whether the viewport is paused: a game is running, or something holds it
/// through [`renzora_viewport_api::ViewportHold`] (the export dialog, while it
/// is open).
pub(crate) fn paused(world: &World) -> bool {
    game_running(world)
        || world
            .get_resource::<renzora_viewport_api::ViewportHold>()
            .is_some_and(|h| h.is_held())
}

/// The first thing found that changed this frame, described for the log.
///
/// Also sets `overlay_changed` when an entity on the overlay layers changed,
/// which only the overlay cameras need to redraw for. That is decided in the
/// same pass over the entities as the scene, so the scan is not paid twice;
/// on a frame that returns before the scan, the scene renders, and the overlay
/// with it.
fn find_change(
    world: &mut World,
    state: &mut DetectState,
    last_run: bevy::ecs::change_detection::Tick,
    this_run: bevy::ecs::change_detection::Tick,
    overlay_changed: &mut bool,
) -> Option<String> {
    let changed = |ticks: Option<bevy::ecs::change_detection::ComponentTicks>| {
        ticks.is_some_and(|t| t.is_changed(last_run, this_run))
    };
    // A span per stage, so the profiler says which part of this scan the time
    // goes to. Without them the scan was first optimised in the wrong place:
    // much of the cost turned out to be a query rebuilt every frame (see
    // `primary`).
    let inputs_span = info_span!("viewport_scan_inputs").entered();

    // Input over a viewport. Read every cursor every frame so a stale backlog
    // never wakes it later. Plain movement is left out: nothing in the scene
    // follows the cursor, and the gizmo handle that lights up under it is
    // drawn by the overlay camera, which `ViewportOverlayChanged` wakes alone.
    let hovered = world
        .get_resource::<Viewports>()
        .is_some_and(|v| v.slots.iter().any(|s| s.hovered && s.docked));
    let scrolled = world
        .get_resource::<Messages<MouseWheel>>()
        .is_some_and(|m| state.wheel.read(m).count() > 0);
    let buttons = world
        .get_resource::<ButtonInput<MouseButton>>()
        .is_some_and(|b| b.get_pressed().next().is_some() || b.get_just_released().next().is_some());
    let keys = world
        .get_resource::<ButtonInput<KeyCode>>()
        .is_some_and(|k| k.get_pressed().next().is_some() || k.get_just_released().next().is_some());
    let mut assets_changed = None;
    if let Some(m) = world.get_resource::<Messages<AssetEvent<Mesh>>>() {
        if state.meshes.read(m).count() > 0 {
            assets_changed = Some("a mesh asset");
        }
    }
    if let Some(m) = world.get_resource::<Messages<AssetEvent<StandardMaterial>>>() {
        if state.standard.read(m).count() > 0 {
            assets_changed = Some("a material asset");
        }
    }
    if let Some(m) = world.get_resource::<Messages<AssetEvent<GraphMaterial>>>() {
        if state.graph.read(m).count() > 0 {
            assets_changed = Some("a graph material asset");
        }
    }
    if let Some(m) = world.get_resource::<Messages<AssetEvent<Image>>>() {
        if state.images.read(m)
            .any(|e| !matches!(e, AssetEvent::Unused { .. } | AssetEvent::Removed { .. }))
        {
            assets_changed = Some("a texture");
        }
    }

    if hovered && (scrolled || buttons || keys) {
        return Some("input over the viewport".into());
    }
    if let Some(what) = assets_changed {
        return Some(what.into());
    }

    // Editor state that changes the picture without touching the scene.
    if changed(world.get_resource_change_ticks::<ViewportSettings>())
        || changed(world.get_resource_change_ticks::<EditorSelection>())
        || changed(world.get_resource_change_ticks::<renzora_scene_api::EffectRouting>())
        || changed(world.get_resource_change_ticks::<ClearColor>())
        || changed(world.get_resource_change_ticks::<GizmoConfigStore>())
    {
        return Some("editor settings or selection".into());
    }

    // Viewport panels resizing or docking. `Viewports` itself is written every
    // frame (hover, screen position), so hash only what the render depends on.
    let slots = world.get_resource::<Viewports>().map_or(0, |v| {
        v.slots.iter().fold(0u64, |h, s| {
            mix(mix(h, ((s.current_size.x as u64) << 32) | s.current_size.y as u64), s.docked as u64)
        })
    });
    if slots != state.slots {
        state.slots = slots;
        return Some("a viewport resized or docked".into());
    }

    drop(inputs_span);
    let cameras_span = info_span!("viewport_scan_cameras").entered();

    // The viewport cameras: only what moves the picture.
    let watched: Vec<ComponentId> = camera_components()
        .iter()
        .filter_map(|t| world.components().get_id(*t))
        .collect();
    let cameras = state
        .cameras
        .get_or_insert_with(|| world.query_filtered::<EntityRef, CameraFilter>());
    for camera in cameras.iter(world) {
        let active = camera.get::<Camera>().is_some_and(|c| c.is_active)
            || camera.contains::<ViewportRedrawIdle>();
        if active && watched.iter().any(|id| changed(camera.get_change_ticks_by_id(*id))) {
            return Some("the viewport camera moved".into());
        }
    }

    drop(cameras_span);
    let scene_span = info_span!("viewport_scan_scene").entered();

    // The scene. Everything not on the ignore list counts.
    let ignored: Vec<ComponentId> = ignored_components()
        .iter()
        .filter_map(|t| world.components().get_id(*t))
        .collect();
    // What the primary viewport camera can see, so offscreen rigs (material
    // preview, thumbnails) on their own render layers don't keep it awake.
    // The query is kept between frames: building one matches it against
    // every archetype in the world, the editor UI's included. Built here
    // every frame, it was about 0.09 ms of this exclusive system's time.
    let view_layers = state
        .primary
        .get_or_insert_with(|| world.query_filtered::<Option<&RenderLayers>, PrimaryFilter>())
        .iter(world)
        .next()
        .flatten()
        .cloned()
        .unwrap_or_default();
    // Game UI drawn as 2D is drawn into the viewport's picture by a camera of
    // its own, on layers of its own: a button changing colour under the cursor
    // is a change to the picture.
    let view_layers = {
        use renzora_viewport_api::{GAME_UI_DRAW_LAYER_BASE, GAME_UI_DRAW_LAYER_COUNT};
        (GAME_UI_DRAW_LAYER_BASE..GAME_UI_DRAW_LAYER_BASE + GAME_UI_DRAW_LAYER_COUNT)
            .fold(view_layers, |l, i| l.with(i))
    };
    // What the overlay cameras draw: the shared overlay layer and every slot's
    // private gizmo layer (see `VIEWPORT_3D_GIZMO_LAYER_BASE`).
    let overlay_layers = {
        use renzora_viewport_api::{VIEWPORT_3D_GIZMO_LAYER_BASE, VIEWPORT_COUNT};
        (0..VIEWPORT_COUNT).fold(RenderLayers::layer(1), |l, i| {
            l.with(VIEWPORT_3D_GIZMO_LAYER_BASE + i)
        })
    };
    let scene = state
        .scene
        .get_or_insert_with(|| world.query_filtered::<EntityRef, SceneFilter>());
    scene.update_archetypes(world);
    drop(scene_span);
    let _entities_span = info_span!("viewport_scan_entities").entered();
    let mut signature = 0u64;
    let mut overlay_signature = 0u64;
    // Up to `MAX_NAMED` changes, so the report lists every per-frame writer at
    // once rather than one a session: fixing the first only revealed the next.
    const MAX_NAMED: usize = 5;
    let mut found: Vec<String> = Vec::new();
    let layers_id = world.components().get_id(TypeId::of::<RenderLayers>());
    // Where an entity with no `RenderLayers` draws, decided once rather than
    // per entity (see the quiet-archetype pass below).
    let default_in_view = RenderLayers::default().intersects(&view_layers);
    let default_in_overlay = !default_in_view && RenderLayers::default().intersects(&overlay_layers);
    // Archetype by archetype, reading each component's change ticks straight
    // out of its table column rather than looking every component of every
    // entity up by id, which cost a storage lookup per component per entity.
    // A scan that sees any change on any component reads every tick, but
    // which components to read is cached per archetype (see `ArchetypeScan`).
    let mut columns: Vec<(ComponentId, &[std::cell::UnsafeCell<bevy::ecs::change_detection::Tick>])> = Vec::new();
    for archetype_id in scene.matched_archetypes() {
        let archetype = &world.archetypes()[archetype_id];
        // Archetypes are never deleted, so every kind of entity a closed scene
        // held is still matched here, empty. Nothing in one can change.
        if archetype.is_empty() {
            continue;
        }
        let table = &world.storages().tables[archetype.table_id()];
        let index = archetype_id.index();
        if state.archetypes.len() <= index {
            state.archetypes.resize_with(index + 1, || None);
        }
        let scan = state.archetypes[index]
            .get_or_insert_with(|| ArchetypeScan::new(archetype, table, &ignored, layers_id));
        columns.clear();
        columns.extend(
            scan.columns
                .iter()
                .filter_map(|&id| Some((id, table.get_changed_ticks_slice_for(id)?))),
        );
        // Sparse-set components are rare and keep the per-entity lookup.
        let sparse = &scan.sparse;
        let has_layers = scan.has_layers;
        // The quiet-archetype pass, which is nearly every archetype on an idle
        // frame. Without `RenderLayers` every entity here draws in the same
        // place, so the per-entity layer lookup is not needed, and "did
        // anything here change" is answered one column at a time: a tight
        // walk down one contiguous tick array instead of hopping across every
        // column for each entity in turn. Only an archetype where something
        // did change falls through to the per-entity loop, which names what
        // changed for the report. Sparse-set components keep that loop too,
        // their ticks not being in the table.
        if !has_layers && sparse.is_empty() {
            if !default_in_view && !default_in_overlay {
                continue;
            }
            // The table holds only this archetype's entities, so its whole
            // tick array can be read in order. Otherwise another archetype
            // (one differing only in sparse-set components) shares the table,
            // and only this archetype's rows are read.
            let whole_table = archetype.len() == table.entity_count();
            let newer = |tick: &std::cell::UnsafeCell<bevy::ecs::change_detection::Tick>| {
                // SAFETY: as in the per-entity loop below, an exclusive
                // system holds `&mut World`, so nothing writes these ticks.
                unsafe { *tick.get() }.is_newer_than(last_run, this_run)
            };
            let any_changed = columns.iter().any(|(_, ticks)| {
                if whole_table {
                    ticks.iter().any(newer)
                } else {
                    archetype
                        .entities()
                        .iter()
                        .any(|e| newer(&ticks[e.table_row().index()]))
                }
            });
            if !any_changed {
                for archetype_entity in archetype.entities() {
                    let bits = mix(archetype_entity.id().to_bits(), archetype_id.index() as u64);
                    if default_in_view {
                        signature = signature.wrapping_add(bits);
                    } else {
                        overlay_signature = overlay_signature.wrapping_add(bits);
                    }
                }
                continue;
            }
        }
        for archetype_entity in archetype.entities() {
            let entity = archetype_entity.id();
            let row = archetype_entity.table_row().index();
            // The first component changed since the last run, if any.
            let hit = || -> Option<ComponentId> {
                columns
                    .iter()
                    .find(|(_, ticks)| {
                        // SAFETY: this is an exclusive system holding `&mut
                        // World`, so no system is writing these ticks, and
                        // `row` is this entity's row in the archetype's table.
                        let tick = unsafe { *ticks[row].get() };
                        tick.is_newer_than(last_run, this_run)
                    })
                    .map(|(id, _)| *id)
                    .or_else(|| {
                        let entity_ref = world.entity(entity);
                        sparse
                            .iter()
                            .copied()
                            .find(|id| changed(entity_ref.get_change_ticks_by_id(*id)))
                    })
            };
            let layers = if has_layers {
                world.get::<RenderLayers>(entity).cloned().unwrap_or_default()
            } else {
                RenderLayers::default()
            };
            if !layers.intersects(&view_layers) {
                // Not in the scene picture. On an overlay layer it decides the
                // overlay's redraw instead: a gizmo handle's material swapping
                // as the cursor reaches it is a change here, and only the
                // overlay has to show it.
                if layers.intersects(&overlay_layers) {
                    overlay_signature =
                        overlay_signature.wrapping_add(mix(entity.to_bits(), archetype_id.index() as u64));
                    if !*overlay_changed && hit().is_some() {
                        *overlay_changed = true;
                    }
                }
                continue;
            }
            signature = signature.wrapping_add(mix(entity.to_bits(), archetype_id.index() as u64));
            if found.len() >= MAX_NAMED {
                continue;
            }
            if let Some(id) = hit() {
                let name = world
                    .get::<Name>(entity)
                    .map_or_else(|| format!("{entity}"), |n| n.to_string());
                // Which component, so the report names the system to look at.
                let component = world
                    .components()
                    .get_info(id)
                    .map_or_else(|| "a component".to_string(), |c| c.name().to_string());
                found.push(format!("{component} on '{name}'"));
            }
        }
    }
    if overlay_signature != state.overlay_signature {
        state.overlay_signature = overlay_signature;
        *overlay_changed = true;
    }
    let found = (!found.is_empty()).then(|| found.join(", "));
    if signature != state.signature {
        state.signature = signature;
        return Some(found.unwrap_or_else(|| "an entity was added, removed or changed shape".into()));
    }
    found
}

/// Cheap 64-bit mix for the signatures. Only compared with itself, never stored.
fn mix(h: u64, v: u64) -> u64 {
    (h ^ v.wrapping_mul(0x9E37_79B9_7F4A_7C15)).rotate_left(27).wrapping_mul(0x94D0_49BB_1331_11EB)
}

#[cfg(test)]
mod tests {
    use super::*;
    use renzora_project_api::PlayModeState;

    fn app() -> App {
        let mut app = App::new();
        app.init_resource::<ViewportRedraw>()
            .init_resource::<PlayModeState>()
            .add_systems(Update, detect_viewport_changes);
        app
    }

    fn set_game(app: &mut App, running: bool) {
        app.world_mut().resource_mut::<PlayModeState>().game_launched = running;
    }

    /// A running game pauses the viewport however much the scene changes (the
    /// live link mirrors the game's movement into it), and stopping it renders
    /// again straight away.
    #[test]
    fn a_running_game_pauses_the_viewport_until_it_stops() {
        let mut app = app();
        set_game(&mut app, true);
        let mover = app.world_mut().spawn((Transform::default(), GlobalTransform::default())).id();
        for i in 0..5 {
            app.world_mut().get_mut::<Transform>(mover).unwrap().translation.x = i as f32;
            app.update();
            let redraw = app.world().resource::<ViewportRedraw>();
            assert!(!redraw.should_render() && !redraw.should_render_overlay(), "rendered while a game ran");
        }

        set_game(&mut app, false);
        app.update();
        assert!(app.world().resource::<ViewportRedraw>().should_render(), "did not wake when the game stopped");
    }

    /// A still scene stops rendering, and a change to one entity wakes it, in
    /// both a table of its own (read as one tick array) and a table shared
    /// with an archetype that differs only in a sparse-set component (read
    /// row by row).
    #[test]
    fn a_still_scene_idles_and_a_change_wakes_it() {
        #[derive(Component)]
        #[component(storage = "SparseSet")]
        struct Marker;

        let mut app = app();
        let alone = app.world_mut().spawn((Transform::default(), GlobalTransform::default())).id();
        let shared = app
            .world_mut()
            .spawn((Transform::default(), GlobalTransform::default(), Name::new("shared")))
            .id();
        app.world_mut()
            .spawn((Transform::default(), GlobalTransform::default(), Name::new("other"), Marker));

        for mover in [alone, shared] {
            for _ in 0..SETTLE_FRAMES + 2 {
                app.update();
            }
            assert!(!app.world().resource::<ViewportRedraw>().should_render(), "a still scene kept rendering");

            app.world_mut().get_mut::<Transform>(mover).unwrap().translation.x += 1.0;
            app.update();
            assert!(app.world().resource::<ViewportRedraw>().should_render(), "a moved entity did not wake the viewport");
        }
    }

    /// In Realtime the scene renders every frame, but the overlay settles like
    /// it does without Realtime, and a change in the scene wakes it again.
    #[test]
    fn realtime_overlay_redraws_only_after_a_change() {
        let mut app = app();
        app.insert_resource(ViewportSettings {
            realtime: true,
            ..default()
        });
        let mover = app.world_mut().spawn((Transform::default(), GlobalTransform::default())).id();
        for _ in 0..SETTLE_FRAMES + OVERLAY_SETTLE_FRAMES + 2 {
            app.update();
        }
        let redraw = app.world().resource::<ViewportRedraw>();
        assert!(redraw.should_render(), "Realtime stopped rendering the scene");
        assert!(!redraw.should_render_overlay(), "the overlay kept rendering with nothing changing");

        app.world_mut().get_mut::<Transform>(mover).unwrap().translation.x = 1.0;
        app.update();
        assert!(
            app.world().resource::<ViewportRedraw>().should_render_overlay(),
            "a moved entity did not redraw the overlay"
        );
    }
}
