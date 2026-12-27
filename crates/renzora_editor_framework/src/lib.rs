//! Renzora Editor — pluggable editor shell with docking panel system.
//!
//! The UI framework (docking, panels, widgets, theme) lives in `renzora_ui`,
//! and the editor's window state (document tabs, toasts, floating panels) in
//! `renzora_shell_api`. This crate adds the Bevy plugin that wires it all
//! together.

pub mod bevy_inspectors;
pub mod camera;
pub mod entity_icons;
#[cfg(not(target_arch = "wasm32"))]
pub mod file_dialog;
pub mod material_thumbnail_registry;
pub mod model_thumbnail_registry;
pub mod scene_thumbnail_registry;
pub mod sdk;
pub mod settings;
pub mod window_chrome;

// The editor's window state, at the `renzora_editor_framework::*` paths it has
// always had. It was a crate of its own, `renzora_ui`, until it moved into the
// shell contract.
pub use renzora_editor_api::AssetDragPayload;
pub use renzora_shell_api::{
    document_tabs, floating, panel, shape_drag, toast, tree, viewport_maximize, DocTabAction, DocTabKind,
    DocumentTab, DocumentTabState, EditorContext, EditorPanel, FloatingPanel, FloatingPanels, PanelLocation,
    PanelRegistry, PendingShapeDrop, ShapeDragPreview, ShapeDragPreviewState, ShapeDragState, Toasts,
    TreeDropZone, ViewportMaximized,
};

// Editor CONTRACT moved into `renzora` core (Operation Merge fold). Re-exported
// here at the SAME `renzora_editor_framework::*` paths so this crate's own framework code
// and the bundle-side panels keep resolving `renzora_editor_framework::FieldDef` /
// `AppEditorExt` / the field macros etc. The field macros now expand to
// `renzora_editor_api::FieldDef` (one shared contract — no `renzora_editor_framework` dependency).
pub use renzora_editor_api::{shortcut_dispatch_system, AppEditorExt, ComponentIconEntry, ComponentIconRegistry, EditorSelection, EntityPreset, FieldDef, FieldType, FieldValue, HierarchyExpandRequests, InspectableComponent, InspectorEntry, InspectorRegistry, NativeInspectorDrawer, NativeInspectorRegistry, SceneStarter, SceneStarterRegistry, ShortcutEntry, ShortcutHandler, ShortcutRegistry, SpawnRegistry, ToolActiveStyle, ToolActivator, ToolEntry, ToolPredicate, ToolSection, ToolbarRegistry};
pub use renzora_scene_api::HierarchyOrder;
pub use renzora_editor_api::{bool_field, color_rgba_field, enum_u32_field, float_field, int_field, string_field, tuple_color_field, vec3_color_field};
pub use material_thumbnail_registry::{
    material_thumb_path, migrate_legacy_thumbnail_cache, thumbnail_cache_dir,
    MaterialThumbnailRegistry,
};
pub use model_thumbnail_registry::{model_thumb_path, ModelThumbnailRegistry};
pub use scene_thumbnail_registry::{scene_thumb_path, SceneThumbnailRegistry};
pub use renzora_editor_api::Inspectable;

/// Late-bound hooks for actions that live in downstream crates the editor
/// framework can't depend on directly (avoids a cycle with `renzora_undo`).
/// Downstream crates install hooks in their `Plugin::build`; the menu /
/// title bar handlers call them when present.
#[derive(bevy::prelude::Resource, Default, Clone)]
pub struct EditorActionHooks {
    pub undo: Option<fn(&mut bevy::prelude::World)>,
    pub redo: Option<fn(&mut bevy::prelude::World)>,
    pub can_undo: Option<fn(&bevy::prelude::World) -> bool>,
    pub can_redo: Option<fn(&bevy::prelude::World) -> bool>,
}

/// Insert this as a resource to request the context-menu plugin open its
/// "Add Component" overlay at a given screen position. Consumed (removed)
/// by the plugin once opened. Lives in the SDK so any panel can fire the
/// request without depending on the plugin crate directly.
#[derive(bevy::prelude::Resource, Clone, Copy, Debug)]
pub struct OpenAddComponentMenuRequest {
    pub screen_pos: bevy::prelude::Vec2,
}
pub use settings::{
    CustomFonts, EditorSettings, ExternalSceneEdits, InspectorExpandDefault, MonoFont,
    SettingsTab, UiFont,
};

// Re-export core marker components so downstream crates can use `renzora_editor_framework::HideInHierarchy` etc.
pub use renzora_project_api::SplashState;
pub use renzora_scene_api::{EditorCamera, EditorLocked, HideInHierarchy};

// Both authored identity components moved into the contract crate so a scene
// save carries them into the runtime; re-exported here because every editor
// crate already reaches for them under this path.
pub use renzora_scene_api::{EntityIcon, EntityLabelColor};
pub use entity_icons::{entity_icon_name, ENTITY_ICON_CHOICES};

// `HierarchyOrder` moved into `renzora` core (re-exported at top of file).

/// One-shot flag set by scene loading code; read and cleared by the
/// hierarchy crate after the tree cache is built. When `true`, the
/// hierarchy will auto-select its top entity (provided the user hasn't
/// already selected something on this scene).
#[derive(Resource, Default)]
pub struct AutoSelectFirstHierarchyEntity(pub bool);

// `HierarchyExpandRequests` moved into `renzora` core (re-exported at top).

pub use renzora_scene_api::EntityGroup;

/// Optional extension filter for the asset browser. When set, only files with
/// these extensions (and folders) appear in the grid/list/tree. Mirrors the
/// `HierarchyFilter` pattern: other crates set this when their workspace
/// becomes active and unset it on leave.
#[derive(Resource, Default, Clone, PartialEq, Eq, Debug)]
pub struct AssetBrowserExtensionFilter(pub Option<Vec<String>>);

/// Filter mode for the hierarchy panel. Other panels can set this to restrict
/// which entities are shown (e.g. UI workspace only shows cameras + canvases).
#[derive(Resource, Default, Clone, PartialEq, Eq, Debug)]
pub enum HierarchyFilter {
    /// Show all entities (default).
    #[default]
    All,
    /// Show only entities that have at least one of the listed component type names.
    /// Component names are matched via Bevy's `AppTypeRegistry`.
    OnlyWithComponents(Vec<&'static str>),
    /// Hide entities that (or whose ancestors) have any of the listed component type names.
    ExcludeDescendantsOf(Vec<&'static str>),
}

// (spawn-registry types re-exported from `renzora` at the top of this file)

/// The tool-mode vocabulary moved to the **contract crate**, next to the
/// `ToolbarRegistry` and `ToolEntry` that already lived there — an editing tool
/// shipped as a plugin needs `ActiveTool::None` to make the built-in picking and
/// gizmo systems disengage, and `EditorCommands` to write to the world from a
/// panel that renders with `&World`. Re-exported so existing paths still resolve.
pub use renzora_editor_api::{ActiveTool, EditorCommands, GizmoMode};

/// Reference frame the transform gizmo operates in — shared so the gizmo and
/// the viewport toolbar toggle agree.
///
/// `World`: handles align to the world axes (X/Y/Z). `Local`: handles align to
/// the selected object's own orientation. Both write back through any parent
/// transform, so the object moves/rotates/scales correctly regardless of how
/// it's nested. Scale is always evaluated along local axes (a non-uniform world
/// scale of a rotated object can't be expressed as a `Transform`), so the
/// toggle only changes the scale gizmo's handle orientation, not its math.
#[derive(bevy::prelude::Resource, Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum GizmoSpace {
    #[default]
    World,
    Local,
}

impl GizmoSpace {
    /// World-space orientation for the gizmo's axes, given the selection's world
    /// rotation. World mode ignores it; Local mode aligns to it.
    pub fn basis(self, world_rotation: bevy::prelude::Quat) -> bevy::prelude::Quat {
        match self {
            Self::World => bevy::prelude::Quat::IDENTITY,
            Self::Local => world_rotation,
        }
    }
}


use bevy::prelude::*;
use renzora_theme::ThemeManager;


/// Whether the editor overlay is active or hidden.
#[derive(States, Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EditorState {
    #[default]
    Active,
    Inactive,
}

