//! Live link, editor end. The game end, and the why of the whole thing, is in
//! `renzora_live_link`.
//!
//! The editor listens for the game Play launches, then forwards what tools
//! queue on [`GameLink`] (input, screenshot requests) and files the game's
//! replies. The editor's world never holds anything of the game's: the scene
//! being edited stays exactly as the user left it while the game runs.
//!
//! Everything but the plugin is gated off the web build. The link is a TCP
//! socket to a child process, and a browser has neither, so the web editor
//! carries the plugin as an empty one: the generated plugin list adds every
//! editor plugin on every target, so the crate has to compile there.

#[cfg(not(target_arch = "wasm32"))]
use std::io::{BufRead, BufReader, Write};
#[cfg(not(target_arch = "wasm32"))]
use std::net::{TcpListener, TcpStream};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc::{channel, Receiver, Sender};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{Arc, Mutex};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;

use bevy::prelude::*;
#[cfg(not(target_arch = "wasm32"))]
use renzora_live_link::{decode_base64, LinkMessage};
#[cfg(not(target_arch = "wasm32"))]
use renzora_log_api::console_info;
use renzora_project_api::{GameInput, GameLink, LiveLinkEndpoint};
#[cfg(not(target_arch = "wasm32"))]
use renzora_scene_api::SceneEntityId;

#[derive(Default)]
pub struct LiveLinkEditorPlugin;

impl Plugin for LiveLinkEditorPlugin {
    fn build(&self, app: &mut App) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let Some((endpoint, incoming, arrived)) = listen() else {
                return;
            };
            app.insert_resource(endpoint)
                .init_resource::<GameLink>()
                .insert_resource(LinkServer {
                    connections: Mutex::new(incoming),
                    arrived,
                    client: None,
                })
                // Both are exclusive, so each is a sync point for its whole
                // schedule even when it returns at once, and with no game
                // running (every editor frame outside Play) they would.
                .add_systems(PreUpdate, receive.run_if(receive_has_work))
                .add_systems(PostUpdate, send.run_if(send_has_work));
        }
        #[cfg(target_arch = "wasm32")]
        let _ = app;
    }
}

#[cfg(not(target_arch = "wasm32"))]
enum Incoming {
    Message(LinkMessage),
    Closed,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Resource)]
struct LinkServer {
    /// Connections that passed the token check, handed over by the listener
    /// thread. A `Mutex` only because a resource must be `Sync`.
    connections: Mutex<Receiver<TcpStream>>,
    /// Raised by the listener thread after it hands over a connection, and
    /// lowered by [`receive`] before it looks. A channel cannot be peeked
    /// without taking from it, so this is what lets a run condition see that a
    /// game is waiting. It is raised after the send, so a connection is never
    /// in the channel with the flag already lowered for it.
    arrived: Arc<AtomicBool>,
    client: Option<Client>,
}

/// Run condition for [`receive`]: a game is connected, or one has arrived.
#[cfg(not(target_arch = "wasm32"))]
fn receive_has_work(server: Res<LinkServer>) -> bool {
    server.client.is_some() || server.arrived.load(Ordering::Acquire)
}

/// Run condition for [`send`]: queued inputs or screenshot requests (which
/// its no-game branch has to clear or answer), or held inputs to release.
#[cfg(not(target_arch = "wasm32"))]
fn send_has_work(server: Res<LinkServer>, link: Res<GameLink>) -> bool {
    server.client.as_ref().is_some_and(|c| !c.releases.is_empty())
        || !link.inputs.is_empty()
        || !link.screenshot_requests.is_empty()
}

#[cfg(not(target_arch = "wasm32"))]
struct Client {
    writer: TcpStream,
    incoming: Mutex<Receiver<Incoming>>,
    /// Releases to send later, for inputs given a hold time.
    releases: Vec<(f32, GameInput)>,
}

/// Bind a loopback port and accept the game on a thread of its own.
///
/// Port 0 lets the OS pick a free one, so two editors on one machine never
/// collide. Only loopback, and only a connection whose first line carries the
/// token, is ever handed to the main thread.
#[cfg(not(target_arch = "wasm32"))]
fn listen() -> Option<(LiveLinkEndpoint, Receiver<TcpStream>, Arc<AtomicBool>)> {
    let listener = match TcpListener::bind(("127.0.0.1", 0)) {
        Ok(l) => l,
        Err(e) => {
            warn!("[live-link] could not listen: {e}; tools will not reach a running game");
            return None;
        }
    };
    let port = listener.local_addr().ok()?.port();
    let token = format!(
        "{:016x}{:016x}",
        SceneEntityId::new_random().0,
        SceneEntityId::new_random().0
    );
    let (tx, rx) = channel();
    let arrived = Arc::new(AtomicBool::new(false));
    let raise = arrived.clone();
    let expected = token.clone();
    std::thread::Builder::new()
        .name("live-link-listen".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                if !accepts(&stream, &expected) {
                    continue;
                }
                if tx.send(stream).is_err() {
                    break;
                }
                raise.store(true, Ordering::Release);
            }
        })
        .ok()?;
    Some((LiveLinkEndpoint { port, token }, rx, arrived))
}

