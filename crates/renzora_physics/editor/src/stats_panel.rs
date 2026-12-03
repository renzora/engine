//! The Physics Stats panel: what the simulation is doing, for whichever
//! physics engine runs each world.
//!
//! It reads only the contract's `PhysicsStats`, never a backend, so it shows
//! avian, Renzora Physics or a plugin's engine the same way. The engine fills
//! the counts; each backend adds its step time and any lines of its own,
//! which appear under the world they belong to.
//!
//! Text is rewritten four times a second and only while the panel is on
//! screen, and a row's text is only touched when it reads differently, so an
//! idle panel marks nothing changed. Step time is smoothed over about a
//! second: a single frame's figure jumps with the fixed clock (two steps one
//! frame, none the next) and cannot be read.

use bevy::prelude::*;
use renzora_ember::font::{ui_font, EmberFonts};
use renzora_ember::inspector::inspector_row;
use renzora_ember::panel::RegisterPanelContent;
use renzora_ember::theme::{rgb, text_primary};
use renzora_physics_api::physics::{PhysicsDim, PhysicsStats, PhysicsStatsWanted, WorldStats};
use renzora_shell_api::RenzoraShellExt;

pub const PANEL_ID: &str = "physics_stats";

/// How often the numbers are rewritten, in seconds.
const REFRESH: f32 = 0.25;
/// Weight of the newest frame in the smoothed step time: about a second at
/// 60 fps.
const SMOOTHING: f32 = 0.05;
/// A frame at 60 fps, the budget the step time is shown against.
const FRAME_MS: f32 = 1000.0 / 60.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Header,
    Bodies,
    Asleep,
    Colliders,
    Joints,
    Contacts,
    Step,
}

#[derive(Component)]
struct StatText(PhysicsDim, Field);

/// The column the backend's own lines go in, rebuilt only when their labels
/// change.
#[derive(Component)]
struct ExtraRows(PhysicsDim);

#[derive(Component)]
struct ExtraValue(PhysicsDim, usize);

/// Smoothed step time per world, and what each world's extra rows were built
/// for.
#[derive(Default)]
struct PanelState {
    since: f32,
    smoothed: [Option<f32>; 2],
    extra_labels: [Vec<String>; 2],
}

pub fn register(app: &mut App) {
    app.register_shell_panel(PANEL_ID, "Physics Stats", "atom", "Debug");
    app.register_panel_content(PANEL_ID, true, build_content);
    app.add_systems(Update, refresh.run_if(renzora_ember::dock::panel_active(PANEL_ID)));
    app.add_systems(Update, renzora_ember::dock::panel_active(PANEL_ID).pipe(ask_for_counts));
}

/// Ask the engine for the counts while the panel is on screen, and stop
/// asking when it is not: counting walks every body each frame, which is
/// wasted with nobody looking. Only a change is acted on, so this costs
/// nothing on the frames in between.
fn ask_for_counts(In(shown): In<bool>, mut asked: Local<bool>, mut commands: Commands) {
    if shown == *asked {
        return;
    }
    *asked = shown;
    if shown {
        commands.insert_resource(PhysicsStatsWanted);
    } else {
        commands.remove_resource::<PhysicsStatsWanted>();
    }
}

fn build_content(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let root = commands
        .spawn(Node {
            flex_direction: FlexDirection::Column,
            padding: UiRect::all(Val::Px(10.0)),
            row_gap: Val::Px(2.0),
            ..default()
        })
        .id();
    for dim in [PhysicsDim::D3, PhysicsDim::D2] {
        let header = commands
            .spawn((
                Text::new(""),
                ui_font(&fonts.ui, 13.0),
                TextColor(rgb(text_primary())),
                Node { margin: UiRect::vertical(Val::Px(6.0)), ..default() },
                StatText(dim, Field::Header),
            ))
            .id();
        commands.entity(root).add_child(header);
        for (label, field) in [
            ("Bodies", Field::Bodies),
            ("Asleep", Field::Asleep),
            ("Colliders", Field::Colliders),
            ("Joints", Field::Joints),
            ("Touching pairs", Field::Contacts),
            ("Step time", Field::Step),
        ] {
            let value = value_text(commands, fonts, StatText(dim, field));
            let row = inspector_row(commands, &fonts.ui, label, value);
            commands.entity(root).add_child(row);
        }
        let extra = commands
            .spawn((Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(2.0), ..default() }, ExtraRows(dim)))
            .id();
        commands.entity(root).add_child(extra);
    }
    root
}

