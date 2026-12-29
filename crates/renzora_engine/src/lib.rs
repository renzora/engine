//! Renzora Runtime — game engine core without editor dependencies.
//!
//! Provides the game camera and core systems.
//! When the editor is present, it renders to an offscreen image.
//! When standalone, it renders directly to the window.

pub mod asset_loading;
pub mod asset_progress;
pub mod asset_reader;
pub mod autoload;
#[cfg(feature = "render_3d")]
pub mod blockout;
pub mod camera;
pub mod camera_script;
mod camera_target_size;
pub mod crash;
pub mod debug_log;
#[cfg(feature = "render_3d")]
pub mod graphics_quality;
#[cfg(feature = "render_3d")]
mod gpu_culling;
#[cfg(feature = "gltf")]
pub mod material_binding;
#[cfg(feature = "render_3d")]
pub mod material_script;
#[cfg(feature = "render_3d")]
pub mod mesh_lod;
pub mod named_entities;
// The primitive meshers behind `MeshPrimitive` (cube, sphere and the
// procedural set) and the registry that names them. Only the `render_3d` mesh
// rehydration turns a primitive into a mesh, so without it they are code
// nothing calls; registered ungated, they kept Bevy's primitive meshers and
// all of these linked into a game that draws no mesh at all.
#[cfg(feature = "render_3d")]
pub mod procedural_meshes;
#[cfg(feature = "render_3d")]
pub mod procedural_meshes_more;
pub mod save_location;
pub mod scene_io;
pub mod screen_shake;
pub mod scene_stream;
#[cfg(feature = "render_3d")]
mod shapes;
#[cfg(feature = "render_2d")]
mod sprite_order;
#[cfg(feature = "render_3d")]
pub use shapes::builtin_shapes;
#[cfg(feature = "render_3d")]
pub mod texture_stream;
pub mod vfs;
pub mod world_partition;

pub use asset_progress::{AssetLoadProgress, LoadProgressState};
pub use asset_reader::{setup_asset_reader, ProjectAssetPath, SharedArchive};
pub use renzora_scene_api::{DefaultCamera, EditorCamera, EditorCamera2d, EditorLocked, EffectRouting, HideInHierarchy, IsolatedCamera, MeshColor, MeshInstanceData, MeshPrimitive, Persistent, PrimaryViewportCamera, SceneCamera, ShapeEntry, ShapeRegistry, ViewportCamera, ViewportCamera2d};
pub use renzora_project_api::{open_project, CurrentProject, PendingSceneLoad, PlayModeCamera, PlayModeState, PlayState, ProjectConfig, RenderingMode, ResolvedRenderingMode, ViewportRenderTarget, WindowConfig};
pub use vfs::Vfs;

// Re-export audio crate so downstream can use renzora_engine::audio types.
// Gated: the lean export strips `renzora_audio` for a silent game (no consumer
// of this re-export exists today, so it's purely a convenience alias).
#[cfg(feature = "audio")]
pub use renzora_audio;
// Re-export physics crate for downstream access. Gated: the lean export strips
// `renzora_physics` for a no-physics game (no consumer of this alias exists).
#[cfg(feature = "physics")]
pub use renzora_physics;

#[cfg(feature = "render_3d")]
use bevy::core_pipeline::prepass::DeferredPrepass;
#[cfg(feature = "render_3d")]
use bevy::pbr::DefaultOpaqueRendererMethod;
use bevy::prelude::*;
use renzora_lighting::Sun;

/// Set `DefaultOpaqueRendererMethod` to match the resolved rendering
/// mode. Bevy's PbrPlugin inserts a Forward default during its own
/// build; we override here so materials follow our resolved choice.
/// `insert_resource` is idempotent, so calling this multiple times is
/// safe. No-op in a 2D (`render_3d` off) build — there's no bevy_pbr.
#[cfg(not(feature = "render_3d"))]
fn apply_rendering_mode(_app: &mut App, _mode: RenderingMode) {}

#[cfg(feature = "render_3d")]
fn apply_rendering_mode(app: &mut App, mode: RenderingMode) {
    match mode {
        RenderingMode::Deferred => {
            app.insert_resource(DefaultOpaqueRendererMethod::deferred());
        }
        // Auto should already be resolved at this point — treat any
        // non-Deferred as Forward (which it semantically is).
        _ => {
            app.insert_resource(DefaultOpaqueRendererMethod::forward());
        }
    }
}

/// The 3D cameras [`ensure_deferred_prepass_on_cameras`] still has to equip.
#[cfg(feature = "render_3d")]
type CamerasWithoutDeferred = (
    With<Camera3d>,
    Without<DeferredPrepass>,
    Without<renzora_scene_api::ViewportOverlayCamera>,
);

/// Safety net: when the project is in Deferred mode, every `Camera3d`
/// in the scene needs `DeferredPrepass` so its prepass queue has the
/// deferred opaque phase. The main editor camera attaches it explicitly
/// at spawn (see `spawn_editor_camera`), but the editor also spins up
/// many auxiliary 3D cameras — material previews, particle/shader
/// previews, model+camera+canvas previews, animation studio, asset-
/// browser and material-editor thumbnails — each in its own crate.
/// Without DeferredPrepass on every one of them, `queue_prepass_material_meshes`
/// panics when a material's `OpaqueRendererMethod::Auto` resolves to
/// Deferred via the global default but the view has no deferred phase.
///
/// We also force `Msaa::Off` on each one. Deferred shading writes the
/// G-buffer at 1× while the depth attachment would be MSAA-resolved —
/// wgpu rejects the mismatched sample counts ("depth view count 4 but
/// color view count 1"). Several thumbnail / preview cameras opt into
/// 4× MSAA for crisper small-resolution renders; in Deferred mode they
/// have to give it up. The visual cost on a 128px thumbnail is minor.
///
/// We deliberately do NOT use an `Added<Camera3d>` filter. The resolved
/// rendering mode is `Forward` at app startup (default) and only flips
/// to `Deferred` once the project loads via `sync_rendering_mode_from_project`
/// at `OnEnter(SplashState::Editor)`. Any `Camera3d` spawned *before*
/// that moment (asset-browser/material thumbnails during splash, GLB-
/// embedded camera nodes added by scene rehydration during `Loading`,
/// etc.) was seen by an `Added<>` query when the mode check still
/// returned `false`, and would never be revisited. The `Without<DeferredPrepass>`
/// filter is what makes scanning every frame cheap: as soon as the
/// marker is on an entity, the query stops returning it.
///
/// The viewport overlay cameras are left out: they draw only gizmos, which
/// are forward and on top, so a deferred prepass would only add a G-buffer and
/// a full-screen lighting pass to every overlay redraw for nothing.
#[cfg(feature = "render_3d")]
fn ensure_deferred_prepass_on_cameras(
    rendering_mode: Res<ResolvedRenderingMode>,
    cameras: Query<Entity, CamerasWithoutDeferred>,
    mut commands: Commands,
) {
    if !rendering_mode.is_deferred() {
        return;
    }
    for entity in &cameras {
        commands
            .entity(entity)
            .try_insert((DeferredPrepass, Msaa::Off));
    }
}

