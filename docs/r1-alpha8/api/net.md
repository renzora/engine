# HTTP API

This layer is how game code and plugins make **HTTP requests**: a request builder, a blocking `fetch` for background threads, and a streaming variant. It is also the contract an HTTP client plugin implements to open the actual socket, since the engine ships none of its own. It is not multiplayer: for replication and RPCs between players, see the [Multiplayer API](/docs/r1-alpha8/api/network).

**Crate:** `renzora_net_api` · **Plugins and scripts:** `renzora::net` (making requests) and `renzora::net_backend` (implementing a client)

## Making requests

`renzora::net` holds the request vocabulary. Callers name the module (`net::Request`, `net::Response`) because the names are generic enough to collide with others.

**Never call `fetch` (or `send`) from a system or from `Plugin::build`.** It blocks the calling thread until the frame loop hands the answer back, and a system runs inside the very frame it would be waiting for. Spawn a thread for the request and post the result back into a resource. If you do call it from a system's thread, it fails with `Error::NoPump` after about 2 seconds instead of hanging; on a thread of your own it waits through slow frames for up to 30 seconds without progress before giving up the same way.

| Name | Kind | What it is |
|---|---|---|
| `renzora::net::Request` | struct | One request, before it is sent. Public fields `method`, `url`, `headers`, `body`, `timeout`, `max_bytes` |
| `renzora::net::Response` | struct | A completed response. Public fields `status: u16`, `headers`, `body: Vec<u8>` |
| `renzora::net::fetch` | fn | `fetch(request) -> Result<Response, Error>`: send and block this thread until the whole response is in. Same as `request.send()` |
| `renzora::net::fetch_stream` | fn | `fetch_stream(request) -> Result<Stream, Error>`: send and receive the body in pieces as they arrive. Same as `request.send_stream()` |
| `renzora::net::is_available` | fn | Whether an HTTP client plugin is loaded. For UI that wants to say "offline" without firing a request to find out |
| `renzora::net::Error` | enum | Why a request produced no response (below) |

Building a request:

- `Request::get(url)`, `post(url)`, `put(url)`, `delete(url)`, or `Request::new(method, url)` for any other method (it is uppercased for you).
- `.header(name, value)`: add a header; repeatable.
- `.bearer(token)`: adds `Authorization: Bearer <token>`. `.maybe_bearer(Option<&str>)` skips the header entirely when there is no token, because some servers reject an empty `Bearer ` where they would have served an anonymous request.
- `.body(content_type, bytes)`: raw bytes with a content type. `.json(&value)`: serialises a value as a JSON body; if it will not serialise, the send returns `Error::Decode`.
- `.timeout(Duration)`: the request timeout, 60 seconds by default.
- `.max_bytes(n)`: fail once the response body passes `n` bytes, enforced while it arrives. Use it when a server chose the URL (a thumbnail, an avatar). `0` means no limit.
- `.send()` / `.send_stream()`.

Reading a response:

- `is_ok()`: whether the status is 2xx. **An HTTP error status is not an `Err`**: a 404 is a successful request with `status == 404`, and `body` is whatever the server sent.
- `json::<T>()`: parses the body as JSON. Here a non-2xx status **is** an error: `Error::Transport` carrying the server's own `{"error": "..."}` message when it sent one, or `"HTTP <status>"` otherwise.
- `text()`: the body as a string, with invalid UTF-8 replaced. `body` stays bytes so images are not corrupted.
- `header(name)`: one response header, matched case-insensitively.

```rust
use renzora::net::{self, Request, Response};

#[derive(renzora::serde::Deserialize)]
#[serde(crate = "renzora::serde")]
struct Score { name: String, points: u32 }

fn load_scores(url: String, token: Option<String>) {
    // A thread of your own: fetch blocks it, never the frame.
    std::thread::spawn(move || {
        let scores: Result<Vec<Score>, net::Error> = Request::get(&url)
            .maybe_bearer(token.as_deref())
            .timeout(std::time::Duration::from_secs(10))
            .send()
            .and_then(|response| response.json());

        let posted = Request::post(&url)
            .json(&renzora::serde_json::json!({ "name": "ada", "points": 120 }))
            .send();
        if let Ok(response) = posted {
            if !response.is_ok() {
                println!("server said {}: {}", response.status, response.text());
            }
        }
    });
}
```

### Errors

| Variant | Meaning |
|---|---|
| `Error::NoBackend` | No HTTP client plugin is loaded, so no request can be made at all. A game exported without one reports this for every request; nothing panics and nothing hangs |
| `Error::NoPump` | The frame loop is not running, so the request can never be handed over. Almost always means `fetch` was called from a system |
| `Error::Transport(message)` | DNS, connect, TLS, timeout, a body larger than `max_bytes`, or a read that died partway. Also what `Response::json` returns for a non-2xx status |
| `Error::Decode(message)` | A JSON body would not serialise, or a response would not parse as the type asked for |

`Error` implements `Display` and `std::error::Error`.

### Streaming

| Name | Kind | What it is |
|---|---|---|
| `renzora::net::Stream` | struct | A streaming response in progress. It is an `Iterator<Item = Chunk>` that ends when the stream does. `status()` is `0` until the first piece arrives. `error()` says why it stopped early (`None` for a clean end). `collect_body()` waits for everything and returns it concatenated. Dropping it cancels the request |
| `renzora::net::Chunk` | struct | One piece of the body. Fields `status` (repeated on every piece) and `data: Vec<u8>`; `text()` reads it as a string |

