//! The viewport's right-click menu: what the Hierarchy's menu does to the
//! selection (rename, duplicate, group, delete), where the selection is.
//!
//! Selecting a few sprites in the view and then going to the Hierarchy to group
//! them was a trip across the screen for something that is about what you are
//! looking at. A right-*click* opens it; a right-*drag* is still the camera (pan
//! in 2D, look around in 3D), so the menu waits for the release and only opens
//! when the pointer barely moved. In 2D a right-click on a sprite that is not
//! selected selects it first, as a click would. It stays out of the way of
//! Paint mode, where a right-click puts the brush down, and of Alt+right-click,
//! which lists everything under the cursor.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use renzora_editor_framework::EditorSelection;
use renzora_ember::font::EmberFonts;
use renzora_ember::widgets::{menu_item, menu_item_styled, menu_sep, screen_menu_flip};
use renzora_project_api::{InputFocusState, PlayModeState};
use renzora_scene_api::HierarchyOrder;
use renzora_viewport_api::{ViewportMode, ViewportSettings, ViewportState, ViewportView};

/// Movement, in window pixels, past which a right hold is a camera drag.
const CLICK_SLOP_PX: f32 = 5.0;

pub(crate) fn register(app: &mut App) {
    app.add_systems(
        Update,
        open_viewport_menu
            .run_if(in_state(renzora_editor_framework::SplashState::Editor))
            // It acts only on the right button going down, being held or
            // coming up, so its `Local` press always sees the release.
            .run_if(|m: Res<ButtonInput<MouseButton>>| {
                m.pressed(MouseButton::Right)
                    || m.just_pressed(MouseButton::Right)
                    || m.just_released(MouseButton::Right)
            }),
    );
}

#[allow(clippy::too_many_arguments)]
fn open_viewport_menu(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    settings: Option<Res<ViewportSettings>>,
    play: Option<Res<PlayModeState>>,
    focus: Option<Res<InputFocusState>>,
    viewport: Option<Res<ViewportState>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut press: Local<Option<Vec2>>,
    mut commands: Commands,
) {
    let cursor = windows.single().ok().and_then(|w| w.cursor_position());
    let alt = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);
    let painting = settings
        .as_ref()
        .is_some_and(|s| matches!(s.viewport_mode, ViewportMode::Paint | ViewportMode::Erase));
    let blocked = alt
        || painting
        || play.is_some_and(|p| p.is_in_play_mode())
        || focus.is_some_and(|f| f.ui_wants_keyboard);

    if mouse.just_pressed(MouseButton::Right) {
        let over = viewport.as_ref().is_some_and(|v| v.hovered);
        *press = if over && !blocked { cursor } else { None };
    }
    if mouse.pressed(MouseButton::Right) {
        // Latch a drag as soon as it leaves the slop, so a drag that comes back
        // near where it started is still a drag.
        if let (Some(p), Some(c)) = (*press, cursor) {
            if p.distance(c) > CLICK_SLOP_PX {
                *press = None;
            }
        }
        return;
    }
    if !mouse.just_released(MouseButton::Right) {
        return;
    }
    let (Some(at), Some(vs), Ok(window)) = (press.take(), viewport, windows.single()) else { return };
    let in_2d = settings.is_some_and(|s| s.viewport_view == ViewportView::Two);
    let rect = Rect::from_corners(vs.screen_position, vs.screen_position + vs.screen_size);
    let win_h = window.height();
    commands.queue(move |world: &mut World| show_menu(world, at, rect, win_h, in_2d));
}

