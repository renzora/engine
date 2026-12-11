//! One video's decoding, off the main thread, and the clock that says which
//! decoded frame is due.
//!
//! The platform decoder runs on a thread of its own and hands frames over a
//! queue only a few frames deep: once it is full the decoder waits, so it
//! never runs far ahead of playback or holds more than a few frames of memory,
//! and a paused video costs a sleeping thread. Dropping the [`Decoder`] drops
//! the queue's end, and the thread stops at its next frame.
//!
//! A looping video is decoded again from the start, and the decoder keeps
//! counting time across the loop, so the clock here only ever moves forward.

use std::path::PathBuf;
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TryRecvError};

use bevy::prelude::*;

/// How many decoded frames may wait. Three covers a frame's hitch in either
/// direction without holding much: a 1080p frame is 8 MB.
const QUEUE: usize = 3;

/// One decoded frame: sRGB BGRA, rows top first, alpha opaque.
pub(crate) struct Frame {
    /// Seconds from the start, counting on across loops.
    pub time: f64,
    pub size: UVec2,
    pub bgra: Vec<u8>,
}

pub(crate) enum Decoded {
    Frame(Frame),
    /// A video that does not loop has no more frames.
    Ended,
    Failed(String),
}

/// What one [`Decoder::advance`] found.
#[derive(Default)]
pub(crate) struct Advance {
    /// The newest frame now due, if a new one is.
    pub frame: Option<Frame>,
    pub ended: bool,
    pub error: Option<String>,
}

pub(crate) struct Decoder {
    queue: Receiver<Decoded>,
    /// A frame taken off the queue that is not due yet.
    waiting: Option<Frame>,
    /// Where playback is, in the video's seconds. It starts at the first
    /// frame, so the time a file takes to open is not skipped over.
    clock: Option<f64>,
}

impl Decoder {
    /// Start decoding `file`.
    pub fn start(file: PathBuf, looping: bool) -> Self {
        let (send, queue) = sync_channel(QUEUE);
        let spawned = std::thread::Builder::new()
            .name("video decode".into())
            .spawn(move || crate::platform::decode(&file, looping, &send));
        let decoder = Self::from_queue(queue);
        if let Err(e) = spawned {
            error!("[video] could not start a decoding thread: {e}");
        }
        decoder
    }

    pub fn from_queue(queue: Receiver<Decoded>) -> Self {
        Self { queue, waiting: None, clock: None }
    }

    /// Move playback on by `seconds` (0 while paused) and take every frame
    /// that is due, keeping the newest. Frames that came late are skipped,
    /// not slowed down for: the video keeps to its own time.
    pub fn advance(&mut self, seconds: f64) -> Advance {
        let mut out = Advance::default();
        if let Some(clock) = self.clock.as_mut() {
            *clock += seconds.max(0.0);
        }
        loop {
            let frame = match self.waiting.take() {
                Some(f) => f,
                None => match self.queue.try_recv() {
                    Ok(Decoded::Frame(f)) => f,
                    Ok(Decoded::Ended) => {
                        out.ended = true;
                        break;
                    }
                    Ok(Decoded::Failed(e)) => {
                        out.error = Some(e);
                        break;
                    }
                    Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
                },
            };
            let clock = *self.clock.get_or_insert(frame.time);
            if frame.time <= clock {
                out.frame = Some(frame);
            } else {
                self.waiting = Some(frame);
                break;
            }
        }
        out
    }
}

/// Send `frame`, or say the player has gone (its queue was dropped).
pub(crate) fn hand_over(queue: &SyncSender<Decoded>, frame: Decoded) -> bool {
    queue.send(frame).is_ok()
}

/// The picture inside a decoded buffer, as top-first BGRA rows with opaque
/// alpha.
///
/// `stride` is the bytes from one row to the next as the decoder lays them,
/// padding included; negative is bottom-up, as Windows lays out RGB. `crop`
/// is the part of the buffer that is picture (`x, y, width, height`): an
/// H.264 frame is coded in 16-pixel blocks, so 1080 rows arrive as 1088 and
/// the last eight are not picture. RGB32's fourth byte is padding, not
/// coverage, so it is written opaque.
pub(crate) fn picture(buffer: &[u8], stride: i32, rows: u32, crop: (u32, u32, u32, u32)) -> Option<Vec<u8>> {
    let (x, y, width, height) = crop;
    let pitch = stride.unsigned_abs() as usize;
    if width == 0 || height == 0 || y + height > rows || (x + width) as usize * 4 > pitch {
        return None;
    }
    let mut out = Vec::with_capacity(width as usize * height as usize * 4);
    for row in y..y + height {
        let stored = if stride < 0 { rows - 1 - row } else { row };
        let start = stored as usize * pitch + x as usize * 4;
        let line = buffer.get(start..start + width as usize * 4)?;
        out.extend_from_slice(line);
    }
    for pixel in out.as_chunks_mut::<4>().0 {
        pixel[3] = 255;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(time: f64) -> Decoded {
        Decoded::Frame(Frame { time, size: UVec2::ONE, bgra: vec![0; 4] })
    }

    #[test]
    fn the_newest_due_frame_is_shown_and_a_later_one_waits() {
        let (send, queue) = sync_channel(8);
        let mut d = Decoder::from_queue(queue);
        for t in [0.0, 0.04, 0.08] {
            send.send(frame(t)).unwrap();
        }
        // The first frame starts the clock.
        assert_eq!(d.advance(0.0).frame.map(|f| f.time), Some(0.0));
        assert!(d.advance(0.01).frame.is_none(), "the next is not due for 30 ms");
        // A long frame skips one: the video keeps its own time.
        assert_eq!(d.advance(0.08).frame.map(|f| f.time), Some(0.08));
    }

    #[test]
    fn a_paused_video_holds_its_frame() {
        let (send, queue) = sync_channel(8);
        let mut d = Decoder::from_queue(queue);
        send.send(frame(0.0)).unwrap();
        send.send(frame(0.04)).unwrap();
        d.advance(0.0);
        for _ in 0..10 {
            assert!(d.advance(0.0).frame.is_none());
        }
    }

    #[test]
    fn the_end_and_a_failure_are_reported() {
        let (send, queue) = sync_channel(8);
        let mut d = Decoder::from_queue(queue);
        send.send(Decoded::Ended).unwrap();
        assert!(d.advance(0.0).ended);
        send.send(Decoded::Failed("no decoder".into())).unwrap();
        assert_eq!(d.advance(0.0).error.as_deref(), Some("no decoder"));
    }

    #[test]
    fn a_picture_is_cropped_turned_top_first_and_made_opaque() {
        // Three rows of two pixels, padded to three pixels a row, bottom-up.
        // Each pixel's blue byte is its row as stored.
        let mut buffer = Vec::new();
        for stored in 0..3u8 {
            for _ in 0..3 {
                buffer.extend_from_slice(&[stored, 0, 0, 0]);
            }
        }
        let out = picture(&buffer, -12, 3, (0, 0, 2, 2)).unwrap();
        // Top first: the stored last row comes first. The padding pixel and
        // the cropped row are gone.
        assert_eq!(out, vec![2, 0, 0, 255, 2, 0, 0, 255, 1, 0, 0, 255, 1, 0, 0, 255]);
        // Top-down needs no turning.
        assert_eq!(picture(&buffer, 12, 3, (1, 2, 1, 1)).unwrap(), vec![2, 0, 0, 255]);
        // A crop past the buffer is refused, not read out of bounds.
        assert!(picture(&buffer, 12, 3, (0, 2, 2, 2)).is_none());
    }
}
