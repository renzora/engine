pub mod highlight;
mod dialogs;
mod editor;
mod moves;
#[cfg(not(target_arch = "wasm32"))]
mod plugin_build;
mod problems;
pub mod state;

pub use state::*;

use bevy::prelude::*;

use renzora_project_api::CurrentProject;
use renzora_ui::markup::MarkupSource;
use renzora_editor_framework::EditorSelection;
use renzora_ui::game_ui::HtmlTemplatePath;
use renzora_ui::interaction::{BLOCK, PASS_THROUGH};
use renzora_ui::UiInteraction;
use renzora_scripting::ScriptComponent;

// ---------------------------------------------------------------------------
// Systems
// ---------------------------------------------------------------------------

/// Make the code editor follow entity selection: selecting an entity *replaces*
/// the open tabs with its editable source files — every file-backed script on a
/// `ScriptComponent`, plus the `.html` UI templates reachable from it (its own
/// `HtmlTemplatePath` and those of every descendant, so selecting a `UiCanvas`
/// opens all of its children's templates as tabs). One tab each, the first
/// focused. Switching entities is not additive — the previous entity's sources
/// are closed.
///
/// Gated on a *signature* of `(selected entity, its resolved source paths)` kept
/// in a `Local`, so this only acts when the selection — or that entity's source
/// set — actually changes, never every frame (which would pin `active_tab` and
/// stop you switching/closing tabs). Selecting an entity with no editable source
/// leaves the editor untouched rather than blanking it on every stray click, so
/// it keeps showing the last source-bearing entity you looked at.
///
/// Unsaved (modified) tabs survive the replace so in-progress edits are never
/// silently dropped — the same rule `close_all`/`close_others` follow.
fn sync_selection_sources(
    selection: Res<EditorSelection>,
    mut state: ResMut<CodeEditorState>,
    project: Option<Res<CurrentProject>>,
    assets: Res<AssetServer>,
    script_query: Query<&ScriptComponent>,
    template_query: Query<&HtmlTemplatePath>,
    children_query: Query<&Children>,
    markup_query: Query<&MarkupSource>,
    mut last_sig: Local<u64>,
) {
    use std::hash::{Hash, Hasher};

    let Some(project) = project else { return };
    let selected = selection.get();

    // Project-relative -> absolute, existing path. Same convention as
    // ScriptEngine::resolve_path / the markup loader.
    let resolve = |rel: std::path::PathBuf| -> Option<std::path::PathBuf> {
        let abs = if rel.is_absolute() {
            rel
        } else {
            project.path.join(rel)
        };
        abs.exists().then_some(abs)
    };

    let mut resolved: Vec<std::path::PathBuf> = Vec::new();

    // Scripts: every file-backed entry, in attachment order. `script_id`-only
    // entries (registered scripts with no file) have no editable source.
    if let Some(sc) = selected.and_then(|e| script_query.get(e).ok()) {
        for entry in &sc.scripts {
            if let Some(abs) = entry.script_path.clone().and_then(resolve) {
                if !resolved.contains(&abs) {
                    resolved.push(abs);
                }
            }
        }
    }

    // UI templates. At edit time the path lives on an `HtmlTemplatePath`
    // component held by each template *instance* entity; a `UiCanvas` is a bare
    // parent whose children carry them. So walk the selected entity and all its
    // descendants collecting every `HtmlTemplatePath` — selecting one instance
    // opens its template, selecting the canvas opens all of its children's
    // templates as tabs.
    if let Some(root) = selected {
        let mut queue = std::collections::VecDeque::from([root]);
        while let Some(e) = queue.pop_front() {
            if let Ok(tp) = template_query.get(e) {
                if let Some(abs) = resolve(std::path::PathBuf::from(&tp.0)) {
                    if !resolved.contains(&abs) {
                        resolved.push(abs);
                    }
                }
            }
            if let Ok(children) = children_query.get(e) {
                for child in children.iter() {
                    queue.push_back(child);
                }
            }
        }
    }

    // At runtime the markup loader expands a template into a tree of nodes that
    // each carry `MarkupSource` (but not `HtmlTemplatePath`). Selecting a built
    // node deep inside the UI resolves back to its template via the asset handle,
    // covering the case the downward `HtmlTemplatePath` walk above can't reach.
    if let Some(ms) = selected.and_then(|e| markup_query.get(e).ok()) {
        if let Some(abs) = assets
            .get_path(&ms.template_handle)
            .map(|p| p.path().to_path_buf())
            .and_then(resolve)
        {
            if !resolved.contains(&abs) {
                resolved.push(abs);
            }
        }
    }

    let mut h = std::collections::hash_map::DefaultHasher::new();
    selected.map(|e| e.to_bits()).hash(&mut h);
    for p in &resolved {
        p.hash(&mut h);
    }
    let sig = h.finish();
    if sig == *last_sig {
        return;
    }
    *last_sig = sig;

    if resolved.is_empty() {
        return;
    }

    // Replace the tab set with this entity's sources: drop every tab that isn't
    // one of them, except unsaved ones (kept so edits aren't lost).
    state
        .open_files
        .retain(|f| f.is_modified || resolved.contains(&f.path));
    for p in &resolved {
        // open_file is idempotent — already-open sources just keep their tab.
        state.open_file(p.clone());
    }
    // Focus the FIRST source so the tabs read left-to-right in attachment order
    // (open_file leaves the last-opened tab active).
    if let Some(idx) = state.open_files.iter().position(|f| f.path == resolved[0]) {
        state.active_tab = Some(idx);
    }
}

