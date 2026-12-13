//! Renzora Camera — orbit camera controller for the editor viewport.
//!
//! Navigation:
//! - Right-click + drag: look around (yaw/pitch)
//! - Right-click + WASD: fly movement
//! - Middle-click drag: orbit around focus point
//! - Alt + left-click drag: orbit around focus point
//! - Scroll wheel: dolly zoom (move along view direction)
//! - Shift: move faster (2x)
//! - Ctrl: move slower (0.25x)
//!
//! The orbit pivot shows as a ring while it is in use (`pivot_marker`).

mod pivot_marker;

use bevy::camera::primitives::Aabb;
use bevy::input::mouse::{MouseMotion, MouseWheel};
use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};
use renzora_shell_api::keybindings::{EditorAction, KeyBindings};
use renzora_viewport_api::{
    CameraOrbitSnapshot, NavOverlayState, ProjectionMode as VpProjectionMode,
    ViewportSettings, ViewportState, ViewportView,
};
use renzora_project_api::InputFocusState;
use renzora_scene_api::{EditorCamera, ViewportCamera};
use renzora_project_api::PlayModeCamera;
use renzora_editor_framework::EditorSelection;

/// Orbit camera state for the editor viewport.
///
/// A resource only. A scene saves it as [`renzora_scene_api::SceneCameraOrbit`]
/// on the scene camera (see [`OrbitCameraState::to_saved`]): reflected as a
/// component, as it once was, anything copying entities by reflection inserted
/// it onto a second entity, which Bevy refuses for a resource.
#[derive(Clone, Resource, Reflect, serde::Serialize, serde::Deserialize)]
#[reflect(Resource)]
pub struct OrbitCameraState {
    /// The point the camera orbits around.
    pub focus: Vec3,
    /// Distance from the focus point.
    pub distance: f32,
    /// Horizontal rotation angle (radians).
    pub yaw: f32,
    /// Vertical rotation angle (radians).
    pub pitch: f32,
    /// Camera projection mode.
    pub projection_mode: ProjectionMode,
}

impl Default for OrbitCameraState {
    fn default() -> Self {
        Self {
            focus: Vec3::ZERO,
            distance: 4.5,
            yaw: 0.3,
            pitch: 0.4,
            projection_mode: ProjectionMode::Perspective,
        }
    }
}

/// How far above the object's horizon F puts the camera, in radians (~10°).
///
/// Shallower than the default orbit pitch on purpose. Not level, though: dead
/// side-on reads as flat and hides every top face.
const FRAME_PITCH: f32 = 0.18;

/// Slack around the fitted distance, so the framed object does not touch the
/// edge of the viewport.
const FRAME_MARGIN: f32 = 1.2;

/// Closest F will place the camera, for an object with no size worth speaking of
/// (a bounds-less light, or a mesh scaled to nothing). Without it, a zero radius
/// puts the camera inside the object and the view goes blank.
const MIN_FRAME_DISTANCE: f32 = 0.35;

impl OrbitCameraState {
    /// This orbit as a scene saves it.
    pub fn to_saved(&self) -> renzora_scene_api::SceneCameraOrbit {
        renzora_scene_api::SceneCameraOrbit {
            focus: self.focus,
            distance: self.distance,
            yaw: self.yaw,
            pitch: self.pitch,
            orthographic: self.projection_mode == ProjectionMode::Orthographic,
        }
    }

    /// The orbit a scene saved.
    pub fn from_saved(saved: &renzora_scene_api::SceneCameraOrbit) -> Self {
        Self {
            focus: saved.focus,
            distance: saved.distance,
            yaw: saved.yaw,
            pitch: saved.pitch,
            projection_mode: if saved.orthographic { ProjectionMode::Orthographic } else { ProjectionMode::Perspective },
        }
    }

    /// Calculate camera position from orbit parameters.
    pub fn calculate_position(&self) -> Vec3 {
        self.focus
            + Vec3::new(
                self.distance * self.pitch.cos() * self.yaw.sin(),
                self.distance * self.pitch.sin(),
                self.distance * self.pitch.cos() * self.yaw.cos(),
            )
    }

    /// Calculate camera transform from orbit parameters.
    pub fn calculate_transform(&self) -> Transform {
        Transform::from_translation(self.calculate_position()).looking_at(self.focus, Vec3::Y)
    }

    /// Focus on a specific point.
    pub fn focus_on(&mut self, point: Vec3) {
        self.focus = point;
    }

    /// Frame a bounding sphere: centre on it, fit it, and look at it near
    /// side-on.
    ///
    /// [`focus_on`](Self::focus_on) only re-aims the orbit, which is why F used
    /// to leave a small object across the scene as the same speck it already
    /// was, seen from the same angle. Distance comes from the object's own size
    /// so framing is scale-independent, and the pitch drops to near its horizon
    /// because F is for looking *at* something: from above, an object's height
    /// foreshortens into nothing and its silhouette (the thing you are usually
    /// checking) is unreadable.
    pub fn frame_on(&mut self, center: Vec3, radius: f32, vertical_fov: f32) {
        self.focus = center;
        // Fit to the frustum's height. `tan` rather than `sin`, which would be
        // the exact fit for a sphere: the sphere already over-estimates the
        // object inside it, so an exact sphere fit frames the object itself with
        // visible slack on every side. `FRAME_MARGIN` then buys back a border.
        let half_fov = (vertical_fov * 0.5).clamp(0.05, 1.5);
        self.distance = (radius / half_fov.tan() * FRAME_MARGIN).max(MIN_FRAME_DISTANCE);
        self.pitch = FRAME_PITCH;
    }

    /// Zoom by delta (positive = closer).
    pub fn zoom(&mut self, delta: f32) {
        self.distance = (self.distance - delta).max(0.1);
    }

    /// Orbit by delta angles.
    pub fn orbit(&mut self, delta_yaw: f32, delta_pitch: f32) {
        self.yaw += delta_yaw;
        self.pitch = (self.pitch + delta_pitch).clamp(-1.5, 1.5);
    }

    /// Aim the orbit camera so it sits at `translation` looking along
    /// `rotation`'s forward (−Z), preserving the current orbit `distance`.
    ///
    /// Used by "go to camera preset" to drive the editor view to a saved angle.
    /// Roll is dropped — the orbit camera is always Y-up (matching
    /// [`Self::calculate_transform`], which `looking_at`s the focus). The focus
    /// is placed `distance` units ahead so subsequent orbit/zoom feel natural.
    pub fn set_from_view(&mut self, translation: Vec3, rotation: Quat) {
        let forward = (rotation * Vec3::NEG_Z).normalize_or_zero();
        if forward == Vec3::ZERO {
            return;
        }
        // position = focus + distance * u, with the camera looking toward focus,
        // so the focus→camera unit vector u = −forward.
        let u = -forward;
        self.pitch = u.y.clamp(-1.0, 1.0).asin().clamp(-1.5, 1.5);
        self.yaw = u.x.atan2(u.z);
        self.focus = translation - u * self.distance;
    }
}

/// Camera projection mode.
#[derive(
    Clone, Copy, PartialEq, Eq, Debug, Default, Reflect, serde::Serialize, serde::Deserialize,
)]
pub enum ProjectionMode {
    #[default]
    Perspective,
    Orthographic,
}

impl ProjectionMode {
    pub fn toggle(&self) -> Self {
        match self {
            Self::Perspective => Self::Orthographic,
            Self::Orthographic => Self::Perspective,
        }
    }
}

/// Camera controller settings.
#[derive(Resource)]
pub struct CameraSettings {
    pub move_speed: f32,
    pub look_sensitivity: f32,
    pub orbit_sensitivity: f32,
    pub pan_sensitivity: f32,
    pub zoom_sensitivity: f32,
    pub invert_y: bool,
    /// Scale scroll zoom by distance from focus. Flying is never scaled: it
    /// moves at exactly `move_speed`.
    pub distance_relative_speed: bool,
}

impl Default for CameraSettings {
    fn default() -> Self {
        Self {
            move_speed: 10.0,
            look_sensitivity: 0.3,
            orbit_sensitivity: 0.5,
            pan_sensitivity: 1.0,
            zoom_sensitivity: 1.0,
            invert_y: false,
            distance_relative_speed: true,
        }
    }
}

/// Tracks whether the camera is actively being dragged.
#[derive(Resource, Default)]
struct CameraDragState {
    dragging: bool,
    /// Where the pointer was when the drag began, and where it is held. winit
    /// cannot lock the cursor on Windows, only confine it, so the hidden
    /// pointer would travel while the camera turns (the camera reads raw
    /// mouse motion, which a held pointer does not stop). A single warp back
    /// on release did not stick: pointer-moved events from the drag still
    /// queued were applied the next frame and put the pointer back where the
    /// drag had left it. So it is held here every frame of the drag, and for
    /// [`RELEASE_HOLD_FRAMES`] after.
    anchor: Option<Vec2>,
    /// Frames left to keep holding the pointer after the drag ended.
    release_hold: u8,
    /// Whether this drag has seen any raw `MouseMotion`. A pointer that
    /// reports absolute positions (a virtual machine's mouse, a pen tablet,
    /// most remote desktops) gets no relative motion from the compositor, so
    /// on Wayland not one `MouseMotion` arrives and the camera did nothing at
    /// all. Until raw motion shows up, the drag reads the cursor position
    /// instead, and does not warp the pointer, since the deltas then come from
    /// the pointer moving (and Wayland refuses the warp anyway).
    raw_seen: bool,
    /// The cursor position the cursor-position fallback last measured from.
    last_cursor: Option<Vec2>,
}

/// Frames the pointer is still held at its anchor after a drag ends, long
/// enough for the drag's last queued pointer-moved events to be applied and
/// overridden.
const RELEASE_HOLD_FRAMES: u8 = 3;

/// The cursor grab mode a look-drag requests, chosen per platform because
/// winit's two modes are complementary, not interchangeable: `Confined` is
/// implemented on Windows, X11 and Wayland and returns `NotSupported` on macOS,
/// while `Locked` is implemented on macOS, Windows and Wayland and returns
/// `NotSupported` on X11. Requesting the mode a platform does not support fails
/// silently, leaving the pointer ungrabbed: on Windows that showed the
/// crosshair during an orbit (why this code reached for `Confined`), and on
/// macOS it left the manual anchor-warp below dragging the visible pointer back
/// to the press point every frame.
///
/// `Locked` also holds the pointer in place at the OS level, so under it the
/// warp is skipped entirely (see the drag loop): warping on top of a real lock
/// is redundant, and on macOS `CGWarpMouseCursorPosition` suppresses motion
/// deltas for ~0.25s afterward, which would stutter the orbit.
///
/// Wayland implements both modes and, like Windows and X11, takes `Confined`:
/// the absolute-pointer fallback below needs a pointer that moves, which
/// `Locked` freezes. The recentre warp that `Confined` normally wants is
/// skipped there; see [`drag_warps_cursor`].
#[cfg(target_os = "macos")]
const DRAG_GRAB_MODE: CursorGrabMode = CursorGrabMode::Locked;
#[cfg(not(target_os = "macos"))]
const DRAG_GRAB_MODE: CursorGrabMode = CursorGrabMode::Confined;

