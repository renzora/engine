//! The Project page — everything stored in `project.toml`.
//!
//! Every control here writes `CurrentProject.config` and immediately calls
//! [`save_project`], so `project.toml` is always current; there is no apply
//! button. Three sidebar categories share this page (`project`, `window`,
//! `rendering`) and its sections are keyed to them via `focus_hide`.

use bevy::prelude::*;

use renzora_physics_api::physics::{PhysicsBackends, PhysicsDim};
use renzora_project_api::{AspectMode, CurrentProject, RenderingMode, StretchMode, TextureFilter, WindowMode};
use renzora_ui::font::{ui_font, EmberFonts};
use renzora_ui::theme::*;
use renzora_ui::widgets::{bind_text_input, section, text_input};
use renzora_viewport::settings::GraphicsQuality;

use crate::lang::tr;
use crate::rows::{ctl_drag, ctl_dropdown, ctl_toggle, focus_hide, note_row, settings_row};
use crate::state::{A_BLUE, A_PURPLE};

fn save_project(w: &mut World) {
    if let Some(cp) = w.get_resource::<CurrentProject>() {
        let _ = cp.save_config();
    }
}

/// One dropdown per world: "Default (<bundled>)" first, then every backend
/// registered for it. Writing `[physics]` is the whole job; `renzora_physics`
/// sees the change and moves the world on the next frame.
fn physics_rows(world: &mut World, body: Entity) {
    let Some(fonts) = world.get_resource::<EmberFonts>().cloned() else {
        return;
    };
    let backends = world.get_resource::<PhysicsBackends>().cloned().unwrap_or_default();
    let mut commands = world.commands();
    for (row, dim, label) in [
        (0, PhysicsDim::D3, "settings.row.physics_backend_3d"),
        (1, PhysicsDim::D2, "settings.row.physics_backend_2d"),
    ] {
        let names: Vec<String> = backends.for_dim(dim).map(|b| b.name().to_string()).collect();
        let default = match backends.default_for(dim) {
            Some(b) => format!("{} ({})", tr("common.default"), b.name()),
            None => tr("common.none"),
        };
        let mut options = vec![default];
        options.extend(names.iter().cloned());
        let refs: Vec<&str> = options.iter().map(|s| s.as_str()).collect();
        let choice = move |config: &renzora_project_api::PhysicsProjectConfig| match dim {
            PhysicsDim::D3 => config.backend_3d.clone(),
            PhysicsDim::D2 => config.backend_2d.clone(),
        };
        let get_names = names.clone();
        let dd = ctl_dropdown(
            &mut commands,
            &fonts,
            &refs,
            0,
            move |w| {
                w.get_resource::<CurrentProject>()
                    .and_then(|c| choice(&c.config.physics))
                    .and_then(|name| get_names.iter().position(|n| *n == name))
                    .map_or(0, |i| i + 1)
            },
            move |w, &i| {
                let picked = i.checked_sub(1).and_then(|i| names.get(i)).cloned();
                if let Some(mut cp) = w.get_resource_mut::<CurrentProject>() {
                    match dim {
                        PhysicsDim::D3 => cp.config.physics.backend_3d = picked,
                        PhysicsDim::D2 => cp.config.physics.backend_2d = picked,
                    }
                }
                save_project(w);
            },
        );
        settings_row(&mut commands, &fonts, body, row, &tr(label), dd);
    }
    note_row(&mut commands, &fonts, body, &tr("settings.hint.physics_backend"));
    world.flush();
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn tab_project(
    commands: &mut Commands,
    fonts: &EmberFonts,
    col: Entity,
    scenes: &[String],
    custom: &[String],
    themes: &[String],
    has_project: bool,
    focus: Option<&str>,
) {
    if !has_project {
        let lbl = commands
            .spawn((
                Text::new(tr("settings.hint.no_project")),
                ui_font(&fonts.ui, 12.0),
                TextColor(rgb(text_muted())),
                Node {
                    margin: UiRect::all(Val::Px(12.0)),
                    ..default()
                },
            ))
            .id();
        commands.entity(col).add_child(lbl);
        return;
    }

    let (sec, body) = section(commands, fonts, "folder-open", &tr("common.project"), A_BLUE);
    commands.entity(col).add_child(sec);
    focus_hide(commands, sec, focus, "project");
    let ti = text_input(commands, &fonts.ui, &tr("settings.input.project_name_placeholder"), "");
    bind_text_input(
        commands,
        ti,
        |w| {
            w.get_resource::<CurrentProject>()
                .map(|c| c.config.name.clone())
                .unwrap_or_default()
        },
        |w, s| {
            if let Some(mut cp) = w.get_resource_mut::<CurrentProject>() {
                cp.config.name = s;
            }
            save_project(w);
        },
    );
    settings_row(commands, fonts, body, 0, &tr("common.name"), ti);

    let scene_opts: Vec<&str> = scenes.iter().map(|s| s.as_str()).collect();
    let sc1 = scenes.to_vec();
    let sc2 = scenes.to_vec();
    let dd = ctl_dropdown(
        commands,
        fonts,
        &scene_opts,
        0,
        move |w| {
            let cur = w
                .get_resource::<CurrentProject>()
                .map(|c| c.config.main_scene.clone())
                .unwrap_or_default();
            sc1.iter().position(|n| *n == cur).unwrap_or(0)
        },
        move |w, &i| {
            if let Some(name) = sc2.get(i).cloned() {
                if let Some(mut cp) = w.get_resource_mut::<CurrentProject>() {
                    cp.config.main_scene = name;
                }
                save_project(w);
            }
        },
    );
    settings_row(commands, fonts, body, 1, &tr("settings.row.boot_scene"), dd);

    // Default UI font for the shipped game (ProjectConfig.ui_font). "Default"
    // keeps the embedded font; other entries are generics + project fonts.
    let mut font_opts: Vec<String> = vec![
        tr("common.default"),
        tr("settings.opt.system_ui"),
        tr("settings.opt.sans_serif"),
        tr("settings.opt.serif"),
        tr("settings.opt.monospace"),
    ];
    font_opts.extend(custom.iter().cloned());
    let font_refs: Vec<&str> = font_opts.iter().map(|s| s.as_str()).collect();
    let fo1 = font_opts.clone();
    let fo2 = font_opts.clone();
    // A project font is saved by its path, not the name shown: a shipped game
    // reads its fonts from the packed archive and has no folder to list, so a
    // bare name found nothing there. A name saved before this still selects.
    use renzora_ui::font::FontRegistry;
    let font_path = |registry: Option<&FontRegistry>, name: &str| {
        registry.and_then(|r| r.project_fonts().into_iter().find(|(n, _)| n == name).map(|(_, p)| p))
    };
    let dd = ctl_dropdown(
        commands,
        fonts,
        &font_refs,
        0,
        move |w| match w
            .get_resource::<CurrentProject>()
            .and_then(|c| c.config.ui_font.clone())
        {
            Some(saved) => {
                let registry = w.get_resource::<FontRegistry>();
                fo1.iter()
                    .position(|n| *n == saved || font_path(registry, n).as_deref() == Some(saved.as_str()))
                    .unwrap_or(0)
            }
            None => 0,
        },
        move |w, &i| {
            // Index 0 = "Default" → None (embedded font).
            let val = if i == 0 {
                None
            } else {
                let registry = w.get_resource::<FontRegistry>();
                fo2.get(i).map(|name| font_path(registry, name).unwrap_or_else(|| name.clone()))
            };
            if let Some(mut cp) = w.get_resource_mut::<CurrentProject>() {
                cp.config.ui_font = val;
            }
            save_project(w);
        },
    );
    settings_row(commands, fonts, body, 2, &tr("settings.row.game_ui_font"), dd);

    // The language the GAME starts in, `default_language`. Separate from the
    // editor's own UI language (Settings > Interface): a game used to start in
    // whichever language the editor user had picked. "Player's system" leaves
    // it unset, so a game follows the player's OS language when a pack for it
    // is loaded, and English otherwise.
    let langs = renzora_lang_api::available();
    let lang_codes: Vec<String> = langs.iter().map(|l| l.code.clone()).collect();
    let mut lang_opts: Vec<String> = vec![tr("settings.opt.system_language")];
    lang_opts.extend(langs.iter().map(|l| format!("{} ({})", l.name, l.code)));
    let lang_refs: Vec<&str> = lang_opts.iter().map(|s| s.as_str()).collect();
    let codes_get = lang_codes.clone();
    let dd = ctl_dropdown(
        commands,
        fonts,
        &lang_refs,
        0,
        move |w| {
            let code = w
                .get_resource::<CurrentProject>()
                .and_then(|c| c.config.default_language.clone());
            code.and_then(|c| codes_get.iter().position(|x| *x == c).map(|i| i + 1))
                .unwrap_or(0)
        },
        move |w, &i| {
            // Index 0 is "Player's system": no fixed language.
            let code = if i == 0 { None } else { lang_codes.get(i - 1).cloned() };
            if let Some(mut cp) = w.get_resource_mut::<CurrentProject>() {
                cp.config.default_language = code;
            }
            save_project(w);
        },
    );
    settings_row(commands, fonts, body, 3, &tr("settings.row.game_language"), dd);

    // The theme the GAME's UI is drawn in, `ui_theme`: the same list as the
    // editor's own theme menu, since a theme made in the Theme tab is a project
    // file a game can use. "Default" leaves it unset (ember's dark theme).
    // Separate from the editor's theme, which stays the user's own.
    let mut theme_opts: Vec<String> = vec![tr("common.default")];
    theme_opts.extend(themes.iter().cloned());
    let theme_refs: Vec<&str> = theme_opts.iter().map(|s| s.as_str()).collect();
    let (to1, to2) = (theme_opts.clone(), theme_opts.clone());
    let dd = ctl_dropdown(
        commands,
        fonts,
        &theme_refs,
        0,
        move |w| {
            w.get_resource::<CurrentProject>()
                .and_then(|c| c.config.ui_theme.clone())
                .and_then(|name| to1.iter().skip(1).position(|n| *n == name).map(|i| i + 1))
                .unwrap_or(0)
        },
        move |w, &i| {
            // Index 0 = "Default" → None.
            let val = if i == 0 { None } else { to2.get(i).cloned() };
            if let Some(mut cp) = w.get_resource_mut::<CurrentProject>() {
                cp.config.ui_theme = val;
            }
            save_project(w);
        },
    );
    settings_row(commands, fonts, body, 4, &tr("settings.row.game_ui_theme"), dd);

    // Whether the hierarchy's eye hides things in the game too
    // (`editor_hidden_in_game`). Play's game reads project.toml when it starts,
    // so a running game picks a change up from its next start.
    let t = ctl_toggle(
        commands,
        false,
        |w| {
            w.get_resource::<CurrentProject>()
                .is_some_and(|c| c.config.editor_hidden_in_game)
        },
        |w, &on| {
            if let Some(mut cp) = w.get_resource_mut::<CurrentProject>() {
                cp.config.editor_hidden_in_game = on;
            }
            save_project(w);
        },
    );
    settings_row(commands, fonts, body, 5, &tr("settings.row.editor_hidden_in_game"), t);
    note_row(commands, fonts, body, &tr("settings.hint.editor_hidden_in_game"));

    // Whether a scene is drawn while it loads (`show_scene_while_loading`).
    // Off hides everything but global scenes until the load hold ends.
    let t = ctl_toggle(
        commands,
        false,
        |w| {
            w.get_resource::<CurrentProject>()
                .is_some_and(|c| c.config.show_scene_while_loading)
        },
        |w, &on| {
            if let Some(mut cp) = w.get_resource_mut::<CurrentProject>() {
                cp.config.show_scene_while_loading = on;
            }
            save_project(w);
        },
    );
    settings_row(commands, fonts, body, 6, &tr("settings.row.show_scene_while_loading"), t);
    note_row(commands, fonts, body, &tr("settings.hint.show_scene_while_loading"));

    // Global scenes — the `autoload` list. Each scene toggled on here loads
    // before the boot scene and every entity it spawns is tagged `Persistent`,
    // so subsequent scene loads skip it. That's how a project keeps one UI
    // scene, one music scene and one networking scene alive across every
    // transition instead of respawning them per level.
    //
    // A toggle per scene rather than an add/remove list: the set of candidates
    // is just `scenes/`, and "which of my scenes are global" is the question
    // being answered. Order follows `scan_scenes` (directory order), which
    // matters only if two global scenes race to touch the same thing at boot.
    let (sec, body) = section(
        commands,
        fonts,
        "layers",
        &tr("settings.cat.global_scenes"),
        A_BLUE,
    );
    commands.entity(col).add_child(sec);
    // Keyed to "project", not a key of its own: `global_scenes` never had a
    // sidebar entry, so every Project category hid it and the toggles could not
    // be reached at all. Same fix as the Language picker under Interface.
    focus_hide(commands, sec, focus, "project");
    if scenes.is_empty() {
        let lbl = commands
            .spawn((
                Text::new(tr("settings.hint.no_scenes")),
                ui_font(&fonts.ui, 12.0),
                TextColor(rgb(text_muted())),
                Node {
                    margin: UiRect::all(Val::Px(12.0)),
                    ..default()
                },
            ))
            .id();
        commands.entity(body).add_child(lbl);
    }
    for (i, scene) in scenes.iter().enumerate() {
        let get_name = scene.clone();
        let set_name = scene.clone();
        let t = ctl_toggle(
            commands,
            false,
            move |w| {
                w.get_resource::<CurrentProject>()
                    .is_some_and(|c| c.config.autoload.contains(&get_name))
            },
            move |w, on| {
                if let Some(mut cp) = w.get_resource_mut::<CurrentProject>() {
                    let list = &mut cp.config.autoload;
                    match (*on, list.iter().position(|a| *a == set_name)) {
                        // Guard against a double-add: the entry is the load
                        // instruction, so a duplicate spawns the scene twice.
                        (true, None) => list.push(set_name.clone()),
                        (false, Some(idx)) => {
                            list.remove(idx);
                        }
                        _ => {}
                    }
                }
                save_project(w);
            },
        );
        settings_row(commands, fonts, body, i, scene, t);
    }

    // Rendering (3D pipeline).
    let (sec, body) = section(commands, fonts, "monitor", &tr("settings.section.rendering_3d"), A_BLUE);
    commands.entity(col).add_child(sec);
    focus_hide(commands, sec, focus, "rendering");
    let rmode_opts = [
        tr("settings.opt.auto_per_platform"),
        tr("settings.opt.forward"),
        tr("settings.opt.deferred"),
    ];
    let rmode_refs: Vec<&str> = rmode_opts.iter().map(|s| s.as_str()).collect();
    let dd = ctl_dropdown(
        commands,
        fonts,
        &rmode_refs,
        0,
        |w| match w
            .get_resource::<CurrentProject>()
            .map(|c| c.config.rendering.mode)
            .unwrap_or_default()
        {
            RenderingMode::Auto => 0,
            RenderingMode::Forward => 1,
            RenderingMode::Deferred => 2,
        },
        |w, &i| {
            let m = match i {
                1 => RenderingMode::Forward,
                2 => RenderingMode::Deferred,
                _ => RenderingMode::Auto,
            };
            if let Some(mut cp) = w.get_resource_mut::<CurrentProject>() {
                cp.config.rendering.mode = m;
            }
            save_project(w);
        },
    );
    settings_row(commands, fonts, body, 0, &tr("common.mode"), dd);

    // Graphics quality, the one tier there is: the runtime resolves it onto the
    // play camera, and the editor viewport follows it too. It used to have an
    // editor-only twin under Viewport > Performance, so a game could ship on a
    // tier nobody had looked at.
    let gq_opts = [tr("common.low"), tr("common.medium"), tr("common.high")];
    let gq_refs: Vec<&str> = gq_opts.iter().map(|s| s.as_str()).collect();
    let dd = ctl_dropdown(
        commands,
        fonts,
        &gq_refs,
        1,
        |w| match w
            .get_resource::<CurrentProject>()
            .map(|c| c.config.rendering.graphics_quality)
            .unwrap_or_default()
        {
            GraphicsQuality::Low => 0,
            GraphicsQuality::Medium => 1,
            GraphicsQuality::High => 2,
        },
        |w, &i| {
            let q = match i {
                0 => GraphicsQuality::Low,
                2 => GraphicsQuality::High,
                _ => GraphicsQuality::Medium,
            };
            if let Some(mut cp) = w.get_resource_mut::<CurrentProject>() {
                cp.config.rendering.graphics_quality = q;
            }
            save_project(w);
        },
    );
    settings_row(commands, fonts, body, 1, &tr("settings.row.graphics_quality"), dd);

    // 3D render scale for the shipped game. Runtime-only by design — the editor
    // uses per-camera `CameraRenderResolution` — which is precisely why it needs
    // a control here: nothing in the editor would ever set it as a side effect.
    let dv = ctl_drag(
        commands,
        fonts,
        1.0,
        0.25,
        2.0,
        0.05,
        |w| {
            w.get_resource::<CurrentProject>()
                .map(|c| c.config.rendering.render_scale)
                .unwrap_or(1.0)
        },
        |w, &v| {
            if let Some(mut cp) = w.get_resource_mut::<CurrentProject>() {
                cp.config.rendering.render_scale = v.clamp(0.25, 2.0);
            }
            save_project(w);
        },
    );
    settings_row(commands, fonts, body, 2, &tr("settings.row.render_scale"), dv);

    // The ceiling on that: the most pixels the game draws however large its
    // window gets. Named by the 16:9 size with as many pixels, which is how
    // people know resolutions. A number typed into project.toml that is none of
    // these shows as Custom, and stays until a preset is picked.
    const PIXEL_PRESETS: [(u32, u32); 7] =
        [(0, 0), (1280, 720), (1600, 900), (1920, 1080), (2560, 1440), (3200, 1800), (3840, 2160)];
    let px_opts: Vec<String> = PIXEL_PRESETS
        .iter()
        .map(|&(w, h)| if w == 0 { tr("settings.opt.unlimited") } else { format!("{w} x {h}") })
        .chain(std::iter::once(tr("common.custom")))
        .collect();
    let px_refs: Vec<&str> = px_opts.iter().map(|s| s.as_str()).collect();
    let dd = ctl_dropdown(
        commands,
        fonts,
        &px_refs,
        0,
        |w| {
            let max_pixels = w
                .get_resource::<CurrentProject>()
                .map(|c| c.config.rendering.max_pixels)
                .unwrap_or(0);
            PIXEL_PRESETS.iter().position(|&(w, h)| w * h == max_pixels).unwrap_or(PIXEL_PRESETS.len())
        },
        |w, &i| {
            let Some(&(width, height)) = PIXEL_PRESETS.get(i) else { return };
            if let Some(mut cp) = w.get_resource_mut::<CurrentProject>() {
                cp.config.rendering.max_pixels = width * height;
            }
            save_project(w);
        },
    );
    settings_row(commands, fonts, body, 3, &tr("settings.row.max_pixels"), dd);

    // The GAME's graphics backend, `[rendering] backend`. Separate from the
    // editor's own (Settings > Editor > Renderer): the game ships with this
    // one, where it used to inherit the editor user's preference. Every
    // backend is offered, not only the ones this machine has, because the game
    // may ship to other platforms; one a player's machine cannot create falls
    // back to Automatic there.
    const GAME_BACKENDS: [renzora_project_api::RendererBackend; 5] = [
        renzora_project_api::RendererBackend::Auto,
        renzora_project_api::RendererBackend::Dx12,
        renzora_project_api::RendererBackend::Vulkan,
        renzora_project_api::RendererBackend::Metal,
        renzora_project_api::RendererBackend::Gl,
    ];
    let backend_strs: Vec<String> = GAME_BACKENDS.iter().map(|b| crate::lang::loc_opt(b.label())).collect();
    let backend_refs: Vec<&str> = backend_strs.iter().map(|s| s.as_str()).collect();
    let dd = ctl_dropdown(
        commands,
        fonts,
        &backend_refs,
        0,
        |w| {
            let backend = w
                .get_resource::<CurrentProject>()
                .map(|c| c.config.rendering.backend)
                .unwrap_or_default();
            GAME_BACKENDS.iter().position(|&b| b == backend).unwrap_or(0)
        },
        |w, &i| {
            let Some(&backend) = GAME_BACKENDS.get(i) else { return };
            if let Some(mut cp) = w.get_resource_mut::<CurrentProject>() {
                cp.config.rendering.backend = backend;
            }
            save_project(w);
        },
    );
    settings_row(commands, fonts, body, 4, &tr("settings.row.game_backend"), dd);
    note_row(commands, fonts, body, &tr("settings.hint.game_backend"));

    note_row(commands, fonts, body, &tr("settings.hint.restart_rendering"));

    // Physics: which backend simulates each world.
    let (sec, body) = section(commands, fonts, "atom", &tr("settings.section.physics"), A_BLUE);
    commands.entity(col).add_child(sec);
    focus_hide(commands, sec, focus, "project");
    // The choices are whatever backends registered this launch, plugins
    // included, so the rows are built with the world in hand.
    commands.queue(move |world: &mut World| physics_rows(world, body));

    // Window.
    let (sec, body) = section(commands, fonts, "desktop", &tr("settings.cat.window"), A_BLUE);
    commands.entity(col).add_child(sec);
    focus_hide(commands, sec, focus, "window");
    let dv = proj_u32_drag(
        commands, fonts, 320.0, 7680.0,
        |c| c.window.width,
        |c, v| c.window.width = v,
    );
    settings_row(commands, fonts, body, 0, &tr("common.width"), dv);
    let dv = proj_u32_drag(
        commands, fonts, 240.0, 4320.0,
        |c| c.window.height,
        |c, v| c.window.height = v,
    );
    settings_row(commands, fonts, body, 1, &tr("common.height"), dv);
    let t = ctl_toggle(
        commands,
        true,
        |w| {
            w.get_resource::<CurrentProject>()
                .map(|c| c.config.window.resizable)
                .unwrap_or(true)
        },
        |w, &v| {
            if let Some(mut cp) = w.get_resource_mut::<CurrentProject>() {
                cp.config.window.resizable = v;
            }
            save_project(w);
        },
    );
    settings_row(commands, fonts, body, 2, &tr("settings.row.resizable"), t);
    let wmode_opts = [
        tr("settings.opt.windowed"),
        tr("settings.opt.fullscreen"),
        tr("settings.opt.borderless"),
    ];
    let wmode_refs: Vec<&str> = wmode_opts.iter().map(|s| s.as_str()).collect();
    let dd = ctl_dropdown(
        commands,
        fonts,
        &wmode_refs,
        0,
        |w| match w
            .get_resource::<CurrentProject>()
            .map(|c| c.config.window.mode)
            .unwrap_or_default()
        {
            WindowMode::Windowed => 0,
            WindowMode::Fullscreen => 1,
            WindowMode::Borderless => 2,
        },
        |w, &i| {
            let m = match i {
                1 => WindowMode::Fullscreen,
                2 => WindowMode::Borderless,
                _ => WindowMode::Windowed,
            };
            if let Some(mut cp) = w.get_resource_mut::<CurrentProject>() {
                cp.config.window.mode = m;
            }
            save_project(w);
        },
    );
    settings_row(commands, fonts, body, 3, &tr("common.mode"), dd);
    // VSync, the one there is: the game's window uses it, and so does the
    // editor's (`renzora_editor_framework::apply_vsync_setting`). There used to
    // be an editor-only VSync as well, and an editor uncapped by it beside a
    // game still capped by this one looked like a frame limiter in the runtime.
    let t = ctl_toggle(
        commands,
        true,
        |w| {
            w.get_resource::<CurrentProject>()
                .map(|c| c.config.window.vsync)
                .unwrap_or(true)
        },
        |w, &v| {
            if let Some(mut cp) = w.get_resource_mut::<CurrentProject>() {
                cp.config.window.vsync = v;
            }
            save_project(w);
        },
    );
    settings_row(commands, fonts, body, 4, &tr("settings.row.vsync"), t);
    // Frame-rate limit, beside VSync because the two are confused and combine:
    // VSync follows the monitor (240 on a 240 Hz screen), this holds the game
    // to a chosen rate on any screen. A value set by hand in project.toml that
    // is not one of the presets shows as Custom, and stays as it is until a
    // preset is picked.
    const FPS_PRESETS: [u32; 6] = [0, 30, 60, 120, 144, 240];
    let fps_opts: Vec<String> = FPS_PRESETS
        .iter()
        .map(|&n| if n == 0 { tr("settings.opt.unlimited") } else { format!("{n} FPS") })
        .chain(std::iter::once(tr("common.custom")))
        .collect();
    let fps_refs: Vec<&str> = fps_opts.iter().map(|s| s.as_str()).collect();
    let dd = ctl_dropdown(
        commands,
        fonts,
        &fps_refs,
        0,
        |w| {
            let max_fps = w
                .get_resource::<CurrentProject>()
                .map(|c| c.config.window.max_fps)
                .unwrap_or(0);
            FPS_PRESETS.iter().position(|&n| n == max_fps).unwrap_or(FPS_PRESETS.len())
        },
        |w, &i| {
            let Some(&max_fps) = FPS_PRESETS.get(i) else { return };
            if let Some(mut cp) = w.get_resource_mut::<CurrentProject>() {
                cp.config.window.max_fps = max_fps;
            }
            save_project(w);
        },
    );
    settings_row(commands, fonts, body, 5, &tr("settings.row.max_fps"), dd);

    // Render Resolution. Shares the "window" key so it sits directly under the
    // Window section: both carry a width/height pair, and the only thing that
    // tells them apart is that this one is the resolution the camera renders at
    // (honoured only when Stretch Mode is Viewport) while the window is the OS
    // surface it gets scaled onto. Calling it "Viewport" — its old name, and
    // still the `[viewport]` key in project.toml — made that unguessable.
    let (sec, body) = section(
        commands,
        fonts,
        "video-camera",
        &tr("settings.section.render_resolution"),
        A_PURPLE,
    );
    commands.entity(col).add_child(sec);
    focus_hide(commands, sec, focus, "window");
    let stretch_opts = [tr("common.disabled"), tr("settings.tab.viewport")];
    let stretch_refs: Vec<&str> = stretch_opts.iter().map(|s| s.as_str()).collect();
    let dd = ctl_dropdown(
        commands,
        fonts,
        &stretch_refs,
        0,
        |w| match w
            .get_resource::<CurrentProject>()
            .map(|c| c.config.viewport.stretch_mode)
            .unwrap_or_default()
        {
            StretchMode::Disabled => 0,
            StretchMode::Viewport => 1,
        },
        |w, &i| {
            let m = if i == 1 {
                StretchMode::Viewport
            } else {
                StretchMode::Disabled
            };
            if let Some(mut cp) = w.get_resource_mut::<CurrentProject>() {
                cp.config.viewport.stretch_mode = m;
            }
            save_project(w);
        },
    );
    settings_row(commands, fonts, body, 0, &tr("settings.row.stretch_mode"), dd);
    let dv = proj_u32_drag(
        commands, fonts, 16.0, 7680.0,
        |c| c.viewport.width,
        |c, v| c.viewport.width = v,
    );
    settings_row(commands, fonts, body, 1, &tr("common.width"), dv);
    let dv = proj_u32_drag(
        commands, fonts, 16.0, 4320.0,
        |c| c.viewport.height,
        |c, v| c.viewport.height = v,
    );
    settings_row(commands, fonts, body, 2, &tr("common.height"), dv);
    let aspect_opts = [
        tr("settings.opt.keep"),
        tr("settings.opt.expand"),
        tr("settings.opt.keep_width"),
        tr("settings.opt.keep_height"),
    ];
    let aspect_refs: Vec<&str> = aspect_opts.iter().map(|s| s.as_str()).collect();
    let dd = ctl_dropdown(
        commands,
        fonts,
        &aspect_refs,
        0,
        |w| match w
            .get_resource::<CurrentProject>()
            .map(|c| c.config.viewport.aspect_mode)
            .unwrap_or_default()
        {
            AspectMode::Keep => 0,
            AspectMode::Expand => 1,
            AspectMode::KeepWidth => 2,
            AspectMode::KeepHeight => 3,
        },
        |w, &i| {
            let m = match i {
                1 => AspectMode::Expand,
                2 => AspectMode::KeepWidth,
                3 => AspectMode::KeepHeight,
                _ => AspectMode::Keep,
            };
            if let Some(mut cp) = w.get_resource_mut::<CurrentProject>() {
                cp.config.viewport.aspect_mode = m;
            }
            save_project(w);
        },
    );
    settings_row(commands, fonts, body, 3, &tr("settings.row.aspect_mode"), dd);

    // Rendering 2D — a single dropdown, so it rides along under Rendering
    // rather than owning a sidebar row of its own.
    let (sec, body) = section(commands, fonts, "image-square", &tr("settings.section.rendering_2d"), A_BLUE);
    commands.entity(col).add_child(sec);
    focus_hide(commands, sec, focus, "rendering");
    let filter_opts = [tr("settings.opt.nearest"), tr("settings.opt.linear")];
    let filter_refs: Vec<&str> = filter_opts.iter().map(|s| s.as_str()).collect();
    let dd = ctl_dropdown(
        commands,
        fonts,
        &filter_refs,
        0,
        |w| match w
            .get_resource::<CurrentProject>()
            .map(|c| c.config.rendering_2d.image_filter)
            .unwrap_or_default()
        {
            TextureFilter::Nearest => 0,
            TextureFilter::Linear => 1,
        },
        |w, &i| {
            let f = if i == 1 {
                TextureFilter::Linear
            } else {
                TextureFilter::Nearest
            };
            if let Some(mut cp) = w.get_resource_mut::<CurrentProject>() {
                cp.config.rendering_2d.image_filter = f;
            }
            save_project(w);
        },
    );
    settings_row(commands, fonts, body, 0, &tr("settings.row.image_filter"), dd);
}

/// A drag-value bound to a `u32` field of the current project's config,
/// saving project.toml on edit.
fn proj_u32_drag(
    commands: &mut Commands,
    fonts: &EmberFonts,
    min: f32,
    max: f32,
    get: fn(&renzora_project_api::ProjectConfig) -> u32,
    set: fn(&mut renzora_project_api::ProjectConfig, u32),
) -> Entity {
    ctl_drag(
        commands,
        fonts,
        min,
        min,
        max,
        1.0,
        move |w| {
            w.get_resource::<CurrentProject>()
                .map(|c| get(&c.config) as f32)
                .unwrap_or(0.0)
        },
        move |w, &v| {
            if let Some(mut cp) = w.get_resource_mut::<CurrentProject>() {
                set(&mut cp.config, v.round().max(0.0) as u32);
            }
            save_project(w);
        },
    )
}