/// Mirror [`EditorSelection`]'s internal write counter onto the resource's Bevy
/// change tick, so anything watching the selection with ordinary change
/// detection actually sees a selection change.
///
/// The resource writes through `&self` (an `RwLock`), which by design bypasses
/// change detection entirely — see `EditorSelection::version`. Without this the
/// reactive `bind_*` closures that read `is_selected(..)` subscribe to a tick
/// that never moves, so they run once and are skipped from then on: the row you
/// just deselected keeps its highlight until an unrelated read of its own (its
/// `UiInteraction`, i.e. hovering it) happens to dirty the binding.
///
/// `PreUpdate` rather than `Update` on purpose. Selection writes come from
/// `Update` systems (hierarchy clicks, viewport picking, spawn commands) that
/// have no ordering relationship with the reactive driver, so bumping here
/// makes the latency a predictable single frame instead of "whichever way the
/// scheduler happened to interleave them this time".
/// Drop selected entities that no longer exist.
///
/// An entity id in the selection outlives the entity itself the moment anything
/// despawns it, and the next consumer to call `World::entity` on it panics —
/// which is how saving a `.html` in the code editor took the editor down:
/// rebuilding a UI template despawns every node under the canvas, one of which
/// was selected, and the panic surfaced a frame later inside
/// `ComponentIconRegistry::entity_icon`, a long way from the despawn.
///
/// Central rather than at each despawn site. Every one of them has this problem
/// — deleting from the hierarchy, a scene reload, a model swap, a template
/// rebuild — and only this one place has to be right. `Query<Entity>` with no
/// filter is the aliveness test: `get` is `Ok` exactly when the entity exists.
///
/// The dead are removed and the living kept, rather than clearing outright:
/// deleting one of five selected objects should leave the other four selected.
fn prune_dead_selection(selection: Res<EditorSelection>, alive: Query<Entity>) {
    let current = selection.get_all();
    if current.is_empty() {
        return;
    }
    let live: Vec<Entity> = current
        .iter()
        .copied()
        .filter(|e| alive.get(*e).is_ok())
        .collect();
    if live.len() != current.len() {
        selection.set_multiple(live);
    }
}

fn sync_selection_change_tick(mut selection: ResMut<EditorSelection>, mut last: Local<u64>) {
    let version = selection.version();
    if version != *last {
        *last = version;
        selection.set_changed();
    }
}

/// Apply queued [`EditorCommands`] (panel/inspector actions push closures here).
pub fn drain_editor_commands_native(world: &mut World) {
    let cmds = world
        .get_resource::<EditorCommands>()
        .map(|ec| ec.drain())
        .unwrap_or_default();
    for cmd in cmds {
        cmd(world);
    }
}

/// Plugin that adds the Renzora editor overlay to any Bevy app.
#[derive(Default)]
pub struct RenzoraEditorPlugin;

