//! Play and Stop: start the game as its own process, or end it.
//!
//! There is one way to play. The editor used to offer four (in the viewport,
//! in a window, in a VR headset, and a "Scripts" simulate mode), and three of
//! them ran the game inside the editor's own world, where a slow game made a
//! slow editor. Now the game lives in the child process `external_runtime`
//! manages, and the editor's `PlayModeState` stays `Editing` while it runs.
//! The request flags on `PlayModeState` remain the way the Play button and
//! shortcuts ask.
//!
//! Simulate is the one thing that runs in the editor's own world, and it is
//! not the game: physics on the scene being edited, the editor still live
//! around it, the scene put back on Stop. See [`start_simulate`].
//!
//! Where the game's window goes is the Embed Game in Editor setting: on, the
//! game's real window is placed inside the editor's Game panel (`game_panel`);
//! off, it opens in a window of its own, exactly as an exported game runs.
//! Either way it is its own process with its own world. Nothing of it is
//! copied into the editor's: the live link (`renzora_live_link`) only carries
//! tool input and screenshots.

use bevy::prelude::*;
use renzora_project_api::PlayModeState;

use crate::external_runtime::{
    self, find_runtime_binary, replace_child, spawn_runtime, ExternalRuntime,
};

/// Present while a Play press is waiting for scripts to compile, so the wait
/// is announced once rather than every frame.
#[derive(Resource)]
struct WaitingForScripts;

/// Run condition for [`handle_play_mode_transitions`]: any request flag is set.
/// The system clears all four, so all four are here, not only the two it acts
/// on. Reading them through `Res` also stops the system from marking
/// `PlayModeState` changed on every frame, which taking it mutably did.
pub fn play_request_pending(play: Option<Res<PlayModeState>>) -> bool {
    play.is_some_and(|p| p.request_play || p.request_stop || p.request_simulate || p.request_pause)
}

