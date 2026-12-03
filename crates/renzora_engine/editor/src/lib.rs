//! Editor-only half of `renzora_engine` (the dual-mode crate split).
//!
//! `renzora_engine` compiles lean — no `editor` cargo feature — so its
//! game-startup code is always present and branches at RUNTIME on
//! `renzora_project_api::EditorSession`. The editor-only pieces that used to live behind
//! `#[cfg(feature = "editor")]` in `renzora_engine` moved here: the editor
//! camera lifecycle, the save-scene observer, the 2D selection auto-view-switch,
//! and the native (ember) crash-report overlay.
//!
//! [`EngineEditorPlugin`] registers via `renzora::add!(.., Editor)`. The editor
//! bundle (`renzora_editor`) links this crate as an rlib and replays its
//! Editor-scope registration at dlopen; the lean runtime never links it.

use bevy::prelude::*;

mod crash_overlay;
mod streaming_panel;

/// Editor-scope companion to `renzora_engine::RuntimePlugin`. Adds the editor
/// camera lifecycle, the save-scene observer, the 2D selection auto-view-switch,
/// and the crash-report overlay.
#[derive(Default)]
pub struct EngineEditorPlugin;

impl Plugin for EngineEditorPlugin {
    fn build(&self, app: &mut App) {
        info!("[editor] EngineEditorPlugin");
        use renzora_engine::camera;

        // Editor camera spawn is deferred until the loading screen hands off to
        // the editor view (`OnEnter(SplashState::Editor)`). By then a project is
        // loaded and `ResolvedRenderingMode` reflects its choice, so the camera
        // attaches the right prepass at spawn time. Bevy 0.18 specializes the
        // prepass pipeline at first render, so the attachments must be correct
        // *at spawn* — they can't be retrofitted. `OnEnter(Editor)` is the only
        // place both conditions hold (the long-form rationale lived in
        // renzora_engine before the split).
        app.init_resource::<renzora_viewport_api::EditorCameraMatrix>()
            .init_resource::<LastSelectionForView2dSwitch>()
            .add_systems(
                OnEnter(renzora_project_api::SplashState::Editor),
                (
                    // MUST run before camera spawn — updates ResolvedRenderingMode
                    // from the loaded project so the camera attaches the right
                    // prepass attachments at spawn time.
                    renzora_engine::sync_rendering_mode_from_project,
                    camera::spawn_editor_camera,
                    camera::spawn_editor_2d_camera,
                )
                    .chain(),
            )
            // …and torn down on the way out, because the spawn above is
            // unconditional and `OnEnter(Editor)` fires again every time a
            // project is reopened (Editor → Splash → Loading → Editor, via the
            // File menu's New/Open Project). Without this, each reopen left the
            // previous project's cameras alive beside the new ones: the scene
            // still rendered, because one of them still held the slot's render
            // target, but the ~45 systems that query `With<EditorCamera>` —
            // orbit navigation, gizmo hover, click-to-select — then saw two and
            // acted on the wrong one. The visible symptom was a viewport you
            // could see but neither move nor click in, while the hierarchy and
            // every UI button kept working.
            //
            // A guard on the spawn instead ("don't spawn if one exists") would
            // stop the duplication but keep the *old* cameras, and the comment
            // above is the reason that is wrong: prepass attachments are
            // specialized at first render and cannot be retrofitted, so a
            // project that switches Forward↔Deferred needs cameras built fresh
            // against the mode it just loaded.
            //
            // `despawn_scene_entities` cannot do this job either — it excludes
            // `EditorCamera` and `HideInHierarchy` on purpose, so a scene clear
            // deliberately preserves exactly these entities.
            .add_systems(OnExit(renzora_project_api::SplashState::Editor), despawn_editor_cameras)
            .add_systems(
                Update,
                (
                    camera::sync_2d_camera_targets.run_if(camera::viewport_2d_targets_unbound),
                    camera::sync_viewport_camera_targets.run_if(camera::viewport_targets_unbound),
                    camera::share_sky_to_secondary_viewports,
                    camera::share_ibl_to_secondary_viewports.run_if(camera::primary_ibl_changed),
                    camera::update_editor_camera_matrix.run_if(camera::editor_camera_matrix_stale),
                    // The controller edits the focused 2D camera live; the
                    // per-slot mirror must run after it (and after the one-shot
                    // framing) so it persists the latest framing and drives the
                    // other slots' cameras from their own stored pan/zoom.
                    (
                        camera::editor_2d_camera_controller,
                        camera::frame_2d_default.run_if(camera::viewing_2d),
                        camera::sync_2d_viewport_cameras,
                    )
                        .chain()
                        .in_set(renzora_viewport_api::Camera2dControlSystems),
                    // Exclusive, so its opening comparison is the condition:
                    // skipped outright until the selection moves.
                    auto_switch_view_on_2d_selection.run_if(selection_moved_since_view_switch),
                ),
            );

        // Save-scene event from the editor.
        app.add_observer(on_save_current_scene);

        // Native (ember) crash-report overlay — surfaces the previous session's
        // crash while in the editor. The runtime-side `CrashReportPlugin` (in
        // renzora_engine) owns the panic hook and the `CrashReportWindowState`
        // this reads.
        // panel-systems-ungated: the crash overlay must appear regardless of which panel is focused
        app.add_systems(
            Update,
            (
                crash_overlay::manage_crash_overlay,
                crash_overlay::crash_overlay_buttons,
            )
                .run_if(in_state(renzora_project_api::SplashState::Editor))
                // The manager is exclusive, a sync point for the schedule even
                // when it returns at once. Both act only while a report is to be
                // shown or the overlay is still up to be torn down.
                .run_if(crash_overlay::crash_overlay_live),
        );

        // Streaming debug panel — snapshot refresh only while the panel is the
        // active tab (hidden panel costs nothing), throttled to 4 Hz.
        {
            use renzora_ember::panel::RegisterPanelContent;
            app.init_resource::<streaming_panel::StreamingDebugSnapshot>()
                .register_panel_content("streaming_debug", true, streaming_panel::build)
                // `systems` applies `panel_active("streaming_debug")` itself — the
                // id no longer has to be repeated here, so it can't drift from the
                // one registered on the line above.
                .systems(
                    Update,
                    streaming_panel::update_streaming_debug_snapshot
                        .run_if(in_state(renzora_project_api::SplashState::Editor))
                        .run_if(bevy::time::common_conditions::on_timer(
                            std::time::Duration::from_millis(250),
                        )),
                );
        }
    }
}


