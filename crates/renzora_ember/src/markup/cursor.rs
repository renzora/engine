//! Custom cursor as a UI component.
//!
//! Any markup entity named `cursor_follow` (via `name="cursor_follow"`) is
//! tracked by [`cursor_follow_system`] each frame: its `Node.left/top` are
//! driven from the primary window's cursor position. While at least one such
//! entity exists, the OS cursor is hidden so the markup cursor is the only
//! one visible.
//!
//! This makes the cursor authorable like any other UI — drop `<cursor />`
//! (the bundled component template) into any markup and you get one. Use any
//! visuals you like: an `<image src="...">`, a styled `<node>`, a composed
//! component template, etc. — just give the root `name="cursor_follow"`.

use bevy::picking::Pickable;
use bevy::prelude::*;
use bevy::ui::{GlobalZIndex, UiScale};
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};

/// Markup name that gets followed by the cursor system. Any entity with
/// `Name(CURSOR_NAME)` has its `Node.left/top` driven from the cursor pos.
const CURSOR_NAME: &str = "cursor_follow";

fn cursor_follow_system(
    windows: Query<&Window, With<PrimaryWindow>>,
    mut cursor_opts: Query<&mut CursorOptions, With<PrimaryWindow>>,
    ui_scale: Res<UiScale>,
    mut cursors: Query<(Entity, &mut Node, &Name, Option<&GlobalZIndex>)>,
    children: Query<&Children>,
    pickable: Query<&Pickable>,
    // Whether a markup cursor existed last frame, so this system hid the OS
    // cursor and owes it back once the markup cursor goes.
    mut hid_os_cursor: Local<bool>,
    mut commands: Commands,
) {
    let Ok(window) = windows.single() else { return };

    // Count + reposition in one pass. Also makes the whole cursor unpickable
    // (so clicks and hovers reach the buttons underneath: the cursor is always
    // exactly where the pointer is, and a node without a `Pickable` blocks),
    // and sets `GlobalZIndex` (so the cursor always paints on top regardless
    // of hierarchy order, which bevy_ui's sibling ordering can otherwise
    // scramble for absolute children intermixed with relative ones). The
    // subtree, not just the root: an image or label inside the cursor is just
    // as much under the pointer. Both inserts are idempotent.
    //
    // `Val::Px` on a UI node is in *design pixels* — bevy_ui multiplies by
    // `UiScale` at render time. `window.cursor_position()` returns the cursor
    // in already-scaled render pixels, so we have to divide by `UiScale` to
    // bring it back into design space. Otherwise the cursor visual drifts
    // away from where buttons think the mouse is whenever the project sets
    // a custom render-target size (renzora_game_ui drives `UiScale` to make
    // design pixels × scale == render pixels).
    let scale = ui_scale.0.max(f32::EPSILON);
    let mut any_cursor_entity = false;
    if let Some(pos) = window.cursor_position() {
        let design_x = pos.x / scale;
        let design_y = pos.y / scale;
        for (entity, mut node, name, zindex) in &mut cursors {
            if name.as_str() == CURSOR_NAME {
                node.left = Val::Px(design_x);
                node.top = Val::Px(design_y);
                node.position_type = PositionType::Absolute;
                for e in std::iter::once(entity).chain(children.iter_descendants(entity)) {
                    let ignored =
                        pickable.get(e).is_ok_and(|p| !p.is_hoverable && !p.should_block_lower);
                    if !ignored {
                        commands.entity(e).insert(Pickable::IGNORE);
                    }
                }
                if zindex.is_none() {
                    commands.entity(entity).insert(GlobalZIndex(i32::MAX));
                }
                any_cursor_entity = true;
            }
        }
    } else {
        // Cursor outside the window — don't move the entity, but still note
        // whether one exists for the OS-cursor toggle below.
        for (_, _, name, _) in &cursors {
            if name.as_str() == CURSOR_NAME {
                any_cursor_entity = true;
                break;
            }
        }
    }

    // Only the OS cursor this system hid is its to show again. It used to
    // write `visible = !any_cursor_entity` every frame, which with no markup
    // cursor (the whole editor, most of the time) meant re-showing the pointer
    // every frame over anyone who had hidden it. The editor camera hides it for
    // a right-drag and holds it at the press point for a few frames after
    // release; this re-showed it on the release frame, wherever the drag's
    // late pointer motion had carried it, a frame before it was put back.
    let took_cursor = any_cursor_entity;
    let gave_back = !any_cursor_entity && *hid_os_cursor;
    *hid_os_cursor = any_cursor_entity;
    if !took_cursor && !gave_back {
        return;
    }
    if let Ok(mut opts) = cursor_opts.single_mut() {
        let want_visible = !any_cursor_entity;
        if opts.visible != want_visible {
            opts.visible = want_visible;
        }
        // Confine the OS cursor to the window while a HUD cursor is alive so
        // the markup (which is positioned from `window.cursor_position()`)
        // can't drift off the window edge. Don't touch `Locked` — scripts
        // that explicitly call `lock_cursor()` for FPS-style mouse-look
        // should win over this confine.
        match (any_cursor_entity, opts.grab_mode) {
            (true, CursorGrabMode::None) => opts.grab_mode = CursorGrabMode::Confined,
            (false, CursorGrabMode::Confined) => opts.grab_mode = CursorGrabMode::None,
            _ => {}
        }
    }
}

pub fn plugin(app: &mut App) {
    app.add_systems(Update, cursor_follow_system);
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;

    fn world() -> (World, Entity) {
        let mut world = World::new();
        world.init_resource::<UiScale>();
        let window = world.spawn((Window::default(), CursorOptions::default(), PrimaryWindow)).id();
        (world, window)
    }

    fn visible(world: &World, window: Entity) -> bool {
        world.get::<CursorOptions>(window).unwrap().visible
    }

    /// The editor camera hides the pointer for a right-drag. With no markup
    /// cursor anywhere, this system has no claim on it and must leave it hidden.
    #[test]
    fn a_pointer_someone_else_hid_stays_hidden() {
        let (mut world, window) = world();
        world.get_mut::<CursorOptions>(window).unwrap().visible = false;
        world.run_system_once(cursor_follow_system).unwrap();
        assert!(!visible(&world, window));
    }

    /// The pointer this system hid for a markup cursor comes back, once, when
    /// that cursor goes.
    #[test]
    fn the_pointer_comes_back_when_the_markup_cursor_goes() {
        let (mut world, window) = world();
        let follow = world.spawn((Node::default(), Name::new(CURSOR_NAME))).id();
        let mut system = IntoSystem::into_system(cursor_follow_system);
        system.initialize(&mut world);

        system.run((), &mut world).unwrap();
        world.flush();
        assert!(!visible(&world, window), "a markup cursor hides the OS one");

        world.despawn(follow);
        system.run((), &mut world).unwrap();
        assert!(visible(&world, window), "and gives it back when it goes");
    }
}
