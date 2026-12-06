//! The project loading screen: the launcher's ribbons, filling with light as
//! the project loads.
//!
//! The ribbons are the progress bar. Left of the fill line they are lit in
//! their full colours, right of it they are a dim lavender, and a soft glow
//! marks where the two meet (`waves.wesl`, driven by [`fill_ribbons`]). Over
//! them there is only the project's name above, and below the percentage and
//! the one step the loader is on, with the file it is working on.
//!
//! **Every number on it is the loader's own.** The fill and the percentage are
//! the units of work the loading tasks have finished over the units they
//! registered ([`crate::loading_ui::task_fraction`]), the same tasks that
//! decide when the screen closes; the step, count and file are the open
//! task's; the megabytes are the on-disk size of the model files that have
//! finished. Nothing is timed, eased or estimated, so a step that takes a
//! while holds the bar still for that while, which is what is happening.
//!
//! It replaced a texture mosaic and a feed of every load step, laid out as a
//! box of panels in the middle of the window. That put the most text on screen
//! at the one moment nobody reads it, and pushed the ribbons, which are the
//! launcher's look, behind a wall of rows. One line that changes says what the
//! feed said, and the ribbons filling say how far along it is.

use bevy::prelude::*;

use renzora_ember::font::EmberFonts;
use renzora_ember::interaction::PASS_THROUGH;
use renzora_ember::reactive::tracked::{bind_display, bind_text};
use renzora_ember::reactive::Rx;

use crate::launcher::style::{self, Face};
use crate::loading::{LoadingBytes, LoadingTasks, TextureLoadProgress};
use crate::loading_ui::{task_fraction, whole_percent};
use crate::waves::{WaveInputs, WaveView};

/// The loading screen's ribbons.
#[derive(Component, Default)]
pub(crate) struct LoadingWaves;

/// The dot beside the current step, which pulses while the load runs. It is
/// the one thing on the screen that moves on its own, and it says only that
/// the loader is running, not how far it has got.
#[derive(Component)]
struct StepDot;

pub(crate) fn register(app: &mut App) {
    app.add_systems(Update, (fill_ribbons, pulse_dot).run_if(any_with_component::<LoadingWaves>));
}

/// The whole screen: the ribbons, then the text over them. Fills its parent.
pub(crate) fn build(commands: &mut Commands, fonts: &EmberFonts, project_name: &str) -> Entity {
    let screen = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                right: Val::Px(0.0),
                bottom: Val::Px(0.0),
                ..default()
            },
            PASS_THROUGH,
            Name::new("loading-screen-content"),
        ))
        .id();

    let waves = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                right: Val::Px(0.0),
                bottom: Val::Px(0.0),
                ..default()
            },
            PASS_THROUGH,
            WaveView,
            LoadingWaves,
            Name::new("loading-waves"),
        ))
        .id();

    let head = build_head(commands, fonts, project_name);
    let foot = build_foot(commands, fonts);

    // The amount read so far in the bottom-left corner, and the build in the
    // bottom-right, small, as the launcher's strip has its links.
    let bytes = style::label(commands, fonts, String::new(), Face::Mono, 11.0, style::text_faint());
    commands.entity(bytes).insert(Node {
        position_type: PositionType::Absolute,
        left: Val::Px(48.0),
        bottom: Val::Px(40.0),
        ..default()
    });
    bind_text(commands, bytes, bytes_text);
    let version = style::label(
        commands,
        fonts,
        renzora_platform_api::version::display(),
        Face::Regular,
        12.0,
        style::text_faint(),
    );
    commands.entity(version).insert(Node {
        position_type: PositionType::Absolute,
        right: Val::Px(48.0),
        bottom: Val::Px(40.0),
        ..default()
    });

    commands.entity(screen).add_children(&[waves, head, foot, bytes, version]);
    screen
}