/// Attach the `ContactShadows` receiver to every main 3D camera, forward and
/// deferred alike, so a light's `contact_shadows_enabled` (the Sun's switch)
/// takes effect. Same cheap `Without<>` scan + before-first-render timing as
/// [`ensure_deferred_prepass_on_cameras`].
///
/// Deferred cameras used to be left out. Bevy 0.19's deferred lighting
/// pipeline built its own key and never checked `Has<ContactShadows>`, so its
/// layout lacked binding 16 while the view's bind group carried it, and wgpu
/// crashed; the receiver went on forward cameras only, which left the Sun's
/// switch doing nothing in a deferred project. Bevy 0.20 specializes the
/// deferred lighting pass with the forward pass's own view key
/// (`ViewKeyCache`), which sets `CONTACT_SHADOWS` from `Has<ContactShadows>`,
/// so the layout and the bind group now always agree.
///
/// `Without<IsolatedCamera>` is load-bearing: contact shadows are a main-view
/// feature, and the offscreen utility cameras (material/model thumbnails, studio
/// previews, env bakes, the game-UI canvas) all carry `IsolatedCamera`. Attaching
/// `ContactShadows` to one of those — e.g. the material-thumbnail capture camera —
/// makes its mesh-view bind group expose binding 16 (`ContactShadowsUniform`)
/// while that render path's `pbr_opaque_mesh_pipeline` specializes *without* the
/// `CONTACT_SHADOWS` key (binding 16 absent), so wgpu hard-quits with a layout
/// mismatch. `renzora_skybox`/`renzora_night_stars` exclude these same cameras.
#[cfg(feature = "render_3d")]
fn ensure_contact_shadows_on_cameras(
    add_cameras: Query<
        (Entity, Has<DeferredPrepass>),
        (
            With<Camera3d>,
            Without<bevy::pbr::ContactShadows>,
            Without<IsolatedCamera>,
        ),
    >,
    // A camera that must not keep `ContactShadows` may have them anyway (a
    // scene that saved the component, say).
    carrying: Query<
        (Entity, Has<IsolatedCamera>, Has<DeferredPrepass>),
        With<bevy::pbr::ContactShadows>,
    >,
    mut commands: Commands,
) {
    for (entity, isolated, deferred) in &carrying {
        if isolated || !contact_shadows_allowed(deferred) {
            commands
                .entity(entity)
                .remove::<bevy::pbr::ContactShadows>();
        }
    }
    for (entity, deferred) in &add_cameras {
        if !contact_shadows_allowed(deferred) {
            continue;
        }
        commands
            .entity(entity)
            .try_insert(bevy::pbr::ContactShadows::default());
    }
}

/// Whether this platform can draw contact shadows on a main 3D camera.
///
/// - **Android: never.** The depth ray march behind them crashes the Mali
///   shader compiler (seen on a Pixel 7a, Mali-G710, driver r54p3) inside
///   `vkCreateGraphicsPipelines`, which takes the game down and cannot be
///   caught. It sits in the main PBR shader, so every 3D scene died on load.
/// - **Web: forward cameras only.** WebGPU allows 12 uniform buffers per shader
///   stage, and the deferred mesh view layout spends its last one elsewhere
///   (see the distance-fog note in `camera.rs`).
#[cfg(feature = "render_3d")]
fn contact_shadows_allowed(deferred: bool) -> bool {
    if cfg!(target_os = "android") {
        return false;
    }
    !(deferred && cfg!(target_arch = "wasm32"))
}

/// Render-world companion to [`ensure_contact_shadows_on_cameras`] that
/// closes a one-frame wgpu crash window in Bevy 0.19's contact-shadows path.
///
/// Bevy decides a mesh pipeline's `CONTACT_SHADOWS` key in
/// `check_views_need_specialization` (render set `PrepareAssets`) by testing for
/// a `ViewContactShadowsUniformOffset` on the view — but that offset isn't
/// written until `prepare_contact_shadows_settings` (set `PrepareResources`,
/// which the set chain `ExtractCommands → PrepareAssets → … → Prepare` runs
/// *later* the same frame). So the first frame a forward camera gains
/// `ContactShadows`, the opaque mesh pipeline specializes WITHOUT binding 16,
/// while that same frame's mesh-view bind group *does* emit binding 16. wgpu
/// validates the two layouts, finds binding 16 in the bind group but not the
/// pipeline, and hard-crashes ("Assigned entry with binding 16 not found in
/// expected bind group layout").
///
/// Our `PostUpdate` guard attaches `ContactShadows` reactively to the already
/// live editor camera, so it hits this window every time. Seeding a placeholder
/// offset *before* `check_views_need_specialization` makes the pipeline key
/// include `CONTACT_SHADOWS` from frame one; `prepare_contact_shadows_settings`
/// overwrites the real value later the same frame, before the bind group is
/// built. Fixes the crash for reactive attach, camera spawn, and
/// Forward↔Deferred switches alike.
#[cfg(feature = "render_3d")]
fn seed_contact_shadows_offset(
    mut commands: Commands,
    views: Query<
        Entity,
        (
            With<bevy::render::view::ExtractedView>,
            With<bevy::pbr::ContactShadows>,
            Without<bevy::pbr::ViewContactShadowsUniformOffset>,
        ),
    >,
) {
    for entity in &views {
        commands
            .entity(entity)
            .insert(bevy::pbr::ViewContactShadowsUniformOffset(0));
    }
}

/// Pull the rendering mode from the just-loaded project and propagate
/// it to `ResolvedRenderingMode` + `DefaultOpaqueRendererMethod`
/// **before** the editor camera spawns. Runs as the first step of
/// `OnEnter(SplashState::Editor)`, chained ahead of camera spawn so
/// the prepass attachments reflect the project's choice.
///
/// No-op when there's no project (engine started without one — splash
/// keeps spinning or the user backed out).
#[cfg(feature = "render_3d")]
pub fn sync_rendering_mode_from_project(
    project: Option<Res<CurrentProject>>,
    mut resolved: ResMut<ResolvedRenderingMode>,
    mut default_method: ResMut<DefaultOpaqueRendererMethod>,
) {
    let Some(project) = project else { return; };
    let mode = project.config.rendering.mode.resolve();
    resolved.0 = mode;
    *default_method = match mode {
        RenderingMode::Deferred => DefaultOpaqueRendererMethod::deferred(),
        _ => DefaultOpaqueRendererMethod::forward(),
    };
    info!("[runtime] rendering mode synced from project: {:?}", mode);
}

/// Plugin that adds the game runtime: camera, scene, and core systems.
/// In non-editor mode, also handles project loading from CLI args.
#[derive(Default)]
pub struct RuntimePlugin;