impl Plugin for RenzoraEditorPlugin {
    fn build(&self, app: &mut App) {
        info!("[editor] RenzoraEditorPlugin");

        app.init_state::<EditorState>()
            .init_resource::<ThemeManager>()
            .init_resource::<PanelRegistry>()
            .init_resource::<renzora_shell_api::ShellPanelRegistry>()
            .init_resource::<FloatingPanels>()
            .init_resource::<DocumentTabState>()
            .init_resource::<renzora_shell_api::EditorContext>()
            .init_resource::<EditorSelection>()
            .init_resource::<EditorCommands>()
            .init_resource::<InspectorRegistry>()
            .init_resource::<SpawnRegistry>()
            .init_resource::<SceneStarterRegistry>()
            .init_resource::<ComponentIconRegistry>()
            .init_resource::<ToolbarRegistry>()
            .init_resource::<ShortcutRegistry>()
            .init_resource::<EditorActionHooks>()
            .init_resource::<MaterialThumbnailRegistry>()
            .init_resource::<ModelThumbnailRegistry>()
            .init_resource::<SceneThumbnailRegistry>()
            .init_resource::<renzora_project_api::IsolationMode>();

        register_builtin_tools(&mut app.world_mut().resource_mut::<ToolbarRegistry>());

        // Unconditional: the selection is read by panels, gizmos and the
        // reactive UI in every editor state, and a missed bump shows up as a
        // stale highlight rather than as an error.
        app.add_systems(PreUpdate, sync_selection_change_tick);
        // Before anything reads the selection this frame — a dead id in it is a
        // panic waiting for the first consumer that calls `World::entity`.
        app.add_systems(PreUpdate, prune_dead_selection.before(sync_selection_change_tick));

        app.add_systems(
            Update,
            shortcut_dispatch_system.run_if(in_state(SplashState::Editor)),
        );


        // Mirror the open document tabs into project.toml so a project reload
        // can restore them. Gated on the Editor state so the default seeded
        // tab (pre-restore, during Splash/Loading) can never clobber the
        // saved list before `load_scene_on_enter_loading` has read it.
        app.add_systems(
            Update,
            // `and_then`, so a change made before the Editor state (the tabs
            // restored during Loading) is still a change on its first frame:
            // a separate condition would be checked, and used up, meanwhile.
            persist_open_tabs
                .run_if(in_state(SplashState::Editor).and_then(resource_changed::<DocumentTabState>)),
        );

        // Register inspector entries and icons for core Bevy components
        bevy_inspectors::register_bevy_inspectors(
            &mut app.world_mut().resource_mut::<InspectorRegistry>(),
        );
        bevy_inspectors::register_bevy_icons(
            &mut app.world_mut().resource_mut::<ComponentIconRegistry>(),
        );
        bevy_inspectors::register_bevy_presets(
            &mut app.world_mut().resource_mut::<SpawnRegistry>(),
        );

        // Before the first read of anything: folds `~/.renzora/editor.toml` into
        // `settings.toml` if that has not happened yet. A no-op afterwards.
        renzora_project_api::settings_file::migrate_legacy_prefs();
        // `from_disk`, not `init_resource`: `Default` is the shipped values, and
        // the saved ones have to be read off disk at boot.
        let settings = EditorSettings::from_disk();
        // Seeded from disk here, not left to the first `sync_splash_effects`:
        // the launcher builds its cinematic on its first frame.
        let splash_effects = renzora_project_api::SplashEffectsSetting(settings.splash_effects);
        let splash_season = renzora_project_api::SplashSeasonSetting(settings.splash_season);
        app.insert_resource(settings)
            .insert_resource(splash_effects)
            .insert_resource(splash_season)
            .init_resource::<renzora_project_api::DevMode>()
            .init_resource::<ActiveTool>()
            .init_resource::<GizmoMode>()
            .init_resource::<CustomFonts>()
            .init_resource::<HierarchyFilter>()
            .init_resource::<renzora_editor_api::SpawnCategoryScope>()
            .init_resource::<AssetBrowserExtensionFilter>()
            .init_resource::<HierarchyExpandRequests>()
            .init_resource::<AutoSelectFirstHierarchyEntity>()
            .init_resource::<renzora_shell_api::Toasts>()
            .add_plugins(window_chrome::WindowChromePlugin)
            .add_systems(PostStartup, camera::spawn_ui_camera)
            // Drain queued `EditorCommands` (panel actions — visibility/lock
            // toggles, undo/redo, etc.) under the native (bevy_ui) shell.
            .add_systems(
                Update,
                // Exclusive, so skipped while the queue is empty rather than
                // started to find it so. A command pushed after the check
                // waits one frame, as one pushed after the drain always has.
                drain_editor_commands_native
                    .run_if(in_state(SplashState::Editor))
                    .run_if(|ec: Option<Res<EditorCommands>>| ec.is_some_and(|ec| !ec.is_empty())),
            )
            .add_observer(show_script_reload_toasts)
            .add_observer(show_hot_plugin_toasts)
            // Not gated: it holds its debounce in a `Local` and has to keep
            // running after the change to write it once things go quiet.
            .add_systems(Update, persist_editor_settings)
            .add_systems(OnEnter(SplashState::Editor), wire_theme_project_path)
            .add_systems(
                Update,
                // `and_then` for the reason given at `persist_open_tabs`.
                sync_active_tool_to_gizmo_mode
                    .run_if(in_state(SplashState::Editor).and_then(resource_changed::<ActiveTool>)),
            )
            // Each mirrors one setting into one place and writes only on a
            // difference; the gates ask that same question before dispatch.
            .add_systems(
                Update,
                (
                    apply_vsync_setting.run_if(vsync_out_of_date),
                    apply_unfocused_throttle.run_if(unfocused_throttle_out_of_date),
                    // Eager so both change ticks advance on every check.
                    sync_dev_mode.run_if(
                        resource_changed::<EditorSettings>
                            .or_eager(resource_changed::<renzora_project_api::DevMode>),
                    ),
                    sync_splash_effects.run_if(
                        |settings: Res<EditorSettings>,
                         effects: Res<renzora_project_api::SplashEffectsSetting>,
                         season: Res<renzora_project_api::SplashSeasonSetting>| {
                            effects.0 != settings.splash_effects || season.0 != settings.splash_season
                        },
                    ),
                    sync_thumbnail_rendering.run_if(
                        |settings: Res<EditorSettings>,
                         current: Option<Res<renzora_project_api::ThumbnailRendering>>| {
                            current.as_deref()
                                != Some(&renzora_project_api::ThumbnailRendering(settings.render_thumbnails))
                        },
                    ),
                ),
            )
            // `apply_ui_scale_setting` stays ungated: it reads a message
            // stream, and also follows the window's own factor.
            .add_systems(
                Update,
                (reset_ui_scale_shortcut.run_if(shortcut_may_fire), apply_ui_scale_setting).chain(),
            )
            .add_systems(
                Update,
                // Its `Local` always holds the mode it last applied, so only
                // a write to the mode can give it work.
                apply_isolation_mode.run_if(
                    in_state(SplashState::Editor).and_then(resource_changed::<renzora_project_api::IsolationMode>),
                ),
            )
            .add_systems(
                Update,
                // It acts only on the frame the left button comes up with an
                // asset being dragged.
                editor_panel_drop.run_if(in_state(SplashState::Editor)).run_if(
                    resource_exists::<AssetDragPayload>.and_then(
                        |mouse: Res<ButtonInput<MouseButton>>| mouse.just_released(MouseButton::Left),
                    ),
                ),
            )
            .add_systems(
                Update,
                // It returns unless some name changed; this is that test.
                // `and_then` matters here: a scene loaded behind the loading
                // screen names everything before the Editor state, and those
                // names must still count as changed on its first frame.
                enforce_entity_ids.run_if(in_state(SplashState::Editor).and_then(
                    any_match_filter::<(
                        Changed<Name>,
                        Without<bevy::ui::Node>,
                        Without<renzora_scene_api::HideInHierarchy>,
                    )>,
                )),
            );
    }
}

/// What [`enforce_entity_ids`] reads per entity: its name, and the name it
/// would have had if a rename made it unique.
type NamedEntity<'a> = (
    Entity,
    bevy::ecs::change_detection::Ref<'a, Name>,
    Option<&'a renzora_scene_api::BindName>,
    Has<ChildOf>,
);

/// Enforce the one-unique-`snake_case`-id-per-entity rule across the scene. Any
/// entity `Name` that carries spaces/invalid characters is sanitized, and
/// duplicate ids are de-duplicated (`_2`, `_3`, …). This is the safety net that
/// covers *every* path — hierarchy/inspector rename, spawn, paste, GLTF import,
/// and loading an old scene with spaced/duplicate names — so nothing has to
/// remember to sanitize at its own call site.
///
/// - Runs only on frames where some `Name` actually changed (via `Ref::is_changed`),
///   then early-outs — cheap in steady state.
/// - Excludes UI nodes (`Without<Node>`): markup nodes use their own `#id`
///   naming scheme and must not be churned or de-duplicated here. Scene UI
///   elements are left out by their `UiMarkup` too, because they get their
///   `Node` only when first built, a frame after they are spawned: in that
///   frame a `<text>WELCOME</text>` (named after its text) was lowercased to
///   `welcome` and pushed its parent `name="welcome"` to `welcome_1`.
/// - Deterministic: top-level entities first, then everything nested, each in
///   `Entity` order, so on a collision a top-level entity keeps the base id
///   and the rest get suffixed: ids never flip-flop between frames regardless
///   of query iteration order. Top level first because entity order alone is
///   not stable across a reload: a scene's own `ground` kept its name while it
///   happened to be created before Bistro's model node `ground`, and became
///   `ground_1` when switching scene tabs and back created them the other way
///   round. Top-level entities are the ones a person named.
/// - Rewrites go through `Commands` (deferred `insert`), avoiding a read+write
///   conflict on `Name`; the re-inserted clean id is idempotent, so the next
///   frame's pass finds nothing to do.
fn enforce_entity_ids(
    // Hidden helpers are left out: they are not saved or looked up by name,
    // and taking part made them take names from the scene. The Animation
    // workspace's copy of a rigged model was spawned first, so it kept
    // `mixamorig_neck` and the scene's own bones became `mixamorig_neck_1`.
    names: Query<
        NamedEntity,
        (
            Without<bevy::ui::Node>,
            Without<renzora_ui_api::UiMarkup>,
            Without<renzora_scene_api::HideInHierarchy>,
        ),
    >,
    mut commands: Commands,
) {
    if !names.iter().any(|(_, n, ..)| n.is_changed()) {
        return;
    }
    let mut current: Vec<(Entity, String, Option<String>, bool)> = names
        .iter()
        .map(|(e, n, bind, nested)| (e, n.as_str().to_string(), bind.map(|b| b.0.clone()), nested))
        .collect();
    current.sort_by_key(|(e, _, _, nested)| (*nested, *e));

    let mut taken: bevy::platform::collections::HashSet<String> = Default::default();
    for (e, raw, bind, _) in &current {
        let clean = renzora_scene_api::sanitize_id(raw);
        let unique = renzora_scene_api::unique_id(&clean, |c| taken.contains(c));
        taken.insert(unique.clone());
        // A suffix added only to make the name unique is not the entity's
        // name as far as its animation is concerned: keep the one it would
        // have had, so a second copy of a rigged model still binds its clips.
        // See `renzora_scene_api::BindName`.
        //
        // The record is made once. An entity renamed a second time (its
        // `face_jaw_1` collides again and becomes `face_jaw_2`) already has
        // it, and recording `face_jaw_1` over `face_jaw` bound nothing: the
        // clip still says `face_jaw`, so the stage lost the bone and its pose
        // stopped following the clip. Only a name that is not a suffixed
        // form of the record (a rename by hand) replaces it.
        let already = bind.as_deref().is_some_and(|b| is_suffixed_form(&clean, b));
        if unique != clean && &unique != raw && !already {
            commands.entity(*e).try_insert(renzora_scene_api::BindName(clean.clone()));
        }
        if &unique != raw {
            // `try_insert`, because deferring is what makes this reachable: the
            // rewrite is queued from a read-only pass and applied later, and a
            // scene load despawns every named entity in between. A GLTF import
            // is the worst case — it produces exactly the colliding names this
            // system exists to de-duplicate, so the entities queued here are the
            // ones most likely to be gone by the time the queue drains.
            //
            // A plain `insert` logged one "the entity with ID Nv1 is invalid"
            // per renamed entity on every scene load, naming a command that only
            // `bevy_ecs/debug` could identify. Renaming an entity that no longer
            // exists is a no-op by definition, so silence is the correct outcome
            // rather than a swallowed error.
            commands.entity(*e).try_insert(Name::new(unique));
        }
    }
}