/// "OPENING" over the project's name, centred above the ribbons. The name's
/// last word is bold, as the launcher's headings set theirs.
fn build_head(commands: &mut Commands, fonts: &EmberFonts, project_name: &str) -> Entity {
    let head = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                right: Val::Px(0.0),
                top: Val::Percent(16.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: Val::Px(12.0),
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();
    let caption = style::caption(commands, fonts, &renzora_lang_api::t("splash.opening"));
    let (light, bold) = split_name(project_name);
    let name = commands
        .spawn((
            Text::new(light),
            style::font(fonts, Face::Light, 52.0),
            TextColor(style::text()),
            TextLayout::no_wrap(),
            PASS_THROUGH,
        ))
        .id();
    let span = commands
        .spawn((TextSpan::new(bold), style::font(fonts, Face::Bold, 52.0), TextColor(style::text())))
        .id();
    commands.entity(name).add_child(span);
    commands.entity(head).add_children(&[caption, name]);
    head
}

/// The name split for [`build_head`]: everything up to the last word, then
/// the last word. A one-word name is all bold.
fn split_name(name: &str) -> (String, String) {
    let name = name.trim();
    match name.rfind(' ') {
        Some(i) => (name[..=i].to_string(), name[i + 1..].to_string()),
        None => (String::new(), name.to_string()),
    }
}

/// The percentage, and under it the step the loader is on, centred below the
/// ribbons.
fn build_foot(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let foot = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                right: Val::Px(0.0),
                bottom: Val::Percent(16.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: Val::Px(14.0),
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();

    let pct = commands
        .spawn((
            Text::new("0"),
            style::font(fonts, Face::Light, 40.0),
            TextColor(style::text()),
            TextLayout::no_wrap(),
            PASS_THROUGH,
        ))
        .id();
    let sign = commands
        .spawn((TextSpan::new("%"), style::font(fonts, Face::Light, 18.0), TextColor(style::text_muted())))
        .id();
    commands.entity(pct).add_child(sign);
    bind_text(commands, pct, |w| {
        let fraction = w.get_resource::<LoadingTasks>().map_or(0.0, task_fraction);
        whole_percent(fraction).to_string()
    });

    let step = commands
        .spawn((
            Node { flex_direction: FlexDirection::Row, align_items: AlignItems::Center, column_gap: Val::Px(10.0), ..default() },
            PASS_THROUGH,
        ))
        .id();
    let dot = commands
        .spawn((
            Node {
                width: Val::Px(8.0),
                height: Val::Px(8.0),
                flex_shrink: 0.0,
                border_radius: BorderRadius::all(Val::Px(4.0)),
                ..default()
            },
            BackgroundColor(style::accent()),
            BoxShadow(vec![ShadowStyle {
                color: style::accent().with_alpha(0.8),
                x_offset: Val::Px(0.0),
                y_offset: Val::Px(0.0),
                spread_radius: Val::Px(0.0),
                blur_radius: Val::Px(10.0),
            }]),
            StepDot,
            PASS_THROUGH,
        ))
        .id();
    let label = style::label(commands, fonts, String::new(), Face::Regular, 14.0, style::text_soft());
    commands.entity(label).insert(TextLayout::no_wrap());
    bind_text(commands, label, |w| current_step(w).0);
    let file = style::label(commands, fonts, String::new(), Face::Mono, 12.0, style::text_faint());
    commands.entity(file).insert(TextLayout::no_wrap());
    bind_text(commands, file, |w| current_step(w).1);
    bind_display(commands, file, |w| !current_step(w).1.is_empty());
    commands.entity(step).add_children(&[dot, label, file]);

    commands.entity(foot).add_children(&[pct, step]);
    foot
}

/// "3 of 41", in the current language's word order.
fn n_of(n: u32, total: u32) -> String {
    renzora_lang_api::t("splash.n_of_m").replace("{n}", &n.to_string()).replace("{total}", &total.to_string())
}

/// What the loader is doing now, and the file it is on (empty when it names
/// none): the first unfinished step, else the texture decode, else the plain
/// word for loading.
fn current_step(w: &Rx) -> (String, String) {
    let open = w
        .get_resource::<LoadingTasks>()
        .and_then(|tasks| tasks.tasks().iter().find(|(_, t)| !t.is_done()).map(|(_, t)| t));
    if let Some(task) = open {
        let label = if task.total > 1 {
            format!("{}  {}", task.label, n_of(task.completed, task.total))
        } else {
            task.label.clone()
        };
        return (label, task.detail.clone().unwrap_or_default());
    }
    if let Some(tex) = w.get_resource::<TextureLoadProgress>() {
        if tex.total > 0 && tex.loaded < tex.total {
            let label = format!("{}  {}", renzora_lang_api::t("splash.loading_textures"), n_of(tex.loaded, tex.total));
            return (label, String::new());
        }
    }
    (renzora_lang_api::t("splash.loading"), String::new())
}

/// "41.2 of 129.0 MB" once the size of what is being read is known.
fn bytes_text(w: &Rx) -> String {
    match w.get_resource::<LoadingBytes>() {
        Some(b) if b.total > 0 => {
            const MB: f64 = 1_048_576.0;
            format!(
                "{} MB",
                renzora_lang_api::t("splash.n_of_m")
                    .replace("{n}", &format!("{:.1}", b.loaded as f64 / MB))
                    .replace("{total}", &format!("{:.1}", b.total as f64 / MB))
            )
        }
        _ => String::new(),
    }
}

// ── Keeping it live ──────────────────────────────────────────────────────────

/// Hand the shader the load's real progress as the ribbons' fill. Not eased:
/// an eased fill trails the load and so shows a value it is not at, and the
/// percentage under it would have to choose between agreeing with the
/// ribbons and being true.
fn fill_ribbons(tasks: Res<LoadingTasks>, mut views: Query<&mut WaveInputs, With<LoadingWaves>>) {
    let fraction = task_fraction(&tasks);
    for mut inputs in &mut views {
        // y = the fill, z = 1 to draw it; x (the launcher's picture) stays 0.
        let want = Vec4::new(0.0, fraction, 1.0, 0.0);
        if inputs.hero != want {
            inputs.hero = want;
        }
    }
}

/// Breathe the step's dot while the load runs.
fn pulse_dot(time: Res<Time>, mut dots: Query<&mut BackgroundColor, With<StepDot>>) {
    let pulse = 0.55 + 0.45 * (time.elapsed_secs() * 4.0).sin();
    for mut bg in &mut dots {
        bg.0 = style::accent().with_alpha(pulse);
    }
}

#[cfg(test)]
mod tests {
    use super::split_name;

    #[test]
    fn the_last_word_of_a_name_is_the_bold_one() {
        assert_eq!(split_name("Tiny Room Builder"), ("Tiny Room ".to_string(), "Builder".to_string()));
        assert_eq!(split_name("Arena"), (String::new(), "Arena".to_string()));
        assert_eq!(split_name("  "), (String::new(), String::new()));
    }
}