impl Plugin for RuntimePlugin {
    fn build(&self, app: &mut App) {
        info!("[runtime] RuntimePlugin");
        // Models stored as `.rvg` load as glTF models (their scene goes
        // through Bevy's glTF loader), in the editor and the game alike.
        #[cfg(feature = "gltf")]
        app.add_plugins(renzora_rvg::model::RvgModelPlugin);
        // Editor-vs-game branch. `renzora_engine` is compiled lean (no `editor`
        // cargo feature), so the editor/runtime split that used to be
        // `#[cfg]`-gated is decided at RUNTIME from `EditorSession`, inserted by
        // `add_engine_plugins(is_editor)` before this plugin builds. Defaults to
        // game (`false`) if absent — the safe shipping behaviour.
        let is_editor = app
            .world()
            .get_resource::<renzora_project_api::EditorSession>()
            .map(|s| s.0)
            .unwrap_or(false);
        // Default rendering mode (auto-resolved by platform). Gets
        // overridden below if `project.toml` specifies an explicit
        // mode. Must exist before camera spawn so the spawn site can
        // decide whether to attach `DeferredPrepass`.
        app.init_resource::<ResolvedRenderingMode>();
        let initial_mode = app.world().resource::<ResolvedRenderingMode>().0;
        info!("[runtime] default rendering mode: {:?}", initial_mode);
        apply_rendering_mode(app, initial_mode);
        // The active graphics-quality tier, readable by every renderer crate
        // (clouds, environment-map IBL, the enforcement below). Exists in both
        // editor and game so downstream reads never miss it; the runtime seeds
        // it from project config in every session (`graphics_quality`).
        app.init_resource::<renzora_project_api::ResolvedGraphicsQuality>();
        app.register_type::<MeshPrimitive>()
            .register_type::<MeshColor>()
            .register_type::<renzora_scene_api::EditedMesh>()
            .register_type::<MeshInstanceData>()
            .register_type::<renzora_scene_api::MeshLod>()
            .register_type::<renzora_scene_api::StandardGeometry>()
            .register_type::<SceneCamera>()
            // The editor seeds it onto every scene camera, so a game reads it
            // back from every scene; unregistered, each load warned.
            .register_type::<renzora_scene_api::CameraEffectsSeeded>()
            // The editor's saved view, which every scene camera the editor
            // saved carries; a game reads past it.
            .register_type::<renzora_scene_api::SceneCameraOrbit>()
            .register_type::<renzora_scene_api::SceneInstance>()
            .register_type::<renzora_scene_api::WorldPartition>()
            .register_type::<renzora_scene_api::PartitionCell>()
            // Registered by the HOST, not by whatever renders splats, so a
            // scene containing one still loads and saves cleanly with no splat
            // renderer installed: the component rides along as inert data
            // instead of failing type-path resolution.
            .register_type::<renzora_scene_api::GaussianSplat>()
            .register_type::<renzora_scene_api::DefaultCamera>()
            .register_type::<renzora_scene_api::CameraRenderResolution>()
            .register_type::<renzora_viewport_api::RenderResolution>()
            .register_type::<renzora_viewport_api::GraphicsQuality>()
            .register_type::<renzora_scene_api::CameraPreset>()
            .register_type::<renzora_scene_api::CameraPresets>()
            .register_type::<renzora_scene_api::EntityGroup>()
            // Authored identity: the icon and label colour picked in the
            // inspector's entity header. Registered by the host, not the
            // editor, so a scene carrying them still loads in the shipped game.
            .register_type::<renzora_scene_api::EntityIcon>()
            .register_type::<renzora_scene_api::EntityLabelColor>()
            // The hierarchy's root order, saved so a scene reopens in the
            // order it was left in.
            .register_type::<renzora_scene_api::HierarchyOrder>()
            // A child's place among its siblings, written into scene files
            // and consumed by the load; see `scene_io::sibling_order`.
            .register_type::<renzora_scene_api::SiblingIndex>()
            // The editor's "select as one object" choice. Saved with the scene,
            // so registered by the host for the same reason as the two above.
            .register_type::<renzora_scene_api::PickAsUnit>()
            // The hierarchy's eye. Saved with the scene and read by the game,
            // which hides it or not by the project setting.
            .register_type::<renzora_scene_api::EditorHidden>()
            .register_type::<renzora_scene_api::Persistent>()
            .register_type::<renzora_scene_api::Node2d>()
            .register_type::<renzora_scene_api::YSort>()
            .register_type::<renzora_scene_api::SpriteImagePath>()
            .register_type::<renzora_scene_api::SpriteCustomSize>()
            .register_type::<renzora_scene_api::SpriteLook>()
            .register_type::<renzora_scene_api::SpriteDrawMode>()
            .register_type::<renzora_scene_api::SpriteSheet>()
            .register_type::<renzora_scene_api::SpriteAtlasRegion>()
            .register_type::<renzora_animation_api::SpriteImages>()
            .register_type::<renzora_scene_api::ReflectionProbeSource>()
            .register_type::<renzora_world_api::WorldEnvironment>()
            .register_type::<Sun>();

        // Saved games go in a folder named for the game, known once the
        // project loads. Editor and game alike; see `save_location`.
        app.add_systems(
            Update,
            save_location::point_saves_at_project
                .run_if(resource_exists_and_changed::<CurrentProject>),
        );

        // Engine-wide blockout-grid handle for untextured primitives.
        // Registered UNCONDITIONALLY (editor and game sessions both spawn
        // shapes) — it must not live in the `!is_editor` startup block below,
        // where a first version of this silently never ran in the editor. Built
        // at plugin-build time so the editor bundle's later
        // `DefaultGridTexture::from_world` finds and reuses the handle;
        // `add_default_rendering` runs before the engine plugins, so
        // `Assets<Image>` already exists (headless server: it doesn't, and
        // the grid is correctly skipped).
        #[cfg(feature = "render_3d")]
        if app.world().contains_resource::<Assets<Image>>() {
            let mut images = app.world_mut().resource_mut::<Assets<Image>>();
            let grid = renzora_render_api::GridTexture {
                color: images.add(renzora_render_api::build_grid_image()),
                normal: images.add(renzora_render_api::build_grid_normal_image()),
            };
            app.insert_resource(grid);
        }

        // Register the .rmip asset loader so import-baked mipmapped
        // textures can be loaded via `asset_server.load("...rmip")`.
        app.add_plugins(renzora_rmip::RmipPlugin);

        // Asset-path rename/move notifications. Observers (MeshInstanceData,
        // AnimatorComponent, etc.) listen and patch stored asset-relative
        // paths so moved assets don't leave dangling references in the scene.
        app.add_observer(apply_asset_path_changes_to_mesh_instances);
        // Keep project.toml's scene paths pointing at the files they name.
        app.add_observer(follow_project_scene_paths);

        // Camera2d viewport_origin override (Godot convention: world (0,0)
        // renders at the top-left of the viewport instead of the centre).
        // Registered unconditionally so the editor's preset spawns and the
        // runtime's scene load *both* fix the projection. The companion
        // observer catches reflection-loaded `Projection` overwrites.
        app.add_observer(camera::on_camera_2d_inserted);
        app.add_observer(camera::on_projection_inserted_for_2d);
        // Bevy 0.20 made screen-space transmission opt-in per camera; keep it
        // on everywhere so refractive materials look as they always have.
        #[cfg(feature = "render_3d")]
        app.add_observer(camera::on_camera_3d_added_enable_transmission);

        // Sprite scene systems — the 2D half of the pipeline, stripped from a
        // 3D-only lean export via the `render_2d` feature (mirror of how
        // `render_3d` strips PBR from a 2D export).
        #[cfg(feature = "render_2d")]
        {
            // Sprite image binding — needs to run in both editor and runtime
            // builds. In the editor it picks up drag-drop / inspector edits;
            // in the runtime it re-binds Handle<Image> from the path string
            // after scene reflection load (Handle IDs don't survive saves).
            // The observer pattern catches reflection inserts where
            // `Changed<>` doesn't. Two observers cover both insert orders:
            // the path-insert observer fires when `SpriteImagePath` arrives
            // (post-Sprite case), and the sprite-insert observer catches
            // the reverse order (Sprite arrives after the path is already
            // there — common with reflection scene loads).
            app.add_observer(scene_io::on_sprite_image_path_inserted);
            app.add_observer(scene_io::on_sprite_inserted_apply_image_path);
            // Sprites at the same z draw in a fixed order instead of
            // swapping from frame to frame.
            sprite_order::register(app);
            // Load-order safety net: a scene serializes `SpriteImagePath`
            // before `SpriteCustomSize`, so the Sprite is spawned/bound before
            // the saved size lands. This observer applies the size once it's
            // inserted onto an entity that already has a Sprite; the pair of
            // sprite-image observers covers the reverse order. Both editor and
            // runtime, so a resized sprite keeps its size on reload and export.
            app.add_observer(scene_io::on_sprite_custom_size_inserted);
            // Editor-side: mirror user-resized `Sprite.custom_size` into the
            // serializable `SpriteCustomSize` so it survives scene save/load
            // (bevy's `Sprite` itself is dropped by the save filter).
            //
            // Every sprite system here works only on entities carrying the
            // component it is gated on (the first two through a `Changed`
            // filter), so with none in the scene, as in any 3D scene, it has
            // nothing to do and nothing to miss.
            app.add_systems(
                Update,
                scene_io::mirror_sprite_custom_size.run_if(any_with_component::<bevy::sprite::Sprite>),
            );
            // A path written into an existing `SpriteImagePath` (not
            // inserted) still loads its image.
            app.add_systems(
                Update,
                scene_io::rebind_changed_sprite_image_paths
                    .run_if(any_with_component::<renzora_scene_api::SpriteImagePath>),
            );
            // Sprite-sheet cropping: derive `Sprite.rect` from the persisted
            // `SpriteSheet` grid + loaded image size. Runs in both editor and
            // runtime so a frame animated by the animation panel plays back
            // identically in the exported game.
            app.add_systems(
                Update,
                scene_io::apply_sprite_sheet_crop.run_if(any_with_component::<renzora_scene_api::SpriteSheet>),
            );
            // Flip, tint and nine-slice / tile from the saved `SpriteLook`,
            // editor and game alike, since `Sprite` itself is never saved.
            app.add_systems(
                Update,
                scene_io::apply_sprite_look.run_if(any_with_component::<renzora_scene_api::SpriteLook>),
            );
            app.add_observer(scene_io::on_sprite_sheet_removed);
            // Multi-tile "object" cropping: derive `Sprite.rect` from the
            // persisted `SpriteAtlasRegion` block so a tree/house stamped as a
            // single sprite from a multi-tile palette selection renders (and
            // reopens/ships) as one entity showing its atlas slice.
            app.add_systems(
                Update,
                scene_io::apply_sprite_atlas_region
                    .run_if(any_with_component::<renzora_scene_api::SpriteAtlasRegion>),
            );
            // Y-sort: derive Z from world Y for `YSort` entities so lower
            // sprites draw in front (top-down "walk behind the tree" ordering).
            // Both editor and runtime — the sort must look the same shipped.
            app.add_systems(
                Update,
                scene_io::apply_y_sort.run_if(any_with_component::<renzora_scene_api::YSort>),
            );
        }

        app.add_plugins(debug_log::DebugLogPlugin);

        // Web: back the shared text reader with the browser's directory handle.
        // Its default reads through `std::fs`, which on wasm fails for every
        // path — that is what left the material resolver reporting "Failed to
        // read material file" for every `.material` in the project.
        //
        // OUTSIDE the `!is_editor` block below, deliberately. The rpak branch in
        // there installs its own reader, but only for a shipped game; the editor
        // never enters it, so a reader installed there would never reach the
        // editor that actually needs one.
        //
        // Installed here rather than in `renzora` because that crate is the
        // contract crate and holds no dependency beyond Bevy and serde. One
        // override covers every `VirtualFileReader` consumer.
        #[cfg(target_arch = "wasm32")]
        app.insert_resource(renzora_project_api::VirtualFileReader::new(|path| {
            renzora_webfs::read_text_cached(std::path::Path::new(path))
        }));

        // Game startup: rpak/project/scene load + scene rehydration. Runs only
        // in a game session — in the editor the splash/project flow owns this.
        if !is_editor {
            // Try VFS first (rpak), then CLI --project, then local project.toml
            let vfs = Vfs::detect();

            if vfs.has_archive() {
                // Share the archive with the asset reader so it can serve
                // assets directly from memory (no temp extraction needed).
                if let Some(archive_arc) = vfs.archive_arc() {
                    if let Some(shared) = app.world().get_resource::<SharedArchive>() {
                        shared.set(archive_arc);
                    }
                }

                // Load project config from the rpak archive
                if let Some(toml_str) = vfs.read_string("project.toml") {
                    match toml::from_str::<ProjectConfig>(&toml_str) {
                        Ok(mut config) => {
                            info!("Loaded project from rpak: {}", config.name);
                            if let Some(scene) = parse_scene_arg() {
                                info!("[runtime] --scene: starting in {scene}");
                                config.main_scene = scene;
                            }
                            // Use a sentinel path — scene_io reads from Vfs, not disk.
                            let project_path = std::path::PathBuf::from(".");
                            // Same timing fix as the disk path below: set
                            // the asset reader path before Startup so
                            // observer-driven asset loads resolve correctly.
                            if let Some(asset_path) = app.world().get_resource::<ProjectAssetPath>()
                            {
                                asset_path.set(project_path.clone());
                            }
                            // Override the default rendering mode if the
                            // project explicitly specifies one. `Auto`
                            // (default) resolves to platform-appropriate.
                            let resolved = config.rendering.mode.resolve();
                            info!("[runtime] rendering mode (rpak): {:?}", resolved);
                            app.insert_resource(ResolvedRenderingMode(resolved));
                            apply_rendering_mode(app, resolved);
                            app.insert_resource(CurrentProject {
                                path: project_path,
                                config,
                            });
                        }
                        Err(e) => {
                            error!("Failed to parse project.toml from rpak: {}", e);
                        }
                    }
                } else {
                    error!("rpak archive has no project.toml");
                }
                // The project's translations. The language runtime cannot
                // open the archive, so they are handed over here, before it
                // builds and chooses the language the game starts in.
                if let Some(archive) = vfs.archive() {
                    let sources: Vec<(String, String)> = archive
                        .paths()
                        .filter(|p| p.starts_with("languages/") && p.to_ascii_lowercase().ends_with(".toml"))
                        .filter_map(|key| vfs.read_string(key).map(|src| (key.to_string(), src)))
                        .collect();
                    app.insert_resource(renzora_lang_api::ProjectLanguagePacks { sources });
                    // The project's themes, for the same reason: a game lists
                    // them by looking in `themes/`, and an archive has no
                    // folder to look in. See `renzora_ui::game_theme`.
                    let files: Vec<(String, String)> = archive
                        .paths()
                        .filter(|p| p.starts_with("themes/") && p.to_ascii_lowercase().ends_with(".toml"))
                        .filter_map(|key| vfs.read_string(key).map(|src| (key.to_string(), src)))
                        .collect();
                    app.insert_resource(renzora_project_api::ProjectThemeSources { files });
                }
                // Provide a VirtualFileReader backed by Vfs so material/shader
                // resolution reads from the rpak archive instead of disk.
                let vfs_for_reader = vfs.clone();
                app.insert_resource(renzora_project_api::VirtualFileReader::new(move |path| {
                    vfs_for_reader.read_string(path)
                }));
                // The same archive for plugins, as bytes: the files a plugin
                // shipped in it at export (a compiled build, a runtime) are
                // binary, and a plugin reads them off its own threads.
                if let Some(archive) = vfs.archive_arc() {
                    renzora_project_api::install_game_archive(std::sync::Arc::new(PluginArchive(archive)));
                }
                app.insert_resource(vfs);
            } else {
                app.insert_resource(vfs);

                #[cfg(not(target_arch = "wasm32"))]
                let project_path = parse_project_arg().or_else(|| {
                    let local = std::path::PathBuf::from("project.toml");
                    if local.exists() {
                        Some(local)
                    } else {
                        None
                    }
                });
                #[cfg(target_arch = "wasm32")]
                let project_path: Option<std::path::PathBuf> = None;

                if let Some(toml_path) = project_path {
                    match open_project(&toml_path) {
                        Ok(mut project) => {
                            info!(
                                "Loaded project: {} ({})",
                                project.config.name,
                                project.path.display()
                            );
                            if let Some(scene) = parse_scene_arg() {
                                info!("[runtime] --scene: starting in {scene}");
                                project.config.main_scene = scene;
                            }
                            // Set the asset reader path *immediately*,
                            // before any Startup system runs. Otherwise
                            // `load_current_scene` (Startup) fires
                            // observers like `on_sprite_image_path_inserted`
                            // which call `asset_server.load(...)` while
                            // the asset reader still has no project_path
                            // — the load resolves to "not found" and
                            // sprites render invisibly. The Update-time
                            // `sync_project_asset_path` system also runs,
                            // but only after the damage is done.
                            if let Some(asset_path) = app.world().get_resource::<ProjectAssetPath>()
                            {
                                asset_path.set(project.path.clone());
                            }
                            // Override default rendering mode if the
                            // project specifies one.
                            let resolved = project.config.rendering.mode.resolve();
                            info!("[runtime] rendering mode (disk): {:?}", resolved);
                            app.insert_resource(ResolvedRenderingMode(resolved));
                            apply_rendering_mode(app, resolved);
                            app.insert_resource(project);
                        }
                        Err(e) => {
                            error!("Failed to load project from {}: {}", toml_path.display(), e);
                        }
                    }
                }
            }

            app.add_systems(
                Startup,
                (
                    setup_vfs_script_reader,
                    autoload::load_autoloads,
                    scene_io::load_current_scene,
                )
                    .chain(),
            )
            .add_systems(
                Update,
                scene_io::expand_added_scene_instances.run_if(scene_io::scene_instance_added_in_game),
            )
            .add_systems(
                Update,
                (
                    // Each rehydrate fixes up only the entities its gate finds
                    // (`rehydrate_suns` reacts to `Added<Sun>`), so a shut gate
                    // means nothing to fix and nothing missed.
                    scene_io::rehydrate_suns.run_if(scene_io::suns_present),
                    scene_io::rehydrate_lights.run_if(scene_io::lights_need_rehydrate),
                    scene_io::rehydrate_visibility.run_if(scene_io::visibility_needs_rehydrate),
                ),
            )
            .add_systems(
                Update,
                (
                    scene_io::rehydrate_cameras.run_if(scene_io::cameras_need_rehydrate),
                    scene_io::sync_play_mode_camera,
                    scene_io::enforce_single_active_camera,
                ),
            )
            // `Last`, so everything that spawns this frame has had its commands
            // applied before the guard looks. It is two-strike anyway, but
            // running at the end of the frame keeps the suspect set from
            // churning against systems that spawn in `Update`.
            .add_systems(Last, named_entities::reject_unnamed_entities);

            // 3D mesh + glTF model rehydration — only with the `render_3d` pipeline
            // (a 2D game has no 3D primitives or glTF models). Loading glTF is
            // purely visual, so it also skips on a dedicated server (no render
            // world; its `server.rpak` strips meshes, avoiding "Path not found").
            #[cfg(feature = "render_3d")]
            // `apply_edited_meshes` is chained after the primitive rehydrate
            // so an edited primitive's geometry deterministically wins the
            // same-frame `Mesh3d` insert race.
            app.add_systems(
                Update,
                (
                    scene_io::rehydrate_meshes.run_if(scene_io::meshes_need_rehydrate),
                    scene_io::apply_edited_meshes.run_if(scene_io::edited_meshes_pending),
                )
                    .chain(),
            );

            // Split from the primitive rehydrate above rather than chained onto
            // it: these two load `bevy::gltf::Gltf`, so they compile out with the
            // `gltf` feature, and a `#[cfg]` can't sit on a link in a method
            // chain. Primitive rehydration is unaffected either way.
            #[cfg(feature = "gltf")]
            app.add_systems(
                Update,
                (
                    // `Added<MeshInstanceData>` is its trigger.
                    scene_io::rehydrate_mesh_instances
                        .run_if(any_with_component::<renzora_scene_api::MeshInstanceData>),
                    scene_io::finish_mesh_instance_rehydrate
                        .run_if(any_with_component::<scene_io::PendingMeshInstanceRehydrate>),
                )
                    .run_if(not(resource_exists::<renzora_project_api::DedicatedServer>)),
            );

            // Re-link spawned glTF meshes to the `.material` graphs the
            // importer extracted. Editor-only until now, which meant a
            // shipped game silently rendered the raw glTF material instead —
            // invisible for a metal-rough model, and a scene of untextured
            // white metal for a spec-glossiness one. See `material_binding`.
            // The editor registers `renzora_viewport`'s equivalents, which
            // additionally arm the hierarchy flatten pass.
            #[cfg(feature = "gltf")]
            app.add_observer(material_binding::bind_scene_models_on_ready)
                .add_systems(
                    Update,
                    material_binding::bind_material_refs
                        .run_if(not(resource_exists::<renzora_project_api::DedicatedServer>)),
                );
        }

        // Distance LODs + texture tier streaming run in BOTH sessions — the
        // editor registers its own mesh-instance rehydrate (renzora_scene),
        // and these ride on its results, so they must NOT sit inside the
        // `!is_editor` game-boot block above (they'd silently never exist in
        // the editor — LOD probes wouldn't run and the texture settings
        // resource would be missing, which the Streaming panel surfaces as
        // "disabled").
        #[cfg(feature = "render_3d")]
        {
            // Keep the blockout grid a constant size in world units however a
            // shape is scaled or modeled. In `PostUpdate` after transform
            // propagation because it reads world scale, and a frame behind would
            // show a stretched grid for that frame every time the gizmo moves.
            app.add_systems(
                PostUpdate,
                blockout::project_blockout_uvs.after(TransformSystems::Propagate),
            );

            // Let the GPU cull ordinary meshes instead of the CPU testing every
            // one against each view every frame. Before the visibility pass so
            // a new mesh is never CPU-culled first; in both sessions so the
            // editor viewport and the game draw the same way.
            app.add_systems(
                PostUpdate,
                gpu_culling::hand_culling_to_gpu
                    .before(bevy::camera::visibility::VisibilitySystems::CheckVisibility),
            );

            // Push `MeshColor` edits into the material. Here rather than beside
            // `rehydrate_meshes` in the game-boot block above, for exactly the
            // reason this block exists: that block is `!is_editor`, and the one
            // place a colour is edited by hand is the editor's inspector.
            // Both systems take their materials from one shared set, one per
            // colour, so primitives of a colour batch. Initialised here, the
            // block both sessions reach.
            // `set_material_color` from scripts. Both sessions, so a script
            // previewed in the editor recolours too.
            app.add_observer(material_script::handle_set_material_color);
            app.init_resource::<blockout::BlockoutMaterials>()
                // Both react only to their component changing.
                .add_systems(
                    Update,
                    (
                        blockout::apply_mesh_color.run_if(any_with_component::<renzora_scene_api::MeshColor>),
                        scene_io::rebuild_changed_primitives
                            .run_if(any_with_component::<renzora_scene_api::MeshPrimitive>),
                    ),
                );

            // Distance LODs ride the mesh-instance rehydrate wave:
            // probe → spawn variants → tag meshes with VisibilityRange. The
            // first two load `_lodN.glb` variants through `bevy::gltf`, so they
            // go with the `gltf` feature; the taggers work on whatever subtrees
            // exist and are kept unconditionally (they simply find none).
            #[cfg(feature = "gltf")]
            app.add_systems(
                Update,
                (
                    mesh_lod::probe_mesh_lods.run_if(
                        any_match_filter::<(
                            With<renzora_scene_api::MeshInstanceData>,
                            With<Children>,
                            Without<mesh_lod::LodProbed>,
                            Without<scene_io::MeshInstanceLoadFailed>,
                        )>,
                    ),
                    mesh_lod::finish_lod_spawn.run_if(any_with_component::<mesh_lod::PendingLodSpawn>),
                )
                    .run_if(not(resource_exists::<renzora_project_api::DedicatedServer>)),
            );
            // A new mesh is tagged only under a model with LODs applied, and
            // `reapply_lod_config` reacts only to `Changed<MeshLod>`; with
            // neither component anywhere both have nothing to do, and their
            // change filters still see what arrived meanwhile once they run.
            app.add_systems(
                Update,
                (
                    mesh_lod::tag_new_lod_meshes.run_if(any_with_component::<mesh_lod::LodApplied>),
                    mesh_lod::reapply_lod_config.run_if(any_with_component::<renzora_scene_api::MeshLod>),
                )
                    .run_if(not(resource_exists::<renzora_project_api::DedicatedServer>)),
            );
            // Second tagger pass right before visibility is computed: glTF
            // world-asset instantiation can land meshes after Update's pass,
            // and an untagged LOD mesh renders fully visible for that frame —
            // a one-frame double-draw flash on top of the other level. This
            // instance's own change ticks see those late arrivals the same
            // frame, so nothing reaches the renderer untagged.
            app.add_systems(
                PostUpdate,
                mesh_lod::tag_new_lod_meshes
                    .before(bevy::camera::visibility::VisibilitySystems::CheckVisibility)
                    .run_if(any_with_component::<mesh_lod::LodApplied>)
                    .run_if(not(resource_exists::<renzora_project_api::DedicatedServer>)),
            );
            // Texture tier streaming: coarse timer — tier flips don't need
            // frame-rate reactivity and each tick walks all material users.
            app.init_resource::<texture_stream::TextureStreamingSettings>()
                .add_systems(
                    Update,
                    texture_stream::stream_texture_tiers
                        .run_if(not(resource_exists::<renzora_project_api::DedicatedServer>))
                        .run_if(bevy::time::common_conditions::on_timer(
                            std::time::Duration::from_millis(500),
                        )),
                );
        }

        // Camera scripting: `set_fov(degrees)` and `camera_fov()`. FOV sits
        // inside the `Projection` enum, which the generic reflect paths cannot
        // reach, so it needs a declared action and a reflected mirror.
        app.register_type::<camera_script::CameraReadState>()
            .add_observer(camera_script::handle_camera_script_actions)
            .add_systems(
                Update,
                (
                    camera_script::auto_init_camera_read_state.run_if(
                        any_match_filter::<(With<Camera>, With<Projection>, Without<camera_script::CameraReadState>)>,
                    ),
                    // The mirror only moves when the projection does, or when
                    // something wrote over it (which it puts back).
                    camera_script::update_camera_read_state.run_if(
                        any_match_filter::<(
                            With<camera_script::CameraReadState>,
                            Or<(Changed<Projection>, Changed<camera_script::CameraReadState>)>,
                        )>,
                    ),
                )
                    .chain(),
            );
        #[cfg(feature = "scripting")]
        {
            let mut extensions = app.world_mut().get_resource_or_insert_with(
                renzora_scripting::extension::ScriptExtensions::default,
            );
            extensions.register(camera_script::CameraScriptExtension);
        }

        // `screen_shake { intensity, duration }`. The offset comes off in
        // `PreUpdate` and goes back on in `PostUpdate` before propagation, so
        // camera scripts in between always read the steady pose; see the module.
        app.init_resource::<screen_shake::ScreenShake>()
            .add_observer(screen_shake::handle_screen_shake)
            .add_systems(PreUpdate, screen_shake::remove_shake.run_if(any_with_component::<screen_shake::AppliedShake>))
            .add_systems(
                PostUpdate,
                screen_shake::apply_shake
                    .run_if(|shake: Res<screen_shake::ScreenShake>| shake.remaining > 0.0)
                    .before(TransformSystems::Propagate),
            );

        // Keep ProjectAssetPath in sync with CurrentProject so the asset reader
        // always resolves from the correct project directory.
        // Both act only on a frame the project (or the archive) changed, and
        // test exactly that first; the gate is the same test before dispatch.
        app.add_systems(
            Update,
            sync_project_asset_path.run_if(resource_exists_and_changed::<CurrentProject>),
        );
        #[cfg(not(target_arch = "wasm32"))]
        app.add_systems(
            Update,
            install_audio_asset_loader.run_if(
                resource_exists_and_changed::<CurrentProject>
                    .or_eager(resource_exists_and_changed::<crate::vfs::Vfs>),
            ),
        );

        // 3D render setup (deferred prepass + contact-shadows fix) — only with the
        // `render_3d` pipeline. A 2D export drops bevy_pbr, so none of this exists.
        #[cfg(feature = "render_3d")]
        {
            // Safety net: in Deferred mode, ensure every 3D camera carries
            // DeferredPrepass so its prepass queue includes the deferred
            // opaque phase. Covers editor previews/thumbnails that spawn
            // their own Camera3d entities without our explicit attachment.
            app.add_systems(
                PostUpdate,
                (
                    ensure_deferred_prepass_on_cameras,
                    ensure_contact_shadows_on_cameras,
                ),
            );

            // Render-world half of the contact-shadows fix: seed the view's
            // `ViewContactShadowsUniformOffset` before Bevy reads it to pick the
            // mesh pipeline key, so the pipeline and the bind group agree on binding
            // 16 from the first frame. See `seed_contact_shadows_offset` for the race.
            if let Some(render_app) = app.get_sub_app_mut(bevy::render::RenderApp) {
                render_app.add_systems(
                    bevy::render::Render,
                    seed_contact_shadows_offset
                        .in_set(bevy::render::RenderSystems::PrepareAssets)
                        .before(bevy::pbr::check_views_need_specialization),
                );
            }
        }

        app.init_resource::<ViewportRenderTarget>()
            .init_resource::<renzora_viewport_api::Viewports>()
            .init_resource::<camera::ViewportTargetsBound>()
            .init_resource::<camera::Viewport2dTargetsBound>()
            .init_resource::<scene_io::SceneLoadState>()
            .init_resource::<scene_io::SceneReferenceCache>()
            .init_resource::<asset_progress::AssetLoadProgress>()
            .init_resource::<renzora_platform_api::SceneLoadWork>()
            .add_systems(
                Update,
                (
                    asset_progress::tick_asset_load_progress,
                    asset_progress::publish_asset_progress_to_bridge,
                    asset_progress::publish_scene_load_to_bridge,
                )
                    .chain(),
            );
        // Scene-load completion → scripts. Observers rather than edits at each
        // `world.trigger` site: the streamer, the synchronous loader and the
        // failure paths all fire these events from four different places, and
        // a future fifth would silently miss the inbox.
        app.add_observer(push_scene_loaded_to_scripts);
        app.add_observer(push_scene_load_failed_to_scripts);
        // Global (autoload) scenes in an editor play session — a game build
        // loads them at Startup instead. See the `autoload` module docs.
        app.init_resource::<autoload::AutoloadedEntities>()
            .add_observer(autoload::on_load_autoload_scenes)
            .add_observer(autoload::on_unload_autoload_scenes)
            .add_systems(Update, autoload::propagate_persistent_to_children);
        #[cfg(feature = "render_3d")]
        app.insert_resource(shapes::builtin_shapes());
        app.init_resource::<renzora_scene_api::EffectRouting>();
        // Before Bevy measures camera targets; see the module for the crash.
        camera_target_size::plugin(app);
        app.init_resource::<renzora_project_api::PendingSceneLoad>();
        asset_loading::plugin(app);
        app.init_resource::<scene_stream::SceneStreams>();
        // The stream driver runs right after the request drain so a swap's
        // parse task is polled the same frame it was queued; the instance
        // driver decides load/unload before the driver polls, so a freshly
        // requested expansion starts parsing the same frame.
        app.add_systems(
            Update,
            (
                // All three are exclusive, so each is a sync point for the whole
                // schedule even on a frame its own first check sends it home.
                // Each condition is that first check.
                process_pending_scene_loads
                    .run_if(|p: Res<renzora_project_api::PendingSceneLoad>| !p.requests.is_empty()),
                scene_stream::drive_streamed_scene_instances
                    .run_if(scene_stream::instance_streaming_live),
                scene_stream::drive_scene_streams
                    .run_if(scene_stream::scene_streams_pending),
            )
                .chain()
                .in_set(renzora_scene_api::SceneArrivalSet),
        );
        // A world partition's cells carry their own copy of its radii (a game
        // streams them as plain instances); keep it in step when it is edited.
        app.add_systems(
            Update,
            (
                // Reacts only to `Changed<WorldPartition>`.
                world_partition::sync_partition_cell_radii
                    .run_if(any_with_component::<renzora_scene_api::WorldPartition>),
                world_partition::file_cells_under_partition.run_if(world_partition::has_loose_cells),
                world_partition::reveal_ready_cells.run_if(world_partition::reveals_pending),
                (
                    world_partition::clean_up_cell_hlods,
                    world_partition::spawn_cell_hlods,
                    world_partition::swap_cell_hlods,
                    world_partition::report_stand_in_gaps,
                )
                    .chain()
                    // All four walk cells or their stand-ins, and a stand-in
                    // outliving its cell keeps the gate open until it is
                    // cleaned up. The gap report's `Local` is pruned to live
                    // cells on every run.
                    .run_if(
                        any_match_filter::<
                            Or<(With<renzora_scene_api::PartitionCell>, With<world_partition::PartitionHlod>)>,
                        >,
                    ),
            ),
        );
        #[cfg(feature = "render_3d")]
        app.add_systems(
            Update,
            world_partition::manage_stream_upload_budget.run_if(world_partition::upload_budget_may_change),
        );

        // In a game session, populate EffectRouting from scene cameras. The
        // editor wires effect routing through its own viewport cameras (the
        // editor camera registration lives in `renzora_engine_editor`).
        if !is_editor {
            app.add_systems(Update, update_runtime_effect_routing);
        }

        // The graphics-quality tier, in every session. It is a game setting,
        // so the runtime applies it live from `CurrentProject`: to the game's
        // cameras in a game, and to the viewport cameras in the editor, which
        // only edits the value. The module doc covers which cameras, and why
        // the tier is resolved in `Startup` and `PostUpdate` rather than
        // `Update` (a sky-probe resize there crashed the filter).
        #[cfg(feature = "render_3d")]
        graphics_quality::register(app);

        // Editor camera lifecycle, the save-scene observer and the 2D
        // auto-view-switch moved to the `renzora_engine_editor` crate
        // (`EngineEditorPlugin`, Editor scope) — installed only by the editor
        // bundle, so the lean runtime carries none of it.
    }
}