/// Whether this is a Wayland session.
///
/// The Cargo target only says `linux`, but winit's X11 and Wayland backends
/// disagree about the cursor: Wayland refuses `set_cursor_position` unless the
/// grab is `Locked`, and a pointer that reports absolute positions delivers no
/// relative motion there, which is why the fallback below exists. Ask the
/// session, not the target.
fn is_wayland() -> bool {
    #[cfg(target_os = "linux")]
    {
        static WAYLAND: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *WAYLAND.get_or_init(|| {
            // The test winit itself makes: either variable marks a Wayland
            // session, Wayland is preferred over X11 when both are present, and
            // an empty value counts as unset.
            let set = |name: &str| std::env::var_os(name).is_some_and(|v| !v.is_empty());
            set("WAYLAND_DISPLAY") || set("WAYLAND_SOCKET")
        })
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// Whether a drag may fall back to measuring the cursor's own movement when no
/// raw `MouseMotion` arrives (see `CameraDragState::raw_seen`). Only a Wayland
/// session needs it: there a pointer reporting absolute positions produces no
/// relative motion at all. Windows, macOS and X11 deliver raw motion for every
/// real movement, so there a drag with none is one where the hand held still,
/// and the fallback then read whatever else moved the window's cursor as the
/// mouse moving. A plain right-click on Windows ran entirely on the fallback,
/// and the MCP plugin holding the window's cursor at its own pointer (until the
/// person's mouse moves) turned the camera dozens of degrees on a click.
fn cursor_fallback_allowed() -> bool {
    is_wayland()
}

/// Whether this frame's drag should recentre the pointer with
/// `Window::set_cursor_position`.
///
/// Split out of the drag loop so the Wayland rule is testable. Wayland only
/// allows `set_cursor_position` while the grab is `Locked`, and this drag runs
/// `Confined` there on purpose (see [`DRAG_GRAB_MODE`]). Calling it anyway
/// failed with "cursor position can be set only for locked cursor" on every
/// frame of every drag, plus the three-frame release tail, and Bevy logged each
/// failure as an error. There is nothing to recentre: the compositor confines
/// the pointer to the window for us, and the release tail exists only to
/// unfreeze the hardware mouse after macOS's `Locked` grab, not Wayland's.
///
/// The caller only asks while dragging or in the release tail, so `!dragging`
/// here always means that tail.
fn drag_warps_cursor(
    wayland: bool,
    dragging: bool,
    raw_seen: bool,
    grab_mode: CursorGrabMode,
) -> bool {
    if wayland {
        return false;
    }
    let warps = raw_seen || grab_mode == CursorGrabMode::Locked;
    if dragging {
        warps && grab_mode == CursorGrabMode::Confined
    } else {
        warps
    }
}

/// Smoothed WASD velocity for the editor camera. Each frame the controller
/// computes a target velocity from held keys and lerps the current velocity
/// toward it, so motion eases in when keys are pressed and eases out for a
/// few frames after they're released. Stored separately from `OrbitCameraState`
/// because it's transient per-session state, not something to persist in
/// scene RON.
#[derive(Resource, Default)]
struct CameraVelocityState {
    velocity: Vec3,
}

/// When `true`, zoom and pan preserve `orbit.focus` (the pivot) so orbit
/// rotations stay centered on whatever was focused. Zoom becomes a dolly
/// (changes `distance`), pan is suppressed. Engaged automatically by Focus
/// Selected (F), Frame All (A), and Camera to Cursor (End); toggle with L.
#[derive(Resource, Default)]
pub struct PivotLock(pub bool);

/// Whether a keyboard shortcut can fire this frame: a key went down, or an
/// action was dispatched programmatically (the command palette, a menu).
/// [`KeyBindings::just_pressed`] is true only in those two cases, so a shortcut
/// handler behind this does nothing on any frame it is skipped.
fn shortcut_may_fire(keyboard: Res<ButtonInput<KeyCode>>, keybindings: Res<KeyBindings>) -> bool {
    keyboard.get_just_pressed().next().is_some()
        || keybindings.dispatched.lock().is_ok_and(|set| !set.is_empty())
}

/// True when the selection was written since this condition last ran.
///
/// Selection writes go through `&self` and reach the resource's change tick
/// only in the next `PreUpdate`, so `resource_changed` would see a pick made
/// earlier in this `Update` a frame late. The version counter is bumped by the
/// write itself.
fn selection_version_changed() -> impl FnMut(Option<Res<EditorSelection>>, Local<Option<u64>>) -> bool + Clone {
    |selection: Option<Res<EditorSelection>>, mut last: Local<Option<u64>>| {
        let version = selection.map(|s| s.version());
        let changed = *last != version;
        *last = version;
        changed
    }
}

/// The orbit mirror's trigger: the slots (focus moved, a slot was edited) or
/// the singleton orbit (input, a scene load) changed.
fn orbit_or_slots_changed(
    orbit: Res<OrbitCameraState>,
    viewports: Res<renzora_viewport_api::Viewports>,
) -> bool {
    orbit.is_changed() || viewports.is_changed()
}

/// A viewport's view-angle dropdown left a snap to consume.
fn slot_view_angle_pending(viewports: Res<renzora_viewport_api::Viewports>) -> bool {
    viewports.slots.iter().any(|s| s.pending_view_angle.is_some())
}

/// The nav overlay buttons left a pan, zoom or orbit delta to apply.
fn nav_overlay_has_delta(nav: Option<Res<NavOverlayState>>) -> bool {
    use std::sync::atomic::Ordering::Relaxed;
    nav.is_some_and(|n| {
        n.pan_delta_x.load(Relaxed) != 0
            || n.pan_delta_y.load(Relaxed) != 0
            || n.zoom_delta_y.load(Relaxed) != 0
            || n.orbit_delta_x.load(Relaxed) != 0
            || n.orbit_delta_y.load(Relaxed) != 0
    })
}

/// Everything [`apply_secondary_viewport_cameras`] derives a camera's pose
/// from: the slots, the shared projection settings and fov, play mode, and the
/// cameras themselves (a new one, or one something else moved, such as play
/// driving it). Its own writes are `set_if_neq`, so after a change it runs at
/// most one extra frame and finds nothing to do.
#[allow(clippy::type_complexity)]
fn secondary_cameras_may_be_stale(
    viewports: Res<renzora_viewport_api::Viewports>,
    fov: Res<EditorViewportFov>,
    vp_settings: Option<Res<ViewportSettings>>,
    play_mode: Option<Res<renzora_project_api::PlayModeState>>,
    cameras: Query<
        (),
        (
            With<ViewportCamera>,
            Without<PlayModeCamera>,
            Or<(Added<ViewportCamera>, Changed<Transform>, Changed<Projection>)>,
        ),
    >,
) -> bool {
    viewports.is_changed()
        || fov.is_changed()
        || vp_settings.is_some_and(|s| s.is_changed())
        || play_mode.is_some_and(|p| p.is_changed())
        || !cameras.is_empty()
}

#[derive(Default)]
pub struct CameraPlugin;

impl Plugin for CameraPlugin {
    fn build(&self, app: &mut App) {
        info!("[editor] CameraPlugin");
        app.register_type::<OrbitCameraState>()
            .init_resource::<OrbitCameraState>()
            .init_resource::<CameraSettings>()
            .init_resource::<CameraDragState>()
            .init_resource::<CameraVelocityState>()
            .init_resource::<PivotLock>()
            .init_resource::<OrbitMirror>()
            .init_resource::<EditorViewportFov>();
        pivot_marker::install(app);
        // The change-based conditions in the chain below each lead with this
        // state test, in the same condition. The chain's own gate does not stop
        // a system's conditions from being evaluated, so on their own they would
        // also run on the splash and loading screens and use up what changed
        // there (the orbit a loaded scene sets, the settings read at startup),
        // and the editor would open with the camera never moved to it.
        let in_editor = || in_state(renzora_editor_framework::SplashState::Editor);
        app.add_systems(
                Update,
                toggle_pivot_lock
                    .run_if(in_state(renzora_editor_framework::SplashState::Editor))
                    .run_if(shortcut_may_fire),
            )
            .add_systems(PostStartup, apply_initial_orbit)
            // Relocate the EditorCamera marker to the focused viewport before
            // the Update controller/gizmo systems read it (PreUpdate flushes
            // its structural changes before Update).
            .add_systems(
                PreUpdate,
                (relocate_editor_camera_marker, relocate_editor_2d_marker)
                    .run_if(in_state(renzora_editor_framework::SplashState::Editor)),
            )
            .add_systems(
                Update,
                (
                    // Resolve the editor viewport FOV from the active scene
                    // camera before the projection writers consume it.
                    resolve_editor_viewport_fov,
                    // In "change camera to selected" mode, snap the editor view
                    // to a scene camera the frame it's selected.
                    goto_selected_camera.run_if(in_editor().and_then(
                        selection_version_changed().or_eager(resource_exists_and_changed::<ViewportSettings>),
                    )),
                    // Load the focused slot's angle into the singleton orbit…
                    // With neither the slots nor the orbit changed since the last
                    // mirror-out, the orbit already equals the focused slot and
                    // the mirror, so there is nothing to load or adopt.
                    mirror_focused_orbit_in.run_if(in_editor().and_then(orbit_or_slots_changed)),
                    // …then honor any per-viewport view-angle snap (each viewport's
                    // own dropdown), routing the focused slot through the live orbit
                    // and the others straight to their stored angle.
                    apply_per_slot_view_angle.run_if(slot_view_angle_pending),
                    // Copies the header's settings into the orbit and camera
                    // settings, so it only has work when one of the three moved.
                    sync_viewport_settings.run_if(in_editor().and_then(
                        resource_changed::<ViewportSettings>
                            .or_eager(resource_changed::<OrbitCameraState>)
                            .or_eager(resource_changed::<CameraSettings>),
                    )),
                    (handle_view_angle_keys, focus_selected, frame_all).run_if(shortcut_may_fire),
                    handle_camera_view_request
                        .run_if(resource_exists::<renzora_project_api::CameraViewRequest>),
                    camera_to_cursor.run_if(shortcut_may_fire),
                    camera_controller,
                    apply_nav_overlay.run_if(nav_overlay_has_delta),
                    // It already returned early unless one of these two moved.
                    update_camera_projection.run_if(in_editor().and_then(
                        resource_changed::<OrbitCameraState>.or_eager(resource_changed::<EditorViewportFov>),
                    )),
                    (sync_orbit_snapshot, apply_orbit_on_change)
                        .chain()
                        .run_if(in_editor().and_then(resource_changed::<OrbitCameraState>)),
                    // After every writer of the orbit, so whatever moved the
                    // pivot this frame shows it this frame.
                    pivot_marker::track_pivot.run_if(in_editor().and_then(pivot_marker::pivot_may_have_moved)),
                    pivot_marker::draw_pivot.run_if(pivot_marker::marker_showing),
                    // …persist the edited angle back to the focused slot, then
                    // drive the other views from their own stored angles.
                    mirror_focused_orbit_out.run_if(in_editor().and_then(orbit_or_slots_changed)),
                    apply_secondary_viewport_cameras
                        .run_if(in_editor().and_then(secondary_cameras_may_be_stale)),
                    // Last: in play mode, point the focused editor camera at the
                    // game camera so the viewport shows the running game.
                    // Outside play it only restores the saved 2D pose, which
                    // happens on the frame play stops, a change to the state.
                    drive_editor_camera_in_play.run_if(in_editor().and_then(
                        |pm: Option<Res<renzora_project_api::PlayModeState>>| {
                            pm.is_some_and(|pm| pm.is_changed() || pm.is_in_play_mode())
                        },
                    )),
                )
                    .chain()
                    .run_if(in_editor()),
            );
    }
}

/// In play mode, drive the focused **editor** camera to the active game camera's
/// pose + projection.
///
/// Edit and play share one camera: the viewport already renders the editor
/// camera, so moving that camera onto the game camera's view makes the viewport
/// show the running game — with the editor's exact, proven render pipeline (live
/// atmosphere, IBL, post-process, deferred). There's no second camera, no render-
/// target swap, and no per-toggle component churn, so none of the bind-group /
/// pipelined-render crashes can happen. On Stop, the regular camera systems resume
/// and restore the editor pose from the (untouched) orbit state — it snaps back to
/// where you were editing.
#[allow(clippy::type_complexity)]
fn drive_editor_camera_in_play(
    play_mode: Option<Res<renzora_project_api::PlayModeState>>,
    scene_cameras: Query<
        (&GlobalTransform, &Projection),
        (
            With<renzora_scene_api::SceneCamera>,
            Without<EditorCamera>,
            Without<renzora_scene_api::EditorCamera2d>,
        ),
    >,
    cameras_2d_kind: Query<(), With<bevy::camera::Camera2d>>,
    project: Option<Res<renzora_project_api::CurrentProject>>,
    mut editor_cam: Query<
        (&mut Transform, &mut Projection),
        (With<EditorCamera>, Without<renzora_scene_api::EditorCamera2d>),
    >,
    mut editor_cam_2d: Query<
        (&Camera, &mut Transform, &mut Projection),
        (With<renzora_scene_api::EditorCamera2d>, Without<EditorCamera>),
    >,
    mut saved_2d_pose: Local<Option<(Transform, Projection)>>,
) {
    let playing = play_mode.as_ref().is_some_and(|pm| pm.is_in_play_mode());
    let game_cam = play_mode.as_ref().and_then(|pm| pm.active_game_camera);
    let game_is_2d = game_cam.is_some_and(|e| cameras_2d_kind.get(e).is_ok());

    // The 2D editor camera's pan/zoom state lives IN its transform/projection
    // (delta-based controller, no authoritative orbit resource like the 3D
    // camera has) — so driving it during play must snapshot the editor pose
    // and put it back on Stop, or play would trash where the user was editing.
    if !(playing && game_is_2d) {
        if let Some((t, p)) = saved_2d_pose.take() {
            if let Ok((_, mut tr, mut pr)) = editor_cam_2d.single_mut() {
                *tr = t;
                *pr = p;
            }
        }
    }
    if !playing {
        return;
    }
    let Some(game_cam) = game_cam else {
        return;
    };
    let Ok((gt, src_proj)) = scene_cameras.get(game_cam) else {
        return;
    };

    if game_is_2d {
        // 2D game camera: drive the editor 2D camera (Camera2d) — NOT the 3D
        // editor camera. Transplanting an orthographic projection onto the
        // Camera3d fed the sprites through the wrong pipeline and the panel
        // kept showing the editor's own pan/zoom, so sprites never lined up
        // with the camera-boundary rect during play.
        let Ok((cam, mut tr, mut pr)) = editor_cam_2d.single_mut() else {
            return;
        };
        if saved_2d_pose.is_none() {
            *saved_2d_pose = Some((*tr, pr.clone()));
        }

        // The runtime renders the game camera into a project-resolution
        // (W×H) target, so its visible world rect is W×H×ortho-scale from
        // its top-left translation (viewport_origin is (0,1) by our Godot
        // convention). The panel image has a different size/aspect, so fit
        // that rect: scale to CONTAIN it (extra world may peek beyond one
        // axis instead of letterbox bars) and center it in the panel.
        let game_scale = match src_proj {
            Projection::Orthographic(o) => o.scale,
            _ => 1.0,
        };
        let (w, h) = project
            .map(|p| {
                (
                    p.config.viewport.width.max(1) as f32,
                    p.config.viewport.height.max(1) as f32,
                )
            })
            .unwrap_or((1920.0, 1080.0));
        let game_extent = Vec2::new(w, h) * game_scale;
        let img = cam.logical_target_size().unwrap_or(game_extent);
        let fit = (game_extent.x / img.x.max(1.0)).max(game_extent.y / img.y.max(1.0));

        if let Projection::Orthographic(ref mut o) = *pr {
            o.scale = fit;
            o.viewport_origin = Vec2::new(0.0, 1.0);
        }
        let (_, _, translation) = gt.to_scale_rotation_translation();
        let visible = img * fit;
        tr.translation.x = translation.x - (visible.x - game_extent.x) * 0.5;
        tr.translation.y = translation.y + (visible.y - game_extent.y) * 0.5;
        return;
    }

    let Ok((mut transform, mut projection)) = editor_cam.single_mut() else {
        return;
    };

    let (scale, rotation, translation) = gt.to_scale_rotation_translation();
    *transform = Transform {
        translation,
        rotation,
        scale,
    };
    // Copy the game camera's projection (FOV/near); Bevy re-derives the aspect from
    // the viewport render target. Don't let an authored short far plane (Bevy's
    // 1 km default) clip the sky / distant terrain.
    *projection = src_proj.clone();
    if let Projection::Perspective(ref mut p) = *projection {
        p.far = p.far.max(100_000.0);
    }
}

/// Set the runtime camera transform from initial orbit state.
fn apply_initial_orbit(
    orbit: Res<OrbitCameraState>,
    mut cameras: Query<(Entity, &mut Transform), With<EditorCamera>>,
) {
    for (entity, mut transform) in &mut cameras {
        let t = orbit.calculate_transform();
        renzora_log_api::console_info(
            "Camera",
            format!(
            "apply_initial_orbit: entity={:?} focus={:?} dist={:.2} yaw={:.3} pitch={:.3} pos={:?}",
            entity, orbit.focus, orbit.distance, orbit.yaw, orbit.pitch, t.translation
        ),
        );
        *transform = t;
    }
}

/// Sync camera state from viewport header settings.
fn sync_viewport_settings(
    mut orbit: ResMut<OrbitCameraState>,
    mut settings: ResMut<CameraSettings>,
    mut vp: ResMut<ViewportSettings>,
) {
    // Sync projection mode. Written only when it differs: this runs every
    // frame, and an unconditional write marked `OrbitCameraState` changed every
    // frame, so `apply_orbit_on_change` rewrote the camera every frame and the
    // viewport, seeing the camera "move", never idled.
    let proj = match vp.projection_mode {
        VpProjectionMode::Perspective => ProjectionMode::Perspective,
        VpProjectionMode::Orthographic => ProjectionMode::Orthographic,
    };
    if orbit.projection_mode != proj {
        orbit.projection_mode = proj;
    }

    // Sync camera settings, likewise only when something differs.
    let c = &vp.camera;
    let current = &*settings;
    if current.move_speed != c.move_speed
        || current.look_sensitivity != c.look_sensitivity
        || current.orbit_sensitivity != c.orbit_sensitivity
        || current.pan_sensitivity != c.pan_sensitivity
        || current.zoom_sensitivity != c.zoom_sensitivity
        || current.invert_y != c.invert_y
        || current.distance_relative_speed != c.distance_relative_speed
    {
        settings.move_speed = c.move_speed;
        settings.look_sensitivity = c.look_sensitivity;
        settings.orbit_sensitivity = c.orbit_sensitivity;
        settings.pan_sensitivity = c.pan_sensitivity;
        settings.zoom_sensitivity = c.zoom_sensitivity;
        settings.invert_y = c.invert_y;
        settings.distance_relative_speed = c.distance_relative_speed;
    }

    // Apply pending view angle — guard so DerefMut only fires when we
    // actually have a command to consume. Otherwise the blind `.take()`
    // marks ViewportSettings as changed every frame, which cascades into
    // spurious saves and resource-change log spam elsewhere.
    if vp.pending_view_angle.is_some() {
        if let Some(cmd) = vp.pending_view_angle.take() {
            orbit.yaw = cmd.yaw;
            orbit.pitch = cmd.pitch;
        }
    }

    // Send the camera home (the viewport's Home button). Same reset the Home
    // key's `ResetCamera` action performs, and guarded the same way as the view
    // angle above so clearing the flag doesn't mark the resource changed every
    // frame.
    if vp.pending_camera_home {
        vp.pending_camera_home = false;
        let def = OrbitCameraState::default();
        orbit.focus = def.focus;
        orbit.distance = def.distance;
        orbit.yaw = def.yaw;
        orbit.pitch = def.pitch;
    }
}

/// Consume each viewport slot's own `pending_view_angle` (set by that viewport's
/// view-angle dropdown), so every viewport can be snapped to a different preset
/// independently. The focused slot goes through the live [`OrbitCameraState`]
/// (persisted by `mirror_focused_orbit_out`); the others are written straight to
/// their stored angle, which `apply_secondary_viewport_cameras` drives each frame.
fn apply_per_slot_view_angle(
    mut viewports: ResMut<renzora_viewport_api::Viewports>,
    mut orbit: ResMut<OrbitCameraState>,
) {
    use renzora_viewport_api::VIEWPORT_COUNT;
    let focused = viewports.focused.min(VIEWPORT_COUNT - 1);
    for i in 0..VIEWPORT_COUNT {
        let Some(slot) = viewports.slots.get_mut(i) else {
            continue;
        };
        if slot.pending_view_angle.is_none() {
            continue;
        }
        let Some(cmd) = slot.pending_view_angle.take() else {
            continue;
        };
        if i == focused {
            orbit.yaw = cmd.yaw;
            orbit.pitch = cmd.pitch;
        } else {
            slot.yaw = cmd.yaw;
            slot.pitch = cmd.pitch;
        }
    }
}

/// Handle view angle and projection toggle keyboard shortcuts.
fn handle_view_angle_keys(
    keyboard: Res<ButtonInput<KeyCode>>,
    keybindings: Res<KeyBindings>,
    input_focus: Res<InputFocusState>,
    play_mode: Option<Res<renzora_project_api::PlayModeState>>,
    mut orbit: ResMut<OrbitCameraState>,
    mut vp: ResMut<ViewportSettings>,
    mouse_button: Res<ButtonInput<MouseButton>>,
) {
    use std::f32::consts::{FRAC_PI_2, PI};

    if play_mode.as_ref().is_some_and(|pm| pm.is_in_play_mode()) {
        return;
    }
    if keybindings.rebinding.is_some() {
        return;
    }
    if input_focus.ui_wants_keyboard {
        return;
    }
    if mouse_button.pressed(MouseButton::Right) {
        return;
    }

    if keybindings.just_pressed(EditorAction::ViewFront, &keyboard) {
        orbit.yaw = 0.0;
        orbit.pitch = 0.0;
    }
    if keybindings.just_pressed(EditorAction::ViewBack, &keyboard) {
        orbit.yaw = PI;
        orbit.pitch = 0.0;
    }
    if keybindings.just_pressed(EditorAction::ViewLeft, &keyboard) {
        orbit.yaw = -FRAC_PI_2;
        orbit.pitch = 0.0;
    }
    if keybindings.just_pressed(EditorAction::ViewRight, &keyboard) {
        orbit.yaw = FRAC_PI_2;
        orbit.pitch = 0.0;
    }
    if keybindings.just_pressed(EditorAction::ViewTop, &keyboard) {
        orbit.yaw = 0.0;
        orbit.pitch = FRAC_PI_2;
    }
    if keybindings.just_pressed(EditorAction::ViewBottom, &keyboard) {
        orbit.yaw = 0.0;
        orbit.pitch = -FRAC_PI_2;
    }
    if keybindings.just_pressed(EditorAction::ToggleProjection, &keyboard) {
        orbit.projection_mode = orbit.projection_mode.toggle();
        // Sync back to viewport settings
        vp.projection_mode = match orbit.projection_mode {
            ProjectionMode::Perspective => VpProjectionMode::Perspective,
            ProjectionMode::Orthographic => VpProjectionMode::Orthographic,
        };
    }
    if keybindings.just_pressed(EditorAction::ResetCamera, &keyboard) {
        let def = OrbitCameraState::default();
        orbit.focus = def.focus;
        orbit.distance = def.distance;
        orbit.yaw = def.yaw;
        orbit.pitch = def.pitch;
    }
}

/// The world-space bounding sphere of `entity` together with its descendants.
///
/// The whole subtree, because an imported model is a parent holding nothing but
/// its parts: measuring only the entity you clicked would frame an empty point.
///
/// `None` when nothing in the subtree has an [`Aabb`] — a light, a marker, an
/// empty. Those have a position but no size, so there is nothing to fit to and
/// the caller falls back to re-centring alone.
fn selection_bounds(
    entity: Entity,
    children: &Query<&Children>,
    bounds: &Query<(&GlobalTransform, &Aabb)>,
) -> Option<(Vec3, f32)> {
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    let mut any = false;

    let subtree = core::iter::once(entity).chain(children.iter_descendants::<Children>(entity));
    for e in subtree {
        let Ok((gt, aabb)) = bounds.get(e) else {
            continue;
        };
        // All eight corners through the entity's own transform. An `Aabb` is in
        // local space, so transforming just its min and max gives the wrong
        // extent the moment the entity is rotated.
        let center = Vec3::from(aabb.center);
        let half = Vec3::from(aabb.half_extents);
        for i in 0..8u32 {
            let sign = Vec3::new(
                if i & 1 == 0 { -1.0 } else { 1.0 },
                if i & 2 == 0 { -1.0 } else { 1.0 },
                if i & 4 == 0 { -1.0 } else { 1.0 },
            );
            let world = gt.transform_point(center + half * sign);
            min = min.min(world);
            max = max.max(world);
        }
        any = true;
    }

    any.then(|| {
        let center = (min + max) * 0.5;
        (center, (max - center).length())
    })
}

/// Focus the camera on the currently selected entity (F key).
fn focus_selected(
    keyboard: Res<ButtonInput<KeyCode>>,
    keybindings: Res<KeyBindings>,
    input_focus: Res<InputFocusState>,
    play_mode: Option<Res<renzora_project_api::PlayModeState>>,
    selection: Res<EditorSelection>,
    mut orbit: ResMut<OrbitCameraState>,
    mut pivot_lock: ResMut<PivotLock>,
    transforms: Query<&GlobalTransform>,
    children: Query<&Children>,
    bounds: Query<(&GlobalTransform, &Aabb)>,
    projections: Query<&Projection, With<EditorCamera>>,
    mouse_button: Res<ButtonInput<MouseButton>>,
) {
    if play_mode.as_ref().is_some_and(|pm| pm.is_in_play_mode()) {
        return;
    }
    if keybindings.rebinding.is_some() {
        return;
    }
    if input_focus.ui_wants_keyboard {
        return;
    }
    if mouse_button.pressed(MouseButton::Right) {
        return;
    }

    if keybindings.just_pressed(EditorAction::FocusSelected, &keyboard) {
        let Some(entity) = selection.get() else { return };

        // The viewport's own vertical fov, not an assumed one: framing computed
        // against the wrong angle is wrong by exactly the ratio between them,
        // and a project that widens the fov would find F leaving a margin it
        // never asked for. Orthographic viewports have no fov to read, so they
        // fall through to the default and still get sensible re-centring.
        let vertical_fov = projections
            .iter()
            .find_map(|p| match p {
                Projection::Perspective(p) => Some(p.fov),
                _ => None,
            })
            .unwrap_or(std::f32::consts::FRAC_PI_4);

        match selection_bounds(entity, &children, &bounds) {
            Some((center, radius)) => orbit.frame_on(center, radius, vertical_fov),
            // Nothing to measure. Centre on where it is and leave the distance
            // alone rather than inventing one: for a light or an empty, how far
            // back you want to be is a question about the scene around it, which
            // this cannot see.
            None => {
                if let Ok(gt) = transforms.get(entity) {
                    orbit.focus_on(gt.translation());
                }
            }
        }
        pivot_lock.0 = true;
    }
}

/// Toggle pivot lock on/off (keybinding L).
fn toggle_pivot_lock(
    keyboard: Res<ButtonInput<KeyCode>>,
    keybindings: Res<KeyBindings>,
    input_focus: Res<InputFocusState>,
    play_mode: Option<Res<renzora_project_api::PlayModeState>>,
    mut pivot_lock: ResMut<PivotLock>,
    mouse_button: Res<ButtonInput<MouseButton>>,
) {
    if play_mode.as_ref().is_some_and(|pm| pm.is_in_play_mode()) {
        return;
    }
    if keybindings.rebinding.is_some() {
        return;
    }
    if input_focus.ui_wants_keyboard {
        return;
    }
    if mouse_button.pressed(MouseButton::Right) {
        return;
    }
    if keybindings.just_pressed(EditorAction::TogglePivotLock, &keyboard) {
        pivot_lock.0 = !pivot_lock.0;
        info!(
            "[camera] pivot lock {}",
            if pivot_lock.0 { "ON" } else { "OFF" }
        );
    }
}

/// Frame all scene entities — compute a bounding sphere over mesh entity
/// positions and set the orbit focus + distance to fit them all in view.
fn frame_all(
    keyboard: Res<ButtonInput<KeyCode>>,
    keybindings: Res<KeyBindings>,
    input_focus: Res<InputFocusState>,
    play_mode: Option<Res<renzora_project_api::PlayModeState>>,
    mut orbit: ResMut<OrbitCameraState>,
    mut pivot_lock: ResMut<PivotLock>,
    meshes: Query<&GlobalTransform, (With<Mesh3d>, Without<EditorCamera>, Without<PlayModeCamera>)>,
    mouse_button: Res<ButtonInput<MouseButton>>,
) {
    if play_mode.as_ref().is_some_and(|pm| pm.is_in_play_mode()) {
        return;
    }
    if keybindings.rebinding.is_some() {
        return;
    }
    if input_focus.ui_wants_keyboard {
        return;
    }
    if mouse_button.pressed(MouseButton::Right) {
        return;
    }
    if !keybindings.just_pressed(EditorAction::FrameAll, &keyboard) {
        return;
    }

    let mut count = 0u32;
    let mut centroid = Vec3::ZERO;
    for gt in &meshes {
        centroid += gt.translation();
        count += 1;
    }
    if count == 0 {
        return;
    }
    centroid /= count as f32;

    let mut max_dist = 1.0f32;
    for gt in &meshes {
        let d = gt.translation().distance(centroid);
        if d > max_dist {
            max_dist = d;
        }
    }

    orbit.focus = centroid;
    orbit.distance = (max_dist * 2.5).max(3.0);
    pivot_lock.0 = true;
}

/// Consume one-shot `CameraViewRequest`s from the View menu (Zoom In/Out,
/// Reset Zoom, Fit All) and apply them to the orbit camera.
fn handle_camera_view_request(
    mut commands: Commands,
    request: Option<Res<renzora_project_api::CameraViewRequest>>,
    play_mode: Option<Res<renzora_project_api::PlayModeState>>,
    mut orbit: ResMut<OrbitCameraState>,
    mut pivot_lock: ResMut<PivotLock>,
    meshes: Query<&GlobalTransform, (With<Mesh3d>, Without<EditorCamera>, Without<PlayModeCamera>)>,
    transforms: Query<&GlobalTransform>,
    children: Query<&Children>,
    bounds: Query<(&GlobalTransform, &Aabb)>,
    projections: Query<&Projection, With<EditorCamera>>,
) {
    let Some(request) = request else { return };
    if play_mode.as_ref().is_some_and(|pm| pm.is_in_play_mode()) {
        commands.remove_resource::<renzora_project_api::CameraViewRequest>();
        return;
    }
    match *request {
        renzora_project_api::CameraViewRequest::ZoomIn => {
            let delta = orbit.distance * 0.2;
            orbit.zoom(delta);
        }
        renzora_project_api::CameraViewRequest::ZoomOut => {
            let delta = -orbit.distance * 0.2;
            orbit.zoom(delta);
        }
        renzora_project_api::CameraViewRequest::ResetZoom => {
            orbit.distance = OrbitCameraState::default().distance;
        }
        renzora_project_api::CameraViewRequest::FrameAll => {
            let mut count = 0u32;
            let mut centroid = Vec3::ZERO;
            for gt in &meshes {
                centroid += gt.translation();
                count += 1;
            }
            if count > 0 {
                centroid /= count as f32;
                let mut max_dist = 1.0f32;
                for gt in &meshes {
                    let d = gt.translation().distance(centroid);
                    if d > max_dist {
                        max_dist = d;
                    }
                }
                orbit.focus = centroid;
                orbit.distance = (max_dist * 2.5).max(3.0);
                pivot_lock.0 = true;
            }
        }
        // The same path the F key takes, down to reading the viewport's own fov
        // rather than assuming one. Framing against the wrong angle is wrong by
        // exactly the ratio between them.
        renzora_project_api::CameraViewRequest::Frame(entity) => {
            let vertical_fov = projections
                .iter()
                .find_map(|p| match p {
                    Projection::Perspective(p) => Some(p.fov),
                    _ => None,
                })
                .unwrap_or(std::f32::consts::FRAC_PI_4);
            match selection_bounds(entity, &children, &bounds) {
                Some((center, radius)) => orbit.frame_on(center, radius, vertical_fov),
                // Nothing measurable: centre on it and leave the distance alone.
                // How far back you want to be from a light or an empty is a
                // question about the scene around it, which this cannot see.
                None => {
                    if let Ok(gt) = transforms.get(entity) {
                        orbit.focus_on(gt.translation());
                    }
                }
            }
            pivot_lock.0 = true;
        }
        renzora_project_api::CameraViewRequest::LookAt { eye, target } => {
            let offset = eye - target;
            let distance = offset.length();
            // An eye sitting on its own target has no direction to face, and
            // normalising it would hand the camera a NaN it never recovers from.
            if distance > 1e-4 {
                // u is the focus-to-camera unit vector, matching the convention
                // `calculate_position` and `set_from_view` both use.
                let u = offset / distance;
                orbit.focus = target;
                orbit.distance = distance.max(0.1);
                orbit.pitch = u.y.clamp(-1.0, 1.0).asin().clamp(-1.5, 1.5);
                orbit.yaw = u.x.atan2(u.z);
                pivot_lock.0 = true;
            }
        }
        renzora_project_api::CameraViewRequest::SetOrbit {
            focus,
            yaw,
            pitch,
            distance,
        } => {
            orbit.focus = focus;
            orbit.yaw = yaw;
            // Clamped to the same range the mouse orbit is held to, so a value
            // out of it cannot put the view somewhere dragging can never undo.
            orbit.pitch = pitch.clamp(-1.5, 1.5);
            orbit.distance = distance.max(0.1);
            pivot_lock.0 = true;
        }
    }
    commands.remove_resource::<renzora_project_api::CameraViewRequest>();
}

/// Move the camera's orbit pivot to the point under the mouse cursor: the
/// scene surface there, or the ground plane where there is none. Keeps the
/// camera's world position unchanged; only the pivot/distance/yaw/pitch are
/// recomputed.
///
/// The surface comes first because the plane alone put the pivot underground
/// on anything raised: over a 300 m mountain it landed hundreds of metres
/// below the slope you pointed at, and orbit and zoom took that distance.
#[allow(clippy::too_many_arguments)]
fn camera_to_cursor(
    keyboard: Res<ButtonInput<KeyCode>>,
    keybindings: Res<KeyBindings>,
    input_focus: Res<InputFocusState>,
    play_mode: Option<Res<renzora_project_api::PlayModeState>>,
    viewport: Option<Res<ViewportState>>,
    window_q: Query<&Window, With<PrimaryWindow>>,
    camera_q: Query<(&Camera, &GlobalTransform), With<EditorCamera>>,
    mut orbit: ResMut<OrbitCameraState>,
    mut pivot_lock: ResMut<PivotLock>,
    mouse_button: Res<ButtonInput<MouseButton>>,
    mut surface: SurfaceAhead,
) {
    if play_mode.as_ref().is_some_and(|pm| pm.is_in_play_mode()) {
        return;
    }
    if keybindings.rebinding.is_some() {
        return;
    }
    if input_focus.ui_wants_keyboard {
        return;
    }
    if mouse_button.pressed(MouseButton::Right) {
        return;
    }
    if !keybindings.just_pressed(EditorAction::CameraToCursor, &keyboard) {
        return;
    }

    let Some(viewport) = viewport else { return };
    let Ok(window) = window_q.single() else {
        return;
    };
    let Some(cursor) = window.cursor_position() else {
        return;
    };
    let vp_min = viewport.screen_position;
    let vp_max = vp_min + viewport.screen_size;
    if cursor.x < vp_min.x || cursor.y < vp_min.y || cursor.x > vp_max.x || cursor.y > vp_max.y {
        return;
    }
    let Some((camera, cam_xform)) = camera_q.iter().next() else {
        return;
    };
    let viewport_pos = Vec2::new(
        (cursor.x - vp_min.x) / viewport.screen_size.x * viewport.current_size.x as f32,
        (cursor.y - vp_min.y) / viewport.screen_size.y * viewport.current_size.y as f32,
    );
    let Ok(ray) = camera.viewport_to_world(cam_xform, viewport_pos) else {
        return;
    };
    let dir = ray.direction.as_vec3();
    let on_plane = || {
        let t = -ray.origin.y / dir.y;
        (dir.y.abs() > 1e-6 && t > 0.0 && t <= 10_000.0).then_some(t)
    };
    let Some(t) = surface.distance(ray).or_else(on_plane) else {
        return;
    };
    let target = ray.origin + dir * t;

    let current_cam_pos = orbit.calculate_position();
    let delta = current_cam_pos - target;
    let distance = delta.length().max(0.1);
    let yaw = delta.x.atan2(delta.z);
    let pitch = (delta.y / distance).asin().clamp(-1.5, 1.5);
    orbit.focus = target;
    orbit.distance = distance;
    orbit.yaw = yaw;
    orbit.pitch = pitch;
    pivot_lock.0 = true;
}

/// Scroll steps toward a surface go no further than this share of the
/// distance left to it, so each notch closes half the gap instead of carrying
/// the camera through the mesh: the step size follows the orbit distance,
/// which scrolling leaves unchanged, so close up it was as large as from
/// across the room.
const SURFACE_APPROACH_SHARE: f32 = 0.5;

/// Closer than this to the surface ahead, scrolling steps at full size again,
/// so a wall can still be scrolled through rather than approached forever.
const SURFACE_PASS_THROUGH: f32 = 0.02;

/// The scene surface straight ahead of the editor camera, which scroll zoom
/// slows down for. Only the scene counts: editor helpers carry
/// `HideInHierarchy` or draw on overlay layers, and a gizmo handle in the way
/// must not stop the camera.
#[derive(bevy::ecs::system::SystemParam)]
struct SurfaceAhead<'w, 's> {
    ray_cast: bevy::picking::mesh_picking::ray_cast::MeshRayCast<'w, 's>,
    helpers: Query<
        'w,
        's,
        (
            Has<renzora_editor_framework::HideInHierarchy>,
            Option<&'static bevy::camera::visibility::RenderLayers>,
        ),
    >,
}

impl SurfaceAhead<'_, '_> {
    /// How far along `ray` the nearest scene surface is.
    fn distance(&mut self, ray: Ray3d) -> Option<f32> {
        let helpers = &self.helpers;
        let scene_only = |entity: Entity| {
            helpers.get(entity).is_ok_and(|(hidden, layers)| {
                !hidden
                    && layers.is_none_or(|l| l.intersects(&bevy::camera::visibility::RenderLayers::layer(0)))
            })
        };
        // `Visible`, not Bevy's default `VisibleInView`: an idle viewport runs
        // no visibility pass, so the default saw every mesh as unseen and the
        // first scroll step after idling found no surface ahead.
        let settings = bevy::picking::mesh_picking::ray_cast::MeshRayCastSettings::default()
            .with_visibility(bevy::picking::mesh_picking::ray_cast::RayCastVisibility::Visible)
            .with_filter(&scene_only);
        self.ray_cast.cast_ray(ray, &settings).first().map(|(_, hit)| hit.distance)
    }
}

/// How far one scroll step of `step` toward a surface `clearance` away may
/// go: capped near the surface, uncapped once all but touching it, and
/// uncapped with nothing ahead.
fn scroll_step_toward_surface(step: f32, clearance: Option<f32>) -> f32 {
    match clearance {
        Some(clearance) if clearance > SURFACE_PASS_THROUGH => step.min(clearance * SURFACE_APPROACH_SHARE),
        _ => step,
    }
}

fn camera_controller(
    mut orbit: ResMut<OrbitCameraState>,
    settings: Res<CameraSettings>,
    vp_settings: Option<Res<ViewportSettings>>,
    mut pivot_lock: ResMut<PivotLock>,
    mut drag: ResMut<CameraDragState>,
    mut velocity: ResMut<CameraVelocityState>,
    viewport: Option<Res<ViewportState>>,
    active_tool: Option<Res<renzora_editor_framework::ActiveTool>>,
    play_mode: Option<Res<renzora_project_api::PlayModeState>>,
    time: Res<Time>,
    // Paired to stay within Bevy's sixteen system parameters.
    (keyboard, mouse_button): (Res<ButtonInput<KeyCode>>, Res<ButtonInput<MouseButton>>),
    mut mouse_motion: MessageReader<MouseMotion>,
    mut scroll_events: MessageReader<MouseWheel>,
    mut camera_query: Query<&mut Transform, With<EditorCamera>>,
    mut window_query: Query<(&mut Window, &mut CursorOptions), With<PrimaryWindow>>,
    mut surface_ahead: SurfaceAhead,
) {
    // Don't touch cursor or process input during play mode
    if play_mode.as_ref().is_some_and(|pm| pm.is_in_play_mode()) {
        mouse_motion.clear();
        scroll_events.clear();
        velocity.velocity = Vec3::ZERO;
        return;
    }

    // Only drive the 3D editor camera when the viewport is showing it. In UI
    // (and 2D) mode this system would otherwise still consume mouse input and
    // orbit/pan/zoom the 3D camera in the background — even while the pointer
    // is over UI panels.
    let view = vp_settings
        .as_ref()
        .map(|s| s.viewport_view)
        .unwrap_or(ViewportView::Three);
    if view != ViewportView::Three {
        mouse_motion.clear();
        scroll_events.clear();
        velocity.velocity = Vec3::ZERO;
        return;
    }

    let viewport_hovered = viewport.as_ref().is_none_or(|v| v.hovered);

    let Ok(mut transform) = camera_query.single_mut() else {
        mouse_motion.clear();
        scroll_events.clear();
        velocity.velocity = Vec3::ZERO;
        return;
    };

    // Read once, up front: whether any raw motion arrived this frame decides
    // below both whether the pointer is warped and where the drag's delta
    // comes from (see `CameraDragState::raw_seen`).
    let raw_motion: Option<Vec2> = mouse_motion
        .read()
        .map(|ev| ev.delta)
        .reduce(|a, b| a + b);

    let right_pressed = mouse_button.pressed(MouseButton::Right);
    let middle_pressed = mouse_button.pressed(MouseButton::Middle);
    let left_pressed = mouse_button.pressed(MouseButton::Left);
    let right_just_pressed = mouse_button.just_pressed(MouseButton::Right);
    let middle_just_pressed = mouse_button.just_pressed(MouseButton::Middle);
    let right_just_released = mouse_button.just_released(MouseButton::Right);
    let middle_just_released = mouse_button.just_released(MouseButton::Middle);
    let alt_held = keyboard.pressed(KeyCode::AltLeft) || keyboard.pressed(KeyCode::AltRight);
    let ctrl_held =
        keyboard.pressed(KeyCode::ControlLeft) || keyboard.pressed(KeyCode::ControlRight);
    let shift_held = keyboard.pressed(KeyCode::ShiftLeft) || keyboard.pressed(KeyCode::ShiftRight);

    let invert_y = if settings.invert_y { -1.0f32 } else { 1.0 };
    let slow_mult = if ctrl_held { 0.25 } else { 1.0 };
    let distance_mult = if settings.distance_relative_speed {
        (orbit.distance / 10.0).max(0.1)
    } else {
        1.0
    };

    let look_speed = settings.look_sensitivity * 0.01 * slow_mult;
    let orbit_speed = settings.orbit_sensitivity * 0.01 * slow_mult;
    // Scrolling moves the camera as flying does, so it takes the camera speed
    // too (`[` / `]`, the toolbar): with only its own sensitivity, a camera
    // slowed for fine work still lurched a full step per notch. Relative to
    // the default speed, so an untouched setting scrolls as it always did.
    let zoom_speed = settings.zoom_sensitivity
        * (settings.move_speed / CameraSettings::default().move_speed)
        * slow_mult
        * distance_mult;
    // Flying moves at exactly the camera speed set, in units a second, never
    // scaled by the orbit distance. Scaled, the toolbar's number said nothing
    // about how fast WASD would go: after framing a whole level the same
    // setting flew dozens of times faster, with nothing on screen to say why.
    // Scrolling keeps the distance scale, since a step proportional to how far
    // away you are is what makes scrolling usable at every scale.
    let move_speed = settings.move_speed * slow_mult;
    let delta = time.delta_secs();

    // --- WASD smoothed velocity ---
    // Compute target velocity from held WASD/QE while right-dragging, then
    // lerp the current velocity toward it. Runs every frame so motion eases
    // out for a few frames after release rather than stopping instantly.
    //
    let mut target_velocity = Vec3::ZERO;
    if right_pressed && drag.dragging {
        let forward = Vec3::new(
            orbit.pitch.cos() * orbit.yaw.sin(),
            orbit.pitch.sin(),
            orbit.pitch.cos() * orbit.yaw.cos(),
        )
        .normalize();
        let right_dir = Vec3::new(orbit.yaw.cos(), 0.0, -orbit.yaw.sin()).normalize();

        let mut move_delta = Vec3::ZERO;
        if keyboard.pressed(KeyCode::KeyW) {
            move_delta -= forward;
        }
        if keyboard.pressed(KeyCode::KeyS) {
            move_delta += forward;
        }
        if keyboard.pressed(KeyCode::KeyA) {
            move_delta -= right_dir;
        }
        if keyboard.pressed(KeyCode::KeyD) {
            move_delta += right_dir;
        }
        // Q/E climb and descend at their own, ground-relative pace: near the
        // floor a full-speed vertical stride overshoots straight through it or
        // rockets away from what you were lining up, and the horizontal speed's
        // `distance_mult` doesn't help — that scales with the orbit distance,
        // not with how much room is left below you. Ease from a quarter speed at
        // ground level up to full by `VERTICAL_FULL_SPEED_HEIGHT`, and treat
        // "ground" as y=0 (the editor grid's plane, and where scenes are built).
        //
        // E/Q are not surrendered in Edit mode, though `E` is also extrude
        // there. Held right mouse is the whole gesture here, and the modeling
        // shortcuts stand down while it is: giving up vertical navigation for
        // the entire time Edit mode is open cost more than the clash did, and
        // did not even fix it — `E` while flying still extruded, because the
        // key was surrendered in the direction that kept the collision.
        let mut vertical = 0.0f32;
        if keyboard.pressed(KeyCode::KeyE) {
            vertical += 1.0;
        }
        if keyboard.pressed(KeyCode::KeyQ) {
            vertical -= 1.0;
        }
        if move_delta.length_squared() > 0.0 {
            target_velocity = move_delta.normalize() * move_speed;
        }
        if vertical != 0.0 {
            const VERTICAL_FULL_SPEED_HEIGHT: f32 = 20.0;
            const VERTICAL_MIN_MULT: f32 = 0.25;
            let height = transform.translation.y.abs();
            let t = (height / VERTICAL_FULL_SPEED_HEIGHT).clamp(0.0, 1.0);
            let mult = VERTICAL_MIN_MULT + (1.0 - VERTICAL_MIN_MULT) * t;
            target_velocity.y += vertical * move_speed * mult;
        }
    }
    // Frame-rate independent exponential smoothing — stiffness ~14 gives
    // ~0.2s ease-in/out, subtle but noticeable.
    let smooth = (1.0 - (-14.0 * delta).exp()).clamp(0.0, 1.0);
    velocity.velocity = velocity.velocity.lerp(target_velocity, smooth);
    if velocity.velocity.length_squared() > 1e-8 {
        orbit.focus += velocity.velocity * delta;
        // WASD fly breaks pivot lock — only when actively pressing keys, not
        // during the trailing decay (otherwise pivot lock stays off forever
        // after a single tap).
        if target_velocity.length_squared() > 0.0 && pivot_lock.0 {
            pivot_lock.0 = false;
        }
    } else {
        velocity.velocity = Vec3::ZERO;
    }

    // --- Cursor lock/unlock ---
    // Only start the drag if the click originated inside the viewport.
    if (right_just_pressed || middle_just_pressed) && viewport_hovered {
        drag.dragging = true;
        drag.anchor = window_query.single().ok().and_then(|(w, _)| w.cursor_position());
        drag.last_cursor = drag.anchor;
        drag.raw_seen = false;
        drag.release_hold = 0;
    } else if drag.dragging && raw_motion.is_some() {
        drag.raw_seen = true;
    }
    // The drag's motion this frame: raw deltas when the platform delivers
    // them, otherwise how far the cursor moved. Measured before any warp
    // below, which in fallback mode never runs, so the last position stays
    // the real one.
    let mut motion = Vec2::ZERO;
    if drag.dragging {
        if drag.raw_seen {
            motion = raw_motion.unwrap_or(Vec2::ZERO);
        } else if !cursor_fallback_allowed() {
            // No raw motion yet, and this platform always sends it for a real
            // movement: the hand has not moved, so neither does the camera.
        } else if let Some(now) = window_query.single().ok().and_then(|(w, _)| w.cursor_position())
        {
            if let Some(last) = drag.last_cursor {
                motion = now - last;
            }
            drag.last_cursor = Some(now);
        }
    }
    if (right_just_released || middle_just_released) && drag.dragging {
        drag.dragging = false;
        drag.release_hold = RELEASE_HOLD_FRAMES;
    }
    // Hold the pointer at the anchor through the drag and briefly after it. The
    // warp runs in two cases, and is skipped in two:
    //
    //   * `Confined` (Windows/X11), while dragging: the pointer still roams
    //     inside the window, so recenter it every frame to keep a long drag off
    //     the window edge.
    //   * Either mode, in the release tail (`!drag.dragging`): warp once the
    //     grab has been dropped back to `None`. This is what unfreezes the
    //     pointer under `Locked` on macOS, where releasing the OS lock does not
    //     on its own re-associate the hardware mouse with the on-screen cursor,
    //     so without a warp to kick it the pointer stays stuck where the drag
    //     ended. The anchor is the press point, which is where `Locked` already
    //     froze the (hidden) cursor, so this restores motion with no visible
    //     jump. `RELEASE_HOLD_FRAMES` of it covers the frame the grab is still
    //     being released on.
    //
    // The skipped cases are `Locked` *while dragging* and every warp on
    // Wayland; both are decided by [`drag_warps_cursor`]. Warping on top of a
    // live OS lock is redundant and, on macOS, suppresses motion deltas for
    // ~0.25s after each warp (see `DRAG_GRAB_MODE`), while Wayland rejects the
    // call outright and logged an error for each one.
    //
    // Neither runs for a drag that never saw raw motion: its deltas are the
    // pointer's own movement, which a warp back to the anchor would erase.
    // `Locked` keeps the release warp regardless, since a press released
    // without moving delivers no raw motion and still needs the unfreeze.
    if drag.dragging || drag.release_hold > 0 {
        let release_tail = !drag.dragging;
        if drag_warps_cursor(is_wayland(), drag.dragging, drag.raw_seen, DRAG_GRAB_MODE) {
            if let (Some(at), Ok((mut window, _))) = (drag.anchor, window_query.single_mut()) {
                // The release tail warps unconditionally: a just-released macOS
                // `Locked` leaves the cursor frozen *at* the anchor, so a
                // position-equality guard would skip the one warp that
                // re-associates it. The active `Confined` recenter keeps the
                // guard, since there it is a per-frame no-op once centered.
                if release_tail || window.cursor_position() != Some(at) {
                    window.set_cursor_position(Some(at));
                }
            }
        }
        if !drag.dragging {
            drag.release_hold -= 1;
            if drag.release_hold == 0 {
                drag.anchor = None;
            }
        }
    }

    // Enforce the hidden/grabbed cursor every frame *while* dragging, not just
    // on the press edge — so a transient reset from another system can't re-show
    // it mid-drag. The grab mode is `DRAG_GRAB_MODE`, chosen per platform
    // because winit implements `Confined` and `Locked` on disjoint sets of
    // platforms; requesting the wrong one fails silently and leaves the pointer
    // ungrabbed. Combined with `visible = false` it hides the pointer for the
    // look-drag.
    if let Ok((_, mut cursor)) = window_query.single_mut() {
        if drag.dragging {
            if cursor.visible {
                cursor.visible = false;
            }
            if cursor.grab_mode != DRAG_GRAB_MODE {
                cursor.grab_mode = DRAG_GRAB_MODE;
            }
        } else if drag.release_hold > 0 {
            // The release tail: the grab is dropped at once (the macOS unfreeze
            // warp above needs it gone), but the pointer stays hidden until the
            // hold is over. Shown on the release frame, it appeared for one
            // frame wherever the drag's late pointer-moved events had carried
            // it, then jumped back to the anchor when the warp landed. Re-hidden
            // every frame, as during the drag, in case anything else showed it.
            if cursor.visible {
                cursor.visible = false;
            }
            if cursor.grab_mode != CursorGrabMode::None {
                cursor.grab_mode = CursorGrabMode::None;
            }
        } else if !cursor.visible {
            cursor.visible = true;
            cursor.grab_mode = CursorGrabMode::None;
        }
    }
    // On the press frame, skip the rest so the first accumulated motion delta
    // doesn't jerk the camera.
    if (right_just_pressed || middle_just_pressed) && drag.dragging {
        return;
    }

    // --- Scroll wheel: dolly zoom (only when hovering viewport) ---
    if !viewport_hovered && !drag.dragging {
        scroll_events.clear();
        return;
    }

    // Skip scroll zoom when terrain/foliage tool is active — scroll controls brush radius instead
    let tool_active = active_tool
        .as_ref()
        .is_some_and(|t| t.is_terrain_or_foliage());

    let mut scroll_changed = false;
    if !tool_active {
        let notches: Vec<f32> = scroll_events.read().map(|ev| ev.y).collect();
        // `forward` points from the focus to the camera, so the view looks
        // along its negation. One ray a frame, and only while scrolling in.
        let forward = Vec3::new(
            orbit.pitch.cos() * orbit.yaw.sin(),
            orbit.pitch.sin(),
            orbit.pitch.cos() * orbit.yaw.cos(),
        );
        let mut clearance = notches
            .iter()
            .any(|&y| y > 0.0)
            .then(|| Dir3::new(-forward).ok())
            .flatten()
            .and_then(|view| surface_ahead.distance(Ray3d::new(orbit.calculate_position(), view)));
        for y in notches {
            let mut step = y * zoom_speed;
            if step > 0.0 {
                step = scroll_step_toward_surface(step, clearance);
                clearance = clearance.map(|c| c - step);
            }
            if pivot_lock.0 {
                // Dolly: move the camera along the view ray by changing
                // distance, leaving `focus` anchored.
                orbit.distance = (orbit.distance - step).max(0.1);
            } else {
                orbit.focus -= forward * step;
            }
            scroll_changed = true;
        }
    } else {
        scroll_events.clear();
    }

    if scroll_changed && !drag.dragging {
        let t = orbit.calculate_transform();
        *transform = t;
        return;
    }

    if !drag.dragging {
        return;
    }

    // === Right-click: look around (or Shift+Right to pan) ===
    // WASD fly is handled above via the smoothed-velocity block so motion
    // eases in/out independently of the look/pan state machine.
    if right_pressed {
        let right_dir = Vec3::new(orbit.yaw.cos(), 0.0, -orbit.yaw.sin()).normalize();
        if shift_held {
            // Shift+Right drag = pan the camera (slide focus in view plane).
            // Suppressed when pivot is locked so orbit stays centered.
            if !pivot_lock.0 {
                let pan_speed = 0.003 * orbit.distance.max(0.5);
                let view_dir = Vec3::new(
                    orbit.pitch.cos() * orbit.yaw.sin(),
                    orbit.pitch.sin(),
                    orbit.pitch.cos() * orbit.yaw.cos(),
                );
                let up_dir = right_dir.cross(view_dir).normalize();
                orbit.focus -= right_dir * motion.x * pan_speed;
                orbit.focus += up_dir * motion.y * pan_speed;
            }
        } else {
            // Mouse look (pivot-preserved).
            let cam_pos = orbit.calculate_position();
            orbit.yaw -= motion.x * look_speed;
            orbit.pitch += motion.y * look_speed * invert_y;
            orbit.pitch = orbit.pitch.clamp(-1.5, 1.5);
            // Keep camera in same position, recalculate focus.
            let new_dir = Vec3::new(
                orbit.pitch.cos() * orbit.yaw.sin(),
                orbit.pitch.sin(),
                orbit.pitch.cos() * orbit.yaw.cos(),
            );
            orbit.focus = cam_pos - new_dir * orbit.distance;
        }
    }
    // === Middle-click or Alt+Left: orbit ===
    else if middle_pressed || (left_pressed && alt_held) {
        orbit.yaw -= motion.x * orbit_speed;
        orbit.pitch += motion.y * orbit_speed * invert_y;
        orbit.pitch = orbit.pitch.clamp(-1.5, 1.5);
    }

    // Apply orbit to transform
    let t = orbit.calculate_transform();
    *transform = t;
}

/// Apply pan/zoom from the viewport nav overlay buttons.
fn apply_nav_overlay(
    nav: Option<Res<NavOverlayState>>,
    settings: Res<CameraSettings>,
    pivot_lock: Res<PivotLock>,
    mut orbit: ResMut<OrbitCameraState>,
    mut camera_query: Query<&mut Transform, With<EditorCamera>>,
) {
    let Some(nav) = nav else { return };

    let pan_dx = nav
        .pan_delta_x
        .swap(0, std::sync::atomic::Ordering::Relaxed) as f32
        / 1000.0;
    let pan_dy = nav
        .pan_delta_y
        .swap(0, std::sync::atomic::Ordering::Relaxed) as f32
        / 1000.0;
    let zoom_dy = nav
        .zoom_delta_y
        .swap(0, std::sync::atomic::Ordering::Relaxed) as f32
        / 1000.0;

    let orbit_dx = nav
        .orbit_delta_x
        .swap(0, std::sync::atomic::Ordering::Relaxed) as f32
        / 1000.0;
    let orbit_dy = nav
        .orbit_delta_y
        .swap(0, std::sync::atomic::Ordering::Relaxed) as f32
        / 1000.0;

    let has_pan = pan_dx != 0.0 || pan_dy != 0.0;
    let has_zoom = zoom_dy != 0.0;
    let has_orbit = orbit_dx != 0.0 || orbit_dy != 0.0;

    if !has_pan && !has_zoom && !has_orbit {
        return;
    }

    if has_pan && !pivot_lock.0 {
        let pan_speed = 0.003 * orbit.distance.max(0.5);
        let right_dir = Vec3::new(orbit.yaw.cos(), 0.0, -orbit.yaw.sin()).normalize();
        let up_dir = Vec3::new(
            -orbit.pitch.sin() * orbit.yaw.sin(),
            orbit.pitch.cos(),
            -orbit.pitch.sin() * orbit.yaw.cos(),
        )
        .normalize();
        orbit.focus -= right_dir * pan_dx * pan_speed;
        orbit.focus += up_dir * pan_dy * pan_speed;
    }

    if has_zoom {
        let zoom_speed = 0.02 * orbit.distance.max(0.5);
        orbit.distance -= zoom_dy * zoom_speed;
        orbit.distance = orbit.distance.clamp(
            renzora_viewport_api::EDITOR_ZOOM_MIN,
            renzora_viewport_api::EDITOR_ZOOM_MAX,
        );
    }

    if has_orbit {
        let orbit_speed = settings.orbit_sensitivity * 0.01;
        let invert_y = if settings.invert_y { -1.0 } else { 1.0 };
        orbit.yaw -= orbit_dx * orbit_speed;
        orbit.pitch += orbit_dy * orbit_speed * invert_y;
        orbit.pitch = orbit.pitch.clamp(-1.5, 1.5);
    }

    if let Ok(mut transform) = camera_query.single_mut() {
        *transform = orbit.calculate_transform();
    }
}

/// Desired editor-viewport perspective FOV (radians), mirrored from the active
/// scene camera so the editor view previews the game camera's field of view.
///
/// `apply_projection` is the **single** writer of the viewport cameras'
/// projection, so the fov is fed through it rather than via a separate
/// post-write system. A previous attempt wrote the fov in its own system that
/// ran *after* `apply_projection` had already written aspect/far — touching the
/// projection twice per frame — which jolted the atmosphere/TAA on the primary
/// viewport camera. Folding it into the one writer keeps the projection written
/// exactly once per camera per frame.
#[derive(Resource)]
struct EditorViewportFov(f32);

impl Default for EditorViewportFov {
    fn default() -> Self {
        Self(std::f32::consts::FRAC_PI_4)
    }
}

/// Mirror the active scene camera's perspective FOV into [`EditorViewportFov`]
/// (the `DefaultCamera`, else the first `SceneCamera`; falls back to the 45°
/// default when there's no scene camera). Runs before the projection writers.
fn resolve_editor_viewport_fov(
    vp_settings: Option<Res<ViewportSettings>>,
    selection: Option<Res<EditorSelection>>,
    scene_cams: Query<
        (Entity, &Projection, Has<renzora_scene_api::DefaultCamera>),
        With<renzora_scene_api::SceneCamera>,
    >,
    mut out: ResMut<EditorViewportFov>,
) {
    use renzora_viewport_api::EditorCameraSource;
    let source = vp_settings
        .as_ref()
        .map(|s| s.camera.editor_camera_source)
        .unwrap_or_default();

    let mut fov = None;
    if source == EditorCameraSource::Selected {
        if let Some(sel) = selection.as_ref().and_then(|s| s.get()) {
            if let Ok((_, Projection::Perspective(p), _)) = scene_cams.get(sel) {
                fov = Some(p.fov);
            }
        }
    }
    if fov.is_none() {
        let mut first = None;
        for (_, proj, is_default) in &scene_cams {
            if let Projection::Perspective(p) = proj {
                if is_default {
                    fov = Some(p.fov);
                    break;
                }
                if first.is_none() {
                    first = Some(p.fov);
                }
            }
        }
        fov = fov.or(first);
    }
    let fov = fov.unwrap_or(std::f32::consts::FRAC_PI_4);
    if out.0 != fov {
        out.0 = fov;
    }
}

/// In `EditorCameraSource::Selected` mode, jump the editor fly-camera to a scene
/// camera's pose the moment it's selected (one-shot per selection change).
fn goto_selected_camera(
    vp_settings: Option<Res<ViewportSettings>>,
    selection: Option<Res<EditorSelection>>,
    scene_cams: Query<&GlobalTransform, With<renzora_scene_api::SceneCamera>>,
    mut orbit: ResMut<OrbitCameraState>,
    mut last: Local<Option<Entity>>,
) {
    use renzora_viewport_api::EditorCameraSource;
    let source = vp_settings
        .as_ref()
        .map(|s| s.camera.editor_camera_source)
        .unwrap_or_default();
    if source != EditorCameraSource::Selected {
        *last = None;
        return;
    }
    let selected = selection.as_ref().and_then(|s| s.get());
    if selected == *last {
        return;
    }
    *last = selected;
    if let Some(e) = selected {
        if let Ok(gt) = scene_cams.get(e) {
            // One line per selection (not per frame) — handy to see when the
            // editor view snaps to a scene camera.
            renzora_log_api::console_info(
                "CameraGoto",
                format!("snapped editor view to selected scene camera {e:?}"),
            );
            let t = gt.compute_transform();
            orbit.set_from_view(t.translation, t.rotation);
        }
    }
}

/// Apply a perspective/orthographic projection to one camera, matching the
/// editor's conventions (seamless ortho↔perspective at the orbit distance,
/// metre-scale FixedVertical ortho). Shared by the focused-camera updater and
/// the secondary-viewport sync.
/// How close to the editor camera geometry is still drawn, in metres. Bevy's
/// default of 0.1 sliced the near side off anything small looked at up close:
/// in a scene built at a tenth of real size, a car's panels vanished from a
/// quarter of a metre away and the view went straight into its interior. Not
/// tied to the orbit distance, since the mouse wheel moves the pivot forward
/// rather than shortening the distance, which is how a close look is usually
/// reached. Bevy's 3D depth is reverse-Z with an infinite far plane, so a near
/// plane this close costs no visible depth precision.
const EDITOR_NEAR_CLIP: f32 = 0.01;

/// Whether `projection` already is what [`apply_projection`] would make it.
///
/// Callers check this before taking the projection mutably. Writing it
/// through a mutable reference marks it changed even when every value is the
/// same, and the viewport reads a changed projection as the camera moving: it
/// was written every frame for every viewport camera, so the viewport never
/// idled and rendered the whole scene each frame with nothing moving.
fn projection_matches(
    projection: &Projection,
    mode: ProjectionMode,
    distance: f32,
    aspect: f32,
    fov: f32,
) -> bool {
    match (mode, projection) {
        (ProjectionMode::Perspective, Projection::Perspective(p)) => {
            p.aspect_ratio == aspect && p.near == EDITOR_NEAR_CLIP && p.far == 100_000.0 && p.fov == fov
        }
        (ProjectionMode::Orthographic, Projection::Orthographic(o)) => {
            let viewport_height = 2.0 * distance * (fov * 0.5).tan();
            o.scale == 1.0
                && matches!(
                    o.scaling_mode,
                    bevy::camera::ScalingMode::FixedVertical { viewport_height: h } if h == viewport_height
                )
        }
        _ => false,
    }
}

fn apply_projection(
    projection: &mut Projection,
    mode: ProjectionMode,
    distance: f32,
    aspect: f32,
    fov: f32,
) {
    match mode {
        ProjectionMode::Perspective => {
            if !matches!(*projection, Projection::Perspective(_)) {
                *projection = Projection::Perspective(PerspectiveProjection {
                    fov,
                    aspect_ratio: aspect,
                    near: EDITOR_NEAR_CLIP,
                    far: 100_000.0,
                    ..default()
                });
            } else if let Projection::Perspective(ref mut persp) = *projection {
                persp.aspect_ratio = aspect;
                persp.near = EDITOR_NEAR_CLIP;
                persp.far = 100_000.0;
                persp.fov = fov;
            }
        }
        ProjectionMode::Orthographic => {
            // Match the perspective FOV at the orbit-focus distance so the
            // toggle is seamless: ortho's vertical world extent =
            // 2 * distance * tan(fov / 2). `default_3d()` ships with a
            // pixel-units scaling mode, which makes scale=1 mean "1 pixel
            // per world unit" — useless for a metre-scale 3D scene.
            // FixedVertical pins the visible world-height directly in
            // metres, independent of viewport pixel size.
            let viewport_height = 2.0 * distance * (fov * 0.5).tan();
            if !matches!(*projection, Projection::Orthographic(_)) {
                let mut ortho = OrthographicProjection::default_3d();
                ortho.scaling_mode = bevy::camera::ScalingMode::FixedVertical { viewport_height };
                ortho.scale = 1.0;
                ortho.far = 100_000.0;
                ortho.near = -100_000.0;
                *projection = Projection::Orthographic(ortho);
            } else if let Projection::Orthographic(ref mut ortho) = *projection {
                ortho.scaling_mode = bevy::camera::ScalingMode::FixedVertical { viewport_height };
                ortho.scale = 1.0;
            }
        }
    }
}

/// Update the focused camera's projection based on orbit state.
fn update_camera_projection(
    orbit: Res<OrbitCameraState>,
    viewport: Option<Res<ViewportState>>,
    fov: Res<EditorViewportFov>,
    mut camera_query: Query<&mut Projection, With<EditorCamera>>,
) {
    if !orbit.is_changed() && !fov.is_changed() {
        return;
    }

    let Ok(mut projection) = camera_query.single_mut() else {
        return;
    };

    let aspect = viewport
        .as_ref()
        .filter(|v| v.screen_size.x > 0.0 && v.screen_size.y > 0.0)
        .map(|v| v.screen_size.x / v.screen_size.y)
        .unwrap_or(16.0 / 9.0);

    if !projection_matches(&projection, orbit.projection_mode, orbit.distance, aspect, fov.0) {
        apply_projection(&mut projection, orbit.projection_mode, orbit.distance, aspect, fov.0);
    }
}

// ── Multi-viewport plumbing ─────────────────────────────────────────────────
//
// The editor keeps one singleton `OrbitCameraState` (and the `EditorCamera`
// marker) representing whichever viewport the user is focused on, so the whole
// existing single-camera controller / gizmo / overlay stack "just works" on the
// focused view. These systems mirror the focused slot in and out of that
// singleton and drive the other slots' cameras directly from their stored orbit.

/// Move the `EditorCamera` marker onto the focused viewport's camera (and off
/// the others) so every `With<EditorCamera>` system targets the focused view.
/// Runs in `PreUpdate` so the structural change is flushed before the `Update`
/// controller/gizmo systems read it.
fn relocate_editor_camera_marker(
    viewports: Res<renzora_viewport_api::Viewports>,
    cameras: Query<(Entity, &ViewportCamera, Has<EditorCamera>)>,
    mut commands: Commands,
) {
    let focused = viewports.focused;
    for (entity, vc, has_marker) in cameras.iter() {
        let want = vc.0 == focused;
        if want && !has_marker {
            commands.entity(entity).insert(EditorCamera);
        } else if !want && has_marker {
            commands.entity(entity).remove::<EditorCamera>();
        }
    }
}

/// Move the `EditorCamera2d` marker onto the focused viewport's 2D camera (and
/// off the others) so every `With<EditorCamera2d>` system — the 2D picker, grid,
/// rulers, tile/sprite tools — targets the focused view. The 2D sibling of
/// [`relocate_editor_camera_marker`]; runs in the same `PreUpdate` step so the
/// structural change is flushed before the `Update` 2D controller/tool systems
/// read it. Each slot's 2D camera keeps rendering its own image regardless of
/// the marker (that's `is_active` + `RenderTarget`, not this) — the marker only
/// decides which one the single-camera tool stack drives.
fn relocate_editor_2d_marker(
    viewports: Res<renzora_viewport_api::Viewports>,
    cameras: Query<(Entity, &renzora_scene_api::ViewportCamera2d, Has<renzora_scene_api::EditorCamera2d>)>,
    mut commands: Commands,
) {
    let focused = viewports.focused;
    for (entity, vc, has_marker) in cameras.iter() {
        let want = vc.0 == focused;
        if want && !has_marker {
            commands.entity(entity).insert(renzora_scene_api::EditorCamera2d);
        } else if !want && has_marker {
            commands
                .entity(entity)
                .remove::<renzora_scene_api::EditorCamera2d>();
        }
    }
}

/// Tracks the slot currently bound to the singleton `OrbitCameraState` and the
/// last value mirrored out.
///
/// `active` is set by `mirror_in` and used by `mirror_out` so the write-back
/// always targets the *same* slot that was loaded — even if `Viewports.focused`
/// changes mid-frame (the focus resolver runs in another crate and the
/// scheduler may interleave it between `mirror_in` and `mirror_out`). Without
/// this, hovering a viewport would copy the previous view's angle into it.
///
/// `last_*` lets `mirror_in` tell an *external* write of the singleton (scene
/// load / tab switch / reset) apart from the value the mirror round-trips.
#[derive(Resource, Default)]
struct OrbitMirror {
    active: usize,
    last_active: usize,
    focus: Vec3,
    distance: f32,
    yaw: f32,
    pitch: f32,
    initialized: bool,
}

/// Load the focused slot's orbit into the singleton `OrbitCameraState` at the
/// start of the camera update, so the controller edits the focused view.
///
/// If something outside the camera loop changed the singleton since the last
/// mirror-out (e.g. a scene/tab switch restoring a saved camera), that change
/// is adopted into the focused slot instead of being overwritten.
fn mirror_focused_orbit_in(
    viewports: Res<renzora_viewport_api::Viewports>,
    mut orbit: ResMut<OrbitCameraState>,
    mut mirror: ResMut<OrbitMirror>,
) {
    use renzora_viewport_api::VIEWPORT_COUNT;
    let focused = viewports.focused.min(VIEWPORT_COUNT - 1);
    let externally_changed = mirror.initialized
        && mirror.last_active == focused
        && (orbit.focus != mirror.focus
            || orbit.distance != mirror.distance
            || orbit.yaw != mirror.yaw
            || orbit.pitch != mirror.pitch);
    // Lock the write-back target to the slot we're about to edit this frame.
    mirror.active = focused;
    if externally_changed {
        // Keep the external value; mirror-out will persist it to the slot.
        return;
    }
    if let Some(slot) = viewports.slots.get(focused) {
        // Only the placement fields are per-view; projection mode stays shared
        // (driven by the header), so leave `orbit.projection_mode` alone. Avoid
        // a spurious change-tick when the value already matches.
        if orbit.focus != slot.focus
            || orbit.distance != slot.distance
            || orbit.yaw != slot.yaw
            || orbit.pitch != slot.pitch
        {
            orbit.focus = slot.focus;
            orbit.distance = slot.distance;
            orbit.yaw = slot.yaw;
            orbit.pitch = slot.pitch;
        }
    }
}

/// Write the (possibly edited) singleton orbit back to the slot that
/// `mirror_in` loaded this frame, so the focused view's angle persists and a
/// mid-frame focus change can't redirect the write to the wrong slot.
fn mirror_focused_orbit_out(
    orbit: Res<OrbitCameraState>,
    mut viewports: ResMut<renzora_viewport_api::Viewports>,
    mut mirror: ResMut<OrbitMirror>,
) {
    use renzora_viewport_api::VIEWPORT_COUNT;
    let active = mirror.active.min(VIEWPORT_COUNT - 1);
    // Written only when different: an unconditional write marked `Viewports`
    // changed every frame, which kept every system gated on it awake.
    let stale = viewports.slots.get(active).is_some_and(|slot| {
        slot.focus != orbit.focus
            || slot.distance != orbit.distance
            || slot.yaw != orbit.yaw
            || slot.pitch != orbit.pitch
    });
    if stale {
        if let Some(slot) = viewports.slots.get_mut(active) {
            slot.focus = orbit.focus;
            slot.distance = orbit.distance;
            slot.yaw = orbit.yaw;
            slot.pitch = orbit.pitch;
        }
    }
    mirror.last_active = active;
    mirror.focus = orbit.focus;
    mirror.distance = orbit.distance;
    mirror.yaw = orbit.yaw;
    mirror.pitch = orbit.pitch;
    mirror.initialized = true;
}

/// Drive every *non-focused* viewport camera's transform + projection from its
/// stored slot orbit. The focused camera is handled by the regular controller
/// path, so it's skipped here to avoid double-writes.
fn apply_secondary_viewport_cameras(
    viewports: Res<renzora_viewport_api::Viewports>,
    vp_settings: Option<Res<ViewportSettings>>,
    fov: Res<EditorViewportFov>,
    play_mode: Option<Res<renzora_project_api::PlayModeState>>,
    mut cameras: Query<(&ViewportCamera, &mut Transform, &mut Projection), Without<PlayModeCamera>>,
) {
    // During play the viewport camera is driven to the game camera's pose by
    // `drive_editor_camera_in_play` — don't fight it by re-applying orbit poses.
    if play_mode.as_ref().is_some_and(|pm| pm.is_in_play_mode()) {
        return;
    }
    let focused = viewports.focused;
    let mode = match vp_settings.map(|s| s.projection_mode).unwrap_or_default() {
        VpProjectionMode::Perspective => ProjectionMode::Perspective,
        VpProjectionMode::Orthographic => ProjectionMode::Orthographic,
    };
    let _ = focused;
    for (vc, mut transform, mut projection) in cameras.iter_mut() {
        let Some(slot) = viewports.slots.get(vc.0) else {
            continue;
        };
        let orbit = OrbitCameraState {
            focus: slot.focus,
            distance: slot.distance,
            yaw: slot.yaw,
            pitch: slot.pitch,
            projection_mode: mode,
        };
        // Drive *every* viewport camera from its own slot (not just the
        // non-focused ones). The focused slot is kept up to date by the
        // controller via `mirror_focused_orbit_out`, so the focused camera
        // still tracks live input — but no camera ever reads a shared value,
        // which makes it structurally impossible for the views to converge.
        //
        // Written only when different: this runs every frame, and an
        // unconditional write marked every viewport camera as moved, which
        // kept render-on-change from ever idling.
        transform.set_if_neq(orbit.calculate_transform());
        if !projection_matches(&projection, mode, slot.distance, slot.aspect(), fov.0) {
            apply_projection(&mut projection, mode, slot.distance, slot.aspect(), fov.0);
        }
    }
}

/// Apply orbit transform when the resource is replaced (e.g. after scene load).
fn apply_orbit_on_change(
    orbit: Res<OrbitCameraState>,
    mut cameras: Query<&mut Transform, (With<EditorCamera>, Without<PlayModeCamera>)>,
) {
    if !orbit.is_changed() {
        return;
    }
    for mut transform in &mut cameras {
        transform.set_if_neq(orbit.calculate_transform());
    }
}

/// Copy orbit yaw/pitch/distance into the shared snapshot so the viewport's axis
/// gizmo and height ruler can read them.
fn sync_orbit_snapshot(orbit: Res<OrbitCameraState>, mut snapshot: ResMut<CameraOrbitSnapshot>) {
    if orbit.is_changed() {
        snapshot.yaw = orbit.yaw;
        snapshot.pitch = orbit.pitch;
        snapshot.distance = orbit.distance;
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;
    use std::f32::consts::FRAC_PI_4;

    /// The view a scene saves comes back as it went in.
    #[test]
    fn a_saved_orbit_round_trips() {
        let orbit = OrbitCameraState {
            focus: Vec3::new(1.0, 2.0, 3.0),
            distance: 12.0,
            yaw: 0.7,
            pitch: -0.2,
            projection_mode: ProjectionMode::Orthographic,
        };
        let back = OrbitCameraState::from_saved(&orbit.to_saved());
        assert_eq!(back.focus, orbit.focus);
        assert_eq!(back.distance, orbit.distance);
        assert_eq!((back.yaw, back.pitch), (orbit.yaw, orbit.pitch));
        assert_eq!(back.projection_mode, ProjectionMode::Orthographic);
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    // ── framing (F) ──────────────────────────────────────────────────────────

    /// Framing is scale-independent: a bigger object is framed from further
    /// back, in exact proportion, so a chair and a cathedral both fill the
    /// viewport the same way. This is the whole point of fitting to bounds
    /// rather than re-centring, which is what F did before.
    #[test]
    fn framing_distance_scales_with_the_object() {
        let mut small = OrbitCameraState::default();
        small.frame_on(Vec3::ZERO, 1.0, FRAC_PI_4);

        let mut large = OrbitCameraState::default();
        large.frame_on(Vec3::ZERO, 10.0, FRAC_PI_4);

        assert!(close(large.distance, small.distance * 10.0));
    }

    /// The object has to actually fit: at the fitted distance its bounding
    /// sphere must lie inside the frustum's height, with the margin to spare.
    #[test]
    fn a_framed_object_fits_in_the_frame() {
        for fov in [0.4f32, FRAC_PI_4, 1.2] {
            for radius in [0.05f32, 1.0, 250.0] {
                let mut orbit = OrbitCameraState::default();
                orbit.frame_on(Vec3::ZERO, radius, fov);
                // Half the frustum's height at the focus plane.
                let half_height = orbit.distance * (fov * 0.5).tan();
                assert!(
                    half_height > radius,
                    "radius {radius} at fov {fov} did not fit: half height {half_height}"
                );
            }
        }
    }

    /// F centres on the bounds, not on the entity's origin, and looks from near
    /// the object's own horizon. A model whose origin sits at its feet — most
    /// imported ones — would otherwise be framed on the ground under it.
    #[test]
    fn framing_centres_on_the_bounds_and_looks_side_on() {
        let mut orbit = OrbitCameraState {
            pitch: 1.4,
            ..default()
        };
        let center = Vec3::new(2.0, 5.0, -3.0);
        orbit.frame_on(center, 2.0, FRAC_PI_4);

        assert_eq!(orbit.focus, center);
        assert!(close(orbit.pitch, FRAME_PITCH));
        assert!(orbit.pitch < 0.4, "F should look from nearer the side");
    }

    /// A selection with no size must not put the camera inside itself. Zero
    /// radius fits at zero distance, which is a blank viewport.
    #[test]
    fn a_sizeless_selection_keeps_the_camera_outside_it() {
        let mut orbit = OrbitCameraState::default();
        orbit.frame_on(Vec3::ZERO, 0.0, FRAC_PI_4);
        assert!(orbit.distance >= MIN_FRAME_DISTANCE);
    }

    // ── orbit → position ─────────────────────────────────────────────────────

    /// The defining invariant of an orbit camera: wherever it swings to, it
    /// stays exactly `distance` from the focus.
    #[test]
    fn the_camera_always_sits_its_distance_from_the_focus() {
        for yaw in [-3.0f32, -1.0, 0.0, 0.7, 2.5] {
            for pitch in [-1.5f32, -0.4, 0.0, 0.4, 1.5] {
                let orbit = OrbitCameraState {
                    focus: Vec3::new(3.0, -2.0, 8.0),
                    distance: 12.5,
                    yaw,
                    pitch,
                    ..default()
                };
                let d = orbit.calculate_position().distance(orbit.focus);
                assert!(close(d, 12.5), "yaw {yaw} pitch {pitch} gave distance {d}");
            }
        }
    }

    #[test]
    fn zero_pitch_puts_the_camera_level_with_its_focus() {
        let orbit = OrbitCameraState {
            focus: Vec3::new(0.0, 5.0, 0.0),
            distance: 3.0,
            yaw: 1.2,
            pitch: 0.0,
            ..default()
        };
        assert!(close(orbit.calculate_position().y, 5.0));
    }

    #[test]
    fn positive_pitch_lifts_the_camera_above_the_focus() {
        let base = OrbitCameraState { distance: 10.0, yaw: 0.0, pitch: 0.0, ..default() };
        let raised = OrbitCameraState { pitch: 0.9, ..base.clone() };
        let lowered = OrbitCameraState { pitch: -0.9, ..base.clone() };
        assert!(raised.calculate_position().y > base.calculate_position().y);
        assert!(lowered.calculate_position().y < base.calculate_position().y);
    }

    /// Yaw is the horizontal swing, so it must move the camera in XZ and leave
    /// its height alone.
    #[test]
    fn yaw_swings_the_camera_horizontally_only() {
        let a = OrbitCameraState { distance: 6.0, yaw: 0.0, pitch: 0.3, ..default() };
        let b = OrbitCameraState { yaw: 1.4, ..a.clone() };
        let (pa, pb) = (a.calculate_position(), b.calculate_position());
        assert!(close(pa.y, pb.y), "yaw changed the camera's height");
        assert!(pa.xz().distance(pb.xz()) > 0.1, "yaw did not move the camera");
    }

    #[test]
    fn the_transform_looks_back_at_the_focus() {
        let orbit = OrbitCameraState {
            focus: Vec3::new(1.0, 2.0, 3.0),
            distance: 7.0,
            yaw: 0.8,
            pitch: 0.5,
            ..default()
        };
        let transform = orbit.calculate_transform();
        let to_focus = (orbit.focus - transform.translation).normalize();
        let forward = (transform.rotation * Vec3::NEG_Z).normalize();
        assert!(
            to_focus.dot(forward) > 0.999,
            "the camera is not aimed at its focus"
        );
    }

    // ── zoom and orbit clamps ────────────────────────────────────────────────

    #[test]
    fn zooming_in_shortens_the_distance_and_out_lengthens_it() {
        let mut orbit = OrbitCameraState { distance: 10.0, ..default() };
        orbit.zoom(3.0);
        assert!(close(orbit.distance, 7.0));
        orbit.zoom(-2.0);
        assert!(close(orbit.distance, 9.0));
    }

    /// A distance of zero puts the camera on its own focus, and `looking_at`
    /// then has no direction to build a rotation from — the view flips or goes
    /// NaN. The floor is what stops a fast scroll doing that.
    #[test]
    fn zoom_never_reaches_the_focus_point() {
        let mut orbit = OrbitCameraState { distance: 1.0, ..default() };
        orbit.zoom(1000.0);
        assert!(orbit.distance >= 0.1, "distance collapsed to {}", orbit.distance);
        assert!(orbit.calculate_transform().rotation.is_finite());
    }

    /// Pitch is clamped short of ±π/2. At exactly straight-up the focus→camera
    /// vector is parallel to the Y-up reference and `looking_at` degenerates.
    #[test]
    fn orbiting_cannot_pitch_past_the_poles() {
        let mut orbit = OrbitCameraState { pitch: 0.0, ..default() };
        orbit.orbit(0.0, 100.0);
        assert!(orbit.pitch <= 1.5);
        assert!(orbit.pitch < std::f32::consts::FRAC_PI_2);

        orbit.orbit(0.0, -100.0);
        assert!(orbit.pitch >= -1.5);
        assert!(orbit.pitch > -std::f32::consts::FRAC_PI_2);
    }

    /// Yaw deliberately is NOT clamped — it wraps forever, so dragging round and
    /// round keeps spinning instead of hitting a wall.
    #[test]
    fn yaw_accumulates_without_a_limit() {
        let mut orbit = OrbitCameraState { yaw: 0.0, ..default() };
        for _ in 0..10 {
            orbit.orbit(1.0, 0.0);
        }
        assert!(close(orbit.yaw, 10.0));
    }

    #[test]
    fn focusing_moves_the_pivot_and_keeps_the_distance() {
        let mut orbit = OrbitCameraState { distance: 5.0, ..default() };
        orbit.focus_on(Vec3::new(9.0, 1.0, -4.0));
        assert_eq!(orbit.focus, Vec3::new(9.0, 1.0, -4.0));
        assert!(close(orbit.distance, 5.0));
        assert!(close(orbit.calculate_position().distance(orbit.focus), 5.0));
    }

    // ── set_from_view: the "go to camera preset" path ────────────────────────

    /// The round trip that matters: aim the orbit at a pose the orbit itself
    /// produced, and it must land back on the same angles. This is what "go to
    /// camera preset" relies on, and a sign error here sends the editor view
    /// somewhere unrelated to the preset.
    #[test]
    fn set_from_view_round_trips_a_pose_the_orbit_produced() {
        for (yaw, pitch) in [(0.0f32, 0.0f32), (0.7, 0.4), (-2.1, -0.9), (3.0, 1.2)] {
            let source = OrbitCameraState {
                focus: Vec3::new(2.0, 3.0, -1.0),
                distance: 8.0,
                yaw,
                pitch,
                ..default()
            };
            let transform = source.calculate_transform();

            let mut restored = OrbitCameraState { distance: 8.0, ..default() };
            restored.set_from_view(transform.translation, transform.rotation);

            assert!(close(restored.pitch, pitch), "pitch {pitch} -> {}", restored.pitch);
            assert!(
                close(restored.yaw.sin(), yaw.sin()) && close(restored.yaw.cos(), yaw.cos()),
                "yaw {yaw} -> {}",
                restored.yaw
            );
            assert!(
                restored.focus.distance(source.focus) < 1e-3,
                "focus {:?} -> {:?}",
                source.focus,
                restored.focus
            );
        }
    }

    /// The focus is placed `distance` ahead of the camera so a following orbit
    /// or zoom pivots around what the user is looking at, not around wherever
    /// the old focus happened to be.
    #[test]
    fn set_from_view_places_the_focus_ahead_of_the_camera() {
        let mut orbit = OrbitCameraState { distance: 4.0, ..default() };
        let at = Vec3::new(0.0, 0.0, 10.0);
        orbit.set_from_view(at, Quat::IDENTITY); // facing -Z

        assert!(close(orbit.focus.z, 6.0), "focus landed at {:?}", orbit.focus);
        assert!(close(orbit.calculate_position().distance(orbit.focus), 4.0));
    }

    /// Roll is dropped on purpose — the orbit camera is always Y-up. A rolled
    /// input must still produce a level view rather than a tilted horizon.
    #[test]
    fn set_from_view_discards_roll() {
        let mut rolled = OrbitCameraState { distance: 4.0, ..default() };
        let roll = Quat::from_rotation_z(0.9);
        rolled.set_from_view(Vec3::ZERO, roll);

        let mut level = OrbitCameraState { distance: 4.0, ..default() };
        level.set_from_view(Vec3::ZERO, Quat::IDENTITY);

        assert!(close(rolled.yaw, level.yaw));
        assert!(close(rolled.pitch, level.pitch));
    }

    /// A zero rotation quaternion normalizes to nothing. Writing NaN angles from
    /// it would poison the orbit for the rest of the session.
    #[test]
    fn set_from_view_ignores_a_degenerate_rotation() {
        let mut orbit = OrbitCameraState { yaw: 0.5, pitch: 0.25, ..default() };
        orbit.set_from_view(Vec3::ONE, Quat::from_xyzw(0.0, 0.0, 0.0, 0.0));
        assert!(close(orbit.yaw, 0.5));
        assert!(close(orbit.pitch, 0.25));
    }

    #[test]
    fn set_from_view_clamps_a_straight_down_view_to_the_pitch_limit() {
        let mut orbit = OrbitCameraState { distance: 4.0, ..default() };
        orbit.set_from_view(Vec3::ZERO, Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2));
        assert!(orbit.pitch <= 1.5 && orbit.pitch >= -1.5);
        assert!(orbit.calculate_transform().rotation.is_finite());
    }

    // ── drag cursor warping ──────────────────────────────────────────────────

    /// Wayland rejects `set_cursor_position` unless the grab is `Locked`, but
    /// the drag deliberately runs `Confined` there. The old code called it
    /// every frame anyway, and through the release tail too, so Bevy logged
    /// "cursor position can be set only for locked cursor" for each one.
    #[test]
    fn a_wayland_drag_never_warps_the_pointer() {
        for dragging in [true, false] {
            for raw_seen in [true, false] {
                assert!(
                    !drag_warps_cursor(true, dragging, raw_seen, DRAG_GRAB_MODE),
                    "Wayland warped: dragging={dragging} raw={raw_seen}"
                );
            }
        }
    }

    /// X11 and Windows confine the pointer to the window and then recentre it
    /// every frame while dragging, and once more in the release tail, but only
    /// for a drag whose deltas come from raw motion: a warp there would erase
    /// the cursor-position fallback's own measurement.
    #[test]
    fn a_confined_drag_warps_only_while_raw_motion_arrives() {
        assert!(drag_warps_cursor(
            false,
            true,
            true,
            CursorGrabMode::Confined
        ));
        assert!(!drag_warps_cursor(
            false,
            true,
            false,
            CursorGrabMode::Confined
        ));
        // The release tail, the state the system actually passes for the
        // `RELEASE_HOLD_FRAMES` after mouse-up.
        assert!(drag_warps_cursor(
            false,
            false,
            true,
            CursorGrabMode::Confined
        ));
        assert!(!drag_warps_cursor(
            false,
            false,
            false,
            CursorGrabMode::Confined
        ));
    }

    /// macOS locks the pointer, so it is recentred only in the release tail:
    /// the one warp that re-associates the hardware mouse after the lock is
    /// dropped. A press released without moving still needs it.
    #[test]
    fn a_locked_drag_warps_only_on_release() {
        assert!(!drag_warps_cursor(
            false,
            true,
            true,
            CursorGrabMode::Locked
        ));
        assert!(drag_warps_cursor(
            false,
            false,
            false,
            CursorGrabMode::Locked
        ));
    }

    // ── projection mode ──────────────────────────────────────────────────────

    #[test]
    fn toggling_the_projection_twice_returns_to_the_start() {
        assert_eq!(ProjectionMode::Perspective.toggle(), ProjectionMode::Orthographic);
        assert_eq!(ProjectionMode::Orthographic.toggle(), ProjectionMode::Perspective);
        assert_eq!(ProjectionMode::default().toggle().toggle(), ProjectionMode::default());
    }

    #[test]
    fn defaults_are_a_usable_starting_view() {
        let orbit = OrbitCameraState::default();
        assert!(orbit.distance > 0.1, "the default view must not start inside its focus");
        assert!(orbit.pitch.abs() <= 1.5);
        assert_eq!(orbit.projection_mode, ProjectionMode::Perspective);

        let settings = CameraSettings::default();
        assert!(settings.move_speed > 0.0);
        assert!(settings.orbit_sensitivity > 0.0);
        assert!(settings.zoom_sensitivity > 0.0);
        assert!(!settings.invert_y);
    }

    // ── viewport FOV resolution ──────────────────────────────────────────────

    fn perspective(fov: f32) -> Projection {
        Projection::Perspective(PerspectiveProjection { fov, ..default() })
    }

    fn fov_world() -> World {
        let mut world = World::new();
        world.init_resource::<EditorViewportFov>();
        world
    }

    #[test]
    fn with_no_scene_camera_the_viewport_keeps_the_default_fov() {
        let mut world = fov_world();
        world.run_system_once(resolve_editor_viewport_fov).unwrap();
        assert!(close(world.resource::<EditorViewportFov>().0, FRAC_PI_4));
    }

    #[test]
    fn a_lone_scene_cameras_fov_is_mirrored() {
        let mut world = fov_world();
        world.spawn((renzora_scene_api::SceneCamera, perspective(1.1)));
        world.run_system_once(resolve_editor_viewport_fov).unwrap();
        assert!(close(world.resource::<EditorViewportFov>().0, 1.1));
    }

    /// With several cameras in a scene, the one marked default is the one the
    /// game boots into — so it is the one the editor viewport should match,
    /// regardless of spawn order.
    #[test]
    fn the_default_camera_wins_over_the_others() {
        let mut world = fov_world();
        world.spawn((renzora_scene_api::SceneCamera, perspective(0.5)));
        world.spawn((renzora_scene_api::SceneCamera, renzora_scene_api::DefaultCamera, perspective(1.3)));
        world.spawn((renzora_scene_api::SceneCamera, perspective(0.9)));
        world.run_system_once(resolve_editor_viewport_fov).unwrap();
        assert!(close(world.resource::<EditorViewportFov>().0, 1.3));
    }

    /// An orthographic camera has no FOV to mirror; it must be skipped rather
    /// than treated as zero, which would collapse the viewport's frustum.
    #[test]
    fn orthographic_scene_cameras_are_skipped() {
        let mut world = fov_world();
        world.spawn((
            renzora_scene_api::SceneCamera,
            Projection::Orthographic(OrthographicProjection::default_3d()),
        ));
        world.run_system_once(resolve_editor_viewport_fov).unwrap();
        assert!(close(world.resource::<EditorViewportFov>().0, FRAC_PI_4));
    }

    /// Scrolling toward a surface closes half the gap a notch rather than
    /// passing through it, steps as before when it is far away or there is
    /// nothing ahead, and goes through once all but touching it.
    #[test]
    fn scrolling_slows_down_toward_a_surface() {
        assert!(close(scroll_step_toward_surface(2.0, None), 2.0));
        assert!(close(scroll_step_toward_surface(2.0, Some(100.0)), 2.0));
        assert!(close(scroll_step_toward_surface(2.0, Some(1.0)), 0.5));
        assert!(close(scroll_step_toward_surface(2.0, Some(0.01)), 2.0));
    }

    /// A close look at something small keeps its near side: the editor's
    /// projection replaces Bevy's 0.1 m near plane, whether it builds the
    /// projection or updates one already there.
    #[test]
    fn the_editor_camera_draws_geometry_a_few_centimetres_away() {
        let mut built = Projection::Orthographic(OrthographicProjection::default_3d());
        apply_projection(&mut built, ProjectionMode::Perspective, 1.0, 1.5, FRAC_PI_4);
        let mut updated = Projection::Perspective(PerspectiveProjection::default());
        apply_projection(&mut updated, ProjectionMode::Perspective, 1.0, 1.5, FRAC_PI_4);
        for projection in [built, updated] {
            let Projection::Perspective(perspective) = projection else {
                panic!("a perspective projection");
            };
            assert!(perspective.near <= 0.02, "near plane at {} m", perspective.near);
        }
    }

    /// Once applied, the projection matches, so the per-frame systems leave it
    /// alone and the viewport can idle. If `projection_matches` drifted from
    /// what `apply_projection` writes, every frame would rewrite the camera.
    #[test]
    fn an_applied_projection_matches_so_it_is_not_rewritten() {
        for mode in [ProjectionMode::Perspective, ProjectionMode::Orthographic] {
            let mut projection = Projection::Perspective(PerspectiveProjection::default());
            assert!(!projection_matches(&projection, mode, 4.0, 1.5, FRAC_PI_4));
            apply_projection(&mut projection, mode, 4.0, 1.5, FRAC_PI_4);
            assert!(projection_matches(&projection, mode, 4.0, 1.5, FRAC_PI_4), "{mode:?}");
            assert!(
                !projection_matches(&projection, mode, 4.0, 1.8, std::f32::consts::FRAC_PI_3),
                "{mode:?}"
            );
        }
    }
}
