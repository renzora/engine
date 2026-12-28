//! Every path and example on docs/r1-alpha9/api/project.md, compiled. A failure here means the page needs the same change.
#![allow(unused_imports, dead_code, unused_variables)]
use renzora_sdk as renzora;

// Module paths.
use renzora::core::play_mode::PlayState as CorePlayState;
use renzora::project_config::CurrentProject as ModCurrentProject;
use renzora::session::EditorSession as ModEditorSession;
use renzora::{
    game_archive, image_formats, import_formats, model_file, play_mode, plugin_export,
    project_config, project_files, session, settings_file, settings_path,
};

// The open project.
use renzora::{open_project, scene_backdrop_path, scene_thumbnail_path, CurrentProject, ProjectConfig, ProjectThemeSources, VirtualFileReader};

// Config types.
use renzora::{
    AspectMode, AudioConfig, BusConfig, EditorOpenTab, NetworkProjectConfig, PhysicsProjectConfig,
    PlayNetworkMode, RendererBackend, Rendering2dConfig, RenderingConfig, RenderingMode,
    ResolvedGraphicsQuality, ResolvedRenderingMode, StretchMode, TextureFilter, ViewportConfig,
    WindowConfig, WindowMode,
};

// Settings by path.
use renzora::settings_path::{
    coerce, get_setting, set_setting, setting_leaves, value_text, SettingError, SettingsReadState, Value,
};

// Graphics quality.
use renzora::viewport_types::{GraphicsQuality, QualityGate};

// Play mode.
use renzora::{
    game_running, not_in_play_mode, PlayDevice, PlayDevices, PlayModeCamera, PlayModeState, PlayState,
    ViewportBrushActive,
};

// Process kind.
use renzora::{
    DedicatedServer, DevMode, EditorSession, GameInput, GameLink, HostServer, LiveLinkEndpoint,
    PluginBuilds, ScriptBuilds, ThumbnailRendering, ViewportRenderTarget,
};

// Editor requests.
use renzora::{
    AssemblyMeshEntry, AssemblyWriteRequest, CameraViewRequest, ConvertModelsRequested,
    CreateNodeRequested, ExportRequested, ImportInPlaceQueue, ImportPick, ImportRequested,
    ImportTargetDir, IsolationMode, NewSceneRequested, OpenCodeEditorFile, OpenScenePathRequested,
    OpenSceneRequested, OpenUiTemplateFile, PendingAssemblyWrites, PendingSceneLoad,
    SaveAsSceneRequested, SaveSceneRequested, TabSwitchRequest, ToggleCommandPaletteRequested,
    ToggleSettingsRequested, UpdateAvailable, UpdateRequested,
};

// Editor input and panel state.
use renzora::{
    ArrowKeysClaimed, AssetBrowserCwd, AssetDropScrollRequest, FileDragHovering, InputFocusState,
    ModalTransformHud, SceneTabBuffers, SelectAllClaimed, TabSceneSnapshot,
};

// Launcher.
use renzora::{
    RecentProjects, RequestEditorRestart, RequestOpenProject, RequestOpenProjectPath, RequestSwitchProject, SplashEffects,
    SplashEffectsSetting, SplashSeason, SplashSeasonSetting, SplashState,
};

// Files on disk.
use renzora::{
    cached_thumbnail, is_ignored, is_transient, thumbnail_cache_dir, AssetKind, AssetReloadSink,
    ExtraWatchRoots, FileChange, ProjectFileChanged, SelfWrites, IGNORED_DIRS,
};

// Image formats.
use renzora::{
    is_image_extension, is_image_path, is_vector_image_extension, IMAGE_EXTENSIONS,
    RASTER_IMAGE_EXTENSIONS, VECTOR_IMAGE_EXTENSIONS,
};

// Import formats.
use renzora::{
    import_format_for, import_formats as all_import_formats, register_import_format, ConvertedModel,
    ImportConvertFn, ImportConvertOptions, ImportFormat,
};

// Model files.
use renzora::{build_model_file, install_model_file_builder, ModelFileBuilder};

