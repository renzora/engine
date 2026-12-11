//! Windows: Media Foundation's Source Reader.
//!
//! The reader picks whichever decoder Windows has for the file (H.264, HEVC,
//! VP9 and AV1 where their extensions are installed, using the GPU's video
//! hardware when there is any), and its video processor converts the frames
//! to RGB32, so the engine never touches YUV. Each frame is copied out of the
//! reader's buffer into the queue; the copy is a few milliseconds a second
//! even at 1080p, far less than decoding.
//!
//! COM and Media Foundation are started and shut down by this thread for
//! itself, so a decoder never depends on what any other thread has set up.

use std::path::Path;
use std::sync::mpsc::SyncSender;

use bevy::prelude::UVec2;
use windows::core::{Interface, HSTRING};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

use crate::decode::{hand_over, picture, Decoded, Frame};

const STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

pub(crate) fn decode(file: &Path, looping: bool, queue: &SyncSender<Decoded>) {
    // SAFETY: COM and Media Foundation are started and stopped in pairs on
    // this thread, and every interface is dropped before `MFShutdown`, when
    // `play` returns.
    unsafe {
        let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let outcome = match MFStartup(MF_VERSION, MFSTARTUP_FULL) {
            Ok(()) => {
                let outcome = play(file, looping, queue);
                let _ = MFShutdown();
                outcome
            }
            Err(e) => Err(format!("Media Foundation did not start: {e}")),
        };
        if let Err(e) = outcome {
            hand_over(queue, Decoded::Failed(e));
        }
        if com {
            CoUninitialize();
        }
    }
}

/// Decode `file` into `queue`, again from the start each time it ends when it
/// loops, until the player stops listening.
unsafe fn play(file: &Path, looping: bool, queue: &SyncSender<Decoded>) -> Result<(), String> {
    let url = HSTRING::from(file);
    // Where the current pass starts, in the video's time across loops.
    let mut offset = 0.0;
    loop {
        let reader = unsafe { open(&url) }.map_err(|e| format!("cannot open {}: {e}", file.display()))?;
        let mut format = unsafe { Format::of(&reader) }?;
        let (mut last, mut step, mut frames) = (0.0f64, 1.0 / 30.0, 0u32);
        loop {
            let (mut flags, mut stamp, mut sample) = (0u32, 0i64, None);
            unsafe { reader.ReadSample(STREAM, 0, None, Some(&mut flags), Some(&mut stamp), Some(&mut sample)) }
                .map_err(|e| format!("decoding failed: {e}"))?;
            if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                format = unsafe { Format::of(&reader) }?;
            }
            if let Some(sample) = sample {
                // In 100-nanosecond units.
                let time = stamp as f64 / 1e7;
                if frames > 0 && time > last {
                    step = time - last;
                }
                (last, frames) = (time, frames + 1);
                if let Some(bgra) = unsafe { format.copy(&sample) } {
                    let frame = Frame { time: offset + time, size: format.size, bgra };
                    if !hand_over(queue, Decoded::Frame(frame)) {
                        return Ok(());
                    }
                }
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                break;
            }
            if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
                return Err("the decoder reported an error".into());
            }
        }
        if frames == 0 {
            return Err(format!("{} has no video frames Windows can decode", file.display()));
        }
        if !looping {
            hand_over(queue, Decoded::Ended);
            return Ok(());
        }
        // The next pass starts a frame after this one's last.
        offset += last + step;
    }
}

/// A reader for the file's first video stream, converting to RGB32.
unsafe fn open(url: &HSTRING) -> windows::core::Result<IMFSourceReader> {
    unsafe {
        let mut attributes = None;
        MFCreateAttributes(&mut attributes, 2)?;
        let attributes = attributes.ok_or_else(windows::core::Error::empty)?;
        // The advanced processor does the colour conversion, on the GPU with
        // hardware decoding allowed.
        attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
        attributes.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
        let reader = MFCreateSourceReaderFromURL(url, &attributes)?;
        // The picture only: an audio stream left selected would fill up
        // unread and stall the reader.
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        reader.SetStreamSelection(STREAM, true)?;
        let wanted = MFCreateMediaType()?;
        wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        wanted.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
        reader.SetCurrentMediaType(STREAM, None, &wanted)?;
        Ok(reader)
    }
}

/// How the reader lays out its frames.
struct Format {
    /// Rows in the buffer, the coded size's height.
    rows: u32,
    stride: i32,
    /// The picture inside the buffer: `x, y, width, height`.
    crop: (u32, u32, u32, u32),
    size: UVec2,
}