// ---------------------------------------------------------------------------
// Plugin
// ---------------------------------------------------------------------------

/// Builds the code-editor's panel toolbar: a font-size scrubber bound to the
/// editor's live zoom, and Minimap / Whitespace toggle switches bound to the
/// editor settings. Spawned once by the shell's toolbar host (and shown only
/// while the code editor is the active dock tab).
pub(crate) fn build_code_editor_toolbar(
    commands: &mut Commands,
    fonts: &renzora_ui::font::EmberFonts,
) -> Entity {
    use renzora_editor_framework::EditorSettings;
    use renzora_ui::font::ui_font;
    use renzora_ui::reactive::tracked::bind_2way;
    use renzora_ui::theme::{border, header_bg, rgb, text_muted, value_text};
    use renzora_ui::widgets::{drag_value, toggle_switch, DragRange};

    let label = |commands: &mut Commands, text: &str| {
        commands
            .spawn((
                Text::new(text),
                ui_font(&fonts.ui, 12.0),
                TextColor(rgb(text_muted())),
            ))
            .id()
    };

    // A full-width bar inside the code editor panel (below its tab strip).
    let row = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(28.0),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(8.0),
                padding: UiRect::horizontal(Val::Px(8.0)),
                border: UiRect::bottom(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(rgb(header_bg())),
            BorderColor::all(rgb(border())),
            Name::new("code-editor-toolbar"),
        ))
        .id();

    // Font size → the editor's live zoom (`CodeEditorState.font_size`).
    let size_label = label(commands, &renzora_lang_api::t("common.size"));
    let size = drag_value(commands, &fonts.ui, "", value_text(), 14.0, 1.0);
    commands.entity(size).insert(DragRange { min: 8.0, max: 48.0 });
    bind_2way(
        commands,
        size,
        |w| {
            w.get_resource::<CodeEditorState>()
                .map(|s| s.font_size)
                .unwrap_or(14.0)
        },
        |w, v: &f32| {
            if let Some(mut s) = w.get_resource_mut::<CodeEditorState>() {
                s.font_size = *v;
            }
        },
    );

    // Minimap + Whitespace → editor settings (toggle switches).
    let mini_label = label(commands, &renzora_lang_api::t("code.minimap"));
    let mini = toggle_switch(commands, false);
    bind_2way(
        commands,
        mini,
        |w| {
            w.get_resource::<EditorSettings>()
                .map(|s| s.code_show_minimap)
                .unwrap_or(false)
        },
        |w, v: &bool| {
            if let Some(mut s) = w.get_resource_mut::<EditorSettings>() {
                s.code_show_minimap = *v;
            }
        },
    );

    let ws_label = label(commands, &renzora_lang_api::t("code.whitespace"));
    let ws = toggle_switch(commands, false);
    bind_2way(
        commands,
        ws,
        |w| {
            w.get_resource::<EditorSettings>()
                .map(|s| s.code_show_whitespace)
                .unwrap_or(false)
        },
        |w, v: &bool| {
            if let Some(mut s) = w.get_resource_mut::<EditorSettings>() {
                s.code_show_whitespace = *v;
            }
        },
    );

    // Word wrap → soft-wrap long lines instead of horizontal scroll.
    let wrap_label = label(commands, &renzora_lang_api::t_or("code.word_wrap", "Word Wrap"));
    let wrap = toggle_switch(commands, false);
    bind_2way(
        commands,
        wrap,
        |w| {
            w.get_resource::<EditorSettings>()
                .map(|s| s.code_word_wrap)
                .unwrap_or(false)
        },
        |w, v: &bool| {
            if let Some(mut s) = w.get_resource_mut::<EditorSettings>() {
                s.code_word_wrap = *v;
            }
        },
    );

    // Zoom, flanking the size field so the three read as one control: −, the
    // number, +. `CodeEditorState` already had `zoom_in`/`zoom_out` with their
    // own clamps; nothing had ever called them.
    let zoom_out = zoom_button(commands, fonts, "minus", CodeZoom::Out);
    let zoom_in = zoom_button(commands, fonts, "plus", CodeZoom::In);
    let compile = compile_button(commands, fonts);

    commands
        .entity(row)
        .add_children(&[zoom_out, size_label, size, zoom_in, mini_label, mini, ws_label, ws, wrap_label, wrap, compile]);
    #[cfg(not(target_arch = "wasm32"))]
    {
        let buttons = plugin_build::toolbar_buttons(commands, fonts);
        commands.entity(row).add_children(&buttons);
    }
    row
}

