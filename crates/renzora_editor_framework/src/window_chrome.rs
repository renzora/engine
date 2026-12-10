//! Custom window chrome for the borderless editor window: carries out the
//! [`WindowAction`]s the title bar's buttons and the window's edges queue, and
//! keeps the maximize-state mirror. The requests themselves are data in
//! `renzora_shell_api::window_chrome`, so anything can ask without this plugin.

use bevy::app::AppExit;
use bevy::prelude::*;
use bevy::window::{Monitor, PrimaryWindow, Window};
use renzora_shell_api::window_chrome::{WindowAction, WindowActionQueue, WindowActionSet};

/// Register the chrome plugin: call this once on your editor App.
pub struct WindowChromePlugin;

impl Plugin for WindowChromePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WindowActionQueue>()
            .init_resource::<MaximizedStateSeeded>()
            // A one-shot: once seeded it never has work again.
            .add_systems(
                Update,
                init_maximized_state.run_if(|seeded: Res<MaximizedStateSeeded>| !seeded.0),
            )
            .add_systems(Last, apply_window_actions.in_set(WindowActionSet));
    }
}

fn apply_window_actions(
    mut queue: ResMut<WindowActionQueue>,
    mut windows: Query<&mut Window, With<PrimaryWindow>>,
    mut mouse: ResMut<ButtonInput<MouseButton>>,
    mut exit: MessageWriter<AppExit>,
) {
    if queue.is_empty() {
        return;
    }
    let actions = queue.take();
    let Ok(mut window) = windows.single_mut() else {
        return;
    };
    // Set when this frame handed a drag or resize to the window manager. See the
    // note after the loop for why that has to be followed by forgetting the
    // button.
    let mut handed_to_wm = false;
    for action in actions {
        match action {
            WindowAction::None => {}
            WindowAction::Minimize => window.set_minimized(true),
            WindowAction::ToggleMaximize => {
                // winit's maximize targets the monitor work area (taskbar stays
                // visible) and follows the window's current monitor.
                queue.maximized = !queue.maximized;
                window.set_maximized(queue.maximized);
            }
            WindowAction::Close => {
                exit.write(AppExit::Success);
            }
            WindowAction::StartDrag => {
                // Standard OS behaviour: dragging the title bar of a maximized
                // window restores it first (winit does this under the cursor, on
                // the same monitor), then starts the OS drag.
                if queue.maximized {
                    queue.maximized = false;
                    window.set_maximized(false);
                }
                window.start_drag_move();
                handed_to_wm = true;
            }
            WindowAction::StartResize(dir) => {
                window.start_drag_resize(dir);
                handed_to_wm = true;
            }
        }
    }

    // The window manager now owns the button, and it will never give it back.
    //
    // `start_drag_move` / `start_drag_resize` hand the press to the WM's own
    // move/resize loop (on X11, `_NET_WM_MOVERESIZE`). The app keeps running and
    // keeps drawing, but it does not see the mouse-up that ends the drag, so
    // `ButtonInput<MouseButton>` stays "left is held", the handle stays pressed,
    // and the next press on it never registers, so no drag/resize starter
    // fires again. The symptom is exact: you can drag the window once, and the
    // second drag does nothing until you click somewhere first (that click is
    // what finally produces a release Bevy can see).
    //
    // So forget the button here. `reset` rather than `release`, because a
    // synthetic `just_released` would read as a completed click to every button
    // under the cursor, including the one the press started on.
    if handed_to_wm {
        mouse.reset(MouseButton::Left);
    }
}

/// Set once [`init_maximized_state`] has seeded the mirror, which also takes it
/// off the schedule.
#[derive(Resource, Default)]
struct MaximizedStateSeeded(bool);

/// Seed the maximized mirror once at startup: if the window already fills a
/// monitor, treat it as maximized (so the control's icon and first click are
/// correct). Bevy doesn't expose winit's maximized getter, so we infer it.
fn init_maximized_state(
    mut done: ResMut<MaximizedStateSeeded>,
    mut queue: ResMut<WindowActionQueue>,
    windows: Query<&Window, With<PrimaryWindow>>,
    monitors: Query<&Monitor>,
) {
    let Ok(window) = windows.single() else { return };
    if monitors.iter().next().is_none() {
        return; // wait until monitors are enumerated
    }
    done.0 = true;
    let w = window.resolution.physical_width() as i32;
    let h = window.resolution.physical_height() as i32;
    queue.maximized = monitors.iter().any(|m| {
        (w - m.physical_width as i32).abs() < 48 && (h - m.physical_height as i32).abs() < 48
    });
}
