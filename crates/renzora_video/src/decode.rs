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
//!
//! The sound comes over a queue of its own, taken in up to a little past the
//! clock and kept until the clock has passed it (`sound`).

// The frame variants, the `nv12`/`picture`/`scaled` helpers and the
// `Decoded::Frame`/`Ended` variants are constructed only by the Windows Media
// Foundation decoder (`platform::media_foundation`) and in the tests below.
// On Linux, macOS and the other platforms the stub in `platform/mod.rs` only
// ever sends `Decoded::Failed`, so those items read as unused — scope the
// allow to non-Windows, non-test so Windows and test builds still catch real
// dead code.
#![cfg_attr(not(any(windows, test)), allow(dead_code))]

use std::path::PathBuf;
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TryRecvError};

use bevy::prelude::*;

use crate::sound::{Sound, Soundtrack};

/// How many decoded frames may wait. Three covers a frame's hitch in either
/// direction without holding much: a 1080p frame is 8 MB.
const QUEUE: usize = 3;

/// How many stretches of sound may wait. A stretch is a few tens of
/// milliseconds, so this is a few seconds: room for a file whose sound is
/// stored well ahead of its picture, without the decoder stopping on it.
const SOUND_QUEUE: usize = 128;

/// How far past the clock sound is taken in. More than a frame, so the sound
/// a frame plays is always there.
const SOUND_AHEAD: f64 = 0.5;

/// One decoded frame.
pub(crate) struct Frame {
    /// Seconds from the start, counting on across loops.
    pub time: f64,
    pub size: UVec2,
    pub picture: Picture,
}

/// A frame's pixels, rows top first.
pub(crate) enum Picture {
    /// sRGB BGRA, alpha opaque: written into the frame's image as it is.
    Bgra(Vec<u8>),
    /// The decoder's own format: a byte of brightness per pixel, then a pair
    /// of colour bytes per 2 by 2 block. 1.5 bytes a pixel against BGRA's 4,
    /// and no conversion before the decoder hands the frame over; the GPU
    /// turns it into colour (`convert`).
    Nv12 { bytes: Vec<u8>, colour: Yuv },
}

/// How an NV12 picture's numbers mean colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Yuv {
    /// HD's colour matrix (BT.709); otherwise SD's (BT.601).
    pub hd: bool,
    /// Brightness runs 0 to 255; otherwise 16 to 235, as video usually does.
    pub full_range: bool,
}

/// The picture inside a decoded NV12 buffer, cropped and packed: `width` by
/// `height` brightness bytes, then `width` by `height / 2` colour bytes.
///
/// `pitch` is the bytes from one row to the next in both planes, and `rows`
/// the rows the brightness plane has in the buffer, which may be more than
/// the picture's (1080 is coded as 1088): the colour plane starts after them.
/// The crop is rounded in to even numbers, as colour comes in 2 by 2 blocks.
pub(crate) fn nv12(buffer: &[u8], pitch: usize, rows: usize, crop: (u32, u32, u32, u32)) -> Option<Vec<u8>> {
    let even = |v: u32| (v & !1) as usize;
    let (x, y, width, height) = (even(crop.0), even(crop.1), even(crop.2), even(crop.3));
    if width == 0 || height == 0 || x + width > pitch || y + height > rows {
        return None;
    }
    let mut out = Vec::with_capacity(width * height * 3 / 2);
    for row in y..y + height {
        out.extend_from_slice(buffer.get(row * pitch + x..row * pitch + x + width)?);
    }
    let colour = pitch * rows;
    for row in y / 2..(y + height) / 2 {
        let start = colour + row * pitch + x;
        out.extend_from_slice(buffer.get(start..start + width)?);
    }
    Some(out)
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
    sound: Option<Receiver<Sound>>,
    track: Soundtrack,
    /// Where the clock went in the last [`Self::advance`]: the stretch of
    /// sound this frame plays.
    span: (f64, f64),
}

impl Decoder {
    /// Start decoding `file`, its picture (no taller than `max_height` rows,
    /// 0 for any) and its sound.
    pub fn start(file: PathBuf, looping: bool, max_height: u32) -> Self {
        let (send, queue) = sync_channel(QUEUE);
        let (heard, sound) = sync_channel(SOUND_QUEUE);
        let spawned = std::thread::Builder::new()
            .name("video decode".into())
            .spawn(move || crate::platform::decode(&file, looping, max_height, &send, &heard));
        let decoder = Self::from_queues(queue, Some(sound));
        if let Err(e) = spawned {
            error!("[video] could not start a decoding thread: {e}");
        }
        decoder
    }

    pub fn from_queues(queue: Receiver<Decoded>, sound: Option<Receiver<Sound>>) -> Self {
        Self { queue, waiting: None, clock: None, sound, track: Soundtrack::default(), span: (0.0, 0.0) }
    }

    /// Whether the last advance has sound to play: the clock moved, and
    /// there is sound held.
    pub fn hearing(&self) -> bool {
        self.span.1 > self.span.0 && !self.track.is_empty()
    }

    /// Add the sound of the last advance into `out` (stereo), spread over all
    /// of it, at `gain`.
    pub fn sound(&self, out: &mut [f32], gain: f32) {
        self.track.render(self.span.0, self.span.1, out, gain);
    }