// Plugin export.
use renzora::{
    plugin_archive_path, plugin_exports, plugin_file_path, plugin_option_key, plugin_script_extensions,
    register_plugin_export, PluginExport, PluginExportFiles, PluginExportOption, PluginExportTarget,
    PluginFile, PluginFileSource, PluginStageFn,
};

// Game archive.
use renzora::{game_archive_paths, game_archive_read, has_game_archive, install_game_archive, GameArchive};

// Per-user preferences.
use renzora::settings_file::{
    load_project_section, load_section, migrate_legacy_prefs, save_project_section, save_section,
    settings_path as settings_file_path,
};
use renzora::{
    load_autosave, load_console_log_limit, load_dev_mode, load_disabled_plugins,
    load_inspector_component_order, load_language, load_plugin_update_reminders,
    load_renderer_backend, load_skipped_update, load_stats_refresh, load_ui_toolbar_order,
    load_update_channel, project_disabled_plugins, reset_editor_settings_prefs, save_autosave, save_disabled_plugins,
    save_inspector_component_order, save_language, save_plugin_update_reminders,
    save_skipped_update, save_stats_refresh, save_ui_toolbar_order, save_update_channel,
    stat_refresh_throttle, AutoSaveSettings, ProjectEditorState, StatsRefreshSettings,
};

mod the_open_project {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;
    use renzora::{CurrentProject, ScriptCtx, WindowMode};

    // In a plugin system.
    fn cap_frame_rate(mut project: ResMut<CurrentProject>) {
        project.config.window.max_fps = 60;
        project.config.window.mode = WindowMode::Borderless;
    }

    // In a Rust script.
    fn update(ctx: &mut ScriptCtx) {
        let mut project = ctx.world().resource_mut::<CurrentProject>();
        project.config.rendering.render_scale = 0.75;
    }
}

mod by_path {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;
    use renzora::settings_path::{get_setting, set_setting, value_text, SettingError, Value};
    use renzora::CurrentProject;

    fn apply_options(mut project: ResMut<CurrentProject>) {
        let config = &mut project.config;
        match set_setting(config, "window.max_fps", Value::Integer(60)) {
            Ok(changed) => info!("frame cap set (changed: {changed})"),
            Err(SettingError::Invalid { reason, .. }) => warn!("refused: {reason}"),
            Err(e) => warn!("{e}"),
        }
        let _ = set_setting(config, "audio.buses.Master.volume", Value::Float(0.5));
        if let Some(tier) = get_setting(config, "rendering.graphics_quality") {
            info!("quality is {}", value_text(&tier));
        }
    }
}

mod quality {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;
    use renzora::viewport_types::GraphicsQuality;
    use renzora::{CurrentProject, ResolvedGraphicsQuality};

    fn heavy_effect_enabled(quality: Res<ResolvedGraphicsQuality>) -> bool {
        quality.0.ssao()
    }

    fn lower_quality(mut project: ResMut<CurrentProject>) {
        project.config.rendering.graphics_quality = GraphicsQuality::Low;
    }
}

mod play {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;
    use renzora::{game_running, not_in_play_mode, PlayModeState};

    fn build(app: &mut App) {
        app.add_systems(Update, (sway.run_if(game_running), editor_tool.run_if(not_in_play_mode)));
    }

    fn sway() {}
    fn editor_tool() {}

    fn press_play(mut play: ResMut<PlayModeState>) {
        play.play_scene = Some("scenes/level2.bsn".into());
        play.request_play = true;
    }
}

mod process_kind {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;
    use renzora::{DedicatedServer, EditorSession, GameInput, GameLink};

    fn setup(session: Option<Res<EditorSession>>, server: Option<Res<DedicatedServer>>) {
        let in_editor = session.is_some_and(|s| s.is_editor());
        let headless = server.is_some();
    }

    fn jump_in_game(link: Option<ResMut<GameLink>>) {
        let Some(mut link) = link else { return };
        link.inputs.push((GameInput::Key { code: "Space".into(), pressed: true }, Some(0.1)));
        let shot = link.request_screenshot();
    }
}

mod requests {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;
    use renzora::{CameraViewRequest, ExportRequested, ImportPick, ImportRequested};