/// Handles Play/Stop requests each frame.
///
/// While the game is running, *every* request means Stop. That keeps a second
/// press of Play, or a shortcut that only knows "play", from starting a
/// second instance beside the first.
pub fn handle_play_mode_transitions(world: &mut World) {
    use renzora_log_api::*;

    let Some(mut play_mode) = world.get_resource_mut::<PlayModeState>() else {
        return;
    };
    let requested_play = std::mem::take(&mut play_mode.request_play);
    let requested_stop = std::mem::take(&mut play_mode.request_stop);
    let requested_simulate = std::mem::take(&mut play_mode.request_simulate);
    // "Play this scene": which scene to start in, when not the boot scene.
    let play_scene = play_mode.play_scene.take();
    play_mode.request_pause = false;
    let simulating = play_mode.is_simulating();

    // While simulating, every request means Stop, as it does while the game
    // runs: the scene goes back to how it was when Simulate was pressed.
    if simulating {
        if requested_play || requested_stop || requested_simulate {
            stop_simulate(world);
        }
        return;
    }
    if requested_simulate && !requested_stop {
        let alive = world.get_resource::<ExternalRuntime>().is_some_and(|r| r.is_alive());
        if !alive {
            start_simulate(world);
            return;
        }
    }
    if !requested_play && !requested_stop {
        return;
    }
    if requested_stop && world.remove_resource::<WaitingForScripts>().is_some() {
        console_info("PlayMode", "Play cancelled");
        return;
    }

    let alive = world
        .get_resource::<ExternalRuntime>()
        .is_some_and(|r| r.is_alive());
    if alive {
        if let Some(mut runtime) = world.get_resource_mut::<ExternalRuntime>() {
            if external_runtime::kill_runtime(&mut runtime) {
                console_info("PlayMode", "Game stopped");
            }
        }
        return;
    }
    if !requested_play {
        // A Stop while Play was waiting for scripts cancels the wait.
        world.remove_resource::<WaitingForScripts>();
        return;
    }

    // Never start the game ahead of its scripts and plugins. The request is put
    // back, so this runs again next frame and the game starts the frame the last
    // build lands; Stop (any request while waiting is not Play) cancels it.
    let scripts = world
        .get_resource::<renzora_project_api::ScriptBuilds>()
        .is_some_and(|b| b.pending);
    let plugins = world
        .get_resource::<renzora_project_api::PluginBuilds>()
        .is_some_and(|b| !b.building.is_empty());
    if scripts || plugins {
        if !world.contains_resource::<WaitingForScripts>() {
            world.insert_resource(WaitingForScripts);
            let what = if scripts { "scripts" } else { "plugins" };
            console_info(
                "PlayMode",
                format!("Waiting for {what} to finish compiling before starting the game"),
            );
        }
        if let Some(mut play_mode) = world.get_resource_mut::<PlayModeState>() {
            play_mode.request_play = true;
            play_mode.play_scene = play_scene;
        }
        return;
    }
    world.remove_resource::<WaitingForScripts>();

    let Some(binary) = find_runtime_binary() else {
        console_error("PlayMode", "Play failed: no game executable was found");
        return;
    };
    let Some(project_path) = world
        .get_resource::<renzora_project_api::CurrentProject>()
        .map(|p| p.path.clone())
    else {
        console_error("PlayMode", "Play failed: no project is open");
        return;
    };

    // The game reads the scene from disk, so unsaved edits would otherwise be
    // invisible to it.
    world.trigger(renzora_shell_api::SaveCurrentScene);

    console_info(
        "PlayMode",
        format!(
            "Starting the game: {} --no-editor --project {}",
            binary.display(),
            project_path.display(),
        ),
    );
    let live_link = world.get_resource::<renzora_project_api::LiveLinkEndpoint>().cloned();
    // The editor's own profiling key, so the companion can profile the game.
    let profiling_key = world
        .get_resource::<renzora_diagnostics_api::profiling::ProfilingAccess>()
        .map(|a| a.key.clone());
    let network = world
        .get_resource::<renzora_project_api::CurrentProject>()
        .and_then(|p| p.config.network.clone())
        .unwrap_or_default();
    let mut session = PlaySession::from_config(&network);
    // Every process of the session starts in the same scene, or a client would
    // join a server running a different level.
    if let Some(scene) = &play_scene {
        session.with_scene(scene);
        console_info("PlayMode", format!("Playing {scene} instead of the boot scene"));
    }
    if let Some(mut play_mode) = world.get_resource_mut::<PlayModeState>() {
        play_mode.playing_scene = play_scene.clone();
    }

    // A dedicated server first, so it is listening by the time the game asks.
    let server = session.server.as_ref().and_then(|args| {
        console_info("PlayMode", "Starting a dedicated server for the session");
        spawn_runtime(&binary, &project_path, None, None, None, args, "Server")
            .map_err(|e| console_error("PlayMode", format!("Failed to start the server: {e}")))
            .ok()
    });
    if session.server.is_some() && server.is_none() {
        return;
    }

    // The game the editor follows: the only one on the live link, and the one
    // the Game panel shows. Extra multiplayer clients keep windows of their
    // own, since one panel can only show one game.
    let embed_parent = crate::game_panel::embed_parent(world);
    match spawn_runtime(
        &binary,
        &project_path,
        embed_parent,
        live_link.as_ref(),
        profiling_key.as_deref(),
        &session.game,
        "Runtime",
    ) {
        Ok(child) => {
            if let Some(mut runtime) = world.get_resource_mut::<ExternalRuntime>() {
                replace_child(&mut runtime, child);
                runtime.begin_preparing();
                runtime.add_companions(server);
            }
            if embed_parent.is_some() {
                show_game_panel(world);
            }
        }
        Err(e) => {
            console_error("PlayMode", format!("Failed to start the game: {e}"));
            if let Some(mut server) = server {
                let _ = server.kill();
            }
            return;
        }
    }

    for (i, args) in session.clients.iter().enumerate() {
        match spawn_runtime(&binary, &project_path, None, None, None, args, "Client") {
            Ok(child) => {
                if let Some(mut runtime) = world.get_resource_mut::<ExternalRuntime>() {
                    runtime.add_companion(child);
                }
            }
            Err(e) => console_error("PlayMode", format!("Failed to start test client {}: {e}", i + 1)),
        }
    }
}

/// Simulate: run physics (and the animation and scripts gated on the game
/// running) inside the editor, on the scene being edited, with the editor
/// camera, gizmos and inspector all still live.
///
/// Unlike Play this is not the game: no game camera, no boot scene, no
/// separate process. It is for watching bodies fall, stack and settle where
/// they were placed. The scene is snapshotted first, and Stop puts it back,
/// so nothing a simulation moves is ever saved by accident.
fn start_simulate(world: &mut World) {
    world.trigger(renzora_shell_api::SnapshotSceneForSimulate);
    // The snapshot is taken by a queued command; take it before anything moves.
    world.flush();
    if let Some(mut play_mode) = world.get_resource_mut::<PlayModeState>() {
        play_mode.state = renzora_project_api::PlayState::Simulating;
    }
    world.trigger(renzora_shell_api::UnpausePhysics);
    renzora_log_api::console_info("PlayMode", "Simulating: Stop restores the scene");
}

/// End Simulate: pause physics and restore the scene from the snapshot.
fn stop_simulate(world: &mut World) {
    world.trigger(renzora_shell_api::PausePhysics);
    world.trigger(renzora_shell_api::RestoreSimulateSnapshot);
    if let Some(mut play_mode) = world.get_resource_mut::<PlayModeState>() {
        play_mode.state = renzora_project_api::PlayState::Editing;
    }
    renzora_log_api::console_info("PlayMode", "Simulation stopped; scene restored");
}

