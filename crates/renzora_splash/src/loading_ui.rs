//! The loading UI. Two consumers:
//!
//! * **Loading state**: the fullscreen screen between picking a project and
//!   the editor: the splash's ribbons (`waves.rs`) filling with light as the
//!   load runs, under the project's name and the current step
//!   (`loading_screen.rs`).
//! * **Editor overlay**: a dimmed, pointer-blocking letterbox painted over the
//!   editor while a tab's models decode.

use bevy::ecs::world::CommandQueue;
use bevy::prelude::*;

use renzora_ember::font::{ui_font, EmberFonts};
use renzora_ember::interaction::BLOCK;
use renzora_ember::reactive::tracked::{bind_text, bind_with};
use renzora_ember::reactive::Rx;
use renzora_ember::widgets::OverlaySurface;
use renzora_ember::UiInteraction;

use crate::loading::{EditorLoadingOverlayActive, LoadingTasks};
use crate::SplashState;

#[derive(Component)]
pub(crate) struct LoadingScreenRoot;
#[derive(Component)]
pub(crate) struct EditorOverlayRoot;
#[derive(Component)]
struct LoadingFill;
#[derive(Component)]
struct LoadingPercent;
#[derive(Component)]
struct LoadingDetail;

pub(crate) fn register(app: &mut App) {
    app.add_systems(
        Update,
        (
            // Both are exclusive (`&mut World`) and ran every frame regardless of
            // whether their UI existed. They cost roughly the ~14 µs they measure —
            // see `native::register` for why the "exclusive systems cost more than
            // they measure" claim was withdrawn. Each spawns *and* despawns its UI, so the
            // gate is an `or`: the second arm keeps it alive for the teardown pass
            // after its trigger goes away, then both arms go false and it stops
            // permanently. A plain state gate would strand the UI on screen.
            manage_loading_screen.run_if(
                in_state(SplashState::Loading).or_else(any_with_component::<LoadingScreenRoot>),
            ),
            // Keyed on the overlay actually being requested rather than on
            // `SplashState::Editor` — the editor state is true for the whole
            // session, which would defeat the point.
            manage_editor_overlay.run_if(
                editor_overlay_requested.or_else(any_with_component::<EditorOverlayRoot>),
            ),
        ),
    );
}

// ── Colours (mirror loading.rs) ──────────────────────────────────────────────

fn c(r: u8, g: u8, b: u8) -> Color {
    Color::srgb_u8(r, g, b)
}
fn ca(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color::srgba_u8(r, g, b, a)
}

// ── Lifecycle ────────────────────────────────────────────────────────────────

fn manage_loading_screen(world: &mut World) {
    let want = matches!(world.resource::<State<SplashState>>().get(), SplashState::Loading);
    let mut q = world.query_filtered::<Entity, With<LoadingScreenRoot>>();
    let existing: Vec<Entity> = q.iter(world).collect();

    if want && existing.is_empty() {
        if world.get_resource::<EmberFonts>().is_none() {
            return;
        }
        let fonts = world.resource::<EmberFonts>().clone();
        let pname = project_name(&Rx::new(&*world));
        let mut queue = CommandQueue::default();
        {
            let mut commands = Commands::new(&mut queue, world);
            spawn_loading(&mut commands, &fonts, false, &pname);
        }
        queue.apply(world);
    } else if !want && !existing.is_empty() {
        for e in existing {
            world.entity_mut(e).despawn();
        }
    }
}

/// The active project's display name (empty if none is open yet).
fn project_name(world: &Rx) -> String {
    world
        .get_resource::<renzora_project_api::CurrentProject>()
        .map(|p| p.config.name.clone())
        .unwrap_or_default()
}

/// Has something asked for the in-editor loading overlay?
///
/// Used as the *build* arm of `manage_editor_overlay`'s gate. Deliberately not
/// `in_state(SplashState::Editor)` — that is true for the entire editor session,
/// so it would leave the exclusive system running every frame, which is the cost
/// being removed.
fn editor_overlay_requested(active: Option<Res<EditorLoadingOverlayActive>>) -> bool {
    active.is_some_and(|a| a.0)
}

