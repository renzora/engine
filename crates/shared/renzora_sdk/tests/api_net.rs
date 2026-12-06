//! Every path and example on docs/r1-alpha8/api/net.md, compiled. A failure here means the page needs the same change.
#![allow(unused_imports, dead_code, unused_variables)]
use renzora_sdk as renzora;

use renzora::net::{
    fetch, fetch_stream, is_available, shared, Chunk, Error, Request, Response, Shared, Stream,
    Submission, NO_BACKEND,
};
use renzora::net_backend::{
    AppNetBackendExt, Backend, BackendInfo, Caps, Event, EventKind, NetBackend,
};

mod making_requests {
    use renzora_sdk as renzora;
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
}

mod streaming {
    use renzora_sdk as renzora;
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
}

mod client {
    use renzora_sdk as renzora;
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
}

fn examples(response: Response, stream: Stream) {
    let r = Request::new("patch", "https://example.com")
        .header("Accept", "application/json")
        .bearer("tok")
        .put_body();
    let _ = (response.header("content-type"), response.status, response.body.len());
    let _ = (stream.status(), stream.collect_body());
    let errs = [Error::NoBackend, Error::NoPump, Error::Transport(String::new()), Error::Decode(String::new())];
    let q: &'static Shared = shared();
    let _: Vec<Submission> = q.take_queued();
    let _ = (Caps::STREAM.contains(Caps::STREAM), EventKind::Chunk.is_terminal(), EventKind::End, EventKind::Error, EventKind::Response);
    let _: bool = is_available();
    let _: &str = NO_BACKEND;
    let slot = NetBackend::default();
    let _ = Request::get("x").delete_body();
}

trait Helpers { fn put_body(self) -> Request; fn delete_body(self) -> Request; }
impl Helpers for Request {
    fn put_body(self) -> Request { Request::put(&self.url).max_bytes(1024).body("text/plain", Vec::<u8>::new()) }
    fn delete_body(self) -> Request { Request::delete(&self.url) }
}

#[test]
fn every_documented_path_resolves() {}