/// No-op stand-in for a build with scripting stripped.
///
/// Kept as a real system rather than removed from the `Startup` chain at its
/// call site: that chain also orders `load_autoloads` before
/// `load_current_scene`, and dropping a link out of a `.chain()` is an easy way
/// to lose an ordering that has nothing to do with scripting.
#[cfg(not(feature = "scripting"))]
fn setup_vfs_script_reader() {}

/// The game's archive, as `renzora_project_api::game_archive` hands it to
/// plugins: reads only, from the copy the asset reader already shares.
struct PluginArchive(std::sync::Arc<renzora_rpak::RpakArchive>);

impl renzora_project_api::GameArchive for PluginArchive {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        self.0.get(path)
    }

    fn paths_under(&self, prefix: &str) -> Vec<String> {
        self.0.paths().filter(|p| p.starts_with(prefix)).map(str::to_string).collect()
    }
}

/// Wire the VFS file reader into the scripting engine so scripts can be loaded
/// from rpak archives (Android, exported builds) instead of the filesystem.
#[cfg(feature = "scripting")]
fn setup_vfs_script_reader(
    vfs: Res<Vfs>,
    mut engine: Option<ResMut<renzora_scripting::ScriptEngine>>,
) {
    if !vfs.has_archive() {
        return;
    }
    let Some(ref mut engine) = engine else {
        return;
    };
    let vfs = vfs.clone();
    engine.set_file_reader(std::sync::Arc::new(move |path: &std::path::Path| {
        // Try archive-relative key: strip leading "./" and use forward slashes
        let key = path.to_string_lossy().replace('\\', "/");
        let key = key.trim_start_matches("./");
        vfs.read_string(key)
    }));
    info!("[runtime] VFS file reader set on scripting engine");
}

