//! The Editor page — developer switches, auto-save, the graphics backend, and
//! import behaviour, plus the plugin grid it ends with.
//!
//! Four sidebar categories share this page (`general`, `renderer`, `autosave`,
//! `plugins`) and its sections are keyed to them via `focus_hide`.

use bevy::prelude::*;

use renzora_editor_framework::{EditorSettings, ExternalSceneEdits};
use renzora_ui::font::EmberFonts;
use renzora_ui::widgets::section;

use crate::lang::{loc_opt, tr};
use crate::rows::{ctl_drag, ctl_dropdown, ctl_toggle, focus_hide, note_row, settings_row};
use crate::state::{A_BLUE, A_GREEN, A_ORANGE};
use crate::tabs::plugins::plugins_section;

pub(crate) fn tab_editor(
    commands: &mut Commands,
    fonts: &EmberFonts,
    col: Entity,
    focus: Option<&str>,
) {
    let (sec, body) = section(commands, fonts, "wrench", &tr("settings.category.developer"), A_ORANGE);
    commands.entity(col).add_child(sec);
    focus_hide(commands, sec, focus, "general");
    let t = ctl_toggle(
        commands,
        false, // corrected by bind_2way on first frame
        |w| w.resource::<EditorSettings>().dev_mode,
        |w, &v| {
            w.resource_mut::<EditorSettings>().dev_mode = v;
            // Persist so dev mode (and plugins gated on it, e.g. plugins/tracy)
            // survive a restart.
        },
    );
    settings_row(commands, fonts, body, 0, &tr("settings.row.dev_mode"), t);

    let dv = ctl_drag(
        commands,
        fonts,
        renzora_log_api::DEFAULT_MAX_LOG_ENTRIES as f32,
        10.0,
        10000.0,
        10.0,
        |w| w.resource::<EditorSettings>().console_log_limit as f32,
        |w, &v| {
            let limit = (v.round() as usize).clamp(10, 10000);
            w.resource_mut::<EditorSettings>().console_log_limit = limit;
            // Apply immediately to the live buffer cap, then persist.
            renzora_log_api::set_max_log_entries(limit);
        },
    );
    settings_row(commands, fonts, body, 1, &tr("settings.row.console_log_limit"), dv);
    note_row(commands, fonts, body, &tr("settings.hint.console_log_limit"));

    let (sec, body) = section(commands, fonts, "floppy-disk", &tr("settings.cat.autosave"), A_GREEN);
    commands.entity(col).add_child(sec);
    focus_hide(commands, sec, focus, "autosave");
    let t = ctl_toggle(
        commands,
        true,
        |w| w.resource::<renzora_project_api::AutoSaveSettings>().enabled,
        |w, &v| {
            w.resource_mut::<renzora_project_api::AutoSaveSettings>().enabled = v;
            let snap = *w.resource::<renzora_project_api::AutoSaveSettings>();
            let _ = renzora_project_api::save_autosave(&snap);
        },
    );
    settings_row(commands, fonts, body, 0, &tr("settings.row.enable_autosave"), t);
    let dv = ctl_drag(
        commands,
        fonts,
        300.0,
        10.0,
        3600.0,
        10.0,
        |w| w.resource::<renzora_project_api::AutoSaveSettings>().interval_secs as f32,
        |w, &v| {
            let secs = v.round().clamp(10.0, 3600.0) as u32;
            w.resource_mut::<renzora_project_api::AutoSaveSettings>().interval_secs = secs;
            let snap = *w.resource::<renzora_project_api::AutoSaveSettings>();
            let _ = renzora_project_api::save_autosave(&snap);
        },
    );
    settings_row(commands, fonts, body, 1, &tr("settings.row.interval_secs"), dv);
    note_row(commands, fonts, body, &tr("settings.hint.autosave"));

    let (sec, body) = section(commands, fonts, "monitor", &tr("settings.cat.renderer"), A_BLUE);
    commands.entity(col).add_child(sec);
    focus_hide(commands, sec, focus, "renderer");
    let avail: Vec<renzora_project_api::RendererBackend> = renzora_project_api::RendererBackend::available().to_vec();
    let label_strs: Vec<String> = avail.iter().map(|b| loc_opt(b.label())).collect();
    let labels: Vec<&str> = label_strs.iter().map(|s| s.as_str()).collect();
    let av1 = avail.clone();
    let av2 = avail.clone();
    let dd = ctl_dropdown(
        commands,
        fonts,
        &labels,
        0, // reseeded from state by bind_2way on the first frame

        move |w| {
            let b = w.resource::<EditorSettings>().renderer_backend;
            av1.iter().position(|x| *x == b).unwrap_or(0)
        },
        move |w, &i| {
            if let Some(b) = av2.get(i).copied() {
                w.resource_mut::<EditorSettings>().renderer_backend = b;
            }
        },
    );
    settings_row(commands, fonts, body, 0, &tr("settings.row.graphics_backend"), dd);
    note_row(commands, fonts, body, &tr("settings.hint.restart_editor"));

    const SPLASH_EFFECTS: [renzora_project_api::SplashEffects; 3] = [
        renzora_project_api::SplashEffects::Auto,
        renzora_project_api::SplashEffects::Full,
        renzora_project_api::SplashEffects::Reduced,
    ];
    let label_strs = [
        tr("settings.option.splash_effects_auto"),
        tr("settings.option.splash_effects_full"),
        tr("settings.option.splash_effects_reduced"),
    ];
    let labels: Vec<&str> = label_strs.iter().map(|s| s.as_str()).collect();
    let dd = ctl_dropdown(
        commands,
        fonts,
        &labels,
        0, // reseeded from state by bind_2way on the first frame
        |w| {
            let e = w.resource::<EditorSettings>().splash_effects;
            SPLASH_EFFECTS.iter().position(|x| *x == e).unwrap_or(0)
        },
        |w, &i| {
            if let Some(e) = SPLASH_EFFECTS.get(i).copied() {
                w.resource_mut::<EditorSettings>().splash_effects = e;
            }
        },
    );
    settings_row(commands, fonts, body, 1, &tr("settings.row.splash_effects"), dd);
    note_row(commands, fonts, body, &tr("settings.hint.splash_effects"));

    const SPLASH_SEASONS: [(renzora_project_api::SplashSeason, &str); 7] = [
        (renzora_project_api::SplashSeason::Auto, "settings.option.splash_season_auto"),
        (renzora_project_api::SplashSeason::Off, "settings.option.splash_season_off"),
        (renzora_project_api::SplashSeason::NewYear, "settings.option.splash_season_new_year"),
        (renzora_project_api::SplashSeason::Valentines, "settings.option.splash_season_valentines"),
        (renzora_project_api::SplashSeason::Easter, "settings.option.splash_season_easter"),
        (renzora_project_api::SplashSeason::Halloween, "settings.option.splash_season_halloween"),
        (renzora_project_api::SplashSeason::Christmas, "settings.option.splash_season_christmas"),
    ];
    let label_strs = SPLASH_SEASONS.map(|(_, key)| tr(key));
    let labels: Vec<&str> = label_strs.iter().map(|s| s.as_str()).collect();
    let dd = ctl_dropdown(
        commands,
        fonts,
        &labels,
        0, // reseeded from state by bind_2way on the first frame
        |w| {
            let s = w.resource::<EditorSettings>().splash_season;
            SPLASH_SEASONS.iter().position(|(x, _)| *x == s).unwrap_or(0)
        },
        |w, &i| {
            if let Some((s, _)) = SPLASH_SEASONS.get(i).copied() {
                w.resource_mut::<EditorSettings>().splash_season = s;
            }
        },
    );
    settings_row(commands, fonts, body, 2, &tr("settings.row.splash_season"), dd);
    note_row(commands, fonts, body, &tr("settings.hint.splash_season"));

    let t = ctl_toggle(
        commands,
        true,
        |w| w.resource::<EditorSettings>().throttle_when_unfocused,
        |w, &v| w.resource_mut::<EditorSettings>().throttle_when_unfocused = v,
    );
    settings_row(commands, fonts, body, 3, &tr("settings.row.throttle_unfocused"), t);
    note_row(commands, fonts, body, &tr("settings.hint.throttle_unfocused"));

    // Import — the former Assets tab, a single toggle. Folded in here so it
    // stops being a whole sidebar category holding one checkbox.
    let (sec, body) = section(commands, fonts, "folder-open", &tr("common.import"), A_BLUE);
    commands.entity(col).add_child(sec);
    focus_hide(commands, sec, focus, "general");
    let t = ctl_toggle(
        commands, true,
        |w| w.resource::<EditorSettings>().auto_import_on_drop,
        |w, &v| w.resource_mut::<EditorSettings>().auto_import_on_drop = v,
    );
    settings_row(commands, fonts, body, 0, &tr("settings.row.drop_import"), t);
    let t = ctl_toggle(
        commands, true,
        |w| w.resource::<EditorSettings>().render_thumbnails,
        |w, &v| w.resource_mut::<EditorSettings>().render_thumbnails = v,
    );
    settings_row(commands, fonts, body, 1, &tr("settings.row.render_thumbnails"), t);
    note_row(commands, fonts, body, &tr("settings.hint.render_thumbnails"));

    // Scene files — how to resolve the open scene changing on disk while the
    // editor has unsaved changes to it. Only that case: a clean scene always
    // reloads, because there is nothing to lose.
    let (sec, body) = section(
        commands,
        fonts,
        "file-text",
        &tr("common.scenes"),
        A_BLUE,
    );
    commands.entity(col).add_child(sec);
    focus_hide(commands, sec, focus, "general");
    let ext_strs: Vec<String> = ExternalSceneEdits::ALL
        .iter()
        .map(|e| loc_opt(e.label()))
        .collect();
    let ext_labels: Vec<&str> = ext_strs.iter().map(|s| s.as_str()).collect();
    let dd = ctl_dropdown(
        commands,
        fonts,
        &ext_labels,
        // Seeded with the default; reseeded from the resource by bind_2way.
        ExternalSceneEdits::ALL
            .iter()
            .position(|e| *e == ExternalSceneEdits::default())
            .unwrap_or(0),
        |w| {
            let cur = w.resource::<EditorSettings>().external_scene_edits;
            ExternalSceneEdits::ALL
                .iter()
                .position(|e| *e == cur)
                .unwrap_or(0)
        },
        |w, &i| {
            let e = ExternalSceneEdits::ALL.get(i).copied().unwrap_or_default();
            w.resource_mut::<EditorSettings>().external_scene_edits = e;
        },
    );
    settings_row(commands, fonts, body, 0, &tr("settings.row.external_scene_edits"), dd);
    note_row(commands, fonts, body, &tr("settings.hint.external_scene_edits"));

    plugins_section(commands, fonts, col, focus);
}