fn manage_editor_overlay(world: &mut World) {
    let in_editor = matches!(world.resource::<State<SplashState>>().get(), SplashState::Editor);
    let active = world.get_resource::<EditorLoadingOverlayActive>().is_some_and(|a| a.0);
    let want = in_editor && active;

    let mut q = world.query_filtered::<Entity, With<EditorOverlayRoot>>();
    let existing: Vec<Entity> = q.iter(world).collect();

    if want && existing.is_empty() {
        if world.get_resource::<EmberFonts>().is_none() {
            return;
        }
        let fonts = world.resource::<EmberFonts>().clone();
        let mut queue = CommandQueue::default();
        {
            let mut commands = Commands::new(&mut queue, world);
            spawn_loading(&mut commands, &fonts, true, "");
        }
        queue.apply(world);
    } else if !want && !existing.is_empty() {
        for e in existing {
            world.entity_mut(e).despawn();
        }
    }
}

fn spawn_loading(
    commands: &mut Commands,
    fonts: &EmberFonts,
    modal: bool,
    project_name: &str,
) {
    let mut backdrop = commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            right: Val::Px(0.0),
            bottom: Val::Px(0.0),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            ..default()
        },
        // The standalone screen's colour is the wave sky's base, shown for the
        // frame before the backdrop's material attaches.
        BackgroundColor(if modal { ca(8, 10, 16, 180) } else { c(18, 8, 48) }),
        GlobalZIndex(if modal { 9600 } else { 480 }),
        Name::new(if modal { "editor-loading-overlay" } else { "loading-screen" }),
        // Editor chrome: a named root is otherwise saved as scene content.
        renzora_scene_api::HideInHierarchy,
    ));
    if modal {
        backdrop.insert((
            BLOCK,
            UiInteraction::default(),
            renzora_ember::UiCursor::default(),
            OverlaySurface,
            EditorOverlayRoot,
        ));
    } else {
        backdrop.insert(LoadingScreenRoot);
    }
    let backdrop = backdrop.id();

    // Modal editor overlay stays the plain letterbox; the standalone loading screen
    // is the splash's own ribbons filling with light as the load runs, so
    // picking a project does not change the theme under you.
    if modal {
        let panel = build_letterbox(commands, fonts);
        commands.entity(backdrop).add_child(panel);
    } else {
        let screen = crate::loading_screen::build(commands, fonts, project_name);
        commands.entity(backdrop).add_child(screen);
    }
}

/// Track + animated fill + percent label (the smooth bar used by the modal).
fn build_progress_row(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let row = commands
        .spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: Val::Px(10.0),
            ..default()
        })
        .id();
    let track = commands
        .spawn((
            Node {
                flex_grow: 1.0,
                height: Val::Px(12.0),
                overflow: Overflow::clip(),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(4.0)),
                ..default()
            },
            BackgroundColor(ca(6, 6, 12, 220)),
            BorderColor::all(c(48, 50, 72)),
        ))
        .id();
    let fill = commands
        .spawn((
            Node { width: Val::Percent(0.0), height: Val::Percent(100.0), ..default() },
            BackgroundColor(c(90, 180, 255)),
            LoadingFill,
        ))
        .id();
    bind_with(commands, fill, loading_fraction, |world, target, v: &OrderedF32| {
        if let Some(mut n) = world.get_mut::<Node>(target) {
            n.width = Val::Percent((v.0 * 100.0).clamp(0.0, 100.0));
        }
    });
    bind_with(commands, fill, loading_fill_color, |world, target, v: &[u8; 3]| {
        if let Some(mut bg) = world.get_mut::<BackgroundColor>(target) {
            bg.0 = c(v[0], v[1], v[2]);
        }
    });
    commands.entity(track).add_child(fill);

    let percent = commands
        .spawn((
            Node { min_width: Val::Px(44.0), ..default() },
            Text::new("0%".to_string()),
            ui_font(&fonts.mono, 13.0),
            TextColor(c(220, 225, 240)),
            LoadingPercent,
        ))
        .id();
    bind_text(commands, percent, loading_percent_text);
    commands.entity(row).add_children(&[track, percent]);
    row
}