/// Marks the toolbar's **Compile** button.
#[derive(Component)]
pub(crate) struct CompileShaderBtn;

/// Compile: save the open `.wgsl` and ask for it to be recompiled.
///
/// Only meaningful for a shader, so it is only shown for one — see
/// [`sync_compile_button`]. Saving first is not a convenience: the compile acts
/// on the file, and compiling a buffer the author has not written out would
/// report on source that is not what the viewport will load.
fn compile_button(
    commands: &mut Commands,
    fonts: &renzora_ui::font::EmberFonts,
) -> Entity {
    use renzora_ui::font::{icon_text, ui_font};
    use renzora_ui::theme::{accent, rgb, text_primary};

    let btn = commands
        .spawn((
            Node {
                height: Val::Px(20.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                column_gap: Val::Px(4.0),
                padding: UiRect::horizontal(Val::Px(8.0)),
                border_radius: BorderRadius::all(Val::Px(4.0)),
                flex_shrink: 0.0,
                display: Display::None,
                ..default()
            },
            BackgroundColor(rgb(accent()).with_alpha(0.22)),
            UiInteraction::default(),
            BLOCK,
            CompileShaderBtn,
            renzora_ui::cursor_icon::HoverCursor(bevy::window::SystemCursorIcon::Pointer),
        ))
        .id();
    let ic = icon_text(commands, &fonts.phosphor, "play", text_primary(), 11.0);
    commands.entity(ic).insert(PASS_THROUGH);
    let label = commands
        .spawn((
            Text::new(renzora_lang_api::t_or("code.compile", "Compile")),
            ui_font(&fonts.ui, 12.0),
            TextColor(rgb(text_primary())),
            PASS_THROUGH,
        ))
        .id();
    commands.entity(btn).add_children(&[ic, label]);
    btn
}

/// Show **Compile** only while a `.wgsl` is open.
///
/// A per-frame display toggle rather than a rebuild of the toolbar: the bar is
/// spawned once by the shell's toolbar host, and the active file changes far
/// more often than the bar does.
fn sync_compile_button(
    state: Option<Res<CodeEditorState>>,
    mut q: Query<&mut Node, With<CompileShaderBtn>>,
) {
    let shader = state
        .and_then(|s| {
            s.active_tab
                .and_then(|i| s.open_files.get(i))
                .map(|f| is_shader(&f.path))
        })
        .unwrap_or(false);
    for mut node in &mut q {
        let want = if shader { Display::Flex } else { Display::None };
        if node.display != want {
            node.display = want;
        }
    }
}

/// Save the active shader and ask for it to be recompiled.
fn compile_shader_click(
    q: Query<&UiInteraction, (With<CompileShaderBtn>, Changed<UiInteraction>)>,
    mut state: Option<ResMut<CodeEditorState>>,
    mut commands: Commands,
) {
    if !q.iter().any(|i| *i == UiInteraction::Pressed) {
        return;
    }
    let Some(state) = state.as_mut() else { return };
    let Some(path) = state
        .active_tab
        .and_then(|i| state.open_files.get(i))
        .map(|f| f.path.clone())
    else {
        return;
    };
    if !is_shader(&path) {
        return;
    }
    // Written out before the request, so what compiles is what is on disk.
    state.save_active();
    commands.trigger(renzora_scene_api::ShaderCompileRequested { path });
}

/// `.wgsl` or `.wesl` and nothing else. A `.material` carries its compiled
/// shader inside it and writes no shader file to edit; see
/// `renzora_shader_editor::hot_reload`.
fn is_shader(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("wgsl") || e.eq_ignore_ascii_case("wesl"))
}