fn value_text(commands: &mut Commands, fonts: &EmberFonts, marker: impl Bundle) -> Entity {
    commands
        .spawn((Text::new("-"), ui_font(&fonts.ui, 11.0), TextColor(rgb(text_primary())), marker))
        .id()
}

fn slot(dim: PhysicsDim) -> usize {
    match dim {
        PhysicsDim::D3 => 0,
        PhysicsDim::D2 => 1,
    }
}

fn describe(dim: PhysicsDim, field: Field, w: &WorldStats, smoothed: Option<f32>) -> String {
    match field {
        Field::Header => {
            let world = if dim == PhysicsDim::D3 { "3D world" } else { "2D world" };
            let engine = if w.backend.is_empty() { "no engine" } else { w.backend.as_str() };
            format!("{world}: {engine}")
        }
        Field::Bodies => format!("{} dynamic, {} kinematic, {} static", w.dynamic, w.kinematic, w.fixed),
        Field::Asleep => {
            if w.dynamic == 0 {
                "-".into()
            } else {
                format!("{} of {} ({:.0}%)", w.asleep, w.dynamic, 100.0 * w.asleep as f32 / w.dynamic as f32)
            }
        }
        Field::Colliders => w.colliders.to_string(),
        Field::Joints => w.joints.to_string(),
        Field::Contacts => w.contacts.to_string(),
        Field::Step => match smoothed {
            Some(ms) => format!("{ms:.2} ms ({:.0}% of a 60 fps frame), {} step(s) last frame", 100.0 * ms / FRAME_MS, w.steps),
            None => "not reported by this engine".into(),
        },
    }
}

#[allow(clippy::too_many_arguments)]
fn refresh(
    mut commands: Commands,
    time: Res<Time>,
    stats: Option<Res<PhysicsStats>>,
    fonts: Option<Res<EmberFonts>>,
    mut state: Local<PanelState>,
    mut texts: Query<(&StatText, &mut Text), Without<ExtraValue>>,
    mut extra_values: Query<(&ExtraValue, &mut Text), Without<StatText>>,
    extra_rows: Query<(Entity, &ExtraRows, Option<&Children>)>,
) {
    let Some(stats) = stats else { return };
    // Smoothed every frame, shown every REFRESH.
    for dim in [PhysicsDim::D3, PhysicsDim::D2] {
        let i = slot(dim);
        state.smoothed[i] = match (stats.world(dim).step_ms, state.smoothed[i]) {
            (Some(ms), Some(prev)) => Some(prev + SMOOTHING * (ms - prev)),
            (Some(ms), None) => Some(ms),
            (None, _) => None,
        };
    }
    state.since += time.delta_secs();
    if state.since < REFRESH {
        return;
    }
    state.since = 0.0;

    for (StatText(dim, field), mut text) in &mut texts {
        let next = describe(*dim, *field, stats.world(*dim), state.smoothed[slot(*dim)]);
        if text.0 != next {
            text.0 = next;
        }
    }

    let Some(fonts) = fonts else { return };
    for (container, ExtraRows(dim), children) in &extra_rows {
        let i = slot(*dim);
        let extra = &stats.world(*dim).extra;
        let labels: Vec<String> = extra.iter().map(|(l, _)| l.clone()).collect();
        // Rebuilt only when the backend's set of lines changes (a different
        // engine took over), never to update a value.
        if labels != state.extra_labels[i] || children.is_none_or(|c| c.len() != labels.len()) {
            if let Some(children) = children {
                for child in children.iter() {
                    commands.entity(child).despawn();
                }
            }
            for (n, label) in labels.iter().enumerate() {
                let value = value_text(&mut commands, &fonts, ExtraValue(*dim, n));
                let row = inspector_row(&mut commands, &fonts.ui, label, value);
                commands.entity(container).add_child(row);
            }
            state.extra_labels[i] = labels;
        }
    }
    for (ExtraValue(dim, n), mut text) in &mut extra_values {
        if let Some((_, value)) = stats.world(*dim).extra.get(*n) {
            if text.0 != *value {
                text.0 = value.clone();
            }
        }
    }
}