/// Whether `name` is `base` itself or `base` with a numeric suffix added to
/// make it unique (`face_jaw_2` of `face_jaw`).
fn is_suffixed_form(name: &str, base: &str) -> bool {
    name == base
        || name
            .strip_prefix(base)
            .and_then(|tail| tail.strip_prefix('_'))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Keep `EditorSettings.dev_mode` and the contract-level
/// [`renzora_project_api::DevMode`] agreeing, in both directions.
///
/// The contract resource exists so crates that must *watch* the toggle can use
/// change detection instead of re-reading `editor.toml` every frame. It runs
/// both ways because the flag now has two front ends — the Settings tab and the
/// Software Update dialog's own switch — and each writes the one it can reach:
/// the settings panel owns `EditorSettings`, `renzora_update` links no editor
/// framework and can only reach the contract resource.
///
/// Settings wins a genuine tie, which only happens on the first frame where both
/// resources are freshly inserted — `EditorSettings` is the one seeded from disk,
/// so its value is the real answer and the default `DevMode(false)` is not.
/// After that only one side is ever `is_changed()`. Both branches write only on a
/// real difference, so neither re-triggers the other.
/// Write `EditorSettings` back to `settings.toml` shortly after it changes.
///
/// Debounced, because a scrub of the UI-scale slider mutates the resource every
/// frame and each write is a read-modify-write of the file. Waiting for the
/// changes to stop turns a drag into one write instead of sixty.
///
/// This is what replaced twenty-odd `renzora::save_*` calls scattered through
/// the settings panel: a field only persisted if whoever wrote its row
/// remembered to call the matching helper, which is why two thirds of them did
/// not. Nothing has to remember now — changing the resource *is* saving it.
fn persist_editor_settings(
    settings: Res<EditorSettings>,
    time: Res<Time<bevy::time::Real>>,
    mut dirty_at: Local<Option<f64>>,
) {
    /// Quiet period after the last change before the write.
    const DEBOUNCE: f64 = 0.5;
    let now = time.elapsed_secs_f64();
    if settings.is_changed() {
        *dirty_at = Some(now);
        return;
    }
    let Some(t) = *dirty_at else { return };
    if now - t >= DEBOUNCE {
        *dirty_at = None;
        settings.save();
    }
}

fn sync_dev_mode(mut settings: ResMut<EditorSettings>, mut dev: ResMut<renzora_project_api::DevMode>) {
    if settings.is_changed() && dev.0 != settings.dev_mode {
        dev.0 = settings.dev_mode;
    } else if dev.is_changed() && settings.dev_mode != dev.0 {
        settings.dev_mode = dev.0;
    }
}

/// Mirror `EditorSettings.splash_effects` and `splash_season` into the contract
/// resources the splash crate reads, so the launcher honours a change made in
/// Settings the next time it is shown (File > Open Project returns to it in the
/// same process).
fn sync_splash_effects(
    settings: Res<EditorSettings>,
    mut effects: ResMut<renzora_project_api::SplashEffectsSetting>,
    mut season: ResMut<renzora_project_api::SplashSeasonSetting>,
) {
    if effects.0 != settings.splash_effects {
        effects.0 = settings.splash_effects;
    }
    if season.0 != settings.splash_season {
        season.0 = settings.splash_season;
    }
}

/// The present mode [`apply_vsync_setting`] wants for this project.
fn wanted_present_mode(project: Option<&renzora_project_api::CurrentProject>) -> bevy::window::PresentMode {
    if project.is_none_or(|p| p.config.window.vsync) {
        bevy::window::PresentMode::AutoVsync
    } else {
        bevy::window::PresentMode::AutoNoVsync
    }
}

/// Run condition for [`apply_vsync_setting`]: the window is not in the mode
/// the project asks for.
fn vsync_out_of_date(
    project: Option<Res<renzora_project_api::CurrentProject>>,
    windows: Query<&bevy::window::Window, With<bevy::window::PrimaryWindow>>,
) -> bool {
    windows
        .single()
        .is_ok_and(|w| w.present_mode != wanted_present_mode(project.as_deref()))
}

/// Run condition for [`apply_unfocused_throttle`]: the unfocused mode is not
/// the one the setting asks for.
fn unfocused_throttle_out_of_date(
    settings: Res<EditorSettings>,
    winit: Option<Res<bevy::winit::WinitSettings>>,
) -> bool {
    winit.is_some_and(|w| w.unfocused_mode != wanted_unfocused_mode(&settings))
}

/// The unfocused update mode [`apply_unfocused_throttle`] wants.
///
/// Never throttled in a bench run (`--bench`): its window is off-screen and
/// rarely has focus, so the throttle would hold it to 60 fps whenever the
/// person running it is using another window, and the bench would measure the
/// throttle instead of the editor.
fn wanted_unfocused_mode(settings: &EditorSettings) -> bevy::winit::UpdateMode {
    if settings.throttle_when_unfocused && !renzora_diagnostics_api::bench::BenchArgs::active() {
        bevy::winit::WinitSettings::game().unfocused_mode
    } else {
        bevy::winit::UpdateMode::Continuous
    }
}

/// Run condition for a keybinding handler: a key went down, or an action was
/// dispatched without one (a menu, the command palette).
fn shortcut_may_fire(
    keyboard: Res<ButtonInput<KeyCode>>,
    keybindings: Res<renzora_shell_api::keybindings::KeyBindings>,
) -> bool {
    keyboard.get_just_pressed().next().is_some()
        || keybindings.dispatched.lock().is_ok_and(|set| !set.is_empty())
}

/// Apply the game's VSync, `[window] vsync` in `project.toml`, to the editor's
/// window. The editor is the game with chrome on top, so it runs at the frame
/// rate the game will: there is no separate editor VSync to disagree with it.
/// With no project open (the splash) it stays on. Gated on
/// [`vsync_out_of_date`], so it is dispatched only when there is a write to make.
fn apply_vsync_setting(
    project: Option<Res<renzora_project_api::CurrentProject>>,
    mut windows: Query<&mut bevy::window::Window, With<bevy::window::PrimaryWindow>>,
) {
    let Ok(mut window) = windows.single_mut() else {
        return;
    };
    let desired = wanted_present_mode(project.as_deref());
    if window.present_mode != desired {
        window.present_mode = desired;
    }
}

/// Apply `EditorSettings.throttle_when_unfocused` to the window's update mode
/// while it is not focused: Bevy's default of waiting up to 1/60 s between
/// frames, or continuous. The focused mode is left as it is.
///
/// The default throttle saves power while the editor sits behind another
/// window, but it also caps anything measured with the editor in the
/// background at about 60 frames a second, which read as a VSync limit in a
/// profile taken while VSync was off.
/// Mirror `EditorSettings.render_thumbnails` into the contract's
/// [`renzora_project_api::ThumbnailRendering`], which the capture code and the companion
/// link read. Written only on a change, so readers can watch it.
fn sync_thumbnail_rendering(
    settings: Res<EditorSettings>,
    current: Option<Res<renzora_project_api::ThumbnailRendering>>,
    mut commands: Commands,
) {
    let wanted = renzora_project_api::ThumbnailRendering(settings.render_thumbnails);
    if current.as_deref() != Some(&wanted) {
        commands.insert_resource(wanted);
    }
}

fn apply_unfocused_throttle(
    settings: Res<EditorSettings>,
    winit: Option<ResMut<bevy::winit::WinitSettings>>,
) {
    let Some(mut winit) = winit else { return };
    let wanted = wanted_unfocused_mode(&settings);
    if winit.unfocused_mode != wanted {
        winit.unfocused_mode = wanted;
    }
}

/// Apply `EditorSettings.ui_scale` by scaling the primary window's reported
/// DPI factor to `os_scale * ui_scale`. Everything downstream reads that one
/// factor — winit's cursor-position conversion, the UI cameras, egui — so
/// logical px and UI design px remain the same space and no widget math has
/// to know the setting exists.
///
/// Deliberately NOT:
/// - `set_scale_factor_override`: bevy_winit reacts to an override change by
///   resizing the physical window to preserve the logical size (a 1920px
///   window grows to 2880px at 150%) instead of zooming the content in place.
/// - `bevy::ui::UiScale`: global to all UI layout, so it would also scale the
///   UI-canvas tab's render-to-texture game UI (breaking its 1:1 authoring
///   guarantee) — and the canvas systems already own that resource for
///   reference-resolution mapping.
///
/// bevy_winit only writes the base factor back on a real OS DPI change
/// (`react_to_scale_factor_change`), which it announces via
/// `WindowBackendScaleFactorChanged`; we track the true OS factor from those
/// messages (seeded from the window before our first write) and re-apply the
/// multiplier on top. Writing the base factor requests no window resize:
/// bevy_winit's `changed_windows` reconstructs the cached logical size using
/// the *current* base factor, so the physical size round-trips unchanged.
fn apply_ui_scale_setting(
    settings: Res<EditorSettings>,
    mut backend_scale: bevy::ecs::message::MessageReader<
        bevy::window::WindowBackendScaleFactorChanged,
    >,
    mut scale_changed: bevy::ecs::message::MessageWriter<
        bevy::window::WindowScaleFactorChanged,
    >,
    mut os_scale: Local<Option<f32>>,
    mut windows: Query<
        (Entity, &mut bevy::window::Window),
        With<bevy::window::PrimaryWindow>,
    >,
) {
    let Ok((entity, mut window)) = windows.single_mut() else {
        return;
    };
    for msg in backend_scale.read() {
        if msg.window == entity {
            *os_scale = Some(msg.scale_factor as f32);
        }
    }
    let base = *os_scale.get_or_insert_with(|| window.resolution.base_scale_factor());
    let desired = base * settings.ui_scale.clamp(0.5, 3.0);
    if (window.resolution.base_scale_factor() - desired).abs() > 1e-4 {
        window.resolution.set_scale_factor(desired);
        // Writing the factor directly doesn't notify anyone — `camera_system`
        // only recomputes `Camera::computed.target_info` when it sees a
        // window created/resized/scale-changed message, so without this the
        // new scale only shows up after a restart (or a real resize).
        scale_changed.write(bevy::window::WindowScaleFactorChanged {
            window: entity,
            scale_factor: desired as f64,
        });
    }
}

/// `Ctrl+0` (rebindable: [`EditorAction::ResetUiScale`]) snaps the editor UI
/// scale back to 100% — the escape hatch if a scale choice makes the settings
/// panel itself hard to operate.
fn reset_ui_scale_shortcut(
    keyboard: Res<ButtonInput<KeyCode>>,
    keybindings: Res<renzora_shell_api::keybindings::KeyBindings>,
    input_focus: Res<renzora_project_api::InputFocusState>,
    mut settings: ResMut<EditorSettings>,
) {
    if keybindings.rebinding.is_some() || input_focus.ui_wants_keyboard {
        return;
    }
    if !keybindings.just_pressed(
        renzora_shell_api::keybindings::EditorAction::ResetUiScale,
        &keyboard,
    ) {
        return;
    }
    if settings.ui_scale != 1.0 {
        // No explicit save: `persist_editor_settings` writes the whole section
        // shortly after any change to it. That is the point of the change —
        // a setting used to persist only if whoever touched it remembered a
        // matching `save_*` call, and most did not.
        settings.ui_scale = 1.0;
    }
}

/// View menu Isolation Mode: when active, hide all mesh entities that aren't
/// the current selection (or its ancestors/descendants). On deactivate,
/// restore the entities we hid back to `Visibility::Inherited`.
fn apply_isolation_mode(
    iso: Res<renzora_project_api::IsolationMode>,
    selection: Res<EditorSelection>,
    children_q: Query<&Children>,
    parent_q: Query<&ChildOf>,
    mut visibility_q: Query<
        (Entity, &mut Visibility),
        (
            With<Mesh3d>,
            Without<renzora_scene_api::EditorCamera>,
            Without<renzora_scene_api::HideInHierarchy>,
        ),
    >,
    mut hidden_entities: Local<Vec<Entity>>,
    mut last_active: Local<bool>,
) {
    if iso.active == *last_active {
        return;
    }
    *last_active = iso.active;

    if iso.active {
        let mut keep: std::collections::HashSet<Entity> = std::collections::HashSet::new();
        for sel in selection.get_all() {
            keep.insert(sel);
            let mut cur = sel;
            while let Ok(child_of) = parent_q.get(cur) {
                let parent = child_of.parent();
                keep.insert(parent);
                cur = parent;
            }
            collect_descendants(sel, &children_q, &mut keep);
        }
        hidden_entities.clear();
        for (entity, mut vis) in &mut visibility_q {
            if !keep.contains(&entity) && *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
                hidden_entities.push(entity);
            }
        }
    } else {
        let drained: Vec<Entity> = hidden_entities.drain(..).collect();
        for entity in drained {
            if let Ok((_, mut vis)) = visibility_q.get_mut(entity) {
                *vis = Visibility::Inherited;
            }
        }
    }
}

