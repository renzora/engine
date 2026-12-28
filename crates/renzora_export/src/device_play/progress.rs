//! The dialog over the editor while a game is on its way to a phone: each step
//! of the build, what the current one is doing, and how long it has taken.
//!
//! A first build takes minutes, and a line in the status bar is easy to miss for
//! something just asked for. Closing the dialog only hides it: the build carries
//! on and the status bar takes over, so nobody has to sit and watch.

use std::time::Instant;

use bevy::prelude::*;
use renzora_lang_api::{t, t_args};
use renzora_project_api::PlayDevices;
use renzora_ui::font::{icon_text, ui_font, EmberFonts};
use renzora_ui::reactive::tracked::{bind_text, bind_text_color, bind_with};
use renzora_ui::reactive::Rx;
use renzora_ui::style::{Role, Styled};
use renzora_ui::theme::{accent, rgb, text_muted, text_primary};
use renzora_ui::widgets::{button, overlay_sized, progress_indeterminate};
use renzora_ui::UiInteraction;

use super::{DevicePlay, Step};

const WIDTH: f32 = 440.0;
const PADDING: f32 = 18.0;

/// The steps listed, in the order they run. [`Step::Playing`] is not one: the
/// dialog is gone by then.
const STEPS: [(Step, &str); 5] = [
    (Step::Check, "play.device.check"),
    (Step::Build, "play.device.build"),
    (Step::Pack, "play.device.pack"),
    (Step::Install, "play.device.install"),
    (Step::Start, "play.device.start"),
];

#[derive(Component)]
pub(super) struct HideButton;
#[derive(Component)]
pub(super) struct CancelButton;

/// Show the dialog for a run on `device`. `None` before the editor's fonts are
/// loaded, when the status bar is all there is.
pub(super) fn open(world: &mut World, device: &str) -> Option<Entity> {
    let fonts = world.get_resource::<EmberFonts>()?.clone();
    let title = t_args("play.on_device", &[("name", device)]);
    let mut commands = world.commands();
    let root = build(&mut commands, &fonts, &title);
    world.flush();
    Some(root)
}

fn build(commands: &mut Commands, fonts: &EmberFonts, title: &str) -> Entity {
    let (root, content) = overlay_sized(commands, fonts, title, WIDTH, 316.0, true);
    commands.entity(content).insert(Node {
        width: Val::Percent(100.0),
        flex_grow: 1.0,
        min_height: Val::Px(0.0),
        flex_direction: FlexDirection::Column,
        row_gap: Val::Px(10.0),
        padding: UiRect::all(Val::Px(PADDING)),
        ..default()
    });

    let mut rows: Vec<Entity> = STEPS.iter().map(|(step, label)| step_row(commands, fonts, *step, label)).collect();

    let bar = progress_indeterminate(commands, WIDTH - 2.0 * PADDING - 2.0, 6.0);
    commands.entity(bar).entry::<Node>().and_modify(|mut node| node.margin = UiRect::top(Val::Px(6.0)));

    let detail = commands
        .spawn((
            Text::new(""),
            ui_font(&fonts.ui, 12.0),
            TextColor(rgb(text_muted())),
            // A long crate name must not wrap the row under it out of place.
            TextLayout::no_wrap(),
            Node { flex_grow: 1.0, min_width: Val::Px(0.0), overflow: Overflow::clip(), ..default() },
        ))
        .id();
    bind_text(commands, detail, |w| running(w).map(|r| r.status.clone()).unwrap_or_default());
    let time = commands
        .spawn((
            Text::new(""),
            ui_font(&fonts.ui, 12.0),
            TextColor(rgb(text_muted())),
            Node { flex_shrink: 0.0, ..default() },
        ))
        .id();
    bind_text(commands, time, |w| {
        // Read for its own sake: the clock below is not something a binding can
        // follow, and this one moves every frame.
        let _ = w.get_resource::<Time>();
        running(w).map(|r| elapsed(r.started)).unwrap_or_default()
    });
    let line = commands
        .spawn(Node { width: Val::Percent(100.0), column_gap: Val::Px(12.0), ..default() })
        .id();
    commands.entity(line).add_children(&[detail, time]);

    let hide = button(commands, &fonts.ui, &t("play.device.hide"));
    commands.entity(hide).insert(HideButton);
    let cancel = button(commands, &fonts.ui, &t("common.cancel"));
    commands.entity(cancel).insert((CancelButton, Styled::new(Role::Button)));
    let buttons = commands
        .spawn(Node {
            width: Val::Percent(100.0),
            justify_content: JustifyContent::FlexEnd,
            column_gap: Val::Px(8.0),
            // To the bottom of the card, whatever the steps leave.
            margin: UiRect::top(Val::Auto),
            ..default()
        })
        .id();
    commands.entity(buttons).add_children(&[cancel, hide]);

    rows.extend([bar, line, buttons]);
    commands.entity(content).add_children(&rows);
    root
}