    fn show(mut commands: Commands, target: Entity) {
        commands.insert_resource(CameraViewRequest::Frame(target));
        commands.insert_resource(ImportRequested(ImportPick::Given(vec!["C:/art/crate.glb".into()])));
        commands.insert_resource(ExportRequested);
    }
}

mod keyboard {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;
    use renzora::InputFocusState;

    fn claim_keyboard(mut focus: ResMut<InputFocusState>) {
        let terminal_focused = true;
        if terminal_focused {
            focus.plugin_wants_keyboard = true;
        }
    }
}

mod launcher {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;
    use renzora::{RecentProjects, RequestSwitchProject};

    fn reopen_last(mut commands: Commands, recent: Res<RecentProjects>) {
        if let Some(path) = recent.0.first() {
            commands.insert_resource(RequestSwitchProject(path.clone()));
        }
    }
}

mod watching {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;
    use renzora::{AssetKind, FileChange, ProjectFileChanged};

    fn reload_materials(mut changes: MessageReader<ProjectFileChanged>) {
        for change in changes.read() {
            if change.kind == AssetKind::Material && change.is_live() {
                info!("reload {}", change.relative);
            }
            if change.change == FileChange::Removed && change.still_missing() {
                warn!("{} was deleted", change.relative);
            }
        }
    }
}

mod importer {
    use renzora_sdk as renzora;
    use std::path::Path;
    use renzora::{register_import_format, ConvertedModel, ImportConvertOptions, ImportFormat};

    fn my_3mf_to_glb(path: &Path, options: &ImportConvertOptions) -> Result<ConvertedModel, String> {
        let glb = Vec::new(); // convert here, honouring options.scale and options.z_up
        Ok(ConvertedModel { glb, warnings: Vec::new() })
    }

    fn register() {
        register_import_format(ImportFormat {
            name: "3MF (3D Manufacturing Format)",
            extensions: &["3mf"],
            convert: my_3mf_to_glb,
        });
    }
}

mod exporter {
    use renzora_sdk as renzora;
    use renzora::{register_plugin_export, PluginExport, PluginExportFiles, PluginExportOption, PluginExportTarget};

    fn stage(target: &PluginExportTarget) -> Result<PluginExportFiles, String> {
        let mut files = PluginExportFiles::default();
        files.bytes("manifest.json", b"{}".to_vec());
        if target.option("bundle_runtime") {
            files.archive_copy("runtime/core.bin", target.project_root.join("build/core.bin"));
        }
        files.notes.push("shipped the script runtime".into());
        Ok(files)
    }

    fn register() {
        register_plugin_export(PluginExport {
            plugin: "my_lang".into(),
            script_extensions: vec!["mylang".into()],
            stage: Some(stage),
            options: vec![PluginExportOption {
                id: "bundle_runtime".into(),
                label: "Bundle runtime".into(),
                default: true,
                ..Default::default()
            }],
        });
    }
}

mod archive {
    use renzora_sdk as renzora;
    use renzora::{game_archive_paths, game_archive_read, plugin_archive_path};

    fn load_runtime() -> Option<Vec<u8>> {
        let files = game_archive_paths(".renzora/plugins/my_lang/");
        game_archive_read(&plugin_archive_path("my_lang", "runtime/core.bin"))
    }
}

mod plugin_prefs {
    use renzora_sdk as renzora;
    use renzora::serde::{Deserialize, Serialize};
    use renzora::settings_file::{load_section, save_section};

    #[derive(Serialize, Deserialize, Default)]
    #[serde(crate = "renzora::serde")]
    struct MyPluginPrefs {
        grid_size: f32,
    }

    fn prefs() -> MyPluginPrefs {
        load_section("my_plugin").unwrap_or_default()
    }

    fn store(prefs: &MyPluginPrefs) -> std::io::Result<()> {
        save_section("my_plugin", prefs)
    }
}

mod engine_prefs {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;
    use renzora::{load_autosave, stat_refresh_throttle};

    fn build(app: &mut App) {
        let autosave = load_autosave();
        app.add_systems(Update, refresh_panel.run_if(stat_refresh_throttle(|s| s.render_stats_ms)));
    }

    fn refresh_panel() {}
}

#[test]
fn every_documented_path_resolves() {}