**Check `error()` after iterating.** A stream that fails halfway delivers the pieces it got and then stops, which looks like success until you ask. With a client that cannot stream, the whole body arrives as a single chunk, so code that accumulates chunks works either way.

```rust
use renzora::net::Request;

fn stream_reply(url: String) {
    std::thread::spawn(move || {
        let Ok(mut stream) = Request::post(&url).body("text/plain", "hello").send_stream() else {
            return;
        };
        for chunk in &mut stream {
            print!("{}", chunk.text());
        }
        if let Some(err) = stream.error() {
            println!("stream stopped early: {err}");
        }
    });
}
```

### Items for the client driver

These are public so the engine's frame pump (`renzora_net`) can connect the queue to a client. Game code and client plugins do not call them.

| Name | Kind | What it is |
|---|---|---|
| `renzora::net::shared` | fn | The process-wide request queue (`&'static Shared`) |
| `renzora::net::Shared` | struct | The queue itself. Driver methods: `take_queued`, `take_cancels`, `deliver(event)`, `fail_all(reason)`, `tick`, `set_available` |
| `renzora::net::Submission` | struct | A queued request waiting for the client: `request` (a `net_backend::Request`) and `body` |
| `renzora::net::NO_BACKEND` | const `&str` | The marker the pump sends back when there is no client. Callers never see it: it arrives as `Error::NoBackend` |

## Implementing an HTTP client

`renzora::net_backend` is the contract an HTTP client plugin implements. The engine calls it from its frame, so **a backend must never block**: `start` begins a transfer and returns at once, and `poll` hands back whatever finished since the last frame. See [Network Backends](/docs/r1-alpha8/extending/network-backends) for a full walkthrough.

| Name | Kind | What it is |
|---|---|---|
| `renzora::net_backend::Backend` | trait | An HTTP client. `name()`, `init() -> Result<BackendInfo, String>`, `start(&request, body) -> Result<(), String>`, `poll() -> Vec<Event>`, and optional `shutdown()` and `cancel(tag)`. Must be `Send + Sync + 'static` |
| `renzora::net_backend::AppNetBackendExt` | trait on `App` | `app.add_net_backend(backend)`: registers the client. The first registration wins; a second is refused with an error, so in-flight requests are never stranded |
| `renzora::net_backend::NetBackend` | resource | The registered client, `NetBackend(Option<Box<dyn Backend>>)`. There is only ever one |
| `renzora::net_backend::BackendInfo` | struct | What `init` returns: `agent` (the client's name in logs and the default `User-Agent`) and `caps` |
| `renzora::net_backend::Caps` | struct | Capability flags, combined with `|`: `Caps::STREAM` (bodies arrive in pieces), `Caps::CANCEL` (`cancel` really abandons a transfer), `Caps::HEADERS` (arbitrary headers are sent). `contains(other)` tests a flag. The engine relies on these: claiming `STREAM` without delivering chunks makes callers wait forever |
| `renzora::net_backend::Request` | struct | One request as the client sees it: `tag` (echo it on every event), `method` (already uppercase), `url`, `headers`, `stream`, `timeout_ms` (`0` means the client's default), `max_bytes` (`0` means no limit, otherwise enforced during the transfer). The body is passed beside it, not inside |
| `renzora::net_backend::Event` | struct | Something that happened to a request: `tag`, `kind`, `status` (`0` when no response was reached), `headers` (sent once, with the first event that has them), `body` |
| `renzora::net_backend::EventKind` | enum | `Response` (the whole body; terminal), `Chunk` (one piece; more follow), `End` (a stream finished; terminal), `Error` (a transport failure, error text in the body; terminal). A 404 is a `Response`, not an `Error`. `is_terminal()` says whether more will follow |

Rules the engine relies on:

- `start` returning `Err` means the request could not even begin (a URL that will not parse). A request that starts and then fails must report `EventKind::Error` through `poll`, or its caller waits forever.
- `poll` is a drain: an event returned twice is delivered twice.
- `cancel` is only called when `Caps::CANCEL` was claimed. Events still emitted for a cancelled tag are discarded.

```rust
use renzora::bevy::prelude::*;
use renzora::net_backend::{AppNetBackendExt, Backend, BackendInfo, Caps, Event, EventKind, Request};

struct MyClient { finished: Vec<Event> }

impl Backend for MyClient {
    fn name(&self) -> &str { "my-client" }

    fn init(&mut self) -> Result<BackendInfo, String> {
        Ok(BackendInfo { agent: "my-client/1.0".into(), caps: Caps::HEADERS | Caps::CANCEL })
    }

    fn start(&mut self, request: &Request, body: &[u8]) -> Result<(), String> {
        // Begin the transfer on a thread of its own and return at once.
        Ok(())
    }

    fn poll(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.finished)
    }
}

fn build(app: &mut App) {
    app.add_net_backend(MyClient { finished: Vec::new() });
}
```

## For engine crates

Engine crates depend on the layer directly, `renzora_net_api = { path = "../api/renzora_net_api" }`, and write `renzora_net_api::net::Request`, `renzora_net_api::net_backend::Backend` and so on: the same module names, with the crate name in front instead of `renzora`.
