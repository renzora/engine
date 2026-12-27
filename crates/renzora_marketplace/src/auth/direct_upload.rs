//! Sending a large file straight to the marketplace's storage.
//!
//! The site sits behind a proxy that refuses a request over about 100 MB, so a
//! large asset cannot travel inside the publish request. Instead the server
//! hands out one signed URL per part, the parts go to storage directly, and the
//! publish request names the finished upload by id.
//!
//! The file is read from disk one part at a time: it can be 2 GB, and holding
//! that in an editor that already has a project open is asking for trouble.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::Duration;

use renzora_net_api::net::Request;
use serde::Deserialize;

use super::client::{api_base, get_json_raw, post_json_raw};

/// Below this a file goes in the publish request: one request instead of four,
/// and well clear of the proxy's limit.
pub const DIRECT_FROM: u64 = 20 * 1024 * 1024;

/// Tries per part, waiting longer after each. One dropped connection in a
/// 2 GB upload is likely, and should cost one part rather than all of it.
const TRIES: u32 = 5;

/// For one part, 32 MB, on a very slow line.
const PART_TIMEOUT: Duration = Duration::from_secs(30 * 60);

#[derive(Deserialize)]
struct Started {
    id: String,
    part_size: u64,
    parts: Vec<Part>,
}

#[derive(Deserialize)]
struct Part {
    number: u32,
    url: String,
}

#[derive(Deserialize)]
struct Status {
    status: String,
    #[serde(default)]
    error: Option<String>,
}

/// Send a file and return the id to publish it by.
///
/// `None` means this server cannot take direct uploads (an older one, or a
/// local one without object storage), and the caller should put the file in the
/// publish request as before.
pub fn send(token: &str, name: &str, path: &Path, size: u64) -> Result<Option<String>, String> {
    let uploads = format!("{}/api/marketplace/uploads", api_base());
    let response = post_json_raw(
        &uploads,
        &serde_json::json!({ "filename": name, "size": size }),
        Some(token),
    )?;
    if matches!(response.status, 404 | 405) {
        return Ok(None);
    }
    let started: Started = response.json().map_err(|e| e.to_string())?;
    let this_upload = format!("{uploads}/{}", started.id);

    let sent = send_parts(&started, name, path, size)
        .and_then(|parts| finish(&this_upload, token, &parts));
    if let Err(e) = sent {
        // Best effort: anything left is removed by the server after a day.
        let _ = Request::delete(&this_upload).bearer(token).send();
        return Err(e);
    }
    Ok(Some(started.id))
}

fn send_parts(
    started: &Started,
    name: &str,
    path: &Path,
    size: u64,
) -> Result<Vec<serde_json::Value>, String> {
    let unreadable = |e: std::io::Error| format!("Could not read {name}: {e}");
    let mut file = std::fs::File::open(path).map_err(unreadable)?;
    let mut done = Vec::with_capacity(started.parts.len());
    for part in &started.parts {
        let from = u64::from(part.number.saturating_sub(1)) * started.part_size;
        let mut bytes = Vec::new();
        file.seek(SeekFrom::Start(from)).map_err(unreadable)?;
        (&mut file)
            .take(started.part_size.min(size.saturating_sub(from)))
            .read_to_end(&mut bytes)
            .map_err(unreadable)?;
        let etag = with_retries(|| put_part(&part.url, &bytes))?;
        done.push(serde_json::json!({ "number": part.number, "etag": etag }));
    }
    Ok(done)
}

/// No `Authorization` header: the URL is signed, and storage refuses a request
/// that carries both.
fn put_part(url: &str, bytes: &[u8]) -> Result<String, String> {
    let response = Request::put(url)
        .body("application/octet-stream", bytes)
        .timeout(PART_TIMEOUT)
        .send()
        .map_err(|e| format!("Upload failed: {e}"))?;
    match response.header("etag") {
        Some(etag) if response.is_ok() => Ok(etag.to_string()),
        _ => Err(format!("Storage refused part of the file (HTTP {})", response.status)),
    }
}