/// One step: a tick when done, an arrow while it runs, a ring while it waits.
fn step_row(commands: &mut Commands, fonts: &EmberFonts, step: Step, label: &str) -> Entity {
    let row = commands
        .spawn(Node { align_items: AlignItems::Center, column_gap: Val::Px(10.0), ..default() })
        .id();
    let icon = icon_text(commands, &fonts.phosphor, "circle", text_muted(), 16.0);
    bind_with(
        commands,
        icon,
        move |w| state(w, step),
        |world, entity, state| {
            let (name, color) = match state {
                State::Done => ("check-circle", (110, 200, 120)),
                State::Now => ("arrow-circle-right", accent()),
                State::Waiting => ("circle", text_muted()),
            };
            if let (Some(glyph), Some(mut text)) =
                (renzora_ui::phosphor_map::icon_glyph(name), world.get_mut::<Text>(entity))
            {
                text.0 = glyph.to_string();
            }
            if let Some(mut text) = world.get_mut::<TextColor>(entity) {
                text.0 = rgb(color);
            }
        },
    );
    let text = commands
        .spawn((Text::new(t(label)), ui_font(&fonts.ui, 13.0), TextColor(rgb(text_muted()))))
        .id();
    bind_text_color(commands, text, move |w| {
        rgb(if state(w, step) == State::Waiting { text_muted() } else { text_primary() })
    });
    commands.entity(row).add_children(&[icon, text]);
    row
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    Waiting,
    Now,
    Done,
}

fn state(w: &Rx, step: Step) -> State {
    running(w).map_or(State::Waiting, |r| state_of(step, r.step))
}

fn state_of(step: Step, now: Step) -> State {
    match step.cmp(&now) {
        std::cmp::Ordering::Less => State::Done,
        std::cmp::Ordering::Equal => State::Now,
        std::cmp::Ordering::Greater => State::Waiting,
    }
}

fn running<'w>(w: &Rx<'w>) -> Option<&'w super::Running> {
    w.get_resource::<DevicePlay>().and_then(|s| s.running.as_ref())
}

fn elapsed(since: Instant) -> String {
    clock(since.elapsed().as_secs())
}

/// 75 seconds is `1:15`.
fn clock(seconds: u64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// The dialog's two buttons. The X, Escape and a click outside hide it as well;
/// every overlay answers those by itself.
pub(super) fn buttons(
    pressed: Query<(&UiInteraction, Has<CancelButton>), (Changed<UiInteraction>, Or<(With<HideButton>, With<CancelButton>)>)>,
    state: Res<DevicePlay>,
    devices: Option<ResMut<PlayDevices>>,
    mut commands: Commands,
) {
    let mut devices = devices;
    for (interaction, cancel) in &pressed {
        if *interaction != UiInteraction::Pressed {
            continue;
        }
        if cancel {
            if let Some(devices) = devices.as_mut() {
                devices.request_stop = true;
            }
        }
        if let Some(mut dialog) = state.dialog.and_then(|e| commands.get_entity(e).ok()) {
            dialog.try_despawn();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_before_the_current_one_are_ticked() {
        let states = STEPS.map(|(step, _)| state_of(step, Step::Pack));
        assert_eq!(states, [State::Done, State::Done, State::Now, State::Waiting, State::Waiting]);
    }

    #[test]
    fn minutes_and_seconds() {
        assert_eq!(clock(9), "0:09");
        assert_eq!(clock(75), "1:15");
    }
}