/// Excludes `bevy_ui` nodes from a query, and collapses to no filter in a build
/// without bevy_ui (where the `Node` type does not exist at all). Shared by the
/// effect-source scan here and the scene-content guard in `named_entities`, so
/// the one `#[cfg]` that decides whether `bevy::ui::Node` is nameable lives once.
#[cfg(feature = "ui")]
pub(crate) type NotUiNode = Without<bevy::ui::Node>;
#[cfg(not(feature = "ui"))]
pub(crate) type NotUiNode = ();

/// Drawn content (a mesh or a sprite) is never an effect source either. Effect
/// settings live on scene objects such as the World Environment and cameras;
/// what a game spawns and despawns by the hundred is drawn content: note gems,
/// bullets, debris. Counted as sources, each one coming or going rebuilt the
/// routing, which re-applied every camera effect and re-baked the sky: a
/// rhythm game's highway re-baked it nearly every frame.
///
/// Per pipeline, because a lean export strips the other's types.
#[cfg(all(feature = "render_3d", feature = "render_2d"))]
pub type NotDrawnContent = (Without<Mesh3d>, Without<Mesh2d>, Without<Sprite>);
#[cfg(all(feature = "render_3d", not(feature = "render_2d")))]
pub type NotDrawnContent = Without<Mesh3d>;
#[cfg(all(not(feature = "render_3d"), feature = "render_2d"))]
pub type NotDrawnContent = (Without<Mesh2d>, Without<Sprite>);
#[cfg(not(any(feature = "render_3d", feature = "render_2d")))]
pub type NotDrawnContent = ();

