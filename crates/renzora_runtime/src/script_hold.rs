//! A game never runs ahead of its scripts.
//!
//! A game process finds and loads its Rust scripts itself when it starts
//! (`renzora_rust_script::watch`): usually the editor's own libraries, found
//! in a fraction of a second, but a real compile when the source changed just
//! before Play. Meanwhile the scene had loaded and the game was running, so
//! its first frames, or its first seconds, ran with no script at all: no
//! splash, no menu, the level sitting there, and then the script arriving
//! mid-game with its start-up skipped.
//!
//! So until [`ScriptBuilds`] first says nothing is pending, the game is held:
//! virtual time is paused (physics, animation and anything else on game time
//! stand still) and the window is covered in black. Released once, for good:
//! a script rebuilt later is a hot reload, not a start.
//!
//! The editor's Play waits for its own builds before it starts the game (see
//! `renzora_viewport::play_mode`); this is the other half, for builds the
//! game process does itself.

use bevy::prelude::*;
use renzora_project_api::ScriptBuilds;

/// Whether the hold is still on. Starts on; `release` turns it off for good.
#[derive(Resource)]
pub struct ScriptHold {
    pub active: bool,
    /// Whether the hold paused virtual time, so releasing it does not unpause
    /// a pause someone else made.
    paused_time: bool,
    #[cfg(feature = "ui")]
    cover: Option<Entity>,
}

impl Default for ScriptHold {
    fn default() -> Self {
        Self {
            active: true,
            paused_time: false,
            #[cfg(feature = "ui")]
            cover: None,
        }
    }
}

pub(crate) fn register(app: &mut App) {
    app.init_resource::<ScriptHold>()
        .add_systems(PreUpdate, hold.run_if(|h: Res<ScriptHold>| h.active));
}

/// How long a game with no project waits before giving up on its scripts. A
/// game always has one (it is what the scripts are looked for in), so this
/// only stops a broken start from staying black for ever.
const NO_PROJECT_LIMIT: f32 = 10.0;

fn hold(
    builds: Option<Res<ScriptBuilds>>,
    project: Option<Res<renzora_project_api::CurrentProject>>,
    real: Res<Time<Real>>,
    mut state: ResMut<ScriptHold>,
    mut time: ResMut<Time<Virtual>>,
    #[cfg(feature = "ui")] mut commands: Commands,
) {
    // No watcher (scripts compiled in, or none at all): nothing to wait for.
    // Otherwise wait until the scripts have been looked for, not merely until
    // nothing is pending: before the first look, nothing is.
    let pending = builds.is_some_and(|b| b.pending || !b.scanned)
        && (project.is_some() || real.elapsed_secs() < NO_PROJECT_LIMIT);
    if pending {
        if !time.is_paused() {
            time.pause();
            state.paused_time = true;
        }
        #[cfg(feature = "ui")]
        if state.cover.is_none() {
            state.cover = Some(
                commands
                    .spawn((
                        Name::new("script_hold_cover"),
                        crate::load_cover::LoadCoverExempt,
                        Node {
                            position_type: PositionType::Absolute,
                            width: Val::Percent(100.0),
                            height: Val::Percent(100.0),
                            ..default()
                        },
                        BackgroundColor(Color::BLACK),
                        GlobalZIndex(i32::MAX),
                    ))
                    .id(),
            );
        }
        return;
    }
    state.active = false;
    if state.paused_time && time.is_paused() {
        time.unpause();
    }
    #[cfg(feature = "ui")]
    if let Some(cover) = state.cover.take() {
        commands.entity(cover).try_despawn();
    }
}