impl Format {
    unsafe fn of(reader: &IMFSourceReader) -> Result<Self, String> {
        unsafe {
            let kind = reader.GetCurrentMediaType(STREAM).map_err(|e| format!("no video format: {e}"))?;
            let packed = kind.GetUINT64(&MF_MT_FRAME_SIZE).map_err(|e| format!("no frame size: {e}"))?;
            let (width, height) = ((packed >> 32) as u32, packed as u32);
            // Absent, RGB is laid out bottom-up with no padding.
            let stride = kind.GetUINT32(&MF_MT_DEFAULT_STRIDE).map(|s| s as i32).unwrap_or(-(width as i32 * 4));
            // An `MFVideoArea`: two offsets of (fraction u16, whole i16),
            // then a width and height (i32 each).
            let mut area = [0u8; 16];
            let crop = match kind.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &mut area, None) {
                Ok(()) => {
                    let whole = |at: usize| i16::from_le_bytes([area[at], area[at + 1]]).max(0) as u32;
                    let int = |at: usize| i32::from_le_bytes(area[at..at + 4].try_into().unwrap_or_default()).max(0) as u32;
                    let (x, y) = (whole(2), whole(6));
                    let (w, h) = (int(8).min(width.saturating_sub(x)), int(12).min(height.saturating_sub(y)));
                    if w > 0 && h > 0 {
                        (x, y, w, h)
                    } else {
                        (0, 0, width, height)
                    }
                }
                Err(_) => (0, 0, width, height),
            };
            Ok(Self { rows: height, stride, crop, size: UVec2::new(crop.2, crop.3) })
        }
    }

    /// The sample's picture, or `None` for a buffer smaller than its format.
    /// Locked only for the copy.
    ///
    /// A 2D buffer is asked where its top row is and which way its rows run:
    /// that is the only layout Windows promises. Reading the processor's RGB32
    /// by the media type's stride (or the bottom-up default when it has none)
    /// turned every video upside down. The plain lock below is for a buffer
    /// that is not 2D.
    unsafe fn copy(&self, sample: &IMFSample) -> Option<Vec<u8>> {
        unsafe {
            let buffer = sample.ConvertToContiguousBuffer().ok()?;
            if let Ok(plane) = buffer.cast::<IMF2DBuffer>() {
                let (mut top, mut pitch) = (std::ptr::null_mut(), 0i32);
                if plane.Lock2D(&mut top, &mut pitch).is_ok() {
                    let span = pitch.unsigned_abs() as usize * self.rows as usize;
                    // The lowest address of the image: the top row when the
                    // rows run down, the bottom row when they run up.
                    let low = if pitch < 0 { top.offset(pitch as isize * (self.rows as isize - 1)) } else { top };
                    let bytes = std::slice::from_raw_parts(low, span);
                    let out = picture(bytes, pitch, self.rows, self.crop);
                    let _ = plane.Unlock2D();
                    return out;
                }
            }
            let mut data = std::ptr::null_mut();
            let mut length = 0u32;
            buffer.Lock(&mut data, None, Some(&mut length)).ok()?;
            let bytes = std::slice::from_raw_parts(data, length as usize);
            let out = picture(bytes, self.stride, self.rows, self.crop);
            let _ = buffer.Unlock();
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Decodes the video at `RENZORA_VIDEO_SAMPLE`, when it is set, through the
    /// real Media Foundation: the frames come out at its size, in time order,
    /// with the picture's own colours. Nothing to decode without one (CI has
    /// no sample), so it passes.
    #[test]
    fn a_sample_video_decodes_through_media_foundation() {
        let Some(file) = std::env::var_os("RENZORA_VIDEO_SAMPLE") else { return };
        let (send, queue) = std::sync::mpsc::sync_channel(512);
        decode(Path::new(&file), false, &send);
        let mut frames = Vec::new();
        let mut ended = false;
        while let Ok(item) = queue.try_recv() {
            match item {
                Decoded::Frame(f) => frames.push(f),
                Decoded::Ended => ended = true,
                Decoded::Failed(e) => panic!("decoding failed: {e}"),
            }
        }
        assert!(ended && !frames.is_empty());
        let first = &frames[0];
        eprintln!("{} frames of {}, last at {:.3}s", frames.len(), first.size, frames.last().unwrap().time);
        assert_eq!(first.bgra.len(), (first.size.x * first.size.y * 4) as usize);
        assert!(frames.windows(2).all(|w| w[1].time > w[0].time), "frames come in time order");
        // Not a blank picture: a decoder that produced nothing would.
        let distinct: std::collections::HashSet<&[u8]> = first.bgra.as_chunks::<4>().0.iter().map(|p| &p[..]).collect();
        assert!(distinct.len() > 16, "only {} colours", distinct.len());
        // The first frame's raw BGRA, to look at: the right way up, the right
        // colours.
        if let Some(dump) = std::env::var_os("RENZORA_VIDEO_SAMPLE_DUMP") {
            std::fs::write(dump, &first.bgra).unwrap();
        }
        if let Some(expect) = std::env::var_os("RENZORA_VIDEO_SAMPLE_SIZE") {
            assert_eq!(format!("{}x{}", first.size.x, first.size.y), expect.to_string_lossy());
        }
    }
}