/// The entities a game routes effects from: the same filter the editor's
/// routing uses (`renzora_viewport::effect_routing`), so a game and the editor
/// agree on what a source is.
///
/// It used to be every entity without a `Camera`, so anything a game spawned or
/// despawned changed the source set: a short-lived unnamed entity every second
/// or so rebuilt the routing, which made every effect re-apply itself to the
/// camera and re-baked the sky. Effect settings live on named scene entities
/// (the World Environment above all), so unnamed entities, hidden editor
/// chrome and UI nodes are left out.
type RuntimeEffectSources = (
    Without<Camera>,
    With<Name>,
    Without<renzora_scene_api::HideInHierarchy>,
    NotUiNode,
    NotDrawnContent,
);

/// In a game session, route effects from the default scene camera (and every
/// [`RuntimeEffectSources`] entity) to the active rendering camera. Gated at
/// the call site by `EditorSession` (added only when `!is_editor`).
fn update_runtime_effect_routing(
    mut routing: ResMut<renzora_scene_api::EffectRouting>,
    // A camera drawing into the UI is never the game's view.
    cameras: Query<(Entity, Option<&DefaultCamera>, &Camera), (With<SceneCamera>, Without<renzora_scene_api::UiViewCamera>)>,
    all_entities: Query<Entity, RuntimeEffectSources>,
) {
    // Find the active camera (DefaultCamera > first active SceneCamera)
    let active_cam = cameras
        .iter()
        .find(|(_, dc, cam)| dc.is_some() && cam.is_active)
        .or_else(|| cameras.iter().find(|(_, _, cam)| cam.is_active))
        .map(|(e, _, _)| e);

    let Some(target) = active_cam else {
        if !routing.routes.is_empty() {
            routing.routes.clear();
        }
        return;
    };

    // Sources: default camera entity itself + all non-camera entities (World
    // Environment etc.). The non-camera set is sorted by a stable key so the
    // route only compares unequal when the source *set* actually changes —
    // without this, any archetype churn reshuffles the query order, flips
    // `routing.routes != new_routes`, trips `is_changed()`, and forces every
    // effect router to re-apply its component to the camera that frame (which
    // re-marks ~15 components changed → re-extract/re-upload). The editor's
    // `update_effect_routing` sorts for exactly this reason.
    let mut extra: Vec<Entity> = all_entities.iter().collect();
    extra.sort_unstable_by_key(|e| e.to_bits());
    let mut sources: Vec<Entity> = Vec::with_capacity(extra.len() + 1);
    sources.push(target);
    sources.extend(extra);

    let new_routes = vec![(target, sources)];
    if routing.routes != new_routes {
        routing.routes = new_routes;
    }
}