fn show_menu(world: &mut World, at: Vec2, vp_rect: Rect, win_h: f32, in_2d: bool) {
    // In 2D, act on what was clicked: an unselected sprite under the cursor
    // becomes the selection, as a left click would make it.
    if in_2d {
        if let Some(point) = crate::sprite_drop::cursor_to_world_2d(world, at, vp_rect) {
            if let Some(&hit) = crate::list_select_2d::entities_at(world, point).first() {
                let selected = world.get_resource::<EditorSelection>().is_some_and(|s| s.get_all().contains(&hit));
                if !selected {
                    if let Some(selection) = world.get_resource::<EditorSelection>() {
                        selection.set(Some(hit));
                    }
                }
            }
        }
    }
    let selected = world.get_resource::<EditorSelection>().map(|s| s.get_all()).unwrap_or_default();
    if selected.is_empty() {
        return;
    }
    let Some(fonts) = world.get_resource::<EmberFonts>().cloned() else { return };
    let t = renzora_lang_api::t;

    let mut queue = bevy::ecs::world::CommandQueue::default();
    {
        let mut commands = Commands::new(&mut queue, world);
        let menu = screen_menu_flip(&mut commands, at.x, at.y, win_h);
        let mut items = Vec::new();
        if selected.len() == 1 {
            let target = selected[0];
            items.push(menu_item(&mut commands, &fonts, "pencil-simple", &t("hierarchy.context.rename"), move |w| {
                renzora_editor_api::HierarchyRenameRequest::request(w, target);
            }));
        }
        let to_copy = selected.clone();
        items.push(menu_item(&mut commands, &fonts, "copy", &t("hierarchy.context.duplicate"), move |w| {
            renzora_undo::duplicate_entities_with_undo(w, &to_copy);
            ready_to_place(w);
        }));
        let to_group = selected.clone();
        items.push(menu_item(&mut commands, &fonts, "folder-simple", &t("hierarchy.context.group_as_children"), move |w| {
            group_in_place(w, &to_group);
            ready_to_place(w);
        }));
        items.push(menu_sep(&mut commands));
        let to_delete = selected.clone();
        items.push(menu_item_styled(
            &mut commands,
            &fonts,
            "trash",
            &t("hierarchy.context.delete"),
            renzora_ember::theme::close_red(),
            renzora_ember::theme::close_red(),
            move |w| renzora_undo::delete_entities_with_undo_reselect(w, &to_delete),
        ));
        commands.entity(menu).add_children(&items);
    }
    queue.apply(world);
}

/// Leave every mode that owns the left button, so what the action just
/// selected (copies, a new group) can be dragged straight away.
fn ready_to_place(world: &mut World) {
    renzora_viewport_api::return_to_select(world);
    if let Some(mut edit) = world.get_resource_mut::<renzora_physics::ColliderEditMode>() {
        edit.active = false;
    }
}

/// Group `members` under a new entity, as the Hierarchy's Group does, and put
/// the group where the topmost member was. Draw order follows the Hierarchy,
/// so a group that jumped to the top of the scene would pull its members in
/// front of everything; in place, nothing on screen moves.
fn group_in_place(world: &mut World, members: &[Entity]) {
    let parent_of = |w: &World, e: Entity| w.get::<ChildOf>(e).map(|c| c.parent());
    let first = members.first().copied();
    // The members' shared parent, if they have one; otherwise the scene root.
    let shared = first.and_then(|f| parent_of(world, f)).filter(|p| members.iter().all(|&m| parent_of(world, m) == Some(*p)));
    // Where the topmost member sits, among its siblings.
    let slot = match shared {
        Some(p) => world
            .get::<Children>(p)
            .and_then(|c| c.iter().position(|k| members.contains(&k))),
        None => members
            .iter()
            .filter(|&&m| parent_of(world, m).is_none())
            .filter_map(|&m| world.get::<HierarchyOrder>(m).map(|o| o.0))
            .min()
            .map(|o| o as usize),
    };

    let before: Vec<(Entity, Option<Entity>)> = members.iter().map(|&e| (e, parent_of(world, e))).collect();
    renzora_undo::execute(
        world,
        renzora_undo::UndoContext::Scene,
        Box::new(renzora_undo::GroupAsChildrenCmd {
            parent: Entity::PLACEHOLDER,
            group_name: "Group".to_string(),
            members: before,
        }),
    );
    // The command spawned the group as a root: find it as the members' parent.
    let Some(group) = first.and_then(|f| parent_of(world, f)) else { return };
    if world.get::<renzora_scene_api::Node2d>(members[0]).is_some() {
        world.entity_mut(group).insert(renzora_scene_api::Node2d);
    }
    match (shared, slot) {
        (Some(p), Some(i)) => {
            let len = world.get::<Children>(p).map_or(0, |c| c.len());
            world.entity_mut(group).remove_parent_in_place();
            world.entity_mut(p).insert_child(i.min(len), group);
        }
        (None, Some(order)) => {
            // Renumber the roots with the group at the members' old place.
            let mut roots: Vec<(Entity, u32)> = {
                let mut q = world.query_filtered::<(Entity, &HierarchyOrder), Without<ChildOf>>();
                q.iter(world).filter(|(e, _)| *e != group).map(|(e, o)| (e, o.0)).collect()
            };
            roots.sort_by_key(|(_, o)| *o);
            let at = roots.iter().position(|(_, o)| *o as usize >= order).unwrap_or(roots.len());
            roots.insert(at, (group, 0));
            for (i, (e, _)) in roots.into_iter().enumerate() {
                world.entity_mut(e).insert(HierarchyOrder(i as u32));
            }
        }
        _ => {}
    }
    if let Some(selection) = world.get_resource::<EditorSelection>() {
        selection.set(Some(group));
    }
    renzora_editor_api::HierarchyRenameRequest::request(world, group);
}