/// Whether `stream`'s first line is a hello with the right token. Bounded by a
/// timeout so a connection that never speaks cannot hold the listener.
#[cfg(not(target_arch = "wasm32"))]
fn accepts(stream: &TcpStream, token: &str) -> bool {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let Ok(reader) = stream.try_clone() else { return false };
    let mut line = String::new();
    if BufReader::new(reader).read_line(&mut line).is_err() {
        return false;
    }
    let _ = stream.set_read_timeout(None);
    matches!(
        serde_json::from_str::<LinkMessage>(&line),
        Ok(LinkMessage::Hello { token: t }) if t == token
    )
}

/// Read the rest of a connection's lines on a thread, ending with `Closed`.
#[cfg(not(target_arch = "wasm32"))]
fn read_lines(stream: TcpStream, tx: Sender<Incoming>) {
    std::thread::Builder::new()
        .name("live-link-read".into())
        .spawn(move || {
            for line in BufReader::new(stream).lines() {
                let Ok(line) = line else { break };
                if let Ok(message) = serde_json::from_str::<LinkMessage>(&line) {
                    if tx.send(Incoming::Message(message)).is_err() {
                        return;
                    }
                }
            }
            let _ = tx.send(Incoming::Closed);
        })
        .ok();
}

/// Take in a new game, and the screenshots the connected one sent back.
#[cfg(not(target_arch = "wasm32"))]
fn receive(world: &mut World) {
    // Lowered before the channel is read, so a connection sent after this
    // point raises it again and is picked up next frame.
    world.resource::<LinkServer>().arrived.store(false, Ordering::Release);
    let connected = world
        .resource::<LinkServer>()
        .connections
        .lock()
        .ok()
        .and_then(|rx| rx.try_iter().last());
    if let Some(stream) = connected {
        // A newer game replaces the old one.
        end_session(world);
        start_session(world, stream);
        return;
    }

    let Some(client) = world.resource_mut::<LinkServer>().client.take() else {
        return;
    };
    let incoming: Vec<Incoming> = client
        .incoming
        .lock()
        .map(|rx| rx.try_iter().collect())
        .unwrap_or_default();
    let mut closed = false;
    for item in incoming {
        match item {
            Incoming::Message(LinkMessage::Screenshot { req, png }) => {
                let png = png.and_then(|b| decode_base64(&b).ok_or_else(|| "bad screenshot data".to_string()));
                world.resource_mut::<GameLink>().screenshots.insert(req, png);
            }
            Incoming::Message(_) => {}
            Incoming::Closed => closed = true,
        }
    }
    world.resource_mut::<LinkServer>().client = Some(client);
    if closed {
        end_session(world);
    }
}

/// Send whatever tools queued for the game, and the releases now due.
#[cfg(not(target_arch = "wasm32"))]
fn send(world: &mut World) {
    let Some(mut client) = world.resource_mut::<LinkServer>().client.take() else {
        // Keep the queue from growing while there is no game to send to.
        let mut link = world.resource_mut::<GameLink>();
        link.inputs.clear();
        for req in std::mem::take(&mut link.screenshot_requests) {
            link.screenshots.insert(req, Err("no game is running".into()));
        }
        return;
    };

    let dt = world.resource::<Time>().delta_secs();
    let mut messages = Vec::new();
    {
        let mut link = world.resource_mut::<GameLink>();
        for (input, hold) in std::mem::take(&mut link.inputs) {
            if let (Some(hold), Some(release)) = (hold, released(&input)) {
                client.releases.push((hold, release));
            }
            messages.push(LinkMessage::Input(input));
        }
        for req in std::mem::take(&mut link.screenshot_requests) {
            messages.push(LinkMessage::ScreenshotRequest { req });
        }
    }
    client.releases.retain_mut(|(left, input)| {
        *left -= dt;
        if *left <= 0.0 {
            messages.push(LinkMessage::Input(input.clone()));
            false
        } else {
            true
        }
    });

    let failed = !write_all(&mut client.writer, &messages);
    world.resource_mut::<LinkServer>().client = Some(client);
    if failed {
        end_session(world);
    }
}