/// Process pending scene load requests from scripts.
///
/// Clears the current scene (despawns all named non-editor entities),
/// then loads the requested scene.
fn process_pending_scene_loads(world: &mut World) {
    let requests = {
        let mut pending = world.resource_mut::<renzora_project_api::PendingSceneLoad>();
        if pending.requests.is_empty() {
            return;
        }
        std::mem::take(&mut pending.requests)
    };

    // Only process the last request if multiple were queued in one frame
    let scene_name = requests.last().unwrap();

    let scene_path = if let Some(project) = world.get_resource::<CurrentProject>() {
        project.resolve_path(scene_name)
    } else {
        renzora_log_api::console_error("Scene", "No project loaded — cannot load scene");
        return;
    };

    // A global (autoload) scene is already resident and exempt from the despawn
    // sweep below, so loading it again would spawn a second copy alongside the
    // first — ids deduped to `camera_1`, `player_1` and so on. Refuse instead:
    // "go to the scene that is permanently loaded" has no meaningful outcome,
    // and silently doubling it is the worst available answer.
    if world
        .get_resource::<autoload::AutoloadedEntities>()
        .is_some_and(|a| a.is_resident(&scene_path))
    {
        renzora_log_api::console_warn(
            "Scene",
            format!(
                "'{}' is a global scene and is already loaded — ignoring load_scene()",
                scene_name
            ),
        );
        return;
    }

    renzora_log_api::console_info(
        "Scene",
        format!("Loading scene '{}' → {}", scene_name, scene_path.display()),
    );

    // 0. Cancel any half-streamed previous load — its pre-allocated empties
    // have no Name yet, so the despawn pass below would miss them.
    scene_stream::cancel_main_stream(world);

    // 1. Despawn all named non-editor entities (the current scene)
    let mut to_despawn = Vec::new();
    {
        let mut query = world.query_filtered::<Entity, (
            With<Name>,
            Without<EditorCamera>,
            Without<HideInHierarchy>,
            Without<Persistent>,
            // Bevy represents a connected gamepad as an **entity**, and it
            // carries a `Name` — so without this the sweep despawns the
            // player's controller. The pad goes dead the first time a script
            // changes scene, which presents as "the character freezes after a
            // doorway": the keyboard still works because it is a resource, not
            // an entity, so it looks like a movement bug rather than an input
            // one.
            //
            // `scene_io`'s clear and save paths already exclude these (twice),
            // as do `named_entities`' guard and the hierarchy panel. This is the
            // one sweep that did not, and it is the one a *script* triggers —
            // so the editor's own scene switching never showed it.
            Without<bevy::input::gamepad::Gamepad>,
        )>();
        for entity in query.iter(world) {
            // Skip descendants of a `HideInHierarchy` root — the bevy_ui editor
            // chrome (the shell's `ShellRoot` carries it) and other editor-internal
            // subtrees must survive scene loads.
            if !has_hidden_ancestor(world, entity) {
                to_despawn.push(entity);
            }
        }
    }

    renzora_log_api::console_info(
        "Scene",
        format!(
            "Despawning {} entities from current scene",
            to_despawn.len()
        ),
    );

    for entity in to_despawn {
        if world.get_entity(entity).is_ok() {
            world.despawn(entity);
        }
    }

    // 2. Stream the new scene in — parse off-thread, spawn over frames — so a
    // script's `load_scene()` doesn't hitch the running game for the whole
    // deserialize+spawn cost. Editor/boot loads (behind loading screens that
    // expect a fully-populated world on the next frame) keep the synchronous
    // `scene_io::load_scene`.
    scene_stream::start_scene_stream(world, &scene_path);
}