/// Bring the Game panel to the front, adding it beside the viewport when the
/// layout doesn't have one, so the game is on screen when it starts.
///
/// Adding the tab must also arm [`DockDirty`](renzora_ui::dock::DockDirty).
/// Without it the tree said the Game tab was the active one while the UI was
/// never rebuilt: the viewport, no longer its leaf's active tab, dropped to the
/// small stub target a hidden viewport renders at and showed as a blurry
/// square, and the Game panel the game's window is placed over never existed.
fn show_game_panel(world: &mut World) {
    use crate::game_panel::GAME_PANEL_ID;
    use renzora_ui::dock::{Dock, DockDirty, FixedDock, FocusPanelRequest};

    let present = world
        .get_resource::<Dock>()
        .is_some_and(|d| d.tree.contains_panel(GAME_PANEL_ID))
        || world
            .get_resource::<FixedDock>()
            .is_some_and(|f| f.tree.contains_panel(GAME_PANEL_ID));
    if present {
        if let Some(mut focus) = world.get_resource_mut::<FocusPanelRequest>() {
            focus.0 = Some(GAME_PANEL_ID.to_string());
        }
        return;
    }
    if let Some(mut dock) = world.get_resource_mut::<Dock>() {
        if !dock.tree.add_tab("viewport", GAME_PANEL_ID.to_string()) {
            dock.tree.focus_or_add_panel(GAME_PANEL_ID);
        }
    }
    if let Some(mut dirty) = world.get_resource_mut::<DockDirty>() {
        dirty.0 = true;
    }
}

/// The processes one press of Play starts, by their network flags.
#[derive(Debug, PartialEq)]
struct PlaySession {
    /// A headless dedicated server, before everything else.
    server: Option<Vec<String>>,
    /// The game the editor follows over the live link.
    game: Vec<String>,
    /// Extra client windows.
    clients: Vec<Vec<String>>,
}

impl PlaySession {
    fn from_config(net: &renzora_project_api::NetworkProjectConfig) -> Self {
        use renzora_project_api::PlayNetworkMode;
        // Always the loopback address: whatever `server_addr` says is where a
        // shipped game finds its server, not where this machine's test session
        // runs.
        let connect = vec!["--connect".to_string(), format!("127.0.0.1:{}", net.port)];
        let extra = |n: u8| (0..n).map(|_| connect.clone()).collect();
        match net.play_mode {
            PlayNetworkMode::Single => Self { server: None, game: Vec::new(), clients: Vec::new() },
            PlayNetworkMode::Host => {
                Self { server: None, game: vec!["--host".into()], clients: extra(net.play_clients) }
            }
            PlayNetworkMode::Server => Self {
                server: Some(vec!["--server".into()]),
                game: connect.clone(),
                clients: extra(net.play_clients),
            },
        }
    }

    /// Start every process of the session in `scene` (project relative), which
    /// the game takes in place of the boot scene. See `renzora_engine`'s
    /// `parse_scene_arg`.
    fn with_scene(&mut self, scene: &str) {
        let arg = ["--scene".to_string(), scene.to_string()];
        if let Some(server) = &mut self.server {
            server.extend(arg.clone());
        }
        self.game.extend(arg.clone());
        for client in &mut self.clients {
            client.extend(arg.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::PlaySession;
    use renzora_project_api::{NetworkProjectConfig, PlayNetworkMode};

    #[test]
    fn play_sessions() {
        let mut net = NetworkProjectConfig { port: 9000, play_clients: 2, ..Default::default() };
        let single = PlaySession::from_config(&net);
        assert_eq!(single, PlaySession { server: None, game: vec![], clients: vec![] });

        net.play_mode = PlayNetworkMode::Host;
        let host = PlaySession::from_config(&net);
        assert_eq!(host.game, vec!["--host"]);
        assert_eq!(host.clients, vec![vec!["--connect", "127.0.0.1:9000"]; 2]);

        net.play_mode = PlayNetworkMode::Server;
        let dedicated = PlaySession::from_config(&net);
        assert_eq!(dedicated.server, Some(vec!["--server".to_string()]));
        assert_eq!(dedicated.game, vec!["--connect", "127.0.0.1:9000"]);
        assert_eq!(dedicated.clients.len(), 2);
    }
}

/// Mirror whether the game process is alive into
/// [`PlayModeState::game_launched`], for crates that can't see
/// `ExternalRuntime`. Writes only on a change, so readers' change detection
/// means something.
pub fn sync_game_launched(runtime: Res<ExternalRuntime>, mut play_mode: ResMut<PlayModeState>) {
    let alive = runtime.is_alive();
    if play_mode.game_launched != alive {
        play_mode.game_launched = alive;
    }
}