/// Have the server join the parts, then wait while it checks the file. That
/// happens after the answer to `complete`, because the proxy also gives up on a
/// slow response.
fn finish(this_upload: &str, token: &str, parts: &[serde_json::Value]) -> Result<(), String> {
    let mut state: Status = Request::post(&format!("{this_upload}/complete"))
        .json(&serde_json::json!({ "parts": parts }))
        .bearer(token)
        .timeout(Duration::from_secs(120))
        .send()
        .map_err(|e| format!("Upload failed: {e}"))?
        .json()
        .map_err(|e| e.to_string())?;
    loop {
        match state.status.as_str() {
            "ready" => return Ok(()),
            "processing" => {}
            _ => return Err(state.error.unwrap_or_else(|| "The upload failed".into())),
        }
        std::thread::sleep(Duration::from_secs(2));
        state = with_retries(|| {
            get_json_raw(this_upload, Some(token))?.json().map_err(|e| e.to_string())
        })?;
    }
}

fn with_retries<T>(mut attempt: impl FnMut() -> Result<T, String>) -> Result<T, String> {
    for tried in 1..TRIES {
        if let Ok(value) = attempt() {
            return Ok(value);
        }
        std::thread::sleep(Duration::from_secs(1 << (tried - 1)));
    }
    attempt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use renzora_net_api::net::shared;
    use renzora_net_api::net_backend::{Event, EventKind};

    /// The whole exchange against a stand-in server: a part that fails is sent
    /// again, every byte arrives once and in order, and our token never goes to
    /// storage.
    #[test]
    fn a_file_is_sent_in_parts_and_waited_for() {
        let path = std::env::temp_dir().join(format!("renzora-direct-upload-{}", std::process::id()));
        std::fs::write(&path, b"abcdefghij").unwrap();

        let file = path.clone();
        let client = std::thread::spawn(move || send("secret", "a.bin", &file, 10));

        let (mut stored, mut refused, mut polls, mut completed) = (Vec::new(), false, 0, String::new());
        while !client.is_finished() {
            shared().tick();
            for sent in shared().take_queued() {
                let request = sent.request;
                let has_token = request.headers.iter().any(|(name, _)| name == "Authorization");
                let to_storage = request.url.starts_with("http://storage/");
                assert_eq!(has_token, !to_storage, "{}", request.url);

                let (status, body) = if to_storage {
                    if request.url.ends_with("/2") && !std::mem::replace(&mut refused, true) {
                        (500, "")
                    } else {
                        stored.extend(sent.body);
                        (200, "")
                    }
                } else if request.url.ends_with("/uploads") {
                    (200, r#"{"id":"u1","part_size":4,"parts":[{"number":1,"url":"http://storage/1"},
                        {"number":2,"url":"http://storage/2"},{"number":3,"url":"http://storage/3"}]}"#)
                } else if request.url.ends_with("/uploads/u1/complete") {
                    completed = String::from_utf8(sent.body).unwrap();
                    (202, r#"{"id":"u1","status":"processing"}"#)
                } else {
                    polls += 1;
                    (200, r#"{"id":"u1","status":"ready"}"#)
                };
                shared().deliver(Event {
                    tag: request.tag,
                    kind: EventKind::Response,
                    status,
                    headers: vec![("ETag".into(), format!("\"{}\"", stored.len()))],
                    body: body.as_bytes().to_vec(),
                });
            }
            std::thread::sleep(Duration::from_millis(5));
        }

        assert_eq!(client.join().unwrap(), Ok(Some("u1".to_string())));
        let _ = std::fs::remove_file(&path);
        assert_eq!(stored, b"abcdefghij");
        assert!(refused && polls == 1);
        let completed: serde_json::Value = serde_json::from_str(&completed).unwrap();
        assert_eq!(completed["parts"][2], serde_json::json!({ "number": 3, "etag": "\"10\"" }));
    }
}