/// Which way a zoom button steps.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CodeZoom {
    In,
    Out,
}

fn zoom_button(
    commands: &mut Commands,
    fonts: &renzora_ui::font::EmberFonts,
    icon: &str,
    dir: CodeZoom,
) -> Entity {
    use renzora_ui::font::icon_text;
    use renzora_ui::theme::{hover_bg, rgb, text_primary};

    let btn = commands
        .spawn((
            Node {
                width: Val::Px(20.0),
                height: Val::Px(20.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                border_radius: BorderRadius::all(Val::Px(4.0)),
                flex_shrink: 0.0,
                ..default()
            },
            BackgroundColor(rgb(hover_bg())),
            UiInteraction::default(),
            // Blocks its own press: UI nodes pass the pointer through by default, and
            // this sits on a toolbar row inside a panel with its own handlers.
            BLOCK,
            dir,
            renzora_ui::cursor_icon::HoverCursor(bevy::window::SystemCursorIcon::Pointer),
        ))
        .id();
    let ic = icon_text(commands, &fonts.phosphor, icon, text_primary(), 11.0);
    commands.entity(ic).insert(PASS_THROUGH);
    commands.entity(btn).add_child(ic);
    btn
}

/// Zoom buttons, and `Ctrl` `+` / `-` / `0` while the Code Editor panel is up.
///
/// The keys are handled here rather than registered as editor shortcuts because
/// they belong to a panel, not to the application: a global `Ctrl +` would zoom
/// a code editor nobody is looking at. `panel_active` is the same gate the
/// panel's other input uses.
pub(crate) fn code_zoom_input(
    buttons: Query<(&UiInteraction, &CodeZoom), Changed<UiInteraction>>,
    keys: Res<ButtonInput<KeyCode>>,
    mut state: ResMut<CodeEditorState>,
) {
    for (interaction, dir) in &buttons {
        if *interaction != UiInteraction::Pressed {
            continue;
        }
        match dir {
            CodeZoom::In => state.zoom_in(),
            CodeZoom::Out => state.zoom_out(),
        }
    }

    let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
    if !ctrl {
        return;
    }
    // Both the main row and the numpad, and `Equal` as well as `NumpadAdd`
    // because `Ctrl +` on a standard layout is physically `Ctrl` + `=`.
    if keys.any_just_pressed([KeyCode::Equal, KeyCode::NumpadAdd]) {
        state.zoom_in();
    }
    if keys.any_just_pressed([KeyCode::Minus, KeyCode::NumpadSubtract]) {
        state.zoom_out();
    }
    if keys.any_just_pressed([KeyCode::Digit0, KeyCode::Numpad0]) {
        state.zoom_reset();
    }
}

#[derive(Default)]
pub struct CodeEditorPlugin;

impl Plugin for CodeEditorPlugin {
    fn build(&self, app: &mut App) {
        info!("[editor] CodeEditorPlugin");
        app.insert_resource(CodeEditorState::default());
        app.add_observer(moves::follow_asset_moves);

        use renzora_editor_framework::SplashState;
        app.add_systems(
            Update,
            (
                sync_selection_sources,
                consume_open_code_editor_file,
                reload_saved_ui_templates,
                // Follows the dock's panel set alone; a filter someone else
                // wrote is checked again too. The state test comes first, here
                // and on the compile button: the executor checks these gates
                // even while the set's state gate is shut, and a bare change
                // test would use up the dock and toolbar the splash built.
                sync_asset_filter_for_scripting.run_if(
                    in_state(SplashState::Editor).and_then(
                        resource_changed_or_removed::<renzora_ui::dock::Dock>.or_eager(
                            resource_changed::<renzora_editor_framework::AssetBrowserExtensionFilter>,
                        ),
                    ),
                ),
                sync_settings_to_code_editor_prefs,
                // Its key shortcuts act on a key going down, which the set's
                // condition counts as well.
                code_zoom_input
                    .run_if(renzora_ui::dock::panel_active("code_editor"))
                    .in_set(renzora_ui::UiInteractionReactions),
                // Not gated on the panel being active: the toolbar is spawned
                // once by the shell's host and its visibility has to be right
                // the moment the panel is shown, not a frame later. It depends
                // only on the active tab and the button's own node.
                sync_compile_button.run_if(
                    in_state(SplashState::Editor).and_then(
                        resource_changed_or_removed::<CodeEditorState>
                            .or_eager(any_match_filter::<(Changed<Node>, With<CompileShaderBtn>)>),
                    ),
                ),
                compile_shader_click.in_set(renzora_ui::UiInteractionReactions),
            )
                .run_if(in_state(SplashState::Editor)),
        );

        // Bevy-native (ember) code-editor panels for the bevy_ui shell. All
        // bind directly to the shared `CodeEditorState` resource.
        editor::register(app);
        dialogs::register(app);
        #[cfg(not(target_arch = "wasm32"))]
        plugin_build::register(app);
        problems::register(app);
    }
}

/// Mirror the code-editor view preferences from `EditorSettings` (the source
/// the Settings panel and the editor toolbar actually write) into
/// `CodeEditorState`, which the save path reads for trim / auto-close.
///
/// The direction matters: nothing writes these fields on `CodeEditorState`, so
/// the old State→Settings copy reverted every toolbar/settings toggle back to
/// the State default on the very next frame (minimap, whitespace and auto-close
/// appeared to do nothing). Settings is authoritative; State mirrors it.
fn sync_settings_to_code_editor_prefs(
    settings: Res<renzora_editor_framework::EditorSettings>,
    mut editor_state: ResMut<CodeEditorState>,
) {
    if editor_state.show_minimap != settings.code_show_minimap {
        editor_state.show_minimap = settings.code_show_minimap;
    }
    if editor_state.show_whitespace != settings.code_show_whitespace {
        editor_state.show_whitespace = settings.code_show_whitespace;
    }
    if editor_state.auto_close_pairs != settings.code_auto_close_pairs {
        editor_state.auto_close_pairs = settings.code_auto_close_pairs;
    }
    if editor_state.trim_trailing_whitespace_on_save
        != settings.code_trim_trailing_whitespace_on_save
    {
        editor_state.trim_trailing_whitespace_on_save =
            settings.code_trim_trailing_whitespace_on_save;
    }
    if editor_state.mono_font != settings.mono_font {
        editor_state.mono_font = settings.mono_font.clone();
    }
}

/// Hot-reload the game UI when a `.html` template is saved in the editor.
///
/// Saving only writes the file to disk; nothing else changes by itself. To make
/// the running UI pick up the edit immediately, we force the asset server to
/// re-read the template from disk. That replaces the parsed `HtmlTemplate` in
/// `Assets<HtmlTemplate>` (same id) and emits `AssetEvent::Modified`, which the
/// markup plugin watches to despawn and rebuild every canvas using it. The
/// reload is explicit rather than relying on Bevy's file watcher so this works
/// regardless of whether watching is enabled.
///
/// `HtmlTemplatePath`/the loader address templates by their project-relative
/// path (e.g. `ui/health_bar.html`), so we strip the project root off the saved
/// absolute path and normalise to forward slashes — the same asset path the
/// template was loaded under, otherwise `reload` would target a different id.
fn reload_saved_ui_templates(
    mut state: ResMut<CodeEditorState>,
    project: Option<Res<CurrentProject>>,
    server: Res<AssetServer>,
    mut reloads: ResMut<renzora_ui::markup::TemplateReloadRequests>,
) {
    if state.recently_saved.is_empty() {
        return;
    }
    let saved = std::mem::take(&mut state.recently_saved);
    let Some(project) = project else { return };
    for path in saved {
        let is_html = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"))
            .unwrap_or(false);
        if !is_html {
            continue;
        }
        // Only templates under the project asset root have a loadable path.
        let Ok(rel) = path.strip_prefix(&project.path) else {
            continue;
        };
        let asset_path = rel.to_string_lossy().replace('\\', "/");
        info!("code_editor: hot-reloading saved UI template `{asset_path}`");
        // Register the asset id BEFORE the reload so the markup plugin treats the
        // resulting `Modified` as a save and rebuilds. The reload forces an
        // immediate disk re-read so we don't wait on the file watcher.
        reloads.request(&server, &asset_path);
        server.reload(asset_path);
    }
}

/// Consume `OpenCodeEditorFile` resource inserted by other plugins (e.g. asset browser).
fn consume_open_code_editor_file(
    mut commands: Commands,
    request: Option<Res<renzora_project_api::OpenCodeEditorFile>>,
    mut state: ResMut<CodeEditorState>,
) {
    let Some(req) = request else { return };
    state.open_file(req.path.clone());
    commands.remove_resource::<renzora_project_api::OpenCodeEditorFile>();
}

/// While the Scripting workspace is active, restrict the asset browser to text
/// formats (scripts, shaders, configs). Reset when leaving so other workspaces
/// see the full asset list again.
fn sync_asset_filter_for_scripting(
    dock: Option<Res<renzora_ui::dock::Dock>>,
    mut filter: ResMut<renzora_editor_framework::AssetBrowserExtensionFilter>,
) {
    // Keyed on the code editor being docked rather than on a workspace called
    // "Scripting". It used to read `LayoutManager::active_name`, which the
    // bevy_ui dock never updated, so the filter never engaged. Keying on the
    // panel also means docking the code editor into any workspace narrows the
    // browser, which is the behaviour the name was standing in for.
    let is_scripting = dock
        .as_deref()
        .is_some_and(|d| d.tree.contains_panel("code_editor"));
    let desired: Option<Vec<String>> = if is_scripting {
        Some(
            [
                "lua", "rs", "wgsl", "wesl", "glsl", "json", "ron", "toml", "txt", "md",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
        )
    } else {
        None
    };
    if filter.0 != desired {
        filter.0 = desired;
    }
}