/// Write `messages` as JSON lines. False when the game has gone.
#[cfg(not(target_arch = "wasm32"))]
fn write_all(writer: &mut TcpStream, messages: &[LinkMessage]) -> bool {
    for message in messages {
        let Ok(line) = serde_json::to_string(message) else { continue };
        if writeln!(writer, "{line}").is_err() {
            return false;
        }
    }
    true
}

/// The input that undoes `input` after its hold time, if there is one: a
/// pointer move, typed text or an IME event is done the moment it is sent.
#[cfg(not(target_arch = "wasm32"))]
fn released(input: &GameInput) -> Option<GameInput> {
    Some(match input {
        GameInput::Key { code, .. } => GameInput::Key { code: code.clone(), pressed: false },
        GameInput::GamepadButton { button, .. } => {
            GameInput::GamepadButton { button: button.clone(), value: 0.0 }
        }
        GameInput::GamepadAxis { axis, .. } => GameInput::GamepadAxis { axis: axis.clone(), value: 0.0 },
        GameInput::MouseButton { button, .. } => GameInput::MouseButton { button: button.clone(), pressed: false },
        GameInput::Pointer { .. }
        | GameInput::Text { .. }
        | GameInput::ImePreedit { .. }
        | GameInput::ImeCommit { .. } => return None,
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn start_session(world: &mut World, stream: TcpStream) {
    let _ = stream.set_nodelay(true);
    let Ok(reader) = stream.try_clone() else { return };
    let (tx, rx) = channel();
    read_lines(reader, tx);
    world.resource_mut::<LinkServer>().client = Some(Client {
        writer: stream,
        incoming: Mutex::new(rx),
        releases: Vec::new(),
    });
    world.resource_mut::<GameLink>().connected = true;
    console_info("LiveLink", "Game connected");
}

/// The game is gone.
#[cfg(not(target_arch = "wasm32"))]
fn end_session(world: &mut World) {
    if world.resource_mut::<LinkServer>().client.take().is_none() {
        return;
    }
    world.resource_mut::<GameLink>().connected = false;
    console_info("LiveLink", "Game stopped");
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use std::time::Instant;

    /// An editor world with a game connected over a real loopback socket.
    /// Returns the game's end of that socket.
    fn editor_with_game() -> (World, TcpStream) {
        let mut world = World::new();
        world.insert_resource(Time::<()>::default());
        world.init_resource::<GameLink>();
        world.insert_resource(LinkServer {
            connections: Mutex::new(channel().1),
            arrived: Arc::new(AtomicBool::new(false)),
            client: None,
        });
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let game = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (editor_end, _) = listener.accept().unwrap();
        start_session(&mut world, editor_end);
        (world, game)
    }

    /// Run `receive` until `done` holds, as frames would.
    fn frames_until(world: &mut World, done: impl Fn(&mut World) -> bool) {
        let start = Instant::now();
        while !done(world) {
            assert!(start.elapsed() < Duration::from_secs(5), "timed out waiting on the link");
            receive(world);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn read_one(game: &TcpStream) -> LinkMessage {
        game.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut line = String::new();
        BufReader::new(game.try_clone().unwrap()).read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }

    #[test]
    fn a_queued_input_reaches_the_game() {
        let (mut world, game) = editor_with_game();
        let key = GameInput::Key { code: "KeyW".into(), pressed: true };
        world.resource_mut::<GameLink>().inputs.push((key.clone(), None));
        send(&mut world);
        assert_eq!(read_one(&game), LinkMessage::Input(key));
    }

    #[test]
    fn a_screenshot_reply_is_filed_under_its_request() {
        let (mut world, mut game) = editor_with_game();
        let png = renzora_live_link::encode_base64(b"png");
        writeln!(game, "{}", serde_json::to_string(&LinkMessage::Screenshot { req: 7, png: Ok(png) }).unwrap())
            .unwrap();
        frames_until(&mut world, |w| w.resource::<GameLink>().screenshots.contains_key(&7));
        assert_eq!(world.resource::<GameLink>().screenshots[&7], Ok(b"png".to_vec()));
    }

    #[test]
    fn the_game_closing_ends_the_session() {
        let (mut world, game) = editor_with_game();
        assert!(world.resource::<GameLink>().connected);
        drop(game);
        frames_until(&mut world, |w| !w.resource::<GameLink>().connected);
    }
}