/// Queue `on_scene_loaded(path)` for every live script.
///
/// The scripts that hear this are the ones the load did **not** destroy —
/// `Persistent` entities from an autoload scene. A script in the outgoing
/// scene is already despawned by the time this fires.
fn push_scene_loaded_to_scripts(
    trigger: On<scene_io::SceneLoaded>,
    inbox: Option<ResMut<renzora_scripting_api::ScriptSceneInbox>>,
) {
    if let Some(mut inbox) = inbox {
        inbox.pending.push(renzora_scripting_api::SceneEvent {
            path: trigger.event().path.clone(),
            error: None,
        });
    }
}

/// Queue `on_scene_load_failed(path, error)` for every live script.
///
/// Without this a failed load is invisible to game code: the loading screen
/// has no way to tell "still working" from "never arriving", so it hangs.
fn push_scene_load_failed_to_scripts(
    trigger: On<scene_io::SceneLoadFailed>,
    inbox: Option<ResMut<renzora_scripting_api::ScriptSceneInbox>>,
) {
    if let Some(mut inbox) = inbox {
        let ev = trigger.event();
        inbox.pending.push(renzora_scripting_api::SceneEvent {
            path: ev.path.clone(),
            error: Some(ev.error.clone()),
        });
    }
}

/// Whether any ancestor of `e` is marked [`HideInHierarchy`] (editor-internal —
/// the bevy_ui shell chrome, gizmos, previews — that must survive scene loads).
fn has_hidden_ancestor(world: &World, mut e: Entity) -> bool {
    while let Some(parent) = world.get::<ChildOf>(e).map(|c| c.parent()) {
        if world.get::<HideInHierarchy>(parent).is_some() {
            return true;
        }
        e = parent;
    }
    false
}

/// Keep `ProjectAssetPath` in sync whenever `CurrentProject` changes.
fn sync_project_asset_path(
    project: Option<Res<CurrentProject>>,
    asset_path: Option<Res<ProjectAssetPath>>,
) {
    let (Some(project), Some(asset_path)) = (project, asset_path) else {
        return;
    };
    if !project.is_changed() {
        return;
    }
    // `CurrentProject` also changes for edits to its config (a scene switch
    // records the open scene there), which do not move the project.
    let unchanged = asset_path
        .0
        .read()
        .is_ok_and(|current| current.as_deref() == Some(project.path.as_path()));
    if unchanged {
        return;
    }
    info!(
        "[asset_reader] Project path set: {}",
        project.path.display()
    );
    asset_path.set(project.path.clone());
}

/// Install the audio byte loader so Kira can load clips from the virtual
/// filesystem — the `.rpak` archive in exported games, or loose files on disk
/// in the editor — rather than only the process working directory (which is
/// where `from_file` would otherwise look, and miss).
#[cfg(not(target_arch = "wasm32"))]
fn install_audio_asset_loader(
    project: Option<Res<CurrentProject>>,
    vfs: Option<Res<crate::vfs::Vfs>>,
) {
    let Some(project) = project else {
        return;
    };
    let vfs_changed = vfs.as_ref().is_some_and(|v| v.is_changed());
    if !(project.is_changed() || vfs_changed) {
        return;
    }
    let root = project.path.clone();
    let archive = vfs.as_ref().and_then(|v| v.archive_arc());
    renzora_scene_api::set_asset_byte_loader(Box::new(move |key: &str| {
        if let Some(ref archive) = archive {
            if let Some(bytes) = archive.get(key) {
                return Some(bytes);
            }
        }
        std::fs::read(root.join(key)).ok()
    }));
}

/// `--scene <path>`: start in this scene (project relative) rather than the
/// project's boot scene. The editor's "Play this scene" passes it, so a level
/// can be played without making it the boot scene. Only this process's copy of
/// the project changes; a game never writes `project.toml`.
fn parse_scene_arg() -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    let at = args.iter().position(|a| a == "--scene")?;
    args.get(at + 1).filter(|s| !s.starts_with("--")).cloned()
}

#[cfg(not(target_arch = "wasm32"))]
fn parse_project_arg() -> Option<std::path::PathBuf> {
    let args: Vec<String> = std::env::args().collect();
    for i in 0..args.len() {
        if args[i] == "--project" {
            if let Some(path_str) = args.get(i + 1) {
                let path = std::path::PathBuf::from(path_str);
                let toml = if path.is_dir() {
                    path.join("project.toml")
                } else {
                    path
                };
                return Some(toml);
            }
        }
    }
    None
}

/// Rewrites [`MeshInstanceData::model_path`] on every entity when an asset
/// is renamed or moved, so scene references stay valid without a user-
/// initiated save. Animation paths are handled analogously in `renzora_animation`.
/// Follow a renamed or moved scene in `project.toml`.
///
/// Renaming a scene used to leave `main_scene` (and now `autoload`) pointing at
/// the old file. The tab strip and the world followed the rename, so it looked
/// like it had worked — until the next project load found nothing at the
/// recorded path and produced a fresh empty scene, which reads as "renaming
/// created a new scene instead of renaming one".
///
/// Runs for renames from anywhere — the tab strip, the asset browser, a folder
/// move — because it observes the same event they all fire.
fn follow_project_scene_paths(
    trigger: On<renzora_scene_api::AssetPathChanged>,
    project: Option<ResMut<CurrentProject>>,
) {
    let (ev, Some(mut project)) = (trigger.event(), project) else {
        return;
    };
    let mut changed = false;

    if let Some(new_main) = ev.rewrite(&project.config.main_scene) {
        info!(
            "[asset-move] project main_scene '{}' → '{}'",
            project.config.main_scene, new_main
        );
        project.config.main_scene = new_main;
        changed = true;
    }

    // Global scenes are listed by path too, so a renamed global scene would
    // otherwise silently stop loading.
    for i in 0..project.config.autoload.len() {
        if let Some(new_path) = ev.rewrite(&project.config.autoload[i]) {
            info!(
                "[asset-move] autoload '{}' → '{}'",
                project.config.autoload[i], new_path
            );
            project.config.autoload[i] = new_path;
            changed = true;
        }
    }

    if changed {
        if let Err(e) = project.save_config() {
            warn!("failed to save project.toml after scene rename: {e}");
        }
    }
}

fn apply_asset_path_changes_to_mesh_instances(
    trigger: On<renzora_scene_api::AssetPathChanged>,
    mut query: Query<&mut MeshInstanceData>,
) {
    let ev = trigger.event();
    for mut data in query.iter_mut() {
        if let Some(ref path) = data.model_path {
            if let Some(new_path) = ev.rewrite(path) {
                info!(
                    "[asset-move] rewriting MeshInstanceData '{}' → '{}'",
                    path, new_path
                );
                data.model_path = Some(new_path);
            }
        }
    }
}