fn collect_descendants(
    entity: Entity,
    children_q: &Query<&Children>,
    out: &mut std::collections::HashSet<Entity>,
) {
    if let Ok(children) = children_q.get(entity) {
        for child in children.iter() {
            if out.insert(child) {
                collect_descendants(child, children_q, out);
            }
        }
    }
}

/// Observer: show toast notifications when scripts are hot-reloaded.
fn show_script_reload_toasts(
    trigger: On<renzora_shell_api::ScriptsReloaded>,
    mut toasts: ResMut<renzora_shell_api::Toasts>,
) {
    let event = trigger.event();
    match event.names.len() {
        0 => {}
        1 => {
            toasts.success(format!("Reloaded {}", event.names[0]));
        }
        n => {
            toasts.success(format!("Reloaded {} scripts", n));
        }
    }
}

/// Observer: surface the outcome of a mid-session plugin hot-load as a toast.
/// The loader (in the runtime binary) triggers `HotPluginNotice`; this runs in
/// the editor bundle, so the `renzora.dll`-defined event crosses the boundary.
fn show_hot_plugin_toasts(
    trigger: On<renzora_shell_api::HotPluginNotice>,
    mut toasts: ResMut<renzora_shell_api::Toasts>,
) {
    let notice = trigger.event();
    match notice.outcome {
        renzora_shell_api::HotLoadOutcome::Loaded => toasts.success(notice.message.clone()),
        renzora_shell_api::HotLoadOutcome::NeedsReload => toasts.warning(notice.message.clone()),
        renzora_shell_api::HotLoadOutcome::Skipped => toasts.info(notice.message.clone()),
        renzora_shell_api::HotLoadOutcome::Failed => toasts.error(notice.message.clone()),
    }
}