/// The plain centered letterbox (used for the modal editor overlay).
fn build_letterbox(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let letterbox = commands
        .spawn((
            Node {
                width: Val::Px(600.0),
                max_width: Val::Percent(94.0),
                height: Val::Px(180.0),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::Center,
                padding: UiRect::all(Val::Px(18.0)),
                row_gap: Val::Px(14.0),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(6.0)),
                ..default()
            },
            BackgroundColor(ca(20, 22, 32, 215)),
            BorderColor::all(c(48, 50, 72)),
        ))
        .id();
    let title = commands
        .spawn((
            Text::new(renzora_lang_api::t("splash.loading")),
            ui_font(&fonts.ui, 18.0),
            TextColor(c(240, 240, 248)),
        ))
        .id();
    let detail = commands
        .spawn((Text::new(String::new()), ui_font(&fonts.ui, 12.0), TextColor(c(170, 175, 190)), LoadingDetail))
        .id();
    bind_text(commands, detail, loading_detail_text);
    let row = build_progress_row(commands, fonts);
    commands.entity(letterbox).add_children(&[title, detail, row]);
    letterbox
}

// ── Metrics read from LoadingTasks ───────────────────────────────────────────

/// `f32` doesn't implement `Eq`, so wrap it for `bind_with`'s `PartialEq` diff.
#[derive(PartialEq)]
pub(crate) struct OrderedF32(pub(crate) f32);

/// How much of the load is done: the units of work every loading task has
/// finished over the units they registered. Nothing else goes into it, no
/// clock and no smoothing, so the bar is exactly as far along as the loader
/// says it is.
///
/// These tasks are also what close the loading screen (`auto_advance_to_editor`
/// waits for all of them), so 1.0 here and the editor opening are the same
/// moment. Textures are left out for the same reason: the editor opens without
/// waiting for them, and counting them would make a bar that never reaches the
/// end. Before any task is registered nothing is known to be done, so it is 0.
///
/// It used to blend in a timer that crept toward 90% whatever the loader was
/// doing, eased on top, which put a number on screen that no load had reached.
pub(crate) fn task_fraction(tasks: &LoadingTasks) -> f32 {
    let (done, total): (u64, u64) = tasks
        .tasks()
        .iter()
        .fold((0, 0), |(d, t), (_, task)| (d + task.completed.min(task.total) as u64, t + task.total as u64));
    if total == 0 {
        0.0
    } else {
        (done as f64 / total as f64).clamp(0.0, 1.0) as f32
    }
}

/// The whole percent `fraction` has reached. Rounded down, so 100 means every
/// unit is done and not 99.5 of them.
pub(crate) fn whole_percent(fraction: f32) -> u32 {
    (fraction.clamp(0.0, 1.0) * 100.0).floor() as u32
}

fn rx_fraction(world: &Rx) -> f32 {
    world.get_resource::<LoadingTasks>().map_or(0.0, task_fraction)
}

fn loading_fraction(world: &Rx) -> OrderedF32 {
    OrderedF32(rx_fraction(world))
}

fn loading_percent_text(world: &Rx) -> String {
    format!("{}%", whole_percent(rx_fraction(world)))
}

fn loading_detail_text(world: &Rx) -> String {
    let Some(tasks) = world.get_resource::<LoadingTasks>() else {
        return String::new();
    };
    tasks
        .tasks()
        .iter()
        .find(|(_, t)| !t.is_done())
        .map(|(_, t)| match &t.detail {
            Some(d) => format!("{} · {}", t.label, d),
            None => t.label.clone(),
        })
        .unwrap_or_default()
}

fn loading_fill_color(world: &Rx) -> [u8; 3] {
    let t = world.get_resource::<Time>().map(|t| t.elapsed_secs()).unwrap_or(0.0);
    let pulse = 0.5 + 0.5 * (t * 3.2).sin();
    [(90.0 + 40.0 * pulse) as u8, (180.0 - 30.0 * pulse) as u8, 255]
}

#[cfg(test)]
mod tests {
    use super::{task_fraction, whole_percent};
    use crate::loading::LoadingTasks;

    #[test]
    fn nothing_registered_is_nothing_done() {
        assert_eq!(task_fraction(&LoadingTasks::default()), 0.0);
    }

    #[test]
    fn the_fraction_is_units_done_over_units_registered() {
        let mut tasks = LoadingTasks::default();
        let a = tasks.register("Loading assets", 4);
        let _b = tasks.register("Processing models", 4);
        tasks.advance(a, 3);
        assert_eq!(task_fraction(&tasks), 3.0 / 8.0);
        assert_eq!(whole_percent(task_fraction(&tasks)), 37);
    }

    #[test]
    fn a_hundred_only_when_everything_is_done() {
        assert_eq!(whole_percent(0.999), 99);
        assert_eq!(whole_percent(1.0), 100);
    }
}