    /// Move playback on by `seconds` (0 while paused) and take every frame
    /// that is due, keeping the newest. Frames that came late are skipped,
    /// not slowed down for: the video keeps to its own time.
    pub fn advance(&mut self, seconds: f64) -> Advance {
        let mut out = Advance::default();
        let before = self.clock;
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
        if let Some(now) = self.clock {
            self.span = (before.unwrap_or(now), now);
            self.track.forget_before(self.span.0);
            if let Some(sound) = &self.sound {
                // Always taken in, heard or not: the decoder waits on a full
                // queue, and would stop the picture with it.
                while self.track.end().is_none_or(|end| end <= now + SOUND_AHEAD) {
                    match sound.try_recv() {
                        Ok(s) => self.track.add(s),
                        Err(_) => break,
                    }
                }
            }
        }
        out
    }
}

/// The size to decode a `width` by `height` video at, no taller than
/// `max_height` (0 for any) and the same shape. Even both ways: the decoders'
/// scalers work on whole 2 by 2 blocks of colour.
pub(crate) fn scaled(width: u32, height: u32, max_height: u32) -> (u32, u32) {
    if max_height == 0 || height <= max_height || height == 0 {
        return (width, height);
    }
    let even = |v: f64| ((v / 2.0).round() as u32 * 2).max(2);
    (even(width as f64 * max_height as f64 / height as f64), even(max_height as f64))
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
        Decoded::Frame(Frame { time, size: UVec2::ONE, picture: Picture::Bgra(vec![0; 4]) })
    }

    #[test]
    fn an_nv12_picture_is_cropped_from_both_planes() {
        // 4 wide (pitch 6), 4 rows coded as 6: brightness bytes are 10 x row
        // plus column, colour bytes 100 + 10 x row plus column.
        let (pitch, rows) = (6usize, 6usize);
        let mut buffer = vec![0u8; pitch * rows * 3 / 2];
        for r in 0..rows {
            for c in 0..pitch {
                buffer[r * pitch + c] = (10 * r + c) as u8;
            }
        }
        for r in 0..rows / 2 {
            for c in 0..pitch {
                buffer[pitch * rows + r * pitch + c] = (100 + 10 * r + c) as u8;
            }
        }
        // The middle 2 by 2 block at (2, 2): its brightness, then the colour
        // pair of its one block (colour row 1, columns 2 and 3).
        let out = nv12(&buffer, pitch, rows, (2, 2, 2, 2)).unwrap();
        assert_eq!(out, vec![22, 23, 32, 33, 112, 113]);
        // An odd crop is rounded in to whole blocks.
        assert_eq!(nv12(&buffer, pitch, rows, (2, 2, 3, 3)).unwrap().len(), 6);
        // Past the buffer is refused.
        assert!(nv12(&buffer, pitch, rows, (4, 4, 4, 4)).is_none());
    }

    #[test]
    fn the_newest_due_frame_is_shown_and_a_later_one_waits() {
        let (send, queue) = sync_channel(8);
        let mut d = Decoder::from_queues(queue, None);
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
        let mut d = Decoder::from_queues(queue, None);
        send.send(frame(0.0)).unwrap();
        send.send(frame(0.04)).unwrap();
        d.advance(0.0);
        for _ in 0..10 {
            assert!(d.advance(0.0).frame.is_none());
        }
    }

    #[test]
    fn the_sound_played_is_where_the_clock_went_and_pausing_silences_it() {
        let (send, queue) = sync_channel(8);
        let (heard, sound) = sync_channel(8);
        let mut d = Decoder::from_queues(queue, Some(sound));
        send.send(frame(0.0)).unwrap();
        // One second of a 10 Hz ramp, left channel 0..10.
        heard.send(Sound { time: 0.0, rate: 10, samples: (0..10).flat_map(|i| [i as f32, 0.0]).collect() }).unwrap();
        d.advance(0.0);
        assert!(!d.hearing(), "the clock has not moved yet");
        d.advance(0.5);
        assert!(d.hearing());
        // Half a second over five samples: the ramp from 0 to 4.
        let mut out = vec![0.0; 10];
        d.sound(&mut out, 1.0);
        let left: Vec<f32> = out.iter().step_by(2).copied().collect();
        assert!(left.iter().zip([0.0, 1.0, 2.0, 3.0, 4.0]).all(|(a, b)| (a - b).abs() < 1e-4), "{left:?}");
        d.advance(0.0);
        assert!(!d.hearing(), "a paused video is silent");
    }

    #[test]
    fn a_tall_video_is_scaled_down_keeping_its_shape() {
        assert_eq!(scaled(3840, 2160, 1080), (1920, 1080));
        assert_eq!(scaled(1920, 1080, 1080), (1920, 1080), "not taller: untouched");
        assert_eq!(scaled(3840, 2160, 0), (3840, 2160), "0 keeps the file's size");
        // An odd shape still comes out even.
        assert_eq!(scaled(1000, 1001, 500), (500, 500));
        assert_eq!(scaled(4096, 1716, 720), (1718, 720));
    }

    #[test]
    fn the_end_and_a_failure_are_reported() {
        let (send, queue) = sync_channel(8);
        let mut d = Decoder::from_queues(queue, None);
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