/// Returns true if an entity with a terrain-data component is currently selected.
/// Used by terrain toolbar entries and the terrain tool panel to show
/// context-sensitive UI only when a terrain is active.
pub fn is_terrain_selected(world: &World) -> bool {
    let Some(sel) = world.get_resource::<EditorSelection>() else {
        return false;
    };
    let Some(entity) = sel.get() else {
        return false;
    };

    fn has_terrain_component(world: &World, entity: Entity) -> bool {
        let Ok(er) = world.get_entity(entity) else {
            return false;
        };
        let archetype = er.archetype();
        for &component_id in archetype.components() {
            if let Some(info) = world.components().get_info(component_id) {
                let name = info.name();
                if name.contains("TerrainData") || name.contains("TerrainChunkData") {
                    return true;
                }
            }
        }
        false
    }

    if has_terrain_component(world, entity) {
        return true;
    }
    if let Some(parent) = world.get::<ChildOf>(entity) {
        if has_terrain_component(world, parent.0) {
            return true;
        }
    }
    false
}

/// Register the built-in Transform tools with the [`ToolbarRegistry`].
/// Predicate: transform gizmo tools are hidden in 2D view (the 2D editor uses
/// direct pick/drag, not the 3D translate/rotate/scale gizmos) and in the
/// mesh Edit/Sculpt modes (element editing disengages the entity gizmo, so
/// the buttons would be dead weight next to the modeling section).
fn visible_when_not_2d(w: &World) -> bool {
    use renzora_viewport_api::{ViewportMode, ViewportSettings, ViewportView};
    w.get_resource::<ViewportSettings>()
        .map(|s| {
            s.viewport_view != ViewportView::Two
                && !matches!(s.viewport_mode, ViewportMode::Edit | ViewportMode::Sculpt)
        })
        .unwrap_or(true)
}

/// The 2D view is in a tile tool's Paint or Erase mode.
fn painting_in_2d(w: &World) -> bool {
    use renzora_viewport_api::{ViewportMode, ViewportSettings, ViewportView};
    w.get_resource::<ViewportSettings>().is_some_and(|s| {
        s.viewport_view == ViewportView::Two && matches!(s.viewport_mode, ViewportMode::Paint | ViewportMode::Erase)
    })
}

/// Hide in the mesh Edit/Sculpt modes only — for Select, which unlike the
/// gizmo tools stays useful in the 2D view.
fn visible_outside_mesh_modes(w: &World) -> bool {
    use renzora_viewport_api::{ViewportMode, ViewportSettings};
    w.get_resource::<ViewportSettings>()
        .map(|s| !matches!(s.viewport_mode, ViewportMode::Edit | ViewportMode::Sculpt))
        .unwrap_or(true)
}

/// Where the gizmo tools render.
///
/// The shelf, not the top strip. They are the tools you hold rather than a mode
/// that opens other tools, and the left edge is where every image and 3D editor
/// puts the thing in your hand — so the shelf is the surface that matches what
/// they are, and it leaves the strip to the mode buttons and the view controls.
///
/// The group id sorts before `terrain.*`, which puts the gizmos at the top of
/// the shelf: shelf groups render in alphabetical order of this string, globally
/// across every crate that registers one (see [`ToolSection::Shelf`]). These are
/// the tools that are there whatever else is, so they are the block everything
/// contextual appears underneath.
const GIZMO_TOOLS: ToolSection = ToolSection::Shelf("builtin.a-transform");

/// Called once at plugin build time.
fn register_builtin_tools(registry: &mut ToolbarRegistry) {
    // Icons are kebab-case Phosphor names resolved by the native toolbar renderer.

    // Gizmo tools — Select stays in all views; the move/rotate/scale tools hide
    // in 2D. Everything hides in mesh Edit/Sculpt modes.
    registry.register(
        ToolEntry::new(
            "builtin.select",
            "cursor",
            "Select (Q)",
            GIZMO_TOOLS,
        )
        .order(0)
        .visible_if(visible_outside_mesh_modes)
        .active_if(|w| {
            w.get_resource::<ActiveTool>()
                .copied() == Some(ActiveTool::Select)
                && !painting_in_2d(w)
        })
        .on_activate(|w| {
            w.insert_resource(ActiveTool::Select);
            // In the 2D view a tilemap tool puts the view in Paint or Erase
            // mode and leaves the gizmo tool on Select, so this button was
            // already "Select" and clicking it changed nothing: the tile tool
            // stayed live and both buttons stayed lit. Picking Select hands
            // the view back to selecting.
            if painting_in_2d(w) {
                if let Some(mut s) = w.get_resource_mut::<renzora_viewport_api::ViewportSettings>() {
                    s.viewport_mode = renzora_viewport_api::ViewportMode::Scene;
                }
            }
        }),
    );
    registry.register(
        ToolEntry::new(
            "builtin.translate",
            "arrows-out-cardinal",
            "Move (W)",
            GIZMO_TOOLS,
        )
        .order(1)
        .visible_if(visible_when_not_2d)
        .active_if(|w| {
            w.get_resource::<ActiveTool>()
                .copied() == Some(ActiveTool::Translate)
        })
        .on_activate(|w| {
            w.insert_resource(ActiveTool::Translate);
        }),
    );
    registry.register(
        ToolEntry::new(
            "builtin.rotate",
            "arrows-counter-clockwise",
            "Rotate (E)",
            GIZMO_TOOLS,
        )
        .order(2)
        .visible_if(visible_when_not_2d)
        .active_if(|w| {
            w.get_resource::<ActiveTool>()
                .copied() == Some(ActiveTool::Rotate)
        })
        .on_activate(|w| {
            w.insert_resource(ActiveTool::Rotate);
        }),
    );
    registry.register(
        ToolEntry::new(
            "builtin.scale",
            "arrows-out-simple",
            "Scale (R)",
            GIZMO_TOOLS,
        )
        .order(3)
        .visible_if(visible_when_not_2d)
        .active_if(|w| {
            w.get_resource::<ActiveTool>()
                .copied() == Some(ActiveTool::Scale)
        })
        .on_activate(|w| {
            w.insert_resource(ActiveTool::Scale);
        }),
    );

    // Terrain tools (builtin.terrain_sculpt / terrain_paint / foliage_paint) are
    // registered by `renzora_terrain_editor::TerrainEditorPlugin` so their
    // activators can reach `TerrainData` and the inspector tab state directly.

    // Reset View and Grid are NOT here. They are view controls, not tools —
    // neither changes what a click in the viewport does — and they live with
    // pan and zoom in the nav cluster on the right edge, where the camera
    // controls belong together. See `renzora_viewport::nav`.
}

