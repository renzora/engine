//! "Compiling scripts" in the status bar while Rust scripts build, with the
//! file names and a count.
//!
//! It lives beside Play because that is what it explains: since Play waits
//! for the scripts (see `play_mode`), a press during a build would otherwise
//! look like a press that did nothing.

use bevy::prelude::*;
use renzora_project_api::ScriptBuilds;
use renzora_shell_api::{RenzoraShellExt, ShellStatusAlign, ShellStatusBar, ShellStatusItem, ShellStatusSegment};

pub(crate) fn register(app: &mut App) {
    app.register_shell_status_item(ShellStatusItem {
        id: "script-builds",
        // In place of "Ready", which is untrue while scripts compile.
        align: ShellStatusAlign::Ready,
        order: 0,
        render: segments,
    });
}

/// Amber: the colour of something to wait for, not of something wrong.
const COLOR: [u8; 3] = [230, 170, 60];

fn segments(world: &World) -> Vec<ShellStatusSegment> {
    let Some(builds) = world.get_resource::<ScriptBuilds>() else {
        return Vec::new();
    };
    if !builds.pending {
        return Vec::new();
    }
    vec![ShellStatusSegment::new("code", text(builds), COLOR).bar(bar(builds))]
}

fn text(builds: &ScriptBuilds) -> String {
    let mut s = match builds.building.as_slice() {
        [] => "Compiling scripts".to_string(),
        [one] => format!("Compiling {one}"),
        [a, b] => format!("Compiling {a}, {b}"),
        // Opening a project builds every script at once, and naming them all
        // filled the whole status bar.
        [first, rest @ ..] => format!("Compiling {first} and {} more", rest.len()),
    };
    if builds.total > 1 {
        s.push_str(&format!("  {} / {}", builds.done, builds.total));
    }
    s
}

/// A real fraction when there is more than one script to count; a single
/// build has no progress to report, only that it is running.
fn bar(builds: &ScriptBuilds) -> ShellStatusBar {
    if builds.total > 1 {
        ShellStatusBar::Fraction(builds.done as f32 / builds.total as f32)
    } else {
        ShellStatusBar::Busy
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_scripts_and_counts_a_batch() {
        let b = ScriptBuilds {
            pending: true,
            scanned: true,
            building: vec!["enemy.rs".into(), "player.rs".into()],
            done: 1,
            total: 3,
        };
        assert_eq!(text(&b), "Compiling enemy.rs, player.rs  1 / 3");
        let many = ScriptBuilds {
            building: vec!["a.rs".into(), "b.rs".into(), "c.rs".into()],
            total: 27,
            done: 6,
            ..b.clone()
        };
        assert_eq!(text(&many), "Compiling a.rs and 2 more  6 / 27");
        let one = ScriptBuilds { building: vec!["arcane.rs".into()], total: 1, ..b };
        assert_eq!(text(&one), "Compiling arcane.rs");
    }
}
