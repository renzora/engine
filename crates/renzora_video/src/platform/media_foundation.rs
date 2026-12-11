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
//!
//! The sound comes from the same reader, decoded to 32-bit float stereo, and
//! the two are read in whatever order the file stores them. A second reader
//! for the sound would open the file twice and could fall out of step with
//! the first.

use std::path::Path;
use std::sync::mpsc::SyncSender;

use bevy::prelude::UVec2;
use windows::core::{Interface, HSTRING};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

use crate::decode::{hand_over, nv12, picture, scaled, Decoded, Frame, Picture, Yuv};
use crate::sound::{stereo, Sound};

const STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
const ANY: u32 = MF_SOURCE_READER_ANY_STREAM.0 as u32;

pub(crate) fn decode(
    file: &Path,
    looping: bool,
    max_height: u32,
    queue: &SyncSender<Decoded>,
    sound: &SyncSender<Sound>,
) {
    // SAFETY: COM and Media Foundation are started and stopped in pairs on
    // this thread, and every interface is dropped before `MFShutdown`, when
    // `play` returns.
    unsafe {
        let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let outcome = match MFStartup(MF_VERSION, MFSTARTUP_FULL) {
            Ok(()) => {
                let outcome = play(file, looping, max_height, queue, sound);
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
unsafe fn play(
    file: &Path,
    looping: bool,
    max_height: u32,
    queue: &SyncSender<Decoded>,
    sound: &SyncSender<Sound>,
) -> Result<(), String> {
    let url = HSTRING::from(file);
    // Where the current pass starts, in the video's time across loops.
    let mut offset = 0.0;
    loop {
        let reader =
            unsafe { open(&url, max_height) }.map_err(|e| format!("cannot open {}: {e}", file.display()))?;
        let mut format = unsafe { Format::of(&reader) }?;
        let video = unsafe { video_stream(&reader) };
        // A file with no sound, or one Windows cannot decode, plays silent.
        let mut hearing = unsafe { Hearing::open(&reader) };
        let (mut picture_done, mut sound_done) = (false, hearing.is_none());
        let (mut last, mut step, mut frames) = (0.0f64, 1.0 / 30.0, 0u32);
        while !(picture_done && sound_done) {
            let (mut index, mut flags, mut stamp, mut sample) = (0u32, 0u32, 0i64, None);
            unsafe { reader.ReadSample(ANY, 0, Some(&mut index), Some(&mut flags), Some(&mut stamp), Some(&mut sample)) }
                .map_err(|e| format!("decoding failed: {e}"))?;
            if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
                return Err("the decoder reported an error".into());
            }
            let changed = flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0;
            let ended = flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0;
            // In 100-nanosecond units.
            let time = stamp as f64 / 1e7;
            if index == video {
                if changed {
                    format = unsafe { Format::of(&reader) }?;
                }
                if let Some(sample) = sample {
                    if frames > 0 && time > last {
                        step = time - last;
                    }
                    (last, frames) = (time, frames + 1);
                    if let Some(picture) = unsafe { format.picture(&sample) } {
                        let frame = Frame { time: offset + time, size: format.size, picture };
                        if !hand_over(queue, Decoded::Frame(frame)) {
                            return Ok(());
                        }
                    }
                }
                picture_done |= ended;
            } else {
                if changed {
                    hearing = unsafe { Hearing::of(&reader) };
                }
                if let (Some(sample), Some(h)) = (sample, hearing.as_ref()) {
                    if let Some(samples) = unsafe { h.copy(&sample) } {
                        let heard = Sound { time: offset + time, rate: h.rate, samples };
                        if sound.send(heard).is_err() {
                            return Ok(());
                        }
                    }
                }
                sound_done |= ended || hearing.is_none();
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

/// A reader for the file's first video stream, in NV12 where it can be (RGB32
/// where not), scaled down to `max_height` rows when it is taller.
unsafe fn open(url: &HSTRING, max_height: u32) -> windows::core::Result<IMFSourceReader> {
    unsafe {
        let mut attributes = None;
        MFCreateAttributes(&mut attributes, 2)?;
        let attributes = attributes.ok_or_else(windows::core::Error::empty)?;
        // The advanced processor scales, and converts where RGB is asked
        // for, on the GPU with hardware decoding allowed.
        attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
        attributes.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
        let reader = MFCreateSourceReaderFromURL(url, &attributes)?;
        // The picture here, the sound in `Hearing::open`. Anything else (a
        // second audio track, subtitles) stays off: a stream left selected
        // and never read would fill up and stall the reader.
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        reader.SetStreamSelection(STREAM, true)?;
        let wanted = MFCreateMediaType()?;
        wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        // The size to scale to, when the video is taller than the cap. A
        // smaller picture is cheaper all the way: the read back, the copy,
        // and the upload every frame.
        let smaller = reader
            .GetNativeMediaType(STREAM, 0)
            .and_then(|t| t.GetUINT64(&MF_MT_FRAME_SIZE))
            .ok()
            .and_then(|packed| {
                let (width, height) = ((packed >> 32) as u32, packed as u32);
                let (w, h) = scaled(width, height, max_height);
                ((w, h) != (width, height)).then_some((w as u64) << 32 | h as u64)
            });
        // Best first: NV12 is what the decoder makes, 1.5 bytes a pixel and
        // nothing converted; RGB32 is 4, converted before it is handed over.
        // Scaled before full size, as a 4K picture even in NV12 is more than
        // a scaled one in RGB.
        let sizes = match smaller {
            Some(packed) => vec![Some(packed), None],
            None => vec![None],
        };
        let mut last = windows::core::Error::empty();
        for (size, subtype) in sizes.into_iter().flat_map(|s| [(s, MFVideoFormat_NV12), (s, MFVideoFormat_RGB32)]) {
            wanted.SetGUID(&MF_MT_SUBTYPE, &subtype)?;
            match size {
                Some(packed) => wanted.SetUINT64(&MF_MT_FRAME_SIZE, packed)?,
                None => {
                    let _ = wanted.DeleteItem(&MF_MT_FRAME_SIZE);
                }
            }
            match reader.SetCurrentMediaType(STREAM, None, &wanted) {
                Ok(()) => return Ok(reader),
                Err(e) => last = e,
            }
        }
        Err(last)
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
    /// NV12 (and what its numbers mean), or RGB32.
    nv12: Option<Yuv>,
}

impl Format {
    unsafe fn of(reader: &IMFSourceReader) -> Result<Self, String> {
        unsafe {
            let kind = reader.GetCurrentMediaType(STREAM).map_err(|e| format!("no video format: {e}"))?;
            let packed = kind.GetUINT64(&MF_MT_FRAME_SIZE).map_err(|e| format!("no frame size: {e}"))?;
            let (width, height) = ((packed >> 32) as u32, packed as u32);
            let is_nv12 = kind.GetGUID(&MF_MT_SUBTYPE).is_ok_and(|s| s == MFVideoFormat_NV12);
            // Absent, RGB is laid out bottom-up with no padding, and NV12
            // top-down a byte a pixel.
            let unsaid = if is_nv12 { width as i32 } else { -(width as i32 * 4) };
            let stride = kind.GetUINT32(&MF_MT_DEFAULT_STRIDE).map(|s| s as i32).unwrap_or(unsaid);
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
            let nv12 = is_nv12.then(|| Yuv {
                // Unsaid, HD video uses HD's matrix, as players assume.
                hd: kind
                    .GetUINT32(&MF_MT_YUV_MATRIX)
                    .map(|m| m == MFVideoTransferMatrix_BT709.0 as u32)
                    .unwrap_or(crop.3 >= 720),
                full_range: kind.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE).is_ok_and(|r| r == MFNominalRange_0_255.0 as u32),
            });
            let size = match nv12 {
                // Colour comes in 2 by 2 blocks: the crop is rounded in.
                Some(_) => UVec2::new(crop.2 & !1, crop.3 & !1),
                None => UVec2::new(crop.2, crop.3),
            };
            Ok(Self { rows: height, stride, crop, size, nv12 })
        }
    }

    /// The sample's picture, in whichever format the reader gives.
    unsafe fn picture(&self, sample: &IMFSample) -> Option<Picture> {
        unsafe {
            match self.nv12 {
                Some(colour) => self.copy_nv12(sample).map(|bytes| Picture::Nv12 { bytes, colour }),
                None => self.copy(sample).map(Picture::Bgra),
            }
        }
    }

    /// An NV12 sample's two planes, cropped and packed (`decode::nv12`).
    ///
    /// The colour plane starts after the brightness plane's rows, which are
    /// the format's height (a decoder's padded 1088 for a 1080 picture, the
    /// crop taking the picture out of it). A 2D buffer is asked its length
    /// so the slice never runs past what Windows handed over; a buffer too
    /// short for its format is refused by `nv12`, not read past.
    unsafe fn copy_nv12(&self, sample: &IMFSample) -> Option<Vec<u8>> {
        unsafe {
            let rows = self.rows as usize;
            let buffer = sample.ConvertToContiguousBuffer().ok()?;
            if let Ok(plane) = buffer.cast::<IMF2DBuffer2>() {
                let (mut top, mut pitch, mut start, mut length) =
                    (std::ptr::null_mut(), 0i32, std::ptr::null_mut(), 0u32);
                if plane.Lock2DSize(MF2DBuffer_LockFlags_Read, &mut top, &mut pitch, &mut start, &mut length).is_ok() {
                    let out = (pitch > 0).then(|| {
                        // From the top row to the end of the buffer.
                        let span = (length as usize).saturating_sub(top as usize - start as usize);
                        nv12(std::slice::from_raw_parts(top, span), pitch as usize, rows, self.crop)
                    });
                    let _ = plane.Unlock2D();
                    return out.flatten();
                }
            }
            let mut data = std::ptr::null_mut();
            let mut length = 0u32;
            buffer.Lock(&mut data, None, Some(&mut length)).ok()?;
            let bytes = std::slice::from_raw_parts(data, length as usize);
            let out = nv12(bytes, self.stride.unsigned_abs() as usize, rows, self.crop);
            let _ = buffer.Unlock();
            out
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

/// The index the picture's samples arrive under. Reading any stream answers
/// with the real index of the one read, never the "first video stream"
/// shorthand it was selected by.
unsafe fn video_stream(reader: &IMFSourceReader) -> u32 {
    unsafe {
        let mut index = 0;
        while let Ok(selected) = reader.GetStreamSelection(index) {
            let major = reader.GetCurrentMediaType(index).and_then(|t| t.GetMajorType());
            if selected.as_bool() && major.is_ok_and(|m| m == MFMediaType_Video) {
                return index;
            }
            index += 1;
        }
        0
    }
}

/// How the reader lays out the sound.
struct Hearing {
    rate: u32,
    channels: usize,
}

impl Hearing {
    /// Select the file's first sound and ask for it as float stereo, or `None`
    /// when it has none Windows can decode.
    unsafe fn open(reader: &IMFSourceReader) -> Option<Self> {
        unsafe {
            reader.SetStreamSelection(AUDIO, true).ok()?;
            let wanted = MFCreateMediaType().ok()?;
            wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio).ok()?;
            wanted.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float).ok()?;
            wanted.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2).ok()?;
            // A decoder that will not mix down keeps its own channels, and
            // `stereo` folds them.
            let set = reader.SetCurrentMediaType(AUDIO, None, &wanted).is_ok()
                || (wanted.DeleteItem(&MF_MT_AUDIO_NUM_CHANNELS).is_ok()
                    && reader.SetCurrentMediaType(AUDIO, None, &wanted).is_ok());
            match set.then(|| Self::of(reader)).flatten() {
                Some(hearing) => Some(hearing),
                None => {
                    // Selected and never read, it would stall the picture.
                    let _ = reader.SetStreamSelection(AUDIO, false);
                    None
                }
            }
        }
    }

    unsafe fn of(reader: &IMFSourceReader) -> Option<Self> {
        unsafe {
            let kind = reader.GetCurrentMediaType(AUDIO).ok()?;
            let rate = kind.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND).ok()?;
            let channels = kind.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS).ok()? as usize;
            (rate > 0 && channels > 0).then_some(Self { rate, channels })
        }
    }

    /// The sample's sound as stereo. Read as bytes, not cast to floats: the
    /// buffer's alignment is the decoder's business.
    unsafe fn copy(&self, sample: &IMFSample) -> Option<Vec<f32>> {
        unsafe {
            let buffer = sample.ConvertToContiguousBuffer().ok()?;
            let mut data = std::ptr::null_mut();
            let mut length = 0u32;
            buffer.Lock(&mut data, None, Some(&mut length)).ok()?;
            let bytes = std::slice::from_raw_parts(data, length as usize);
            let floats: Vec<f32> = bytes.as_chunks::<4>().0.iter().map(|b| f32::from_ne_bytes(*b)).collect();
            let _ = buffer.Unlock();
            Some(stereo(&floats, self.channels))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Decodes the first three seconds of the video at `RENZORA_VIDEO_SAMPLE`,
    /// when it is set, through the real Media Foundation: the frames come out
    /// at its size, in time order, with the picture's own colours. Nothing to
    /// decode without one (CI has no sample), so it passes.
    ///
    /// Read while it decodes, as a player does, keeping only the first frame:
    /// collecting a whole file first held every frame of a long 4K video in
    /// memory and then waited forever on the full queue.
    #[test]
    fn a_sample_video_decodes_through_media_foundation() {
        let Some(file) = std::env::var_os("RENZORA_VIDEO_SAMPLE") else { return };
        let (send, queue) = std::sync::mpsc::sync_channel(4);
        let (heard, sound) = std::sync::mpsc::sync_channel(64);
        // `RENZORA_VIDEO_SAMPLE_MAX` caps its height, to check the scaling.
        let max = std::env::var("RENZORA_VIDEO_SAMPLE_MAX").ok().and_then(|m| m.parse().ok()).unwrap_or(0);
        let path = std::path::PathBuf::from(&file);
        let started = std::time::Instant::now();
        let decoding = std::thread::spawn(move || decode(&path, false, max, &send, &heard));
        let (mut first, mut times, mut sounds, mut loud) = (None::<Frame>, Vec::new(), Vec::new(), false);
        let mut ended = false;
        // Until three seconds in, or the end. Dropping both queues after
        // stops the decoder at its next send.
        while times.last().is_none_or(|&t| t < 3.0) {
            while let Ok(s) = sound.try_recv() {
                assert!(s.samples.len() % 2 == 0);
                loud |= s.samples.iter().any(|v| v.abs() > 0.01);
                sounds.push((s.time, s.rate, s.samples.len()));
            }
            match queue.recv_timeout(std::time::Duration::from_millis(200)) {
                Ok(Decoded::Frame(f)) => {
                    times.push(f.time);
                    first.get_or_insert(f);
                }
                Ok(Decoded::Ended) => {
                    ended = true;
                    break;
                }
                Ok(Decoded::Failed(e)) => panic!("decoding failed: {e}"),
                // The decoder may be waiting on a full sound queue.
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        let took = started.elapsed().as_secs_f64();
        drop((queue, sound));
        decoding.join().unwrap();
        let first = first.expect("no frames");
        eprintln!(
            "{} frames of {} in {took:.2}s ({:.0} a second), last at {:.3}s, ended {ended}",
            times.len(),
            first.size,
            times.len() as f64 / took,
            times.last().unwrap()
        );
        // Its sound, when it has some: in time order, and not silence.
        if let Some(&(_, rate, _)) = sounds.first() {
            let seconds: f64 = sounds.iter().map(|&(_, r, n)| n as f64 / 2.0 / r as f64).sum();
            eprintln!("sound: {rate} Hz, {seconds:.3}s");
            assert!(sounds.windows(2).all(|w| w[1].0 >= w[0].0), "sound comes in time order");
            assert!(loud, "the sound is not silence");
        }
        assert!(times.windows(2).all(|w| w[1] > w[0]), "frames come in time order");
        let pixels = (first.size.x * first.size.y) as usize;
        // Not a blank picture: a decoder that produced nothing would.
        let (bytes, distinct) = match &first.picture {
            Picture::Bgra(bgra) => {
                assert_eq!(bgra.len(), pixels * 4);
                (bgra, bgra.as_chunks::<4>().0.iter().map(|p| &p[..]).collect::<std::collections::HashSet<_>>().len())
            }
            Picture::Nv12 { bytes, colour } => {
                eprintln!("NV12, {colour:?}");
                assert_eq!(bytes.len(), pixels * 3 / 2);
                (bytes, bytes[..pixels].iter().collect::<std::collections::HashSet<_>>().len())
            }
        };
        assert!(distinct > 16, "only {distinct} levels");
        // The first frame's raw bytes, to look at: the right way up, the
        // right colours.
        if let Some(dump) = std::env::var_os("RENZORA_VIDEO_SAMPLE_DUMP") {
            std::fs::write(dump, bytes).unwrap();
        }
        if let Some(expect) = std::env::var_os("RENZORA_VIDEO_SAMPLE_SIZE") {
            assert_eq!(format!("{}x{}", first.size.x, first.size.y), expect.to_string_lossy());
        }
    }
}