/// Keep `GizmoMode` in sync with `ActiveTool` so gizmo systems that still read
/// `GizmoMode` continue to work during the migration.
fn sync_active_tool_to_gizmo_mode(
    active_tool: Res<ActiveTool>,
    gizmo_mode: Option<ResMut<GizmoMode>>,
) {
    let Some(mut gizmo_mode) = gizmo_mode else {
        return;
    };
    if !active_tool.is_changed() {
        return;
    }
    if let Some(mode) = active_tool.gizmo_mode() {
        if *gizmo_mode != mode {
            *gizmo_mode = mode;
        }
    } else {
        // TerrainSculpt / TerrainPaint / FoliagePaint / None — plugin tool is
        // driving; disengage gizmo + pick + box-select.
        if *gizmo_mode != GizmoMode::None {
            *gizmo_mode = GizmoMode::None;
        }
    }
}

/// When the editor state is entered, tell the ThemeManager about the project
/// directory so it can discover custom `.toml` themes in `<project>/themes/`.
fn wire_theme_project_path(
    project: Option<Res<renzora_project_api::CurrentProject>>,
    mut theme_manager: ResMut<ThemeManager>,
) {
    if let Some(project) = project {
        theme_manager.set_project_path(&project.path);
    }
}

/// Record the open document tabs (`editor_open_tabs`, kept in the per-user
/// settings file) whenever the tab set changes, so a project reload can
/// restore them. Unsaved tabs (no path yet) have nothing to reopen and are
/// skipped.
///
/// Saves the editor state alone, never `project.toml`: the tab list is not in
/// that file, and rewriting it from the in-memory config on every tab change
/// threw away whatever had been written to it since the project opened (by
/// hand, or by an assistant's file tools).
///
/// Change detection fires on *any* `DocumentTabState` mutation (activation,
/// modified-flag churn, MRU touches), so the derived list is compared against
/// what's already in the config first — the disk write only happens when a
/// pathed tab is actually added, closed, retargeted, or reordered.
fn persist_open_tabs(
    tabs: Res<DocumentTabState>,
    project: Option<ResMut<renzora_project_api::CurrentProject>>,
) {
    if !tabs.is_changed() {
        return;
    }
    let Some(mut project) = project else {
        return;
    };
    let open: Vec<renzora_project_api::EditorOpenTab> = tabs
        .tabs
        .iter()
        .filter_map(|t| {
            t.scene_path.as_ref().map(|p| renzora_project_api::EditorOpenTab {
                path: p.clone(),
                kind: t.kind.persist_name().to_string(),
            })
        })
        .collect();
    if project.config.editor_open_tabs == open {
        return;
    }
    project.config.editor_open_tabs = open;
    project.save_editor_state();
}

/// Open (or focus an existing) document tab for the given asset path, then
/// switch to the layout appropriate for its kind. Called by the asset browser
/// when the user double-clicks a file.
pub fn open_asset_tab(world: &mut World, path: &std::path::Path, kind: renzora_shell_api::DocTabKind) {
    use renzora_shell_api::{DocTabKind, DocumentTabState};

    let rel = world
        .get_resource::<renzora_project_api::CurrentProject>()
        .and_then(|p| p.make_relative(path))
        .unwrap_or_else(|| path.to_string_lossy().replace('\\', "/"));

    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| "Untitled".to_string());

    let existing = world
        .get_resource::<DocumentTabState>()
        .and_then(|ts| ts.find_by_path(&rel, kind));

    let switch_ids: Option<(u64, u64)> = if let Some(idx) = existing {
        world
            .get_resource_mut::<DocumentTabState>()
            .and_then(|mut ts| ts.activate_tab(idx))
    } else {
        let old_id = world
            .get_resource::<DocumentTabState>()
            .and_then(|ts| ts.active_tab_id());
        let new_id = world.get_resource_mut::<DocumentTabState>().map(|mut ts| {
            let idx = ts.add_tab_of_kind(name, Some(rel), kind);
            ts.active_tab = idx;
            ts.touch_scene_mru(idx); // no-op for asset kinds
            ts.tabs[idx].id
        });
        match (old_id, new_id) {
            (Some(o), Some(n)) if o != n => Some((o, n)),
            _ => None,
        }
    };

    if let Some((old_id, new_id)) = switch_ids {
        world.insert_resource(renzora_project_api::TabSwitchRequest {
            old_tab_id: old_id,
            new_tab_id: new_id,
        });
    }

    // `EditorContext` and the workspace both follow the active tab, and both are
    // the shell's job: `renzora_shell::sync_workspace_to_active_doc` reads the
    // new tab's kind, writes `EditorContext`, and activates that kind's
    // workspace against the live dock. What used to be called here did the same
    // against `LayoutManager` and `DockingState`, which nothing has rendered
    // since the bevy_ui dock replaced them.

    match kind {
        DocTabKind::Script | DocTabKind::Shader => {
            world.insert_resource(renzora_project_api::OpenCodeEditorFile {
                path: path.to_path_buf(),
            });
        }
        // A UI template opens on the canvas, not in the text editor. The code
        // editor is tabbed beside the viewport in the UI workspace, so the
        // markup is one click away for anyone who wants it.
        DocTabKind::Ui => {
            world.insert_resource(renzora_project_api::OpenUiTemplateFile {
                path: path.to_path_buf(),
            });
        }
        _ => {}
    }
}

// ── Editor drop zones ───────────────────────────────────────────────────────

/// Marks a panel content root as an asset-drop target — dropping a matching
/// asset over it opens that asset in its editor. Attach via [`mark_drop_zone`];
/// handled by [`editor_panel_drop`].
#[derive(Component)]
pub struct EditorDropZone;

/// Make `entity` (a native panel's content root) an asset-drop target: inserts
/// the [`EditorDropZone`] marker plus a `UiCursor` so the drop system can
/// hit-test the cursor against it.
pub fn mark_drop_zone(commands: &mut Commands, entity: Entity) {
    commands
        .entity(entity)
        .insert((EditorDropZone, renzora_ui::UiCursor::default()));
}

/// Map a file path to the document-tab kind it opens as, or `None` for files
/// that don't correspond to an editor-opening asset type.
pub fn doc_kind_for_path(path: &std::path::Path) -> Option<DocTabKind> {
    let name = path.file_name().and_then(|n| n.to_str()).map(|s| s.to_lowercase())?;
    if name.ends_with(".material_bp") || name.ends_with(".material") {
        return Some(DocTabKind::Material);
    }
    // Both particle formats open in the Particles workspace. A `.vfx` opens in
    // the effect editor; an old `.particle` is converted and its tab retargeted
    // at the `.vfx` (`renzora_particles_editor::legacy`), which needs the tab
    // to be a particle one in the first place.
    if name.ends_with(".particle") || name.ends_with(".vfx") {
        return Some(DocTabKind::Particle);
    }
    let ext = name.rsplit('.').next().unwrap_or("");
    Some(match ext {
        "bsn" | "ron" => DocTabKind::Scene,
        "lua" | "js" | "ts" | "py" => DocTabKind::Script,
        // A terrain graph opens in the Terrain workspace's node graph
        // (`renzora_terrain_graph_editor`).
        "tgraph" => DocTabKind::TerrainGraph,
        // See the note on the copy of this table in `renzora_asset_browser`.
        "html" => DocTabKind::Ui,
        "wgsl" | "wesl" | "glsl" | "vert" | "frag" => DocTabKind::Shader,
        _ => return None,
    })
}