/// Listen for the editor's save-scene event and persist the current scene.
fn on_save_current_scene(_trigger: On<renzora_shell_api::SaveCurrentScene>, mut commands: Commands) {
    commands.queue(|world: &mut World| {
        renzora_engine::scene_io::save_current_scene(world);
    });
}

/// Tracks the last selection processed for auto-view-switching, so the 2D-flip
/// fires on selection *change* only — same pattern the UI auto-switch uses, but
/// kept independent so the two systems don't fight over a shared tracker.
#[derive(Resource, Default)]
pub struct LastSelectionForView2dSwitch(pub Option<Entity>);

/// Run condition for [`auto_switch_view_on_2d_selection`]: the same comparison
/// the system opens with, so it starts only on a frame it would act.
fn selection_moved_since_view_switch(
    selection: Option<Res<renzora_editor_api::EditorSelection>>,
    last: Option<Res<LastSelectionForView2dSwitch>>,
) -> bool {
    selection.and_then(|s| s.get()) != last.and_then(|l| l.0)
}

/// When the selection changes to a 2D entity (Sprite, Camera2d or Node2d), flip
/// the viewport to 2D view. When it changes to an *affirmatively 3D* entity
/// (mesh, 3D camera, light) while we're in 2D view, fall back to 3D. Ambiguous
/// selections — a freshly dropped `SceneInstance` root, an empty group node, a
/// still-loading UI canvas — carry no renderable markers either way and must
/// leave the view alone: treating "not 2D" as "3D" used to yank a 2D project's
/// viewport into 3D every time a scene or UI was dropped into the hierarchy.
/// Other view transitions (3D ↔ UI) are left to the UI auto-switch system or
/// the user.
pub fn auto_switch_view_on_2d_selection(world: &mut World) {
    use renzora_viewport_api::{ViewportSettings, ViewportView};

    let current_sel = world
        .get_resource::<renzora_editor_api::EditorSelection>()
        .and_then(|s| s.get());
    let last_sel = world
        .get_resource::<LastSelectionForView2dSwitch>()
        .map(|l| l.0)
        .unwrap_or(None);
    if current_sel == last_sel {
        return;
    }
    if let Some(mut last) = world.get_resource_mut::<LastSelectionForView2dSwitch>() {
        last.0 = current_sel;
    }
    let Some(entity) = current_sel else { return };

    let is_2d = world.get::<bevy::sprite::Sprite>(entity).is_some()
        || world.get::<Camera2d>(entity).is_some()
        || world.get::<renzora_scene_api::Node2d>(entity).is_some();
    let is_3d = world.get::<Mesh3d>(entity).is_some()
        || world.get::<Camera3d>(entity).is_some()
        || world.get::<DirectionalLight>(entity).is_some()
        || world.get::<PointLight>(entity).is_some()
        || world.get::<SpotLight>(entity).is_some();

    let view = world
        .get_resource::<ViewportSettings>()
        .map(|s| s.viewport_view)
        .unwrap_or_default();
    let target = match (is_2d, view) {
        (true, ViewportView::Two) => return,
        (true, _) => ViewportView::Two,
        (false, ViewportView::Two) if is_3d => ViewportView::Three,
        (false, _) => return,
    };
    if let Some(mut settings) = world.get_resource_mut::<ViewportSettings>() {
        settings.viewport_view = target;
    }
}

/// Despawn every editor viewport camera on the way out of the editor view.
///
/// Both spawners run on `OnEnter(SplashState::Editor)` and both spawn
/// unconditionally, once per viewport slot. That is correct for the *first*
/// entry and wrong for every one after it, because reopening a project passes
/// back through Splash and Loading and enters the editor again. See the comment
/// beside the `OnExit` registration for why this is a teardown rather than a
/// guard on the spawn.
///
/// Matched by `ViewportCamera` / `ViewportCamera2d` rather than by
/// `EditorCamera`, deliberately: only slot 0 carries `EditorCamera`, so keying
/// on that would leave the other slots' cameras behind — the same leak in a
/// quieter form, visible only once a second viewport is docked.
fn despawn_editor_cameras(
    mut commands: Commands,
    cameras: Query<
        Entity,
        Or<(
            With<renzora_scene_api::ViewportCamera>,
            With<renzora_scene_api::ViewportCamera2d>,
        )>,
    >,
) {
    let mut n = 0;
    for entity in &cameras {
        commands.entity(entity).despawn();
        n += 1;
    }
    if n > 0 {
        info!("[editor] despawned {n} viewport camera(s) on leaving the editor view");
    }
}
