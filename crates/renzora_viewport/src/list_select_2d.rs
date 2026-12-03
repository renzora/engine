//! List-select in the 2D view: Alt+right-click lists everything under the
//! cursor, topmost first, and picking a row selects it.
//!
//! A click only ever reaches the sprite drawn on top, so a prop standing on a
//! floor tile, a light inside a brazier or one of two stacked sprites can be
//! impossible to click. The list reaches all of them. Locked entities and
//! everything inside them are left out, as they are for a click.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use renzora_editor_framework::EditorSelection;
use renzora_ember::font::EmberFonts;
use renzora_ember::widgets::{menu_item, screen_menu_flip};
use renzora_project_api::{InputFocusState, PlayModeState};
use renzora_scene_api::{EditorLocked, HideInHierarchy, Node2d};
use renzora_viewport_api::{ViewportSettings, ViewportState, ViewportView};

/// Half-size, in world units, of the box a spriteless 2D node (a light, an
/// empty group) is hit by. Matches the marker the 2D picker uses.
const NODE_HALF: f32 = 6.0;

/// Most rows the list shows; past this it is noise, not a choice.
const MAX_ROWS: usize = 24;

pub(crate) fn register(app: &mut App) {
    app.add_systems(
        Update,
        open_list_select_2d
            .run_if(in_state(renzora_editor_framework::SplashState::Editor))
            // Its first check: an Alt+right press.
            .run_if(bevy::input::common_conditions::input_just_pressed(MouseButton::Right)),
    );
}

#[allow(clippy::too_many_arguments)]
fn open_list_select_2d(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    settings: Option<Res<ViewportSettings>>,
    play: Option<Res<PlayModeState>>,
    focus: Option<Res<InputFocusState>>,
    viewport: Option<Res<ViewportState>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut commands: Commands,
) {
    let alt = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);
    if !alt
        || !mouse.just_pressed(MouseButton::Right)
        || settings.is_none_or(|s| s.viewport_view != ViewportView::Two)
        || play.is_some_and(|p| p.is_in_play_mode())
        || focus.is_some_and(|f| f.ui_wants_keyboard)
    {
        return;
    }
    let Some(vs) = viewport.filter(|v| v.hovered) else { return };
    let Ok(window) = windows.single() else { return };
    let Some(cursor) = window.cursor_position() else { return };
    let win_h = window.height();
    let rect = Rect::from_corners(vs.screen_position, vs.screen_position + vs.screen_size);
    commands.queue(move |world: &mut World| show_list(world, cursor, rect, win_h));
}

/// Everything at `cursor`, topmost first, as a menu.
fn show_list(world: &mut World, cursor: Vec2, vp_rect: Rect, win_h: f32) {
    let Some(point) = crate::sprite_drop::cursor_to_world_2d(world, cursor, vp_rect) else { return };
    let hits = entities_at(world, point);
    if hits.is_empty() {
        return;
    }
    let Some(fonts) = world.get_resource::<EmberFonts>().cloned() else { return };
    let rows: Vec<(Entity, String, bool)> = hits
        .into_iter()
        .take(MAX_ROWS)
        .map(|e| {
            let name = world.get::<Name>(e).map_or_else(|| format!("{e}"), |n| n.as_str().to_string());
            (e, name, world.get::<Sprite>(e).is_some())
        })
        .collect();

    let mut queue = bevy::ecs::world::CommandQueue::default();
    {
        let mut commands = Commands::new(&mut queue, world);
        let menu = screen_menu_flip(&mut commands, cursor.x, cursor.y, win_h);
        let items: Vec<Entity> = rows
            .into_iter()
            .map(|(entity, name, is_sprite)| {
                let icon = if is_sprite { "image-square" } else { "shapes" };
                menu_item(&mut commands, &fonts, icon, &name, move |w: &mut World| {
                    if let Some(selection) = w.get_resource::<EditorSelection>() {
                        selection.set(Some(entity));
                    }
                })
            })
            .collect();
        commands.entity(menu).add_children(&items);
    }
    queue.apply(world);
}

/// The named, unlocked 2D entities under `point`, frontmost first: by the
/// hierarchy draw order (`DrawOrder2d`) the renderer uses, Z for anything
/// without one.
pub(crate) fn entities_at(world: &mut World, point: Vec2) -> Vec<Entity> {
    let front = |world: &World, e: Entity, z: f32| {
        world.get::<renzora_scene_api::DrawOrder2d>(e).map_or(z, |d| d.0)
    };
    let is_locked = |world: &World, entity: Entity| {
        std::iter::successors(Some(entity), |&e| world.get::<ChildOf>(e).map(|c| c.parent()))
            .any(|e| world.get::<EditorLocked>(e).is_some())
    };
    let mut found: Vec<(Entity, f32)> = Vec::new();
    {
        let mut sprites = world.query_filtered::<(Entity, &Sprite, &GlobalTransform), (With<Name>, Without<HideInHierarchy>)>();
        let images = world.resource::<Assets<Image>>();
        for (e, sprite, gt) in sprites.iter(world) {
            if renzora_viewport_api::sprite_pick::sprite_hit(sprite, gt, images, point) {
                found.push((e, gt.translation().z));
            }
        }
    }
    for (e, z) in found.iter_mut() {
        *z = front(world, *e, *z);
    }
    let mut nodes = world.query_filtered::<(Entity, &GlobalTransform), (
        With<Node2d>,
        With<Name>,
        Without<Sprite>,
        Without<HideInHierarchy>,
    )>();
    for (e, gt) in nodes.iter(world) {
        let d = (point - gt.translation().truncate()).abs();
        if d.x <= NODE_HALF && d.y <= NODE_HALF {
            found.push((e, gt.translation().z));
        }
    }
    found.retain(|(e, _)| !is_locked(world, *e));
    found.sort_by(|a, b| b.1.total_cmp(&a.1));
    found.into_iter().map(|(e, _)| e).collect()
}