/// On release of a *detached* asset drag whose cursor is over an
/// [`EditorDropZone`], open the dropped asset in its visual editor
/// (material / particle). Script/shader drops are handled by the
/// code editor's own drop target, so they're ignored here.
fn editor_panel_drop(
    mouse: Res<ButtonInput<MouseButton>>,
    payload: Option<Res<AssetDragPayload>>,
    zones: Query<&renzora_ui::UiCursor, With<EditorDropZone>>,
    cmds: Option<Res<EditorCommands>>,
    mut commands: Commands,
) {
    if !mouse.just_released(MouseButton::Left) {
        return;
    }
    let Some(payload) = payload else { return };
    if !payload.is_detached {
        return;
    }
    let Some(kind) = doc_kind_for_path(&payload.path) else { return };
    if !matches!(kind, DocTabKind::Material | DocTabKind::Particle) {
        return;
    }
    if !zones.iter().any(|r| r.cursor_over) {
        return;
    }
    let Some(cmds) = cmds else { return };
    let path = payload.path.clone();
    cmds.push(move |world: &mut World| open_asset_tab(world, &path, kind));
    commands.remove_resource::<AssetDragPayload>();
}

/// Handle "New Project" — close current project and return to splash screen.
/// Public so the bevy_ui shell can drive File > New/Open Project.
pub fn handle_new_project(world: &mut World) {
    world.remove_resource::<renzora_project_api::CurrentProject>();
    world
        .resource_mut::<NextState<SplashState>>()
        .set(SplashState::Splash);
    info!("Returning to splash screen for new project");
}

/// Handle "Open Project" — emit a marker resource the splash plugin
/// consumes (it owns the file dialog + AppConfig + state transition).
/// Keeps `renzora_editor_framework` decoupled from `renzora_splash`.
pub fn handle_open_project(world: &mut World) {
    world.insert_resource(renzora_project_api::RequestOpenProject);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run the pass the way a frame does: registered first, so the names
    /// spawned afterwards are changes it has not seen.
    fn world_with_pass() -> (World, bevy::ecs::system::SystemId) {
        let mut world = World::new();
        let pass = world.register_system(enforce_entity_ids);
        world.run_system(pass).unwrap();
        // A new frame: what is spawned now is newer than the pass's last run.
        world.increment_change_tick();
        (world, pass)
    }

    /// Two new entities, the one the pass reaches first on the left. The
    /// pass goes in `Entity` order, which is not spawn order.
    fn in_order(world: &mut World) -> (Entity, Entity) {
        let (a, b) = (world.spawn_empty().id(), world.spawn_empty().id());
        if a < b {
            (a, b)
        } else {
            (b, a)
        }
    }

    fn name_of(world: &World, e: Entity) -> String {
        world.get::<Name>(e).map(|n| n.as_str().to_string()).unwrap_or_default()
    }

    fn bind_of(world: &World, e: Entity) -> Option<String> {
        world.get::<renzora_scene_api::BindName>(e).map(|b| b.0.clone())
    }

    /// The first collision records the name the entity would have had.
    #[test]
    fn a_renamed_duplicate_remembers_its_name() {
        let (mut world, pass) = world_with_pass();
        let (first, second) = in_order(&mut world);
        world.entity_mut(first).insert(Name::new("face_jaw"));
        world.entity_mut(second).insert(Name::new("face_jaw"));
        world.run_system(pass).unwrap();
        assert_eq!(name_of(&world, second), "face_jaw_1");
        assert_eq!(bind_of(&world, second).as_deref(), Some("face_jaw"));
    }

    /// Scene UI elements keep their names, before their first build gives
    /// them a `Node` as well as after.
    #[test]
    fn scene_ui_elements_keep_their_names() {
        use renzora_ui_api::UiMarkup;
        let (mut world, pass) = world_with_pass();
        let (heading, panel) = in_order(&mut world);
        world.entity_mut(panel).insert((Name::new("welcome"), UiMarkup::new("node")));
        world.entity_mut(heading).insert((Name::new("WELCOME"), UiMarkup::new("text"), ChildOf(panel)));
        world.run_system(pass).unwrap();
        assert_eq!(name_of(&world, panel), "welcome");
        assert_eq!(name_of(&world, heading), "WELCOME");
    }

    /// A model's node of the same name, created first (as a scene tab's
    /// restore can), does not cost the scene's own top-level entity its name.
    #[test]
    fn a_top_level_entity_keeps_its_name_over_a_nested_one() {
        let (mut world, pass) = world_with_pass();
        let (node, authored) = in_order(&mut world);
        let model = world.spawn(Name::new("bistro")).id();
        world.entity_mut(node).insert((Name::new("ground"), ChildOf(model)));
        world.entity_mut(authored).insert(Name::new("ground"));
        world.run_system(pass).unwrap();
        assert_eq!(name_of(&world, authored), "ground");
        assert_eq!(name_of(&world, node), "ground_1");
    }

    /// A hidden helper of the same name (the Animation workspace's copy of a
    /// model, spawned first) does not cost the scene's entity its name.
    #[test]
    fn a_hidden_namesake_takes_no_name() {
        let (mut world, pass) = world_with_pass();
        let (copy, real) = in_order(&mut world);
        world.entity_mut(copy).insert((Name::new("mixamorig_neck"), HideInHierarchy));
        world.entity_mut(real).insert(Name::new("mixamorig_neck"));
        world.run_system(pass).unwrap();
        assert_eq!(name_of(&world, real), "mixamorig_neck");
        assert_eq!(name_of(&world, copy), "mixamorig_neck");
    }

    /// A second collision renames it again and must not record the first
    /// suffix as its name: the bone would stop matching its clip.
    #[test]
    fn a_second_rename_keeps_the_first_record() {
        let (mut world, pass) = world_with_pass();
        // The newcomer sorts before the bone, so it keeps `face_jaw_1` and
        // the bone is the one pushed on to `_2`.
        let (newcomer, bone) = in_order(&mut world);
        world.spawn(Name::new("face_jaw"));
        world.entity_mut(bone).insert((Name::new("face_jaw_1"), renzora_scene_api::BindName("face_jaw".into())));
        world.entity_mut(newcomer).insert(Name::new("face_jaw_1"));
        world.run_system(pass).unwrap();
        assert_eq!(name_of(&world, bone), "face_jaw_2");
        assert_eq!(bind_of(&world, bone).as_deref(), Some("face_jaw"));
    }

    #[test]
    fn suffixed_forms_are_recognised() {
        assert!(is_suffixed_form("face_jaw", "face_jaw"));
        assert!(is_suffixed_form("face_jaw_12", "face_jaw"));
        assert!(!is_suffixed_form("face_jaw_l", "face_jaw"));
        assert!(!is_suffixed_form("chin", "face_jaw"));
    }
}
