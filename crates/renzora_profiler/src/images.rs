//! Small pictures of the window while a profile records, so a slow frame can
//! be matched to what was on screen: a panel opening, a scene loading, an
//! effect switching on.
//!
//! Four a second, [`WIDTH`] pixels wide. The window is read back with Bevy's
//! screenshot, and shrunk in the observer by averaging 2x2 pixels at each
//! point of the small picture rather than copying the full image: a full copy
//! of a 1080p frame is about a millisecond on the main thread, which would
//! put a spike in the very profile the picture is meant to explain.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use bevy::prelude::*;
use bevy::render::render_resource::TextureFormat;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use renzora_companion_proto::frame::FrameImage;
use renzora_diagnostics_api::profiling;

/// The picture's width; the height follows the window's shape.
pub const WIDTH: u32 = 320;
const EVERY: Duration = Duration::from_millis(250);
/// A screenshot that has not come back by now (a minimized window) is given
/// up on, so pictures resume when the window is back.
const GIVE_UP: Duration = Duration::from_secs(2);

static PENDING: Mutex<Option<FrameImage>> = Mutex::new(None);
static IN_FLIGHT: AtomicBool = AtomicBool::new(false);

/// The newest picture, if one arrived since the last call.
pub(crate) fn take() -> Option<FrameImage> {
    PENDING.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// Ask for a picture every [`EVERY`] while recording.
pub(crate) fn request(mut commands: Commands, mut last: Local<Option<Instant>>) {
    if !profiling::is_recording() {
        *last = None;
        return;
    }
    let now = Instant::now();
    if last.is_some_and(|t| now.duration_since(t) < EVERY) {
        return;
    }
    if IN_FLIGHT.load(Ordering::Relaxed) && last.is_some_and(|t| now.duration_since(t) < GIVE_UP) {
        return;
    }
    *last = Some(now);
    IN_FLIGHT.store(true, Ordering::Relaxed);
    let at_ns = profiling::now_ns();
    commands.spawn(Screenshot::primary_window()).observe(move |captured: On<ScreenshotCaptured>| {
        IN_FLIGHT.store(false, Ordering::Relaxed);
        if let Some(image) = shrink(&captured.image, at_ns) {
            *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = Some(image);
        }
    });
}

/// The window's picture at [`WIDTH`], or `None` for a format this does not
/// read (the swapchain is 8-bit RGBA or BGRA everywhere the editor runs).
fn shrink(image: &Image, at_ns: u64) -> Option<FrameImage> {
    let bgra = match image.texture_descriptor.format {
        TextureFormat::Bgra8Unorm | TextureFormat::Bgra8UnormSrgb => true,
        TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb => false,
        _ => return None,
    };
    let data = image.data.as_ref()?;
    let (w, h) = (image.width(), image.height());
    if w < 2 || h < 2 || data.len() < (w * h * 4) as usize {
        return None;
    }
    let width = WIDTH.min(w);
    let height = (h * width / w).max(1);
    let mut rgb = Vec::with_capacity((width * height * 3) as usize);
    for y in 0..height {
        let sy = (y * h / height).min(h - 2);
        for x in 0..width {
            let sx = (x * w / width).min(w - 2);
            let mut sum = [0u32; 3];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let at = (((sy + dy) * w + sx + dx) * 4) as usize;
                let px = &data[at..at + 3];
                let (r, g, b) = if bgra { (px[2], px[1], px[0]) } else { (px[0], px[1], px[2]) };
                sum[0] += u32::from(r);
                sum[1] += u32::from(g);
                sum[2] += u32::from(b);
            }
            rgb.extend(sum.map(|s| (s / 4) as u8));
        }
    }
    Some(FrameImage { at_ns, width: width as u16, height: height as u16, rgb })
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::RenderAssetUsages;
    use bevy::render::render_resource::{Extent3d, TextureDimension};

    #[test]
    fn a_bgra_window_shrinks_to_rgb() {
        // 640x360, left half blue, right half red, as BGRA.
        let (w, h) = (640u32, 360u32);
        let mut data = Vec::with_capacity((w * h * 4) as usize);
        for _y in 0..h {
            for x in 0..w {
                data.extend(if x < w / 2 { [255, 0, 0, 255] } else { [0, 0, 255, 255] });
            }
        }
        let image = Image::new(
            Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            TextureDimension::D2,
            data,
            TextureFormat::Bgra8UnormSrgb,
            RenderAssetUsages::default(),
        );
        let small = shrink(&image, 7).unwrap();
        assert_eq!((small.width, small.height, small.at_ns), (320, 180, 7));
        assert_eq!(&small.rgb[..3], &[0, 0, 255], "blue on the left");
        let last = small.rgb.len() - 3;
        assert_eq!(&small.rgb[last..], &[255, 0, 0], "red on the right");
    }
}
