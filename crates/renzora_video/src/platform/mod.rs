//! The platform's decoder. Each runs on the decoding thread and sends frames
//! and sound until the file ends (when it does not loop) or the player stops
//! listening.

#[cfg(windows)]
mod media_foundation;
#[cfg(windows)]
pub(crate) use media_foundation::decode;

/// Where there is no decoder yet (macOS, iOS, Android, Linux and the web are
/// to come): the video says so and shows nothing.
#[cfg(not(windows))]
pub(crate) fn decode(
    _file: &std::path::Path,
    _looping: bool,
    _max_height: u32,
    queue: &std::sync::mpsc::SyncSender<crate::decode::Decoded>,
    _sound: &std::sync::mpsc::SyncSender<crate::sound::Sound>,
) {
    crate::decode::hand_over(
        queue,
        crate::decode::Decoded::Failed("video is not supported on this platform yet".into()),
    );
}
