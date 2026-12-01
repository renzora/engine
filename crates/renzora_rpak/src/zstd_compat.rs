//! zstd decompression — one call, two implementations.
//!
//! The `zstd` crate builds a vendored libzstd through `cc`, and targeting
//! wasm32-unknown-unknown there is no libc sysroot for that C to compile
//! against: clang stops at `'stdlib.h' file not found` before it reaches any
//! Renzora code. So the web build decodes with `zrip` (pure Rust) instead.
//!
//! Decode-only is enough, not a downgrade: packing lives in `mod pack`, which is
//! already `cfg(not(target_arch = "wasm32"))` because export is a desktop
//! operation. The web runtime only ever *reads* `.rpak` archives.
//!
//! `zrip` is not new weight for the tree either — `renzora_rvg` decodes model
//! bodies with it on every platform, so the wasm build links one copy that was
//! going to be there regardless.

use std::io;

/// Decompress `src`, whose decompressed size the archive's index records as
/// `expected_len`. The caller still checks the length it gets back.
#[cfg(not(target_arch = "wasm32"))]
pub fn decode_all(src: &[u8], _expected_len: usize) -> io::Result<Vec<u8>> {
    zstd::decode_all(src)
}

/// Decompress `src`, whose decompressed size the archive's index records as
/// `expected_len`. The caller still checks the length it gets back.
///
/// `expected_len` caps the output rather than sizing the buffer up front: the
/// packer's frames do not record their own size, and a corrupt index must not
/// reserve gigabytes. A frame that decodes past it fails as soon as it does.
#[cfg(target_arch = "wasm32")]
pub fn decode_all(src: &[u8], expected_len: usize) -> io::Result<Vec<u8>> {
    zrip::decompress_with_limit(src, expected_len)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))
}
